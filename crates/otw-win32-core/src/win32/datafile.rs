//! LoadLibraryEx as a data file (#2420): LOAD_LIBRARY_AS_DATAFILE,
//! LOAD_LIBRARY_AS_IMAGE_RESOURCE and LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE.
//!
//! A program loads a DLL or an exe this way to read its resources (icons,
//! strings, a version block, a manifest, the strings of a `.mui` file)
//! without running anything of it. As measured on Windows Server 2025
//! and 2022, 32- and 64-bit (`scripts/windows-oracle/datafile2420.c`,
//! `testdata/datafile2420-windows.txt`):
//!
//! - A file that is not loaded is mapped, and the handle is the view's
//!   address with a low bit set: bit 0 for AS_DATAFILE and
//!   AS_DATAFILE_EXCLUSIVE, a read-only view of the file's bytes as they
//!   are on the disk (MEM_MAPPED); bit 1 with AS_IMAGE_RESOURCE (alone or
//!   with AS_DATAFILE), the file laid out as an image (MEM_IMAGE). The
//!   last error is 0. A file of the other width loads the same. Every
//!   load is a view of its own. AS_DATAFILE together with
//!   AS_DATAFILE_EXCLUSIVE, or a file handle given, is
//!   ERROR_INVALID_PARAMETER.
//! - A module that is loaded (named by its path, or by its name) is the
//!   answer itself, no bit set, the last error left alone; a file of
//!   the same name in another folder is a view of its own.
//! - The resource calls (FindResource, LoadResource, SizeofResource,
//!   LoadString, LoadIcon, LoadImage, LoadBitmap, LoadMenu,
//!   LoadAccelerators, CreateDialog, EnumResourceNames, FormatMessage)
//!   answer for the handle as for a module; `user::resource_directory`
//!   and `user::find_resource` read a view of the file's bytes through
//!   its section table ([`address`]).
//! - GetProcAddress, GetModuleFileName, DisableThreadLibraryCalls and
//!   GetModuleHandleEx of an address in the view fail with
//!   ERROR_MOD_NOT_FOUND, with the handle's bits or without;
//!   GetModuleHandle does not find the file.
//! - FreeLibrary unmaps the view (TRUE, the last error left); again it
//!   is FALSE with ERROR_BAD_EXE_FORMAT; of the view's address without
//!   the bits FALSE with ERROR_MOD_NOT_FOUND, the view left.
//! - No PE (a text file, a byte, `MZ` with no `PE`): ERROR_BAD_EXE_FORMAT;
//!   an empty file ERROR_FILE_INVALID as a data file,
//!   ERROR_BAD_EXE_FORMAT as an image; no such file ERROR_FILE_NOT_FOUND
//!   (ERROR_MOD_NOT_FOUND is a plain load's).
//! - The file is open while it is loaded exclusively, shared with readers
//!   and a delete only. What a view keeps others from doing to its file
//!   is `shares::loaded`'s (#2451). A file a handle writes, or does not
//!   share reading, is not loaded (ERROR_SHARING_VIOLATION).
//! - An API set's name (`api-ms-win-core-synch-l1-2-0.dll`) is a file's
//!   as any other: the one on the PATH, or beside the program, else
//!   ERROR_FILE_NOT_FOUND, its host's module never (`image2451.c`).
//!
//! A DLL OTW provides itself has no module to tell loaded from not, so:
//! NTDLL, KERNEL32, KERNELBASE, the DLLs a loaded image imports and those
//! the program loaded with LoadLibrary and did not free (`modrefs`) are
//! loaded (the module itself, as Windows answers for them); any other is
//! OTW's own file of it in the system folder (`system_files`: its export
//! directory and its version resource), mapped as any file. A real file
//! of the name found first (the program's folder) is mapped itself. Where
//! a native DLL takes the place of OTW's (`native_dlls`), its file is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::security::FileOp;
use crate::win32::shares::{self, loaded::Kind};
use crate::win32::{crt, kernel32, module, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub const AS_DATAFILE: u32 = 0x2;
pub const AS_IMAGE_RESOURCE: u32 = 0x20;
pub const AS_DATAFILE_EXCLUSIVE: u32 = 0x40;
/// Any of the three.
pub const FLAGS: u32 = AS_DATAFILE | AS_IMAGE_RESOURCE | AS_DATAFILE_EXCLUSIVE;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
const ERROR_FILE_INVALID: u32 = 1006;
const PAGE: u32 = 0x1000;

/// A file loaded as a data file: its handle (the view's address and the
/// bit), the view's size and the file's handle, open while it is loaded.
#[derive(Clone, Copy, Debug)]
struct View {
    handle: u32,
    size: u32,
    file: u32,
}

/// A process's files loaded as data files.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    views: Vec<View>,
    /// The path of each view's file, by its handle (where a `.mui`
    /// satellite of it is looked for, #2450).
    paths: Vec<(u32, Vec<u8>)>,
}

/// The path of the file the data file handle `handle` (with its bits or
/// without) is a view of.
pub fn path_of(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    ctx.shared.borrow().data_files.paths.iter().find(|(of, _)| of & !3 == handle & !3).map(|(_, path)| path.clone())
}

/// A KERNEL32 function, as OTW's own code calls one.
fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    if let Some(outcome) = crate::win32::ipc::call(ctx, memory, name, &wide) {
        return outcome.value;
    }
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// The address of `rva` in the module `module` names: in an image, at
/// its base; in a view of the file's bytes (bit 0 of the handle), where
/// the section it is in has it in the file.
pub fn address(memory: &mut dyn GuestMemory, module: u32, rva: u32) -> Option<u32> {
    let base = module & !3;
    if module & 1 == 0 {
        return base.checked_add(rva);
    }
    let pe = base.checked_add(memory.read_u32(base + 0x3C)?)?;
    let sections = memory.read_u32(pe + 4)? >> 16;
    let first = pe + 24 + (memory.read_u32(pe + 20)? & 0xFFFF);
    for index in 0..sections.min(96) {
        let header = first + index * 40;
        let (virtual_size, start, raw_size, raw) =
            (memory.read_u32(header + 8)?, memory.read_u32(header + 12)?, memory.read_u32(header + 16)?, memory.read_u32(header + 20)?);
        if rva >= start && rva - start < virtual_size.max(raw_size) {
            return base.checked_add(raw)?.checked_add(rva - start);
        }
    }
    // (The headers are where they are in the file.)
    base.checked_add(rva)
}

/// Whether the `limit` bytes at `view` start as a PE does: `MZ`, and
/// `PE` where the header says.
fn is_pe(memory: &mut dyn GuestMemory, view: u32, limit: u32) -> bool {
    if limit < 0x40 || memory.read_bytes(view, 2).as_deref() != Some(b"MZ") {
        return false;
    }
    let Some(pe) = memory.read_u32(view + 0x3C) else { return false };
    pe.checked_add(4).is_some_and(|end| end <= limit) && memory.read_bytes(view + pe, 4).as_deref() == Some(b"PE\0\0")
}

/// Whether the file at the guest `path` is there, not empty, and does
/// not start as a PE does: known from the file itself, before a view of
/// it is asked for (ERROR_BAD_EXE_FORMAT whatever the flags). A header
/// that is further in than the first page is left to the view.
fn no_pe_file(ctx: &ApiContext, path: &[u8]) -> bool {
    use std::io::Read;
    let Ok(host) = crt::resolve(ctx, path, FileOp::Read) else { return false };
    if !host.is_file() {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(&host) else { return false };
    let mut head = [0u8; 0x1000];
    let mut read = 0;
    while read < head.len() {
        match file.read(&mut head[read..]) {
            Ok(0) | Err(_) => break,
            Ok(more) => read += more,
        }
    }
    if read == 0 {
        return false;
    }
    if read < 0x40 || !head.starts_with(b"MZ") {
        return true;
    }
    let pe = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
    match pe.checked_add(4) {
        Some(end) if end <= read => head[pe..end] != *b"PE\0\0",
        // (Past what was read: past the file's end if that was all of it.)
        _ => read < head.len(),
    }
}

/// Whether the image at `base` imports the DLL `file` (`user32.dll`).
fn imports(memory: &mut dyn GuestMemory, base: u32, file: &str) -> bool {
    let found = (|| {
        let pe = base.checked_add(memory.read_u32(base + 0x3C)?)?;
        let directories = pe + 24 + if memory.read_u32(pe + 24)? & 0xFFFF == 0x20B { 112 } else { 96 };
        let table = memory.read_u32(directories + 8)?;
        if table == 0 {
            return None;
        }
        for index in 0..512 {
            let name = memory.read_u32(base + table + index * 20 + 12)?;
            if name == 0 {
                break;
            }
            let dll = String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, u64::from(base) + u64::from(name))).to_ascii_lowercase();
            let dll = if dll.contains('.') { dll } else { format!("{dll}.dll") };
            if dll == file.to_ascii_lowercase() {
                return Some(());
            }
        }
        None
    })();
    found.is_some()
}

/// Whether the DLL `file`, one OTW provides at `handle`, counts as loaded
/// in this process: the three every process has, those its image or a DLL
/// loaded in it imports, and those it loaded itself.
fn in_use(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: &str, handle: u32) -> bool {
    use crate::win32::modrefs;
    let stem = file.to_ascii_lowercase();
    let stem = stem.strip_suffix(".dll").unwrap_or(&stem);
    if matches!(stem, "ntdll" | "kernel32" | "kernelbase") || modrefs::count(ctx, handle).is_some_and(|count| count > 0) {
        return true;
    }
    if ctx.image_base != 0 && imports(memory, ctx.image_base, file) {
        return true;
    }
    // (Not those it freed, whose code stays mapped.)
    let bases: Vec<u32> = ctx.modules.borrow().iter().map(|m| m.image_base).filter(|&base| modrefs::count(ctx, base) != Some(0)).collect();
    bases.into_iter().any(|base| imports(memory, base, file))
}

/// The host file of the native DLL that takes the place of OTW's own at
/// `requested` (its name, or a path in a system folder), and where it is
/// said to live (`native_dlls`, #2124).
fn native(ctx: &ApiContext, memory: &dyn GuestMemory, requested: &str, file: &str) -> Option<(std::path::PathBuf, Vec<u8>)> {
    use crate::win32::native_dlls;
    let natives = native_dlls::active()?;
    if requested.contains(['\\', '/', ':']) {
        crate::win32::system_files::system_dll(&crt::absolute(ctx, requested.as_bytes()))?;
    }
    let host = natives.file(file, memory.ptr_size() == 8, crate::win32::uxtheme::themed(ctx))?;
    let guest = native_dlls::guest_path_of(&host)?;
    Some((host, guest))
}

/// The module that is loaded and `requested` names: by its path (or, of
/// a module whose path OTW has not, its name) when it has a folder, by
/// its name otherwise.
fn loaded(ctx: &ApiContext, requested: &str, file: &str) -> Option<u32> {
    if !requested.contains(['\\', '/', ':']) {
        return module::find_loaded(ctx, file);
    }
    let path = crt::absolute(ctx, requested.as_bytes());
    if path.eq_ignore_ascii_case(&ctx.shared.borrow().program_path) {
        return Some(ctx.image_base);
    }
    let modules = ctx.modules.borrow();
    modules
        .iter()
        .find(|m| if m.path.is_empty() { m.name.eq_ignore_ascii_case(file) } else { m.path.eq_ignore_ascii_case(&path) })
        .map(|m| m.image_base)
}

/// Where the file `requested` names is, and whether it is OTW's own
/// file of a DLL it provides: the path given, or the first folder of
/// the DLL search that has the name (`.dll` added to a name without an
/// extension).
fn locate(ctx: &ApiContext, memory: &dyn GuestMemory, requested: &str) -> Option<(Vec<u8>, bool)> {
    let own = |host: &std::path::Path| {
        use std::io::Read;
        let mut head = [0u8; 0x50];
        std::fs::File::open(host).ok().is_some_and(|mut file| file.read(&mut head).is_ok_and(|read| crate::win32::system_files::is_own(&head[..read])))
    };
    if requested.contains(['\\', '/', ':']) {
        // (As the program names it, no extension added: opening it says
        // what is wrong with it.)
        let guest = crt::absolute(ctx, requested.as_bytes());
        return match crt::resolve(ctx, &guest, FileOp::Read) {
            Ok(host) if !host.exists() => None,
            Ok(host) => Some((guest, own(&host))),
            Err(ERROR_FILE_NOT_FOUND | 3) => None,
            Err(_) => Some((guest, false)),
        };
    }
    for guest in module::search(ctx, requested, Some(module::Bitness::of(memory))) {
        match crt::resolve(ctx, &guest, FileOp::Read) {
            Ok(host) if host.is_file() => return Some((guest, own(&host))),
            Err(5) => return Some((guest, false)),
            _ => {}
        }
    }
    None
}

/// The file at `path` open for reading, shared as a data file's is.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u8]) -> Result<u32, u32> {
    let at = ctx.shared.borrow().heap.alloc(path.len() as u32 + 1).ok_or(ERROR_NOT_ENOUGH_MEMORY)?;
    let _ = memory.write_bytes(at, &[path, &[0]].concat());
    // GENERIC_READ; FILE_SHARE_READ and _DELETE, whatever the flags (a
    // writer is refused, `image2451.c`); OPEN_EXISTING.
    let file = kernel(ctx, memory, "CreateFileA", &[at, 0x8000_0000, 1 | 4, 0, 3, 0, 0]);
    let error = last_error(ctx);
    ctx.shared.borrow().heap.free(at);
    if file == 0 || file == u32::MAX {
        Err(if error == 0 { ERROR_FILE_NOT_FOUND } else { error })
    } else {
        Ok(file)
    }
}

/// A view of the open `file`: its bytes, or (`image`) the image laid
/// out. The view and its size.
fn map(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, image: bool) -> Result<(u32, u32), u32> {
    let length = kernel(ctx, memory, "GetFileSize", &[file, 0]);
    if length == 0 {
        return Err(if image { ERROR_BAD_EXE_FORMAT } else { ERROR_FILE_INVALID });
    }
    if length == u32::MAX {
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    // PAGE_READONLY, and SEC_IMAGE.
    let mapping = kernel(ctx, memory, "CreateFileMappingA", &[file, 0, if image { 0x0100_0002 } else { 0x02 }, 0, 0, 0]);
    if mapping == 0 {
        return Err(if image { ERROR_BAD_EXE_FORMAT } else { last_error(ctx) });
    }
    // FILE_MAP_READ, the whole file.
    let view = kernel(ctx, memory, "MapViewOfFile", &[mapping, 4, 0, 0, 0]);
    let error = last_error(ctx);
    crate::win32::ntfile::close_handle(ctx, memory, mapping);
    if view == 0 {
        return Err(if image { ERROR_BAD_EXE_FORMAT } else { error });
    }
    let size = if image {
        // (SizeOfImage.)
        memory.read_u32(view + 0x3C).and_then(|pe| memory.read_u32(view + pe + 24 + 56)).unwrap_or(length)
    } else {
        length
    };
    if !is_pe(memory, view, size) {
        kernel(ctx, memory, "UnmapViewOfFile", &[view]);
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    Ok((view, size.checked_next_multiple_of(PAGE).unwrap_or(size)))
}

/// LoadLibraryEx of `requested` with one of the data file flags in
/// `flags`: the handle (a module's, or a view's with its bit), or the
/// last error. The last error is 0 after a view was mapped.
pub fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, requested: &str, flags: u32) -> Result<u32, u32> {
    if flags & AS_DATAFILE != 0 && flags & AS_DATAFILE_EXCLUSIVE != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let requested = requested.trim();
    let file = module::file_name(requested);
    if let Some(handle) = loaded(ctx, requested, &file) {
        return Ok(handle);
    }
    let native = native(ctx, memory, requested, &file).filter(|_| !requested.ends_with('.'));
    // (A name that ends with a dot is a file's of no extension, no DLL's;
    // an API set's has no DLL of its own.)
    let own = kernel32::process_module_handle(ctx, &file)
        .filter(|_| !requested.ends_with('.') && !crate::win32::native_dlls::overridden(&file) && kernel32::api_set_module(&file).is_none());
    let has_dir = requested.contains(['\\', '/', ':']);
    let whole = crt::absolute(ctx, requested.as_bytes());
    let found = if native.is_some() { None } else { locate(ctx, memory, requested) };
    // The DLL is OTW's to provide where there is no file of it of the
    // program's or the system's own: named with no folder, or in a
    // system folder, or OTW's file of it found.
    let provided = own.filter(|_| match &found {
        Some((_, is_own)) => *is_own,
        None => !has_dir || crate::win32::system_files::system_dll(&whole).is_some(),
    });
    let path = match (found, provided) {
        _ if native.is_some() => native.as_ref().map(|(_, guest)| guest.clone()).unwrap_or_default(),
        // The module, for a DLL that counts as loaded.
        (_, Some(handle)) if in_use(ctx, memory, &file, handle) => return Ok(handle),
        (Some((path, _)), _) => path,
        // (Opening it says what is wrong, or writes OTW's file of it.)
        (None, _) if has_dir => whole,
        (None, Some(_)) => format!("C:\\WINDOWS\\SYSTEM32\\{file}").into_bytes(),
        (None, None) => return Err(ERROR_FILE_NOT_FOUND),
    };
    let image = flags & AS_IMAGE_RESOURCE != 0;
    // The file stays open only for LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE
    // (no writer, no reader that does not share reading, meanwhile);
    // otherwise it opens meanwhile whatever the share mode, as measured.
    let exclusive = flags & AS_DATAFILE_EXCLUSIVE != 0;
    let opened = match &native {
        Some((host, _)) => std::fs::File::open(host).map_err(|_| ERROR_FILE_NOT_FOUND).and_then(|file| crt::register_file(ctx, file)),
        None => open(ctx, memory, &path),
    };
    let mapped = match opened {
        Ok(opened) if native.is_none() && no_pe_file(ctx, &path) => {
            crate::win32::ntfile::close_handle(ctx, memory, opened);
            Err(ERROR_BAD_EXE_FORMAT)
        }
        Ok(opened) => {
            let mapped = map(ctx, memory, opened, image);
            if mapped.is_err() || !exclusive {
                crate::win32::ntfile::close_handle(ctx, memory, opened);
            }
            mapped.map(|(view, size)| (view, size, if exclusive { opened } else { 0 }))
        }
        Err(error) => Err(error),
    };
    match (mapped, provided) {
        (Ok((view, size, opened)), _) => {
            let handle = view | if image { 2 } else { 1 };
            ctx.shared.borrow_mut().data_files.views.push(View { handle, size, file: opened });
            // What it keeps others from doing to the file (#2451).
            if let Some(host) = native.is_none().then(|| crt::resolve(ctx, &path, FileOp::Read).ok()).flatten() {
                let pid = ctx.shared.borrow().pid;
                shares::with(|s| s.hold(&host.to_string_lossy(), (pid, handle), if image { Kind::Image } else { Kind::Data }));
            }
            ctx.shared.borrow_mut().data_files.paths.push((handle, path));
            ctx.shared.borrow_mut().last_error = 0;
            Ok(handle)
        }
        // (No file of it to show: a program of Windows 95's kind.)
        (Err(ERROR_FILE_NOT_FOUND | 3), Some(handle)) => Ok(handle),
        (Err(error), _) => Err(error),
    }
}

/// The view `handle` is, with its bits or without.
fn view_of(ctx: &ApiContext, handle: u32) -> Option<View> {
    ctx.shared.borrow().data_files.views.iter().find(|view| view.handle & !3 == handle & !3).copied()
}

/// Whether `handle` is a data file's and no module's: one with a low
/// bit, or a view's address.
pub fn is_handle(ctx: &ApiContext, handle: u32) -> bool {
    handle & 3 != 0 || (handle != 0 && view_of(ctx, handle).is_some())
}

/// Whether `module` is the address of a view of a file's bytes, given
/// without the handle's bit: no image to look resources up in
/// (FindResource: ERROR_NOACCESS).
pub fn is_bytes_without_the_bit(ctx: &ApiContext, module: u32) -> bool {
    module & 3 == 0 && view_of(ctx, module).is_some_and(|view| view.handle & 1 != 0)
}

/// FreeLibrary of `handle` when it is a data file's: TRUE and the view
/// unmapped, or FALSE and the last error. None for a module's.
pub fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Result<(), u32>> {
    if !is_handle(ctx, handle) {
        return None;
    }
    if handle & 3 == 0 {
        return Some(Err(ERROR_MOD_NOT_FOUND));
    }
    let position = ctx.shared.borrow().data_files.views.iter().position(|view| view.handle == handle);
    let Some(position) = position else { return Some(Err(ERROR_BAD_EXE_FORMAT)) };
    let view = ctx.shared.borrow_mut().data_files.views.remove(position);
    ctx.shared.borrow_mut().data_files.paths.retain(|(of, _)| *of != handle);
    let pid = ctx.shared.borrow().pid;
    shares::with(|s| s.let_go((pid, handle)));
    let error = last_error(ctx);
    // (Its satellites go with it.)
    crate::win32::resfind::forget(ctx, memory, handle);
    kernel(ctx, memory, "UnmapViewOfFile", &[view.handle & !3]);
    if view.file != 0 {
        crate::win32::ntfile::close_handle(ctx, memory, view.file);
    }
    ctx.shared.borrow_mut().last_error = error;
    Some(Ok(()))
}

/// Whether [`call`] may answer `name`.
pub fn answers(name: &str) -> bool {
    matches!(
        name,
        "FreeLibrary" | "GetProcAddress" | "DisableThreadLibraryCalls" | "GetModuleFileNameA" | "GetModuleFileNameW" | "GetModuleHandleExA" | "GetModuleHandleExW"
            | "LoadLibraryExA" | "LoadLibraryExW"
    )
}

/// The module calls of a data file's handle, answered before any other
/// handler: FreeLibrary, and the calls Windows answers
/// ERROR_MOD_NOT_FOUND for it; LoadLibraryEx with a data file flag and
/// a file handle. None for any other call.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let arg = |index: usize| args.get(index).copied().unwrap_or(0);
    let fail = |error: u32, count: usize| {
        ctx.shared.borrow_mut().last_error = error;
        Some(ApiOutcome::new(0, count))
    };
    let handle = u32::try_from(arg(0)).ok();
    match name {
        "FreeLibrary" => match free(ctx, memory, handle?)? {
            Ok(()) => Some(ApiOutcome::new(1, 1)),
            Err(error) => fail(error, 1),
        },
        "GetProcAddress" if is_handle(ctx, handle?) => fail(ERROR_MOD_NOT_FOUND, 2),
        "DisableThreadLibraryCalls" if is_handle(ctx, handle?) => fail(ERROR_MOD_NOT_FOUND, 1),
        "GetModuleFileNameA" | "GetModuleFileNameW" if is_handle(ctx, handle?) => fail(ERROR_MOD_NOT_FOUND, 3),
        // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS of an address in a view.
        "GetModuleHandleExA" | "GetModuleHandleExW" if arg(0) & 4 != 0 => {
            let address = u32::try_from(arg(1)).ok()?;
            let inside = ctx.shared.borrow().data_files.views.iter().any(|view| address >= view.handle & !3 && address - (view.handle & !3) < view.size);
            if !inside {
                return None;
            }
            if arg(2) != 0 {
                let _ = memory.write_ptr_at(arg(2), 0);
            }
            fail(ERROR_MOD_NOT_FOUND, 3)
        }
        "LoadLibraryExA" | "LoadLibraryExW" if arg(2) as u32 & FLAGS != 0 && arg(1) != 0 => fail(ERROR_INVALID_PARAMETER, 3),
        _ => None,
    }
}

// (Tested with `xview`'s processes: `datafile2420_tests.rs`.)
