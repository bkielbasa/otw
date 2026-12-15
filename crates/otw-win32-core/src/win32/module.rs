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

/// Give a just-mapped module's `__declspec(thread)` data a TLS index and
/// a copy in every thread. Returns its TLS callbacks.
fn setup_tls(memory: &mut dyn GuestMemory, base: u32) -> Vec<u32> {
    let Some(pe) = memory.read_u32(base + 0x3C) else { return Vec::new() };
    let x64 = memory.read_bytes(base + pe + 24, 2).is_some_and(|m| m == [0x0B, 0x02]);
    let directory = base + pe + 24 + if x64 { 112 } else { 96 } + 9 * 8;
    let rva = memory.read_u32(directory).unwrap_or(0);
    if rva == 0 {
        return Vec::new();
    }
    let width = if x64 { 8 } else { 4 };
    let field = |memory: &mut dyn GuestMemory, index: u32| memory.read_u32(base + rva + index * width).unwrap_or(0);
    let (start, end, index_va, callbacks) = (field(memory, 0), field(memory, 1), field(memory, 2), field(memory, 3));
    let zero_fill = memory.read_u32(base + rva + 4 * width).unwrap_or(0);
    let data = if end > start { memory.read_bytes(start, (end - start) as usize).unwrap_or_default() } else { Vec::new() };
    // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
    let template = crate::kernel::sized::tls_template(&data, zero_fill);
    if let Some(index) = memory.add_tls(&template) {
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
    list
}

/// `LOAD_LIBRARY_AS_DATAFILE`, `_AS_IMAGE_RESOURCE` and
/// `_AS_DATAFILE_EXCLUSIVE`: map for resources only.
pub const AS_DATAFILE: u32 = 0x2 | 0x20 | 0x40;

/// `LOAD_WITH_ALTERED_SEARCH_PATH`: a DLL given by its path has the DLLs
/// it needs looked for in its own folder first (not the program's).
pub const WITH_ALTERED_SEARCH_PATH: u32 = 0x8;

/// The folders of the DLLs being loaded with an altered search path, by
/// process: where `find_dll` looks first while they and what they import
/// load.
fn altered_folders() -> std::sync::MutexGuard<'static, std::collections::HashMap<u32, Vec<Vec<u8>>>> {
    static FOLDERS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, Vec<Vec<u8>>>>> = std::sync::OnceLock::new();
    FOLDERS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Load (or find) a DLL. Returns its module handle, or the Win32 error.
pub fn load_library(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    requested: &str,
    flags: u32,
) -> Result<u32, u32> {
    let trimmed = requested.trim();
    if flags & WITH_ALTERED_SEARCH_PATH == 0 || !trimmed.contains(['\\', '/', ':']) {
        return load_library_from(ctx, memory, trimmed, flags);
    }
    let path = crt::absolute(ctx, trimmed.as_bytes());
    let folder = path[..path.iter().rposition(|&b| b == b'\\').unwrap_or(0)].to_vec();
    let pid = ctx.shared.borrow().pid;
    altered_folders().entry(pid).or_default().push(folder);
    let result = load_library_from(ctx, memory, trimmed, flags);
    let mut folders = altered_folders();
    if let Some(stack) = folders.get_mut(&pid) {
        stack.pop();
        if stack.is_empty() {
            folders.remove(&pid);
        }
    }
    result
}

fn load_library_from(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    requested: &str,
    flags: u32,
) -> Result<u32, u32> {
    let requested = requested.trim();
    // An API set name (api-ms-win-*) is its host DLL.
    if let Some(host) = kernel32::api_set_module(&file_name(requested)) {
        if let Some(handle) = kernel32::process_module_handle(ctx, host) {
            return Ok(handle);
        }
    }
    let file = file_name(requested);
    if let Some(base) = find_loaded(ctx, &file) {
        return Ok(base);
    }
    if subsystem_only(&file) {
        return kernel32::process_module_handle(ctx, &file).ok_or(126);
    }
    let Some((guest_path, bytes, identity)) = find_dll(ctx, requested, &mut |guest| brokered_read(ctx, memory, guest)) else {
        // A DLL with Rust handlers but no genuine copy (SHLWAPI, OLEAUT32).
        return kernel32::process_module_handle(ctx, &file).ok_or(126);
    };
    let image = PeImage::parse(bytes).map_err(|_| 193u32)?; // ERROR_BAD_EXE_FORMAT
    // A .NET assembly of IL only, built for any CPU (PE32), loads in a
    // 64-bit process as well: mapped, with nothing of it to run or bind
    // (the .NET runtime loads assemblies this way).
    let flags = if !image.is64 && memory.ptr_size() == 8 && image.is_il_only() { flags | 2 } else { flags };
    // A 64-bit process loads only 64-bit DLLs, a 32-bit one 32-bit DLLs;
    // a system DLL of the other kind is the subsystem's own. (Resources
    // are read from either, as on Windows.)
    if (image.is64 != (memory.ptr_size() == 8) || image.is_arm64() != memory.is_arm64()) && flags & AS_DATAFILE == 0 {
        return kernel32::process_module_handle(ctx, &file).ok_or(193);
    }
    // Everything it needs is there, or nothing of it is loaded.
    if flags & AS_DATAFILE == 0 {
        if let Some(missing) = missing_dependency(ctx, memory, &image) {
            if trace() {
                eprintln!("[module] {file}: {missing}");
            }
            return Err(missing.error());
        }
    }
    if image.size_of_image < image.size_of_headers {
        return Err(193);
    }
    let base = memory
        .map_region(image.image_base, image.size_of_image)
        .ok_or(8u32)?; // ERROR_NOT_ENOUGH_MEMORY
    // A big DLL's image is laid out once and its pages shared by the
    // processes that load it at this base (copy-on-write); others are laid
    // out and relocated a part at a time, straight into the process.
    let shared = identity
        .filter(|_| memory.can_share_pages() && flags & AS_DATAFILE == 0)
        .and_then(|identity| shared_image(&file, &image, &identity, base));
    if !shared.is_some_and(|pages| memory.map_shared_pages(base, &pages))
        && !loader::map_image_into(&file, &image, memory, base).map_err(|_| 193u32)?
    {
        return Err(8);
    }
    let mut module = LoadedModule::at(file.clone(), &image, base);
    module.path = guest_path;
    if flags & AS_DATAFILE != 0 {
        // Nothing of it runs: not even for new threads (an IL-only
        // assembly's entry jumps through an import left unbound).
        module.entry = 0;
    }
    ctx.modules.borrow_mut().push(module);
    if trace() {
        eprintln!("[module] {file} at {base:#010x}");
    }
    if flags & AS_DATAFILE != 0 {
        return Ok(base);
    }

    for dll in &image.imports {
        let target = if subsystem_only(&dll.dll) {
            None
        } else {
            match load_library(ctx, memory, &dll.dll, 0) {
                Ok(handle) if is_genuine(ctx, handle) => Some(handle),
                _ => None,
            }
        };
        for (index, name) in dll.names.iter().enumerate() {
            let genuine = target
                .filter(|_| !prefer_rust_handler(&dll.dll, name))
                .and_then(|handle| proc_address(ctx, memory, handle, name, 0));
            if genuine.is_none() && trace() && !crate::win32::has_implementation(&dll.dll, name) {
                eprintln!("[module] {file}: missing {}!{}", dll.dll, name.display());
            }
            // MSVCRT's variables are data, not functions (libvlccore's
            // `_sys_errlist`, #158).
            let genuine = match genuine {
                None if crate::win32::msvcrt::is_msvcrt(&dll.dll) => name.as_str().and_then(|n| crate::win32::msvcrt::variable(ctx, memory, n)),
                found => found,
            };
            let address = genuine
                .or_else(|| {
                    // An ordinal as GetProcAddress names it (`#17`).
                    let text = match name {
                        ImportName::ByName(text) => text.clone(),
                        ImportName::Ordinal(ordinal) => format!("#{ordinal}"),
                    };
                    crate::win32::native::address(ctx, memory, &dll.dll, &text, || Some(import_thunk(ctx, &dll.dll, name)))
                })
                .unwrap_or_else(|| import_thunk(ctx, &dll.dll, name));
            let size = memory.ptr_size();
            let slot = base
                .wrapping_add(dll.first_thunk_rva)
                .wrapping_add(index as u32 * size);
            memory.write_ptr(slot, u64::from(address));
        }
    }

    if file.eq_ignore_ascii_case("comctl32.dll") {
        crate::win32::user::yield_common_controls(ctx);
    }
    // Static thread-local storage: an index of its own and a copy in every
    // thread; then the TLS callbacks (C++ thread_local initialisation).
    for callback in setup_tls(memory, base) {
        memory.call_guest_wide(callback, &[base as u64, 1, 0]);
    }
    if image.entry_rva != 0 {
        let entry = base.wrapping_add(image.entry_rva);
        let result = memory.call_guest(entry, &[base, 1, 0]);
        if trace() {
            eprintln!("[module] {file} DllMain -> {result:?}");
        }
        if result == Some(0) {
            return Err(1114); // ERROR_DLL_INIT_FAILED
        }
    }
    Ok(base)
}

/// What a DLL about to be loaded needs that is missing: a DLL that is
/// neither loaded, on disk, nor the system's, or a function one lacks.
fn missing_dependency(ctx: &ApiContext, memory: &mut dyn GuestMemory, image: &PeImage) -> Option<dlls::Missing> {
    let x64 = image.is64;
    dlls::missing_dependency(image, &mut |dll| {
        let file = file_name(dll);
        if let Some(base) = find_loaded(ctx, &file) {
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
        let (_, bytes, _) = find_dll(ctx, dll, &mut |guest| brokered_read(ctx, memory, guest))?;
        let found = PeImage::parse(bytes).ok().filter(|found| found.is64 == x64 && found.is_arm64() == image.is_arm64())?;
        Some(dlls::Found::File(found))
    })
}

/// The pages of `image` laid out and relocated for `base`, shared by every
/// process that maps that file there (`identity`: its path, size and
/// time). None when there is no memory for them.
pub fn shared_image(file: &str, image: &PeImage, identity: &str, base: u32) -> Option<std::sync::Arc<crate::kernel::memory::SharedPages>> {
    use crate::kernel::memory::{shared_pages, FillPages, SharedPages};
    shared_pages(&format!("image {identity} at {base:#x}"), || {
        let mut pages = SharedPages::new(image.size_of_image as usize)?;
        let filled = loader::map_image_into(file, image, &mut FillPages { pages: &mut pages, base }, base).ok()?;
        filled.then_some(pages)
    })
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_MODULES").is_some()
}

/// A guest address for an import the subsystem handles.
fn import_thunk(ctx: &ApiContext, dll: &str, name: &ImportName) -> u32 {
    let name = match name {
        ImportName::ByName(name) => name.clone(),
        ImportName::Ordinal(ordinal) => format!("#{ordinal}"),
    };
    kernel32::import_thunk(ctx, dll, &name).unwrap_or(0)
}

fn is_genuine(ctx: &ApiContext, handle: u32) -> bool {
    ctx.modules.borrow().iter().any(|m| m.image_base == handle)
}

/// The last path component, with `.dll` added when there is no extension.
fn file_name(requested: &str) -> String {
    let file = requested.rsplit(['\\', '/']).next().unwrap_or(requested);
    if file.contains('.') {
        file.trim_end_matches('.').to_owned()
    } else {
        format!("{file}.dll")
    }
}

fn find_loaded(ctx: &ApiContext, file: &str) -> Option<u32> {
    let stem = |name: &str| {
        let name = name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_lowercase();
        name.strip_suffix(".dll").map(str::to_owned).unwrap_or(name)
    };
    let wanted = stem(file);
    ctx.modules
        .borrow()
        .iter()
        .find(|m| stem(&m.name) == wanted)
        .map(|m| m.image_base)
}

/// The folders Windows looks for DLLs in after the program's own: the
/// system folder (OTW's is Windows 95's `SYSTEM`; 64-bit installers may use
/// NT's `System32`), then the Windows folder.
pub const SYSTEM_FOLDERS: [&str; 3] = ["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS"];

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

/// The DLL's guest path, contents and, for a big DLL, what tells its file
/// apart (path, size, time), under which processes share its image
/// (`load_library`), searched for as Windows does. A file there that the
/// process's token may not read is read when `broker` says the process's
/// sandbox broker opened it for the process ([`brokered_read`]).
fn find_dll(ctx: &ApiContext, requested: &str, broker: &mut dyn FnMut(&[u8]) -> bool) -> Option<(Vec<u8>, std::sync::Arc<Vec<u8>>, Option<String>)> {
    let has_dir = requested.contains(['\\', '/', ':']);
    let mut candidates: Vec<Vec<u8>> = Vec::new();
    let last = requested.rsplit(['\\', '/']).next().unwrap_or(requested);
    let mut with_ext = requested.as_bytes().to_vec();
    if !last.contains('.') {
        with_ext.extend_from_slice(b".dll");
    }
    if has_dir {
        candidates.push(crt::absolute(ctx, &with_ext));
    } else {
        // Loading a DLL with an altered search path: its folder first.
        let pid = ctx.shared.borrow().pid;
        if let Some(folder) = altered_folders().get(&pid).and_then(|stack| stack.last().cloned()) {
            candidates.push(folder);
        }
        let shared = ctx.shared.borrow();
        let program = &shared.program_path;
        if let Some(end) = program.iter().rposition(|&b| b == b'\\') {
            candidates.push(program[..end].to_vec());
        }
        candidates.push(shared.current_dir.clone());
        drop(shared);
        for dir in SYSTEM_FOLDERS {
            candidates.push(dir.as_bytes().to_vec());
        }
        // Then the folders on the PATH.
        let path = crate::win32::env::get(ctx, "PATH").unwrap_or_default();
        for dir in path.split(';').map(str::trim).filter(|dir| !dir.is_empty()) {
            candidates.push(dir.as_bytes().to_vec());
        }
        for dir in &mut candidates {
            if dir.last() != Some(&b'\\') {
                dir.push(b'\\');
            }
            dir.extend_from_slice(&with_ext);
        }
    }
    for guest in candidates {
        let host = match crt::resolve(ctx, &guest, crate::win32::security::FileOp::Read) {
            Ok(host) => host,
            // There, and refused: its broker may open it.
            Err(5) => match crt::host_path(&crt::absolute(ctx, &guest)) {
                Some(host) if host.is_file() && broker(&guest) => host,
                _ => continue,
            },
            Err(_) => continue,
        };
        if let Some((bytes, identity)) = read_dll(&host) {
            return Some((guest, bytes, identity));
        }
    }
    None
}

/// Big DLLs as last read, by host path, with the size and time of the file
/// they were read from.
struct CachedFile {
    len: u64,
    modified: Option<std::time::SystemTime>,
    bytes: std::sync::Arc<Vec<u8>>,
}

/// Files from this size up are kept once read; at most this much in all.
const CACHE_FROM: u64 = 1 << 20;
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
fn read_dll(host: &std::path::Path) -> Option<(std::sync::Arc<Vec<u8>>, Option<String>)> {
    let metadata = std::fs::metadata(host).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    if len < CACHE_FROM {
        return std::fs::read(host).ok().map(|bytes| (std::sync::Arc::new(bytes), None));
    }
    let identity = Some(format!("{host:?} {len} {modified:?}"));
    if let Some(cached) = file_cache().get(host).filter(|c| c.len == len && c.modified == modified) {
        return Some((cached.bytes.clone(), identity));
    }
    let bytes = std::sync::Arc::new(std::fs::read(host).ok()?);
    let mut cache = file_cache();
    let used: u64 = cache.iter().filter(|(path, _)| path.as_path() != host).map(|(_, c)| c.len).sum();
    if used + len <= CACHE_LIMIT {
        cache.insert(host.to_path_buf(), CachedFile { len, modified, bytes: bytes.clone() });
    }
    Some((bytes, identity))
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
        // KERNELBASE's functions are KERNEL32's (the same thunks).
        let dll = crate::win32::api_set_host(dll).unwrap_or(dll);
        // MSVCRT's variables are data, not functions.
        if crate::win32::msvcrt::is_msvcrt(dll) {
            if let Some(variable) = crate::win32::msvcrt::variable(ctx, memory, &name) {
                return Some(variable);
            }
        }
        if let Some(native) = crate::win32::native::address(ctx, memory, dll, &name, || kernel32::dynamic_thunk(ctx, dll, &name)) {
            return Some(native);
        }
        // MSCOREE's functions it has not got of its own are the runtime's
        // shim's (`mscoreei.dll`), as Windows' MSCOREE forwards them.
        if crate::win32::mscoree::is_mscoree(dll) {
            if let Some(address) = crate::win32::mscoree::forwarded(ctx, memory, &name) {
                return Some(address);
            }
        }
        return kernel32::dynamic_thunk(ctx, dll, &name);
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
    let (dll, symbol) = forward.rsplit_once('.')?;
    let symbol = match symbol.strip_prefix('#') {
        Some(ordinal) => ImportName::Ordinal(ordinal.parse().ok()?),
        None => ImportName::ByName(symbol.to_owned()),
    };
    let dll = format!("{dll}.dll");
    if subsystem_only(&dll) {
        return Some(import_thunk(ctx, &dll, &symbol));
    }
    let target = load_library(ctx, memory, &dll, 0).ok()?;
    if is_genuine(ctx, target) {
        proc_address(ctx, memory, target, &symbol, depth + 1)
    } else {
        Some(import_thunk(ctx, &dll, &symbol))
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
        ctx.shared.borrow_mut().pid = 0x7FF1; // its own, apart from other tests
        ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\SYSTEM\\regsvr32.exe".to_vec();
        ctx.shared.borrow_mut().current_dir = b"C:\\WINDOWS\\SYSTEM".to_vec();
        let dll = "C:\\MS\\AccessibleMarshal.dll";
        assert_eq!(load_library(&ctx, &mut Unmapped, dll, 0), Err(126), "not in the program's folder or the current one");
        // Found: the load goes on to map it.
        assert_eq!(load_library(&ctx, &mut Unmapped, dll, WITH_ALTERED_SEARCH_PATH), Err(8));
        assert!(!altered_folders().contains_key(&0x7FF1), "the folder is forgotten afterwards");
        // A bare name has no folder of its own to look in.
        assert_eq!(load_library(&ctx, &mut Unmapped, "AccessibleMarshal.dll", WITH_ALTERED_SEARCH_PATH), Err(126));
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
        let (read, identity) = read_dll(&path).unwrap();
        assert_eq!(*read, first);
        assert!(file_cache().contains_key(&path));
        // Read again, it is the same bytes, not a copy of them (#77).
        let (again, same) = read_dll(&path).unwrap();
        assert!(std::sync::Arc::ptr_eq(&read, &again));
        assert!(identity.is_some() && identity == same, "the same file is told by the same identity");
        // A changed file (another size) is read again, and is another file.
        let second = vec![2u8; CACHE_FROM as usize + 20];
        std::fs::write(&path, &second).unwrap();
        let (changed, other) = read_dll(&path).unwrap();
        assert_eq!(*changed, second);
        assert_ne!(other, identity);
        // Small files are not kept (nor shared).
        let small = dir.join("small.dll");
        std::fs::write(&small, b"MZ").unwrap();
        assert_eq!(read_dll(&small).unwrap(), (std::sync::Arc::new(b"MZ".to_vec()), None));
        assert!(!file_cache().contains_key(&small));
        assert!(read_dll(&dir).is_none());
        file_cache().remove(&path);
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
        assert!(find_dll(&ctx, "late.dll", &mut |guest| brokered_read(&ctx, &mut m, guest)).is_none(), "no interception: refused");
        let mut m = Brokered::new(&ctx, user, &["NtOpenFile"], &["\\??\\C:\\Program Files\\Mozilla Firefox\\"]);
        let (guest, bytes, _) = find_dll(&ctx, "late.dll", &mut |guest| brokered_read(&ctx, &mut m, guest)).expect("loaded");
        assert_eq!(guest, b"C:\\Program Files\\Mozilla Firefox\\late.dll");
        assert_eq!(bytes.as_slice(), b"MZ late");
        // Only the file that is there was asked for.
        assert_eq!(m.calls, [("NtOpenFile".to_string(), "\\??\\C:\\Program Files\\Mozilla Firefox\\late.dll".to_string())]);
        // Outside the policy: not loaded.
        assert!(find_dll(&ctx, "C:\\Users\\U\\planted.dll", &mut |guest| brokered_read(&ctx, &mut m, guest)).is_none());
        assert_eq!(m.calls.len(), 2);
    }
}
