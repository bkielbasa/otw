//! DLLs loaded while a program runs: `LoadLibrary`, `GetProcAddress` and
//! `GetModuleFileName` for them.
//!
//! A genuine DLL is found on drive C: the way Windows searches (the
//! program's directory, the current directory, `C:\WINDOWS\SYSTEM`,
//! `C:\WINDOWS`), mapped at its preferred base or relocated, its imports
//! bound to other genuine DLLs (loaded the same way) or to the subsystem's
//! own functions, and its DllMain called.
//!
//! The system DLLs the subsystem reimplements (KERNEL32, USER32, OLE32 and
//! so on) are never loaded from disk, even when a genuine copy is there:
//! their handles are synthetic and their exports are dynamic thunks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::{
        loader,
        pe::{ImportName, PeImage},
    },
    win32::{crt, dlls, kernel32, prefer_rust_handler, ApiContext, GuestMemory, LoadedModule},
};

#[path = "module_load.rs"]
mod module_load;
use module_load::{Dependency, Key, Load, Work};

/// DLLs that only the subsystem provides. (COMCTL32 is the subsystem's
/// unless a genuine copy is installed, as Internet Explorer does.)
pub fn subsystem_only(dll: &str) -> bool {
    let name = dll.to_ascii_lowercase();
    let name = name.rsplit(['\\', '/']).next().unwrap_or(&name);
    let stem = name
        .strip_suffix(".dll")
        .or_else(|| name.strip_suffix(".drv"))
        .unwrap_or(name);
    matches!(
        stem,
        "kernel32"
            | "user32"
            | "gdi32"
            | "advapi32"
            | "shell32"
            | "comdlg32"
            | "ole32"
            | "winspool"
            | "wsock32"
            | "winsock"
            | "msvcrt20"
            | "rpcrt4"
            | "advpack"
            | "version"
            | "mpr"
            | "riched32"
            | "lz32"
            | "imm32"
            | "uxtheme"
            | "dwmapi"
            | "bcrypt"
            | "crypt32"
            | "wintrust"
            | "sensapi"
            | "msimg32"
            | "dbghelp"
            | "ntdll"
            | "mscoree"
    )
}

/// Those of the [`subsystem_only`] DLLs that Windows takes from itself
/// even when the program's folder has a file of the name (KnownDLLs and
/// the like; `knowndll1130.c`, #1130): such a file is not loaded with the
/// program. (The others, VERSION or UXTHEME, Windows does load from
/// there.)
pub fn known_dll(dll: &str) -> bool {
    let name = dll.to_ascii_lowercase();
    let name = name.rsplit(['\\', '/']).next().unwrap_or(&name);
    matches!(
        name.strip_suffix(".dll").unwrap_or(name),
        "kernel32" | "user32" | "gdi32" | "advapi32" | "shell32" | "comdlg32" | "ole32" | "rpcrt4" | "imm32" | "crypt32" | "wintrust" | "ntdll"
    )
}

/// Give a just-mapped module's `__declspec(thread)` data a TLS index and
/// a copy in every thread. Returns its TLS callbacks and the index.
fn setup_tls(memory: &mut dyn GuestMemory, base: u32) -> (Vec<u32>, Option<u32>) {
    let Some(pe) = memory.read_u32(base + 0x3C) else { return Default::default() };
    let x64 = memory.read_bytes(base + pe + 24, 2).is_some_and(|m| m == [0x0B, 0x02]);
    let directory = base + pe + 24 + if x64 { 112 } else { 96 } + 9 * 8;
    let rva = memory.read_u32(directory).unwrap_or(0);
    if rva == 0 {
        return Default::default();
    }
    let width = if x64 { 8 } else { 4 };
    let field = |memory: &mut dyn GuestMemory, index: u32| memory.read_u32(base + rva + index * width).unwrap_or(0);
    let (start, end, index_va, callbacks) = (field(memory, 0), field(memory, 1), field(memory, 2), field(memory, 3));
    let zero_fill = memory.read_u32(base + rva + 4 * width).unwrap_or(0);
    let data = if end > start { memory.read_bytes(start, (end - start) as usize).unwrap_or_default() } else { Vec::new() };
    // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
    let template = crate::kernel::sized::tls_template(&data, zero_fill);
    let index = memory.add_tls(&template);
    if let Some(index) = index {
        let _ = memory.write_u32(index_va, index);
    }
    let mut list = Vec::new();
    if callbacks != 0 {
        for slot in 0..64 {
            let callback = memory.read_ptr(callbacks + slot * width).unwrap_or(0) as u32;
            if callback == 0 {
                break;
            }
            list.push(callback);
        }
    }
    (list, index)
}

/// `LOAD_LIBRARY_AS_DATAFILE`: mapped for its resources only
/// (`datafile`, with `_AS_IMAGE_RESOURCE` and `_AS_DATAFILE_EXCLUSIVE`).
pub const AS_DATAFILE: u32 = crate::win32::datafile::AS_DATAFILE;

/// `LOAD_WITH_ALTERED_SEARCH_PATH`: a DLL given by its path has the DLLs
/// it needs looked for in its own folder first (not the program's).
pub const WITH_ALTERED_SEARCH_PATH: u32 = 0x8;

/// `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR`: the folder of a DLL given by its
/// path is searched first for what it needs, as with
/// [`WITH_ALTERED_SEARCH_PATH`]. OBS Studio loads its plugins so
/// (`0x1100`, with `_SEARCH_DEFAULT_DIRS`); obs-browser.dll needs
/// libcef.dll from its own folder (#1916).
pub const SEARCH_DLL_LOAD_DIR: u32 = 0x100;

/// The folders of the DLLs being loaded with an altered search path, by
/// process: where `find_dll` looks first while they and what they import
/// load.
fn altered_folders() -> std::sync::MutexGuard<'static, std::collections::HashMap<u32, Vec<Vec<u8>>>> {
    static FOLDERS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, Vec<Vec<u8>>>>> = std::sync::OnceLock::new();
    FOLDERS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Load (or find) a DLL: once more loaded (`modrefs`), until FreeLibrary.
/// Returns its module handle, or the Win32 error.
pub fn load_library(ctx: &ApiContext, memory: &mut dyn GuestMemory, requested: &str, flags: u32) -> Result<u32, u32> {
    // (What an unloaded DLL left goes first: its room may be wanted.)
    crate::win32::unload::settle(ctx, memory);
    // (What this load finds for what comes with it, kept until it ends.)
    let handle = load(ctx, memory, requested, flags, &mut Load::default())?;
    // (A data file's view counts no module.)
    if handle & 3 == 0 {
        crate::win32::modrefs::add(ctx, handle);
        crate::win32::procs::refresh_modules(ctx, memory);
    }
    Ok(handle)
}

/// [`load_library`], not counted.
fn load(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    requested: &str,
    flags: u32,
    session: &mut Load,
) -> Result<u32, u32> {
    let trimmed = requested.trim();
    // A file of a side-by-side assembly, whatever the flags: that one.
    let private = crate::win32::sxs::dll(ctx, memory.current_thread(), trimmed);
    // As a data file: a view of it, nothing loaded (#2420).
    if flags & crate::win32::datafile::FLAGS != 0 {
        return crate::win32::datafile::load(ctx, memory, private.as_deref().unwrap_or(trimmed), flags);
    }
    if let Some(path) = private {
        return load_library_from(ctx, memory, &path, flags, true, session);
    }
    load_library_from(ctx, memory, trimmed, flags, false, session)
}

/// `private`: `requested` is the path a side-by-side assembly has the DLL
/// at (`sxs`).
fn load_library_from(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    requested: &str,
    flags: u32,
    private: bool,
    session: &mut Load,
) -> Result<u32, u32> {
    let requested = requested.trim();
    let file = file_name(requested);
    let has_ext = file.contains('.');
    // An API set Windows hosts in a native DLL override (#2129): that DLL.
    if let Some(host) = has_ext
        .then(|| crate::win32::native_dlls::api_set_native(&file, memory.ptr_size() == 8, crate::win32::theme::themed(ctx)))
        .flatten()
    {
        return load_library_from(ctx, memory, host, flags, false, session);
    }
    // An API set name (api-ms-win-*) is its host DLL.
    if let Some(host) = has_ext.then(|| kernel32::api_set_module(&file)).flatten() {
        if let Some(handle) = kernel32::process_module_handle(ctx, host) {
            return Ok(handle);
        }
    }
    if let Some(base) = find_loaded_at(ctx, requested, private) {
        return Ok(base);
    }
    // Asked for by a DLL that is being told it goes, itself or one that
    // goes with it: ERROR_NOT_ENOUGH_MEMORY (`unload2599.c`). (Another
    // thread, which on Windows waits for the unload, gets the file's DLL
    // mapped anew at once.)
    let thread = memory.current_thread();
    let going = ctx.modules.borrow().iter().find(|m| m.going && same_name(&m.name, &file)).map(|m| m.image_base);
    if going.is_some_and(|base| crate::win32::modrefs::unloaded_by(ctx, base) == Some(thread)) {
        return Err(8);
    }
    // A native DLL override (#2124): the developer's file, named or not.
    let native = has_ext.then(|| native_file(ctx, memory, &file)).flatten();
    if native.is_none() && has_ext && subsystem_only(&file) {
        return kernel32::process_module_handle(ctx, &file).ok_or(126);
    }
    let is_native = native.is_some();
    // Asked for by its name alone: one of OTW's own that the process has
    // loaded is found so, as any loaded DLL (#3046).
    let by_name = !private && !requested.contains(['\\', '/', ':']);
    if !is_native && by_name {
        if let Some(handle) = crate::win32::modrefs::builtin_loaded(ctx, &file) {
            return Ok(handle);
        }
    }
    // A DLL to run is of the process's kind.
    let wanted = Some(Bitness::of(memory));
    // A big DLL loaded where its image's pages can be shared is read in
    // parts, as its pages are touched (#1952).
    let in_parts = memory.can_share_pages();
    // What this load parsed of it when it looked for what a DLL needs.
    let mut kept = None;
    let found = match native {
        Some(native) => Ok(native),
        None => {
            let key = Key::of(ctx, requested, wanted, in_parts);
            match session.take(&key) {
                Some(dependency) => {
                    kept = Some((dependency.image, dependency.own));
                    Ok(dependency.found)
                }
                None => find_at(ctx, &key, has_root(requested), wanted, &mut |guest| brokered_read(ctx, memory, guest), in_parts),
            }
        }
    };
    // OTW's own DLL, for a search that found no file of the name.
    let own_dll = || {
        let handle = kernel32::process_module_handle(ctx, &file).filter(|_| has_ext && !private && !crate::win32::modrefs::hidden(ctx, &file))?;
        if by_name {
            crate::win32::modrefs::builtin_given(ctx, &file, handle);
        }
        Some(handle)
    };
    let found = match found {
        Ok(found) => found,
        // It is there, and there is no memory for it (#2853).
        Err(NO_MEMORY) => return Err(NO_MEMORY),
        // A DLL with Rust handlers but no genuine copy (SHLWAPI, OLEAUT32).
        // (A file an assembly lists and has not got is nowhere else.)
        Err(_) => return own_dll().ok_or(NOT_FOUND),
    };
    if let Some(base) = ctx
        .modules
        .borrow()
        .iter()
        .find(|m| !m.going && !m.path.is_empty() && m.path.eq_ignore_ascii_case(&found.guest))
        .map(|m| m.image_base)
    {
        return Ok(base);
    }
    // Not while a handle writes the file, or does not share reading it
    // (`image2451.c`, #2451): ERROR_SHARING_VIOLATION.
    if !is_native {
        crate::win32::shares::with(|s| s.may_load(&found.host.to_string_lossy()))?;
    }
    let (image, kept_own) = match kept {
        Some((image, own)) => (std::sync::Arc::unwrap_or_clone(image), Some(own)),
        None => (found.parse().map_err(|_| 193u32)?, None), // ERROR_BAD_EXE_FORMAT
    };
    // A .NET assembly of IL only, built for any CPU (PE32), loads in a
    // 64-bit process as well: mapped, with nothing of it to run or bind
    // (the .NET runtime loads assemblies this way).
    let nothing_runs = !image.is64 && memory.ptr_size() == 8 && image.is_il_only();
    // A 64-bit process loads only 64-bit DLLs, a 32-bit one 32-bit DLLs;
    // a system DLL of the other kind is the subsystem's own. (Resources
    // are read from either, as a data file: `datafile`.)
    if (image.is64 != (memory.ptr_size() == 8) || image.is_arm64() != memory.is_arm64()) && !nothing_runs {
        return own_dll().ok_or(193);
    }
    // What its own manifest depends on is active while it loads.
    let own = match kept_own {
        _ if nothing_runs || is_native => None,
        Some(own) => own,
        None => crate::win32::sxs::of_dll_at(&image, &found.host, &found.guest, found.file.is_some())?,
    };
    let pid = ctx.shared.borrow().pid;
    let altered = flags & (WITH_ALTERED_SEARCH_PATH | SEARCH_DLL_LOAD_DIR) != 0 && requested.contains(['\\', '/', ':']);
    if altered {
        let folder = found.guest[..found.guest.iter().rposition(|&b| b == b'\\').unwrap_or(0)].to_vec();
        altered_folders().entry(pid).or_default().push(folder);
    }
    let own = own.map(|context| crate::win32::sxs::dll_loads(ctx, thread, context));
    let result = place(ctx, memory, file, found, image, Placed { nothing_runs, is_native, private }, session);
    if let Some(own) = own {
        crate::win32::sxs::dll_loaded(ctx, thread, own);
    }
    if altered {
        let mut folders = altered_folders();
        if let Some(stack) = folders.get_mut(&pid) {
            stack.pop();
            if stack.is_empty() {
                folders.remove(&pid);
            }
        }
    }
    result
}

/// ERROR_NOT_ENOUGH_MEMORY and ERROR_MOD_NOT_FOUND.
const NO_MEMORY: u32 = 8;
const NOT_FOUND: u32 = 126;

/// What [`load_library_from`] knows of the DLL it [`place`]s.
struct Placed {
    nothing_runs: bool,
    is_native: bool,
    private: bool,
}

/// Address space for an x64 DLL linked above 4 GiB where such DLLs go
/// (`kernel::dll_base`, #2739). None for any other image, and when there
/// is no room.
fn map_at_the_top(memory: &mut dyn GuestMemory, image: &PeImage) -> Option<u32> {
    use crate::kernel::dll_base;
    if !dll_base::wanted(image) {
        return None;
    }
    // (`mapped` has the last address of each range.)
    let taken: Vec<(u64, u64)> = memory.mapped().into_iter().map(|(first, last)| (first, last.saturating_add(1))).collect();
    let base = dll_base::place(image.size_of_image, &taken)?;
    memory.map_exact(base, image.size_of_image).then_some(base)
}

/// Maps the DLL found, with what it needs, and runs its DllMain.
fn place(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    file: String,
    found: FoundDll,
    image: PeImage,
    kind: Placed,
    session: &mut Load,
) -> Result<u32, u32> {
    let Placed { nothing_runs, is_native, private } = kind;
    // Everything it needs is there, or nothing of it is loaded. (Not
    // looked for again for a DLL this load has looked through already.)
    // (A native override is another file than the drive's of that path.)
    if !nothing_runs && (is_native || !session.is_checked(&found.guest)) {
        if let Some(missing) = missing_dependency(ctx, memory, &image, session)? {
            if trace() || is_native {
                eprintln!("[module] {file}: {missing}");
            }
            return Err(missing.error());
        }
    }
    if image.size_of_image < image.size_of_headers {
        return Err(193);
    }
    let mut image = image;
    let base = match map_at_the_top(memory, &image) {
        Some(base) => {
            // (What its header says once it is laid out.)
            image.image_base = base;
            base
        }
        None => memory.map_region(image.image_base, image.size_of_image).ok_or(8u32)?, // ERROR_NOT_ENOUGH_MEMORY
    };
    // A big DLL's image is laid out once and its pages shared by the
    // processes that load it at this base (copy-on-write); others are laid
    // out and relocated a part at a time, straight into the process.
    let shared = found
        .identity
        .as_deref()
        .filter(|_| memory.can_share_pages() && !nothing_runs)
        .and_then(|identity| shared_image(&file, &image, identity, base, found.file.clone()));
    if !shared.is_some_and(|pages| memory.map_shared_pages(base, &pages)) {
        // Laid out into the process: from the whole file.
        if let Err(error) = lay_out(memory, &file, &found, &image, base) {
            // (Its address space goes back: nothing of it is loaded.)
            memory.unmap(base, image.size_of_image);
            return Err(error);
        }
    }
    if image.high_base().is_some() {
        // Another program loaded as a module, linked above 4 GiB: it is
        // here alone, so its header must not say it is mapped up there as
        // well, as the process's own program is (`images::high_base`).
        let _ = memory.read_u32(base + 0x3C).and_then(|pe| memory.write_u64(base + pe + 24 + 24, u64::from(base)));
    }
    let mut module = LoadedModule::at(file.clone(), &image, base);
    module.path = found.guest;
    module.private = private;
    let native_host = is_native.then(|| found.host.clone());
    if nothing_runs {
        // Nothing of it runs: not even for new threads (an IL-only
        // assembly's entry jumps through an import left unbound).
        module.entry = 0;
    }
    ctx.modules.borrow_mut().push(module);
    // Its file refuses a writer and a delete while it is loaded (#2451).
    crate::win32::modrefs::mapped(ctx, base, (!is_native).then(|| found.host.clone()));
    if trace() {
        eprintln!("[module] {file} at {base:#010x}");
    }
    if nothing_runs {
        crate::win32::modrefs::ready(ctx, base);
        return Ok(base);
    }

    // A native DLL's imports no DLL gave (#2124).
    let mut unbound = Vec::new();
    for dll in &image.imports {
        let target = if subsystem_only(&dll.dll) && !crate::win32::native_dlls::overridden(&dll.dll) {
            if let Some(own) = kernel32::process_module_handle(ctx, &file_name(&dll.dll)) {
                crate::win32::modrefs::needs_builtin_handle(ctx, base, own);
            }
            None
        } else {
            match load(ctx, memory, &dll.dll, 0, session) {
                Ok(handle) if is_genuine(ctx, handle) => {
                    crate::win32::modrefs::needs(ctx, base, handle);
                    Some(handle)
                }
                Ok(handle) => {
                    crate::win32::modrefs::needs_builtin(ctx, base, &file_name(&dll.dll));
                    crate::win32::modrefs::needs_builtin_handle(ctx, base, handle);
                    None
                }
                // (One a search does not find is there for this import.)
                Err(_) => {
                    let file = file_name(&dll.dll);
                    if let Some(own) = kernel32::process_module_handle(ctx, &file).filter(|_| crate::win32::modrefs::hidden(ctx, &file)) {
                        crate::win32::modrefs::builtin_given(ctx, &file, own);
                        crate::win32::modrefs::needs_builtin(ctx, base, &file);
                        crate::win32::modrefs::needs_builtin_handle(ctx, base, own);
                    }
                    None
                }
            }
        };
        for (index, name) in dll.names.iter().enumerate() {
            let genuine = target
                .filter(|_| !prefer_rust_handler(&dll.dll, name))
                .and_then(|handle| proc_address(ctx, memory, handle, name, 0));
            if genuine.is_none() && trace() && !crate::win32::has_implementation(&dll.dll, name) {
                eprintln!("[module] {file}: missing {}!{}", dll.dll, name.display());
            }
            if genuine.is_none() && native_host.is_some() {
                unbound.push((dll.dll.clone(), name.clone()));
            }
            // MSVCRT's variables are data, not functions (libvlccore's
            // `_sys_errlist`, #158).
            let genuine = match genuine {
                None if crate::win32::crt_base::is_msvcrt(&dll.dll) => name.as_str().and_then(|n| dlls::registry::crt().msvcrt_variable(ctx, memory, n)),
                found => found,
            };
            let address = genuine.or_else(|| crate::win32::sysaddr::of_import(ctx, memory, &dll.dll, name)).unwrap_or(0);
            let size = memory.ptr_size();
            let slot = base
                .wrapping_add(dll.first_thunk_rva)
                .wrapping_add(index as u32 * size);
            memory.write_ptr(slot, u64::from(address));
        }
    }
    if let Some(host) = &native_host {
        crate::win32::native_dlls::note_loaded(ctx, &file, &image, base, host, &unbound);
    }
    // Relocated and bound: its pages get their sections' rights before any
    // of its code runs (#1433; the TLS index below is OTW's own write).
    crate::win32::vmem::images::note_loaded(ctx, memory, base);
    crate::win32::vmem::images::give_rights(ctx, memory, base);

    if file.eq_ignore_ascii_case("comctl32.dll") {
        crate::win32::user::yield_common_controls(ctx);
    }
    // Static thread-local storage: an index of its own and a copy in every
    // thread; then the TLS callbacks (C++ thread_local initialisation).
    let (callbacks, tls_index) = setup_tls(memory, base);
    if let Some(module) = ctx.modules.borrow_mut().iter_mut().find(|m| m.image_base == base) {
        module.thread_local = tls_index.is_some() || !callbacks.is_empty();
        module.tls_callbacks = callbacks;
        module.tls_index = tls_index;
    }
    // (Never unloaded: `unload`.)
    if is_native || file.eq_ignore_ascii_case("comctl32.dll") {
        crate::win32::modrefs::pin(ctx, base);
    }
    let result = crate::win32::dll_notices::attach(ctx, memory, base);
    if trace() {
        eprintln!("[module] {file} DllMain -> {result:?}");
    }
    if result == Some(0) {
        crate::win32::unload::refused(ctx, memory, base);
        return Err(1114); // ERROR_DLL_INIT_FAILED
    }
    crate::win32::dll_notices::initialised(ctx, base);
    crate::win32::modrefs::ready(ctx, base);
    Ok(base)
}

/// The DLL `found` (its `image`) laid out into the process at `base`, from
/// the whole file; else the error the load fails with.
fn lay_out(memory: &mut dyn GuestMemory, name: &str, found: &FoundDll, image: &PeImage, base: u32) -> Result<(), u32> {
    let whole = if found.file.is_some() { Some(found.parse_whole()?) } else { None };
    match loader::map_image_into(name, whole.as_ref().unwrap_or(image), memory, base) {
        Ok(true) => Ok(()),
        Ok(false) | Err(loader::LoadError::NoMemory(_)) => Err(NO_MEMORY),
        Err(_) => Err(193), // ERROR_BAD_EXE_FORMAT
    }
}

/// What a DLL about to be loaded needs that is missing: a DLL that is
/// neither loaded, on disk, nor the system's, or a function one lacks.
/// An error when one is there and there is no memory to read it.
fn missing_dependency(ctx: &ApiContext, memory: &mut dyn GuestMemory, image: &PeImage, session: &mut Load) -> Result<Option<dlls::Missing>, u32> {
    let x64 = image.is64;
    // (As the loads of them read them: what is found here is loaded from.)
    let in_parts = memory.can_share_pages();
    // The DLLs looked into, by name: the first of each has all it imports
    // looked for.
    let mut walked = std::collections::HashMap::new();
    let wanted = Bitness { x64, arm64: image.is_arm64() };
    let thread = memory.current_thread();
    // The contexts of the DLLs that come with it, by the number `File` gives
    // each (1 and up); 0: what is active.
    let mut contexts: Vec<Option<std::sync::Arc<crate::win32::sxs::Context>>> = vec![None];
    let mut short = false;
    let missing = dlls::missing_dependency(image, &mut |name, by| {
        let private = crate::win32::sxs::dll_for(ctx, thread, contexts[by].as_ref(), name);
        let dll = private.as_deref().unwrap_or(name);
        if let Some(base) = find_loaded_at(ctx, dll, private.is_some()) {
            return Some(dlls::Found::Loaded(Box::new(move |name: &ImportName| {
                let modules = ctx.modules.borrow();
                let Some(module) = modules.iter().find(|m| m.image_base == base) else {
                    // The subsystem's own: it answers for what it lacks.
                    return true;
                };
                match name {
                    ImportName::ByName(name) => module.exports_by_name.contains_key(name) || module.forwards_by_name.contains_key(name),
                    ImportName::Ordinal(ordinal) => {
                        module.exports_by_ordinal.contains_key(ordinal) || module.forwards_by_ordinal.contains_key(ordinal)
                    }
                }
            })));
        }
        // (Its exports and imports only: a big one is read in parts.)
        let key = Key::of(ctx, dll, Some(wanted), in_parts);
        if session.kept(&key).is_none() {
            let dependency = find_at(ctx, &key, has_root(dll), Some(wanted), &mut |guest| brokered_read(ctx, memory, guest), in_parts);
            short |= matches!(dependency, Err(NO_MEMORY));
            let dependency = dependency.ok()?;
            let found = dependency.parse().ok().filter(|found| found.is64 == x64 && found.is_arm64() == image.is_arm64())?;
            let Ok(own) = crate::win32::sxs::of_dll_at(&found, &dependency.host, &dependency.guest, dependency.file.is_some()) else {
                return Some(dlls::Found::SideBySide);
            };
            session.keep(key.clone(), Dependency { found: dependency, image: std::sync::Arc::new(found), own });
        }
        let kept = session.kept(&key)?;
        walked.entry(file_name(name).to_ascii_lowercase()).or_insert_with(|| kept.found.guest.clone());
        contexts.push(kept.own.clone().or_else(|| contexts[by].clone()));
        Some(dlls::Found::File(kept.image.clone(), contexts.len() - 1))
    });
    if short {
        return Err(NO_MEMORY);
    }
    if missing.is_none() {
        session.checked(walked.into_values().collect());
    }
    Ok(missing)
}

/// The pages of `image` laid out and relocated for `base`, shared by every
/// process that maps that file there (`identity`: its path, size and
/// time). None when there is no memory for them. With `in_parts` (the
/// image parsed from it, `PeImage::parse_file`) the pages are laid out
/// from that file as they are first touched (#1952), else at once.
pub fn shared_image(
    file: &str,
    image: &PeImage,
    identity: &str,
    base: u32,
    in_parts: Option<FileInParts>,
) -> Option<std::sync::Arc<crate::kernel::memory::SharedPages>> {
    use crate::kernel::memory::{shared_pages, FillPages, SharedPages};
    shared_pages(&format!("image {identity} at {base:#x}"), || {
        if let Some(open) = in_parts {
            let source = crate::kernel::lazy_pages::ImageSource::new(file, image, base, Box::new(open)).ok()?;
            return SharedPages::lazy(image.size_of_image as usize, Box::new(source));
        }
        let mut pages = SharedPages::new(image.size_of_image as usize)?;
        let filled = loader::map_image_into(file, image, &mut FillPages { pages: &mut pages, base }, base).ok()?;
        filled.then_some(pages)
    })
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_MODULES").is_some()
}

fn is_genuine(ctx: &ApiContext, handle: u32) -> bool {
    ctx.modules.borrow().iter().any(|m| m.image_base == handle)
}

/// Whether `requested` has a drive or starts at a root (`C:\...`, `C:...`,
/// `\...`, `\\...`), so it names one place and is not looked for across the
/// DLL search folders (`.\leaf.dll` and `sub\leaf.dll` are relative, #2688).
pub(crate) fn has_root(requested: &str) -> bool {
    requested.starts_with(['\\', '/']) || requested.contains(':')
}

/// `requested` with `.dll` added when its last path component has no `.`.
pub(crate) fn with_dll_ext(requested: &str) -> Vec<u8> {
    let last = requested.rsplit(['\\', '/']).next().unwrap_or(requested);
    let mut bytes = requested.as_bytes().to_vec();
    if !last.is_empty() && !last.contains('.') {
        bytes.extend_from_slice(b".dll");
    }
    bytes
}

/// `path` made a clean full guest path (`GetFullPathName`), with any
/// trailing dots or blanks stripped (`leaf.dll.` is `leaf.dll`, #2688).
pub(crate) fn clean_path(ctx: &ApiContext, path: &[u8]) -> Vec<u8> {
    if path.starts_with(b"\\\\?\\") {
        return crt::absolute(ctx, path);
    }
    let mut full = crt::full_path_name_for(ctx, crt::without_device_prefix(path));
    if !full.starts_with(b"\\\\.\\") {
        while full.last().is_some_and(|&b| b == b'.' || b == b' ') {
            full.pop();
        }
    }
    full
}

/// The last path component, with `.dll` added when there is no extension.
pub(crate) fn file_name(requested: &str) -> String {
    let file = requested.rsplit(['\\', '/']).next().unwrap_or(requested);
    if file.is_empty() || file.contains('.') {
        file.trim_end_matches(['.', ' ']).to_owned()
    } else {
        format!("{file}.dll")
    }
}

/// The loaded DLL `requested` names, one of no side-by-side assembly.
pub(crate) fn find_loaded(ctx: &ApiContext, requested: &str) -> Option<u32> {
    find_loaded_at(ctx, requested, false)
}

/// The loaded DLL `requested` names: with `private`, the path a
/// side-by-side assembly has it at. An assembly's DLL is known by its path
/// alone, others by their last part.
pub(crate) fn find_loaded_at(ctx: &ApiContext, requested: &str, private: bool) -> Option<u32> {
    let path = || clean_path(ctx, &with_dll_ext(requested));
    let path = (private || has_root(requested)).then(path).unwrap_or_default();
    let file = file_name(requested);
    let named = |m: &LoadedModule| {
        if private || m.private { m.path.eq_ignore_ascii_case(&path) } else { same_name(&m.name, &file) }
    };
    // (Not one being unloaded.)
    ctx.modules.borrow().iter().find(|m| !m.going && named(m)).map(|m| m.image_base)
}

/// Whether a module's `name` and `file` ([`file_name`]) are the same file
/// name, in any case.
fn same_name(one: &str, file: &str) -> bool {
    let one = one.rsplit(['\\', '/']).next().unwrap_or(one);
    otw_fs::filesystem::same_name(one, file)
}

/// The folders Windows looks for DLLs in after the program's own: the
/// system folder (OTW's is Windows 95's `SYSTEM`; 64-bit installers may use
/// NT's `System32`), then the Windows folder.
pub const SYSTEM_FOLDERS: [&str; 3] = ["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS"];

/// 64-bit Windows' system folder for 32-bit programs: a 32-bit process
/// asking for `System32` is shown this folder (the file system
/// redirector), so the 32-bit DLLs live there under the same names as the
/// 64-bit ones in `System32` (the .NET Framework's `*_clr0400.dll`, #444).
/// A 32-bit process looks here before `SYSTEM32`.
pub const SYSWOW64: &str = crt::SYSWOW64;

/// The kind of process a DLL is loaded into, and so the kind of DLL file
/// a search by name takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Bitness {
    pub x64: bool,
    pub arm64: bool,
}

impl Bitness {
    /// The process's own.
    pub fn of(memory: &dyn GuestMemory) -> Bitness {
        Bitness { x64: memory.ptr_size() == 8, arm64: memory.is_arm64() }
    }

    /// Whether a file found by name is one this process can load: a PE of
    /// its own kind, or (in a 64-bit process) a .NET assembly of IL only
    /// built for any CPU. Windows' loader goes on searching past a DLL of
    /// the other kind (a 64-bit DLL on the PATH of a 32-bit program); a
    /// file that is no PE at all is taken, and refused when it is loaded.
    pub fn fits(self, bytes: &[u8]) -> bool {
        let u16_at = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let Some(pe) = bytes.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return true };
        if bytes.get(pe..pe + 4) != Some(b"PE\0\0".as_slice()) {
            return true;
        }
        let (Some(machine), Some(magic)) = (u16_at(pe + 4), u16_at(pe + 24)) else { return true };
        let is64 = magic == 0x20B;
        if is64 != self.x64 {
            return self.x64
                && machine == crate::kernel::pe::IMAGE_FILE_MACHINE_I386
                && crate::kernel::clrimage::clr_flags(bytes).is_some_and(|flags| flags & crate::kernel::clrimage::ILONLY != 0);
        }
        (machine == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64) == self.arm64
    }
}

/// Whether a sandboxed process whose token may not read the DLL at
/// `guest` may load it all the same: Windows' loader opens a DLL with
/// NtOpenFile, which the process's broker intercepts, and the broker
/// opens it for the process when its policy allows (the program's and
/// the system's folders). OTW's loader reads the file itself; it asks the
/// broker the same way, and reads the file when the broker opened it.
fn brokered_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, guest: &[u8]) -> bool {
    use crate::win32::ntfile;
    let path = String::from_utf8_lossy(guest).into_owned();
    // FILE_SHARE_READ, FILE_SHARE_DELETE, as the loader shares it.
    let Some(handle) = ntfile::brokered_open_existing(ctx, memory, &path, ntfile::OPEN_TO_LOAD, 5, ntfile::FOR_A_FILE) else {
        return false;
    };
    ntfile::close_handle(ctx, memory, handle);
    if trace() {
        eprintln!("[module] {path}: opened through the sandbox's broker");
    }
    true
}

/// The guest paths the DLL `requested` is looked for at, in order
/// (`.dll` added to a name without an extension): the path it gives, or
/// its name in the folder of a DLL being loaded with an altered search
/// path, the program's, SetDllDirectory's, the current one, the system
/// folders (SysWOW64 before `System32` for a 32-bit `wanted`) and those
/// on the PATH.
pub(crate) fn search(ctx: &ApiContext, requested: &str, wanted: Option<Bitness>) -> Vec<Vec<u8>> {
    let mut candidates: Vec<Vec<u8>> = Vec::new();
    let with_ext = with_dll_ext(requested);
    if has_root(requested) {
        return vec![clean_path(ctx, &with_ext)];
    }
    // Loading a DLL with an altered search path: its folder first.
    let pid = ctx.shared.borrow().pid;
    if let Some(folder) = altered_folders().get(&pid).and_then(|stack| stack.last().cloned()) {
        candidates.push(folder);
    }
    let dll_directory = crate::win32::smallapi::dll_directory(ctx);
    let shared = ctx.shared.borrow();
    let program = &shared.program_path;
    if let Some(end) = program.iter().rposition(|&b| b == b'\\') {
        candidates.push(program[..end].to_vec());
    }
    // SetDllDirectory's folder, the process's own or its parent's
    // (`crt2145.c`, #2145: GIMP's plug-ins import libgimp from
    // GIMP's `bin`, the folder GIMP sets).
    if let Some(directory) = dll_directory {
        candidates.push(String::from_utf16_lossy(&directory).into_bytes());
    }
    candidates.push(shared.current_dir.clone());
    drop(shared);
    for dir in SYSTEM_FOLDERS {
        if dir.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM32") && wanted.is_some_and(|wanted| !wanted.x64) {
            candidates.push(SYSWOW64.as_bytes().to_vec());
        }
        candidates.push(dir.as_bytes().to_vec());
    }
    // Then the folders on the PATH.
    let path = crate::win32::env::get(ctx, "PATH").unwrap_or_default();
    for dir in path.split(';').map(str::trim).filter(|dir| !dir.is_empty()) {
        candidates.push(dir.as_bytes().to_vec());
    }
    for dir in &mut candidates {
        if !dir.ends_with(b"\\") && !dir.ends_with(b"/") {
            dir.push(b'\\');
        }
        dir.extend_from_slice(&with_ext);
        *dir = clean_path(ctx, dir);
    }
    candidates
}

/// The DLL's guest path, contents and, for a big DLL, what tells its file
/// apart (path, size, time), under which processes share its image
/// (`load_library`), searched for as Windows does. A file there that the
/// process's token may not read is read when `broker` says the process's
/// sandbox broker opened it for the process ([`brokered_read`]). Searched
/// for by name, a DLL not of the `wanted` kind is passed over
/// ([`Bitness::fits`]); one given by its path is taken as it is.
/// `in_parts`: a big native DLL may be read in parts ([`FoundDll::file`]).
/// [`NOT_FOUND`] when it is nowhere, [`NO_MEMORY`] when the file found
/// cannot be read for want of memory.
fn find_dll(
    ctx: &ApiContext,
    requested: &str,
    wanted: Option<Bitness>,
    broker: &mut dyn FnMut(&[u8]) -> bool,
    in_parts: bool,
) -> Result<FoundDll, u32> {
    find_at(ctx, &Key::of(ctx, requested, wanted, in_parts), has_root(requested), wanted, broker, in_parts)
}

/// [`find_dll`] in the places of `key`, `rooted` for a path given whole.
fn find_at(
    ctx: &ApiContext,
    key: &Key,
    rooted: bool,
    wanted: Option<Bitness>,
    broker: &mut dyn FnMut(&[u8]) -> bool,
    in_parts: bool,
) -> Result<FoundDll, u32> {
    module_load::count(Work::Search);
    for guest in key.places().to_vec() {
        // A path the program gave goes through its file system redirector
        // (`System32` is SysWOW64 for a 32-bit one); the folders searched
        // by name are taken as they are, a DLL of the other kind passed
        // over: a drive's 32-bit DLLs from before SysWOW64 may be in
        // `System32`.
        let resolved = if rooted {
            crt::resolve(ctx, &guest, crate::win32::security::FileOp::Read)
        } else {
            crt::resolve_unredirected(ctx, &guest, crate::win32::security::FileOp::Read)
        };
        let host = match resolved {
            Ok(host) => host,
            // There, and refused: its broker may open it.
            Err(5) => match crt::host_path(&crt::absolute(ctx, &guest)) {
                Some(host) if host.is_file() && broker(&guest) => host,
                _ => continue,
            },
            Err(_) => continue,
        };
        let stamp = stamp_of(&host);
        let (bytes, identity, file) = match read_dll(&host, in_parts) {
            Ok(read) => read,
            Err(NO_MEMORY) => return Err(NO_MEMORY),
            Err(_) => continue,
        };
        if !rooted && wanted.is_some_and(|wanted| !wanted.fits(&bytes)) {
            if trace() {
                eprintln!("[module] {}: of the other kind, passed over", String::from_utf8_lossy(&guest));
            }
            continue;
        }
        return Ok(FoundDll { guest, bytes, identity, file, host, stamp });
    }
    Err(NOT_FOUND)
}

/// The developer's file for `file` when it is a native DLL override
/// (#2124, `native_dlls`): read whole, of the process's width (comctl32
/// version 6 for a program whose manifest asks for it). Said to live in
/// the system folder of its width.
fn native_file(ctx: &ApiContext, memory: &dyn GuestMemory, file: &str) -> Option<FoundDll> {
    let natives = crate::win32::native_dlls::active()?;
    let host = natives.file(file, memory.ptr_size() == 8, crate::win32::theme::themed(ctx))?;
    let bytes = std::sync::Arc::new(std::fs::read(&host).ok()?);
    let guest = crate::win32::native_dlls::guest_path_of(&host).unwrap_or_default();
    Some(FoundDll { guest, bytes, identity: None, file: None, host, stamp: None })
}

/// What tells a file is still the one that was read: its size and time.
fn stamp_of(host: &std::path::Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let metadata = std::fs::metadata(host).ok().filter(|metadata| metadata.is_file())?;
    Some((metadata.len(), metadata.modified().ok()))
}

/// A DLL `find_dll` found: its guest path, its bytes (its first page alone
/// when it is read in parts), for a big one what tells its file apart
/// (path, size, time), under which processes share its image
/// (`load_library`), and the file open to be read in parts (#1952).
struct FoundDll {
    guest: Vec<u8>,
    bytes: std::sync::Arc<Vec<u8>>,
    identity: Option<String>,
    file: Option<FileInParts>,
    host: std::path::PathBuf,
    /// [`stamp_of`] the file when it was found.
    stamp: Option<(u64, Option<std::time::SystemTime>)>,
}

impl FoundDll {
    /// Whether the file is still as it was when it was read.
    fn unchanged(&self) -> bool {
        self.stamp.is_some() && self.stamp == stamp_of(&self.host)
    }

    /// Its image: read in parts from its file (headers, exports, imports)
    /// or from its bytes.
    fn parse(&self) -> Result<PeImage, crate::kernel::pe::PeError> {
        module_load::count(Work::Parse);
        match &self.file {
            Some(file) => PeImage::parse_file(file),
            None => PeImage::parse(self.bytes.clone()),
        }
    }

    /// Its image from the whole file (one read in parts, laid out into a
    /// process after all).
    fn parse_whole(&self) -> Result<PeImage, u32> {
        let bytes = match &self.file {
            Some(_) => read_dll(&self.host, false)?.0,
            None => self.bytes.clone(),
        };
        module_load::count(Work::Parse);
        PeImage::parse(bytes).map_err(|_| 193)
    }
}

/// A file open to be read in parts: the pages of a DLL's image or of a
/// view of the file are read from it when a process first touches them
/// (#1952: Firefox's 174 MB xul.dll was read whole at every cold start;
/// #1953: its omni.ja archives copied whole into their views). The handle
/// keeps the file as it was if it is deleted or replaced while mapped (the
/// kernel's file layer reads it into memory first), as Windows keeps a
/// mapped image; its length is the file's when opened.
/// (A copy is the same handle.)
#[derive(Clone)]
pub struct FileInParts {
    file: std::sync::Arc<std::sync::Mutex<std::fs::File>>,
    len: u64,
}

impl FileInParts {
    /// The file at `host`, `len` bytes long, opened.
    pub(crate) fn open(host: &std::path::Path, len: u64) -> Option<Self> {
        Some(Self { file: std::sync::Arc::new(std::sync::Mutex::new(std::fs::File::open(host).ok()?)), len })
    }

    /// A handle of its own (its own position) to the open file `file`.
    pub fn of(file: &std::fs::File) -> Option<Self> {
        let len = file.metadata().ok()?.len();
        Some(Self { file: std::sync::Arc::new(std::sync::Mutex::new(file.try_clone().ok()?)), len })
    }
}

impl crate::kernel::pe::ReadAt for FileInParts {
    fn len(&self) -> u64 {
        self.len
    }
    // (On a host a copy of a handle shares its position with the program's
    // handle, which reads and writes without the process's lock: never
    // moved, #2968.)
    #[cfg(feature = "std")]
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
        let file = self.file.lock().unwrap_or_else(|p| p.into_inner());
        crate::win32::crt::positioned::read_at(&file, buffer, offset).unwrap_or(0)
    }
    #[cfg(not(feature = "std"))]
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = self.file.lock().unwrap_or_else(|p| p.into_inner());
        // (A handle of its own: its own position.)
        let position = file.stream_position().unwrap_or(0);
        let mut done = 0;
        if file.seek(SeekFrom::Start(offset)).is_ok() {
            while done < buffer.len() {
                match file.read(&mut buffer[done..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => done += n,
                }
            }
        }
        let _ = file.seek(SeekFrom::Start(position));
        done
    }
}

/// A file named with no folder, looked for where a DLL loaded as a data
/// file is (the program's folder, the current one, the system folders,
/// the PATH; `.dll` added when the name has no extension), of either
/// kind: its guest path and contents. GetFileVersionInfoSizeW finds
/// "msvcp140.dll" in the system folder this way (OBS Studio, #1916).
pub(crate) fn find_data_file(ctx: &ApiContext, name: &str) -> Option<(Vec<u8>, std::sync::Arc<Vec<u8>>)> {
    find_dll(ctx, name, None, &mut |_| false, false).ok().map(|found| (found.guest, found.bytes))
}

/// Big DLLs as last read, by host path, with the size and time of the file
/// they were read from.
struct CachedFile {
    len: u64,
    modified: Option<std::time::SystemTime>,
    bytes: std::sync::Arc<Vec<u8>>,
}

/// Files from this size up are kept once read, or read in parts; at most
/// this much in all.
pub(crate) const CACHE_FROM: u64 = 1 << 20;
const CACHE_LIMIT: u64 = 1 << 30;

fn file_cache() -> std::sync::MutexGuard<'static, std::collections::HashMap<std::path::PathBuf, CachedFile>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, CachedFile>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// A DLL's bytes. Each process loads its DLLs again (each of Firefox's
/// content processes its 180 MB xul.dll, a quarter of a second to read):
/// big ones are read once and shared, never copied (a copy of xul.dll for
/// every process that loads it ran a 3 GiB machine out of memory), while
/// the file is unchanged.
///
/// `in_parts`: a big native DLL (no CLR header: a .NET assembly is read
/// whole) is not read but opened, its first page alone read (what tells
/// its kind, `Bitness::fits`), its image read in parts (#1952).
///
/// [`NOT_FOUND`]: no file that can be read; [`NO_MEMORY`]: no room for it.
fn read_dll(host: &std::path::Path, in_parts: bool) -> Result<(std::sync::Arc<Vec<u8>>, Option<String>, Option<FileInParts>), u32> {
    let unread = |error: std::io::Error| if error.kind() == std::io::ErrorKind::OutOfMemory { NO_MEMORY } else { NOT_FOUND };
    let metadata = std::fs::metadata(host).map_err(unread)?;
    if !metadata.is_file() {
        return Err(NOT_FOUND);
    }
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    if len < CACHE_FROM {
        // (OTW's own file of a DLL it provides, which a program opened as
        // a file, is no DLL to load: `system_files`, #2349.)
        module_load::count(Work::Read);
        let bytes = std::fs::read(host).map_err(unread)?;
        if crate::win32::system_files::is_own(&bytes) {
            return Err(NOT_FOUND);
        }
        return Ok((std::sync::Arc::new(bytes), None, None));
    }
    let identity = Some(format!("{host:?} {len} {modified:?}"));
    if in_parts {
        if let Some(file) = FileInParts::open(host, len) {
            module_load::count(Work::Read);
            let mut head = vec![0u8; 4096];
            let n = crate::kernel::pe::ReadAt::read_at(&file, 0, &mut head);
            head.truncate(n);
            // A native PE whose headers tell it so; anything else whole.
            if crate::kernel::pe::data_directory(&head, crate::kernel::pe::CLR_DIRECTORY) == Some((0, 0)) {
                return Ok((std::sync::Arc::new(head), identity, Some(file)));
            }
        }
    }
    if let Some(cached) = file_cache().get(host).filter(|c| c.len == len && c.modified == modified) {
        return Ok((cached.bytes.clone(), identity, None));
    }
    module_load::count(Work::Read);
    let read = std::fs::read(host).or_else(|error| {
        if unread(error) == NOT_FOUND {
            return Err(NOT_FOUND);
        }
        // No room for it: the files kept that no process has now go, and
        // it is tried once more (#2853).
        file_cache().retain(|_, kept| std::sync::Arc::strong_count(&kept.bytes) > 1);
        std::fs::read(host).map_err(unread)
    });
    let bytes = std::sync::Arc::new(read?);
    let mut cache = file_cache();
    let used: u64 = cache.iter().filter(|(path, _)| path.as_path() != host).map(|(_, c)| c.len).sum();
    if used + len <= CACHE_LIMIT {
        cache.insert(host.to_path_buf(), CachedFile { len, modified, bytes: bytes.clone() });
    }
    Ok((bytes, identity, None))
}

/// Whether the comctl32 a process has (version 6 with the common
/// controls manifest, `version_6`, else version 5) exports `name` (an
/// ordinal as `#n`; `win32::comctl32_versions`). Any other DLL's: yes.
pub fn comctl32_exports(dll: &str, name: &str, version_6: bool) -> bool {
    !dll.eq_ignore_ascii_case("comctl32.dll") || crate::win32::comctl32_versions::exports(name, version_6)
}

/// An export of a genuine module, following forwarders.
pub fn proc_address(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    handle: u32,
    name: &ImportName,
    depth: usize,
) -> Option<u32> {
    if depth > 8 {
        return None;
    }
    if !is_genuine(ctx, handle) {
        // A DLL the subsystem provides: its functions as dynamic thunks.
        let dll = kernel32::process_module_name(ctx, handle)?;
        let name = match name {
            ImportName::ByName(name) => name.clone(),
            ImportName::Ordinal(ordinal) => format!("#{ordinal}"),
        };
        if !kernel32::exports(dll, &name) {
            return None;
        }
        // The task dialog is comctl32 version 6's alone (#887): a program
        // without that manifest gets version 5, which has neither export
        // (Windows, LABELS guests, run 50394543470).
        if !comctl32_exports(dll, &name, crate::win32::theme::themed(ctx)) {
            return None;
        }
        // KERNELBASE's functions are KERNEL32's (the same thunks), but
        // for those of another DLL it exports too (#2486).
        let dll = crate::win32::also_exported::host(dll, &name);
        // MSVCRT's variables are data, not functions.
        if crate::win32::crt_base::is_msvcrt(dll) {
            if let Some(variable) = dlls::registry::crt().msvcrt_variable(ctx, memory, &name) {
                return Some(variable);
            }
        }
        // MSCOREE's functions it has not got of its own are the runtime's
        // shim's (`mscoreei.dll`), as Windows' MSCOREE forwards them.
        if crate::win32::mscoree::is_mscoree(dll) {
            if let Some(address) = crate::win32::mscoree::forwarded(ctx, memory, &name) {
                return Some(address);
            }
        }
        // The address the program's own import of it has (#2530).
        return crate::win32::sysaddr::of(ctx, memory, dll, &name);
    }
    let forward = {
        let modules = ctx.modules.borrow();
        let module = modules.iter().find(|m| m.image_base == handle)?;
        let (found, forward) = match name {
            ImportName::ByName(name) => (
                module.exports_by_name.get(name).copied(),
                module.forwards_by_name.get(name).cloned(),
            ),
            ImportName::Ordinal(ordinal) => (
                module.exports_by_ordinal.get(ordinal).copied(),
                module.forwards_by_ordinal.get(ordinal).cloned(),
            ),
        };
        if found.is_some() {
            return found;
        }
        forward?
    };
    let (dll, symbol) = loader::forward_target(&forward)?;
    if subsystem_only(&dll) && !crate::win32::native_dlls::overridden(&dll) {
        if let Some(own) = kernel32::process_module_handle(ctx, &file_name(&dll)) {
            crate::win32::modrefs::needs_builtin_handle(ctx, handle, own);
        }
        return crate::win32::sysaddr::of_import(ctx, memory, &dll, &symbol);
    }
    let target = load(ctx, memory, &dll, 0, &mut Load::default()).ok()?;
    if is_genuine(ctx, target) {
        // (Loaded as long as the DLL that forwards to it.)
        crate::win32::modrefs::needs(ctx, handle, target);
        proc_address(ctx, memory, target, &symbol, depth + 1)
    } else {
        crate::win32::modrefs::needs_builtin(ctx, handle, &file_name(&dll));
        crate::win32::modrefs::needs_builtin_handle(ctx, handle, target);
        crate::win32::sysaddr::of_import(ctx, memory, &dll, &symbol)
    }
}

/// The guest path of a module loaded at run time.
pub fn module_path(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    ctx.modules
        .borrow()
        .iter()
        .find(|m| m.image_base == handle && !m.path.is_empty())
        .map(|m| m.path.clone())
}

#[cfg(all(test, feature = "std"))]
#[path = "module_known_dll_tests.rs"]
mod known_dll_tests;

#[cfg(all(test, feature = "std"))]
#[path = "module_imports_only_tests.rs"]
mod imports_only_tests;
#[cfg(all(test, feature = "std"))]
#[path = "module_search_tests.rs"]
mod search_tests;
#[cfg(all(test, feature = "std"))]
#[path = "module_forward_tests.rs"]
mod forward_tests;
#[cfg(all(test, feature = "std"))]
#[path = "module_place_tests.rs"]
mod place_tests;
#[cfg(test)]
#[path = "module_memory_tests.rs"]
mod memory_tests;

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::kernel::pe::testing::pe;

    /// Memory with room for nothing: a load that gets as far as mapping
    /// the DLL fails there (ERROR_NOT_ENOUGH_MEMORY), after every check.
    struct Unmapped;
    impl GuestMemory for Unmapped {
        fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
    }

    /// #887, as Windows (LABELS and LABELS6 guests, run 50394543470):
    /// GetProcAddress finds TaskDialog and TaskDialogIndirect in comctl32
    /// version 6 and in version 5 neither, by name or by ordinal.
    #[test]
    fn the_task_dialog_is_comctl32_version_6s_alone() {
        for name in ["TaskDialog", "TaskDialogIndirect", "#344", "#345"] {
            assert!(comctl32_exports("COMCTL32.dll", name, true), "{name}");
            assert!(!comctl32_exports("comctl32.dll", name, false), "{name}");
            assert!(comctl32_exports("USER32.dll", name, false), "{name}: another DLL's");
        }
        assert!(comctl32_exports("COMCTL32.dll", "InitCommonControlsEx", false));
        assert!(comctl32_exports("COMCTL32.dll", "#17", false));
    }

    #[test]
    fn load_library_fails_while_a_dll_the_library_needs_is_missing() {
        let root = crate::win32::crt::TestDir::drive("loadlibrary").kept();
        std::fs::create_dir_all(root.join("APP/platforms")).unwrap();
        std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
        // A Qt plug-in (32-bit here) needing the C++ runtime, and the
        // system's own DLLs.
        let plugin = pe(false, true, &[("KERNEL32.dll", &["Sleep"]), ("MSVCP140.dll", &["_Thrd_yield"])], &["qt_plugin_instance"]);
        std::fs::write(root.join("APP/platforms/qwindows.dll"), plugin).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
        ctx.shared.borrow_mut().current_dir = b"C:\\APP".to_vec();
        let load = || load_library(&ctx, &mut Unmapped, "C:\\APP\\platforms\\qwindows.dll", 0);
        assert_eq!(load(), Err(126), "ERROR_MOD_NOT_FOUND");
        assert!(ctx.modules.borrow().is_empty(), "nothing of it stays loaded");
        // An older runtime without the function.
        std::fs::write(root.join("WINDOWS/SYSTEM/MSVCP140.dll"), pe(false, true, &[], &["_Thrd_sleep"])).unwrap();
        assert_eq!(load(), Err(127), "ERROR_PROC_NOT_FOUND");
        // The runtime installed: the load goes on to map the plug-in.
        std::fs::write(root.join("WINDOWS/SYSTEM/MSVCP140.dll"), pe(false, true, &[], &["_Thrd_yield"])).unwrap();
        assert_eq!(load(), Err(8));
        // The C++ runtime is not the system's: without a file, it is not
        // there.
        assert_eq!(load_library(&ctx, &mut Unmapped, "vcruntime140.dll", 0), Err(126));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dll_of_the_other_kind_is_passed_over_in_a_search_by_name() {
        // #444: the .NET Framework's 32-bit runtime needs the 32-bit
        // `*_clr0400.dll`, which 64-bit Windows keeps in SysWOW64 under
        // the names of the 64-bit ones in System32.
        let root = crate::win32::crt::TestDir::drive("bitness-search").kept();
        for dir in ["APP", "WINDOWS/SYSTEM32", "WINDOWS/SysWOW64"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let x86 = pe(false, true, &[], &["_Thrd_yield"]);
        let x64 = pe(true, true, &[], &["_Thrd_yield"]);
        std::fs::write(root.join("WINDOWS/SYSTEM32/msvcr120_clr0400.dll"), &x64).unwrap();
        std::fs::write(root.join("WINDOWS/SysWOW64/msvcr120_clr0400.dll"), &x86).unwrap();
        // A 64-bit DLL in the program's folder, a 32-bit one on the system.
        std::fs::write(root.join("APP/both.dll"), &x64).unwrap();
        std::fs::write(root.join("WINDOWS/SYSTEM32/both.dll"), &x86).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
        ctx.shared.borrow_mut().current_dir = b"C:\\APP".to_vec();
        let find = |name: &str, wanted: Option<Bitness>| find_dll(&ctx, name, wanted, &mut |_| false, false).ok().map(|found| String::from_utf8(found.guest).unwrap());
        let (x86_process, x64_process) = (Bitness { x64: false, arm64: false }, Bitness { x64: true, arm64: false });
        assert_eq!(find("msvcr120_clr0400.dll", Some(x86_process)).as_deref(), Some("C:\\WINDOWS\\SysWOW64\\msvcr120_clr0400.dll"));
        assert_eq!(find("msvcr120_clr0400.dll", Some(x64_process)).as_deref(), Some("C:\\WINDOWS\\SYSTEM32\\msvcr120_clr0400.dll"));
        assert_eq!(find("both.dll", Some(x86_process)).as_deref(), Some("C:\\WINDOWS\\SYSTEM32\\both.dll"), "the program's 64-bit copy passed over");
        assert_eq!(find("both.dll", Some(x64_process)).as_deref(), Some("C:\\APP\\both.dll"));
        // Any kind (a data file), and a DLL given by its path: the first.
        assert_eq!(find("both.dll", None).as_deref(), Some("C:\\APP\\both.dll"));
        assert_eq!(find("C:\\APP\\both.dll", Some(x86_process)).as_deref(), Some("C:\\APP\\both.dll"));
        // None of the right kind: not found.
        std::fs::remove_file(root.join("WINDOWS/SysWOW64/msvcr120_clr0400.dll")).unwrap();
        assert_eq!(find("msvcr120_clr0400.dll", Some(x86_process)), None);

        // What a 32-bit DLL needs is looked for among the 32-bit DLLs.
        let runtime = pe(false, true, &[("msvcr120_clr0400.dll", &["_Thrd_yield"])], &["GetRequestedRuntimeInfo"]);
        std::fs::write(root.join("APP/mscoreei.dll"), runtime).unwrap();
        let load = || load_library(&ctx, &mut Unmapped, "C:\\APP\\mscoreei.dll", 0);
        assert_eq!(load(), Err(126), "only the 64-bit one: ERROR_MOD_NOT_FOUND");
        std::fs::write(root.join("WINDOWS/SysWOW64/msvcr120_clr0400.dll"), &x86).unwrap();
        assert_eq!(load(), Err(8), "found: on to mapping it");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Both Visual C++ runtimes installed (#37): the x64 one's DLLs in the
    /// system folder, the x86 one's under the same names in SysWOW64. A
    /// 64-bit program loads the first, a 32-bit one the second, by name
    /// or (under WOW64, through the file system redirector) by its
    /// System32 path; a 32-bit DLL a drive kept in System32 from before
    /// SysWOW64 is still found by name.
    #[test]
    fn each_kind_of_program_loads_its_own_visual_cpp_runtime() {
        let root = crate::win32::crt::TestDir::drive("vcruntime-bitness").kept();
        for dir in ["APP", "WINDOWS/SYSTEM", "WINDOWS/SYSTEM32", "WINDOWS/SysWOW64"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let x86 = pe(false, true, &[], &["_Query_perf_frequency"]);
        let x64 = pe(true, true, &[], &["_Query_perf_frequency"]);
        std::fs::write(root.join("WINDOWS/SYSTEM/msvcp140.dll"), &x64).unwrap();
        std::fs::write(root.join("WINDOWS/SysWOW64/msvcp140.dll"), &x86).unwrap();
        std::fs::write(root.join("WINDOWS/SYSTEM32/old32.dll"), &x86).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
        ctx.shared.borrow_mut().needs_nt = true;
        let find = |name: &str, wanted: Bitness| find_dll(&ctx, name, Some(wanted), &mut |_| false, false).ok().map(|found| String::from_utf8(found.guest).unwrap());
        let (x86_process, x64_process) = (Bitness { x64: false, arm64: false }, Bitness { x64: true, arm64: false });
        assert_eq!(find("msvcp140.dll", x64_process).as_deref(), Some("C:\\WINDOWS\\SYSTEM\\msvcp140.dll"));
        assert_eq!(find("msvcp140.dll", x86_process).as_deref(), Some("C:\\WINDOWS\\SysWOW64\\msvcp140.dll"));
        assert_eq!(find("old32.dll", x86_process).as_deref(), Some("C:\\WINDOWS\\SYSTEM32\\old32.dll"));
        let bytes = find_dll(&ctx, "C:\\WINDOWS\\System32\\msvcp140.dll", Some(x86_process), &mut |_| false, false).unwrap().bytes;
        assert!(x86_process.fits(&bytes), "System32 is SysWOW64 for it");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_process_loads_dlls_of_its_own_kind_and_any_cpu_assemblies() {
        let (x86, x64, arm64) =
            (Bitness { x64: false, arm64: false }, Bitness { x64: true, arm64: false }, Bitness { x64: true, arm64: true });
        let dll32 = pe(false, true, &[("mscoree.dll", &["_CorDllMain"])], &[]);
        let dll64 = pe(true, true, &[], &[]);
        let dll_arm64 = crate::kernel::pe::testing::pe_for_machine(crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64, true, true, &[], &[]);
        let any_cpu = crate::kernel::pe::testing::with_clr_header(dll32.clone(), 1);
        assert!(x86.fits(&dll32) && !x86.fits(&dll64) && !x86.fits(&dll_arm64));
        assert!(x64.fits(&dll64) && !x64.fits(&dll32) && !x64.fits(&dll_arm64));
        assert!(arm64.fits(&dll_arm64) && !arm64.fits(&dll64));
        // An assembly of IL only, built for any CPU, in both.
        assert!(x64.fits(&any_cpu) && x86.fits(&any_cpu));
        // Not a PE: taken, and refused when loaded.
        assert!(x86.fits(b"MZ") && x64.fits(b""));
    }

    /// LOAD_WITH_ALTERED_SEARCH_PATH (regsvr32's): the DLLs a DLL given by
    /// its path needs are found in its own folder, wherever the program
    /// and the current directory are; without the flag, they are not.
    #[test]
    fn an_altered_search_path_finds_what_a_dll_needs_in_its_own_folder() {
        let root = crate::win32::crt::TestDir::drive("altered-search").kept();
        std::fs::create_dir_all(root.join("MS")).unwrap();
        std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
        let proxy = pe(false, true, &[("KERNEL32.dll", &["Sleep"]), ("VCRUNTIME140.dll", &["memcpy"])], &["DllRegisterServer"]);
        std::fs::write(root.join("MS/AccessibleMarshal.dll"), proxy).unwrap();
        std::fs::write(root.join("MS/VCRUNTIME140.dll"), pe(false, true, &[], &["memcpy"])).unwrap();
        let ctx = ApiContext::default();
        let pid = ctx.shared.borrow().pid;
        ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\SYSTEM\\regsvr32.exe".to_vec();
        ctx.shared.borrow_mut().current_dir = b"C:\\WINDOWS\\SYSTEM".to_vec();
        let dll = "C:\\MS\\AccessibleMarshal.dll";
        assert_eq!(load_library(&ctx, &mut Unmapped, dll, 0), Err(126), "not in the program's folder or the current one");
        // Found: the load goes on to map it.
        assert_eq!(load_library(&ctx, &mut Unmapped, dll, WITH_ALTERED_SEARCH_PATH), Err(8));
        assert!(!altered_folders().contains_key(&pid), "the folder is forgotten afterwards");
        // A bare name has no folder of its own to look in.
        assert_eq!(load_library(&ctx, &mut Unmapped, "AccessibleMarshal.dll", WITH_ALTERED_SEARCH_PATH), Err(126));
        // LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | _SEARCH_DEFAULT_DIRS, as OBS
        // Studio loads its plugins (obs-browser.dll needs libcef.dll from
        // its own folder, #1916): the same.
        assert_eq!(load_library(&ctx, &mut Unmapped, dll, 0x1100), Err(8));
        assert_eq!(load_library(&ctx, &mut Unmapped, dll, 0x1000), Err(126), "the default folders alone");
        assert!(!altered_folders().contains_key(&pid));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn msvcrt_loads_by_name_as_the_subsystems_own() {
        // A UPX-packed program (the 7-Zip SFX of Firefox's installer)
        // loads MSVCRT.dll itself and looks up its functions.
        let root = crate::win32::crt::TestDir::drive("loadmsvcrt").kept();
        std::fs::create_dir_all(&root).unwrap();
        let ctx = ApiContext::default();
        let handle = load_library(&ctx, &mut Unmapped, "MSVCRT.dll", 0).expect("MSVCRT.dll loads");
        assert_eq!(load_library(&ctx, &mut Unmapped, "msvcrt", 0), Ok(handle));
        assert_eq!(kernel32::system_module_name(handle), Some("MSVCRT.dll"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn big_dlls_are_read_once_while_unchanged() {
        let dir = crate::win32::crt::TestDir::new("dll-cache").kept();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.dll");
        let first = vec![1u8; CACHE_FROM as usize + 10];
        std::fs::write(&path, &first).unwrap();
        let (read, identity, _) = read_dll(&path, false).unwrap();
        assert_eq!(*read, first);
        assert!(file_cache().contains_key(&path));
        // Read again, it is the same bytes, not a copy of them (#77).
        let (again, same, _) = read_dll(&path, false).unwrap();
        assert!(std::sync::Arc::ptr_eq(&read, &again));
        assert!(identity.is_some() && identity == same, "the same file is told by the same identity");
        // A changed file (another size) is read again, and is another file.
        let second = vec![2u8; CACHE_FROM as usize + 20];
        std::fs::write(&path, &second).unwrap();
        let (changed, other, _) = read_dll(&path, false).unwrap();
        assert_eq!(*changed, second);
        assert_ne!(other, identity);
        // Small files are not kept (nor shared).
        let small = dir.join("small.dll");
        std::fs::write(&small, b"MZ").unwrap();
        let (bytes, identity, file) = read_dll(&small, true).unwrap();
        assert_eq!((bytes, identity, file.is_none()), (std::sync::Arc::new(b"MZ".to_vec()), None, true));
        assert!(!file_cache().contains_key(&small));
        assert!(read_dll(&dir, false).is_err());
        file_cache().remove(&path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_big_native_dll_is_opened_to_be_read_in_parts_and_others_are_read_whole() {
        // #1952: Firefox's xul.dll, 174 MB, was read whole at every cold
        // start; its image's pages are read as they are touched instead.
        let dir = crate::win32::crt::TestDir::new("dll-in-parts").kept();
        std::fs::create_dir_all(&dir).unwrap();
        let mut native = pe(true, true, &[], &["f"]);
        native.resize(CACHE_FROM as usize + 0x1000, 0x5A);
        let path = dir.join("native.dll");
        std::fs::write(&path, &native).unwrap();
        let (head, identity, file) = read_dll(&path, true).unwrap();
        assert_eq!(*head, native[..4096], "its first page alone");
        assert!(identity.is_some());
        let file = file.expect("open to be read in parts");
        assert_eq!(crate::kernel::pe::ReadAt::len(&file), native.len() as u64);
        let mut part = [0u8; 16];
        assert_eq!(crate::kernel::pe::ReadAt::read_at(&file, native.len() as u64 - 8, &mut part), 8);
        assert_eq!(part[..8], native[native.len() - 8..]);
        assert!(!file_cache().contains_key(&path), "nothing of it kept whole");
        // An assembly (a CLR header) and a file that is no PE: whole.
        let assembly = dir.join("assembly.dll");
        let mut bytes = crate::kernel::pe::testing::with_clr_header(pe(false, true, &[], &[]), 1);
        bytes.resize(CACHE_FROM as usize + 0x1000, 0);
        std::fs::write(&assembly, &bytes).unwrap();
        let (read, _, file) = read_dll(&assembly, true).unwrap();
        assert!(file.is_none() && *read == bytes);
        let junk = dir.join("junk.dll");
        std::fs::write(&junk, vec![1u8; CACHE_FROM as usize]).unwrap();
        assert!(read_dll(&junk, true).unwrap().2.is_none());
        for path in [&assembly, &junk] {
            file_cache().remove(path);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 64-bit process's memory with room everywhere.
    #[derive(Default)]
    struct Roomy(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Roomy {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
            Some(preferred)
        }
    }

    /// A 64-bit process's memory that can map shared pages: what it was
    /// given, by address.
    #[derive(Default)]
    struct Sharing {
        memory: Roomy,
        shared: Vec<(u32, std::sync::Arc<crate::kernel::memory::SharedPages>)>,
    }
    impl GuestMemory for Sharing {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            match self.shared.iter().find(|(at, pages)| va >= *at && ((va - at) as usize) < pages.len()) {
                Some((at, pages)) if !self.memory.0.contains_key(&va) => Some(pages.read((va - at) as usize, len)),
                _ => self.memory.read_bytes(va, len),
            }
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
            Some(preferred)
        }
        fn can_share_pages(&self) -> bool {
            true
        }
        fn map_shared_pages(&mut self, va: u32, pages: &std::sync::Arc<crate::kernel::memory::SharedPages>) -> bool {
            self.shared.push((va, pages.clone()));
            true
        }
    }

    #[test]
    fn processes_loading_a_big_dll_share_its_laid_out_image() {
        // Every Firefox process loads the 181 MB xul.dll: one copy of its
        // image, mapped copy-on-write into each (#77), not one each.
        let root = crate::win32::crt::TestDir::drive("shared-image").kept();
        std::fs::create_dir_all(root.join("APP")).unwrap();
        let mut big = pe(true, true, &[], &["f"]);
        big.resize(CACHE_FROM as usize + 0x1000, 0);
        std::fs::write(root.join("APP/big.dll"), &big).unwrap();
        std::fs::write(root.join("APP/small.dll"), pe(true, true, &[], &["f"])).unwrap();
        let process = || {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
            (ctx, Sharing::default())
        };
        let (first, mut first_memory) = process();
        let (second, mut second_memory) = process();
        let base = load_library(&first, &mut first_memory, "C:\\APP\\big.dll", 0).expect("loads");
        assert_eq!(load_library(&second, &mut second_memory, "C:\\APP\\big.dll", 0), Ok(base));
        let (at, pages) = &first_memory.shared[0];
        assert_eq!(*at, base);
        assert!(std::sync::Arc::ptr_eq(pages, &second_memory.shared[0].1), "the same pages, not a copy each");
        assert!(pages.is_lazy(), "laid out from its file as its pages are touched (#1952)");
        assert_eq!(pages.read(0, 2), b"MZ", "the image laid out");
        assert_eq!(first_memory.read_bytes(base, 2).unwrap(), b"MZ");
        assert!(first_memory.memory.0.len() < 0x1000, "nothing of the image copied into the process");
        // A small DLL is written in as before.
        let small = load_library(&first, &mut first_memory, "C:\\APP\\small.dll", 0).expect("loads");
        assert_eq!(first_memory.shared.len(), 1);
        assert_eq!(first_memory.memory.read_bytes(small, 2).unwrap(), b"MZ");
        file_cache().remove(&root.join("APP/big.dll"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_il_only_assembly_built_for_any_cpu_loads_in_a_64_bit_process_with_nothing_to_run() {
        // The .NET runtime loads its assemblies with LoadLibraryEx; one
        // built for any CPU is a PE32 file importing mscoree.dll's
        // _CorDllMain, which Windows' loader neither binds nor calls.
        let root = crate::win32::crt::TestDir::drive("il-only").kept();
        std::fs::create_dir_all(root.join("APP")).unwrap();
        let native = pe(false, true, &[("mscoree.dll", &["_CorDllMain"])], &[]);
        std::fs::write(root.join("APP/Native.dll"), &native).unwrap();
        std::fs::write(root.join("APP/App.dll"), crate::kernel::pe::testing::with_clr_header(native, 1)).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().program_path = b"C:\\APP\\HOST.EXE".to_vec();
        let mut memory = Roomy::default();
        assert_eq!(load_library(&ctx, &mut memory, "C:\\APP\\Native.dll", 8), Err(193), "a 32-bit DLL of code: ERROR_BAD_EXE_FORMAT");
        let base = load_library(&ctx, &mut memory, "C:\\APP\\App.dll", 8).expect("loads");
        let modules = ctx.modules.borrow();
        let module = modules.iter().find(|m| m.image_base == base).unwrap();
        assert_eq!(module.entry, 0, "not even new threads run its entry point");
        drop(modules);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod broker_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::win32::ntfile::testing::{user_and_lockdown, Brokered};

    #[test]
    fn a_dll_a_sandbox_may_not_read_is_loaded_when_its_broker_opens_it() {
        // #68: after its process lowered its token, Firefox's loader opens
        // a DLL with NtOpenFile, which the broker intercepts and allows
        // for the program's folder. OTW's loader reads the file itself; it
        // asks the broker the same way.
        let drive = crate::win32::crt::TestDir::drive("module-broker");
        std::fs::create_dir_all(drive.join("Program Files/Mozilla Firefox")).unwrap();
        std::fs::create_dir_all(drive.join("Users/U")).unwrap();
        std::fs::write(drive.join("Program Files/Mozilla Firefox/late.dll"), b"MZ late").unwrap();
        std::fs::write(drive.join("Users/U/planted.dll"), b"MZ planted").unwrap();
        let (user, lockdown) = user_and_lockdown();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = lockdown;
        ctx.shared.borrow_mut().program_path = b"C:\\Program Files\\Mozilla Firefox\\firefox.exe".to_vec();
        let mut m = Brokered::new(&ctx, user.clone(), &[], &["\\??\\C:\\Program Files\\Mozilla Firefox\\"]);
        assert!(find_dll(&ctx, "late.dll", None, &mut |guest| brokered_read(&ctx, &mut m, guest), false).is_err(), "no interception: refused");
        let mut m = Brokered::new(&ctx, user, &["NtOpenFile"], &["\\??\\C:\\Program Files\\Mozilla Firefox\\"]);
        let found = find_dll(&ctx, "late.dll", None, &mut |guest| brokered_read(&ctx, &mut m, guest), false).expect("loaded");
        assert_eq!(found.guest, b"C:\\Program Files\\Mozilla Firefox\\late.dll");
        assert_eq!(found.bytes.as_slice(), b"MZ late");
        // Only the file that is there was asked for.
        assert_eq!(m.calls, [("NtOpenFile".to_string(), "\\??\\C:\\Program Files\\Mozilla Firefox\\late.dll".to_string())]);
        // Outside the policy: not loaded.
        assert!(find_dll(&ctx, "C:\\Users\\U\\planted.dll", None, &mut |guest| brokered_read(&ctx, &mut m, guest), false).is_err());
        assert_eq!(m.calls.len(), 2);
    }
}
