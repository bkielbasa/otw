//! DBGHELP's symbol handler: SymInitialize's sessions, by the handle
//! they were opened with, each with its list of modules; the modules'
//! symbols from their export tables (SymExport: OTW's images have no
//! PDB, and Windows answers so without one); the process's modules
//! (EnumerateLoadedModules64); ImagehlpApiVersion,
//! MakeSureDirectoryPathExists and ImageDirectoryEntryToData. Each answer
//! as measured on Windows (`dbg1613.c`, the `Sym...` lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{last_error, own_process, rd32, read, read_string, set_error, string_bytes, wide_process, wr32, wr64, write};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_ENVVAR_NOT_FOUND: u32 = 203;
const ERROR_INVALID_ADDRESS: u32 = 487;
/// What EnumerateLoadedModules64 leaves of a handle that is no process:
/// the status itself (STATUS_INVALID_CID), as measured.
const STATUS_INVALID_CID: u32 = 0xC000_000B;

/// SYMOPT_UNDNAME: SymGetOptions before anything set them.
const DEFAULT_OPTIONS: u32 = 0x2;
/// SYMOPT_DEFERRED_LOADS: a module's symbols are read when first asked.
const DEFERRED_LOADS: u32 = 0x4;

/// SymType: SymExport, SymDeferred.
const SYM_EXPORT: u32 = 4;
const SYM_DEFERRED: u32 = 5;
/// SYMFLAG_EXPORT; SymTagPublicSymbol.
const SYMFLAG_EXPORT: u32 = 0x200;
const TAG_PUBLIC_SYMBOL: u32 = 10;

/// The sizes of IMAGEHLP_MODULE64 Windows takes (its three versions),
/// and of IMAGEHLP_MODULEW64.
const MODULE_SIZES: [u32; 3] = [0x248, 0x548, 0x690];
const MODULE_SIZES_W: [u32; 2] = [0x468, 0xCC0];

#[derive(Debug, Default)]
pub struct State {
    /// SymSetOptions' options, once set.
    options: Option<u32>,
    /// SymInitialize's sessions: the handle, how many times initialized,
    /// its modules.
    sessions: Vec<(u64, Session)>,
    /// ImagehlpApiVersion's block (the program's version) and
    /// ImagehlpApiVersionEx's (DBGHELP's own), once made.
    versions: Option<(u32, u32)>,
    /// Where SymFunctionTableAccess64 copies the function entry.
    entry_copy: u32,
}

#[derive(Debug, Default)]
struct Session {
    refs: u32,
    modules: Vec<Module>,
}

#[derive(Clone, Debug)]
struct Module {
    base: u64,
    size: u32,
    /// The image's path (IMAGEHLP_MODULE64.ImageName).
    path: String,
    /// Whether its symbols were read (else SymDeferred).
    loaded: bool,
}

impl Module {
    /// ModuleName: the file's name without its extension.
    fn name(&self) -> String {
        module_name(&self.path)
    }
}

fn module_name(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    stem.chars().take(31).collect()
}

/// A module of the process: where it is and its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub base: u64,
    pub size: u32,
    pub path: String,
}

/// The process's modules, the program first, then in the order loaded.
pub fn process_images(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<Image> {
    let program = String::from_utf8_lossy(&ctx.shared.borrow().program_path).into_owned();
    let modules: Vec<_> = ctx.modules.borrow().iter().filter(|m| !m.going).cloned().collect();
    let mut images = Vec::new();
    let mut add = |memory: &mut dyn GuestMemory, m: &crate::win32::LoadedModule, main: bool| {
        let path = if !m.path.is_empty() {
            String::from_utf8_lossy(&m.path).into_owned()
        } else if main && !program.is_empty() {
            program.clone()
        } else if m.name.contains('\\') {
            m.name.clone()
        } else {
            format!("C:\\Windows\\System32\\{}", m.name)
        };
        let size = if m.size != 0 { m.size } else { header(memory, u64::from(m.image_base)).map_or(0, |h| h.size) };
        images.push(Image { base: u64::from(m.image_base), size, path });
    };
    if let Some(main) = modules.iter().find(|m| m.image_base == ctx.image_base && ctx.image_base != 0) {
        add(memory, main, true);
    }
    for m in modules.iter().filter(|m| m.image_base != ctx.image_base && m.image_base != 0) {
        add(memory, m, false);
    }
    images
}

/// What a PE image's headers say.
#[derive(Clone, Copy, Debug, Default)]
struct Header {
    machine: u16,
    time: u32,
    checksum: u32,
    size: u32,
    /// The data directories: where they start, how many.
    directories: u64,
    count: u32,
    sections: u64,
    section_count: u32,
}

fn header(memory: &mut dyn GuestMemory, base: u64) -> Option<Header> {
    if read(memory, base, 2)? != b"MZ" {
        return None;
    }
    let pe = base + u64::from(rd32(memory, base + 0x3C)?);
    if rd32(memory, pe)? != 0x4550 {
        return None;
    }
    let file = read(memory, pe + 4, 20)?;
    let machine = u16::from_le_bytes([file[0], file[1]]);
    let section_count = u32::from(u16::from_le_bytes([file[2], file[3]]));
    let time = u32::from_le_bytes([file[4], file[5], file[6], file[7]]);
    let optional_size = u64::from(u16::from_le_bytes([file[16], file[17]]));
    let optional = pe + 24;
    let wide = read(memory, optional, 2)? == [0x0B, 0x02];
    let (count_at, directories) = if wide { (optional + 108, optional + 112) } else { (optional + 92, optional + 96) };
    Some(Header {
        machine,
        time,
        checksum: rd32(memory, optional + 64)?,
        size: rd32(memory, optional + 56)?,
        directories,
        count: rd32(memory, count_at)?,
        sections: optional + optional_size,
        section_count,
    })
}

/// A named export: its name, address, and place in the name table (from 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub address: u64,
    pub index: u32,
}

/// The module's named exports (not its forwarders), in name order.
pub fn exports(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64) -> Vec<Export> {
    if let Some(found) = exports_in_memory(memory, base).filter(|found| !found.is_empty()) {
        return found;
    }
    // A module whose image is not there to read: what the loader kept.
    let modules = ctx.modules.borrow();
    let Some(module) = modules.iter().find(|m| u64::from(m.image_base) == base) else { return Vec::new() };
    let mut names: Vec<(&String, &u32)> = module.exports_by_name.iter().collect();
    names.sort();
    names.into_iter().enumerate().map(|(i, (name, &address))| Export { name: name.clone(), address: u64::from(address), index: i as u32 + 1 }).collect()
}

fn exports_in_memory(memory: &mut dyn GuestMemory, base: u64) -> Option<Vec<Export>> {
    let h = header(memory, base)?;
    if h.count == 0 {
        return Some(Vec::new());
    }
    let rva = u64::from(rd32(memory, h.directories)?);
    let length = u64::from(rd32(memory, h.directories + 4)?);
    if rva == 0 {
        return Some(Vec::new());
    }
    let dir = base + rva;
    let names = rd32(memory, dir + 24)?.min(65_536);
    let functions = base + u64::from(rd32(memory, dir + 28)?);
    let name_table = base + u64::from(rd32(memory, dir + 32)?);
    let ordinals = base + u64::from(rd32(memory, dir + 36)?);
    let mut found = Vec::new();
    for i in 0..u64::from(names) {
        let name_rva = rd32(memory, name_table + i * 4)?;
        let ordinal = read(memory, ordinals + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
        let function = u64::from(rd32(memory, functions + u64::from(ordinal) * 4)?);
        // A forwarder points into the export directory.
        if function == 0 || (function >= rva && function < rva + length) {
            continue;
        }
        let name = read_string(memory, base + u64::from(name_rva), false)?;
        found.push(Export { name, address: base + function, index: i as u32 + 1 });
    }
    Some(found)
}

/// The symbol at `address`: the nearest export at or below it (the first
/// by name of those at one place), its size to the next export above it
/// (0 for the last), and the displacement.
pub fn symbol_at(exports: &[Export], address: u64) -> Option<(Export, u32, u64)> {
    let best = exports.iter().filter(|e| e.address <= address).map(|e| e.address).max()?;
    let export = exports.iter().filter(|e| e.address == best).min_by_key(|e| e.index)?.clone();
    let next = exports.iter().map(|e| e.address).filter(|&a| a > best).min();
    let size = next.map_or(0, |next| (next - best).min(u64::from(u32::MAX)) as u32);
    Some((export, size, address - best))
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SymGetOptions" | "ImagehlpApiVersion" => 0,
        "SymCleanup" | "SymSetOptions" | "SymRefreshModuleList" | "ImagehlpApiVersionEx" | "MakeSureDirectoryPathExists" => 1,
        "SymGetModuleBase64" | "SymUnloadModule64" => 2,
        "SymInitialize" | "SymInitializeW" | "SymGetModuleInfo64" | "SymGetModuleInfoW64" | "SymFromName" | "SymFromNameW"
        | "EnumerateLoadedModules64" | "EnumerateLoadedModulesW64" | "EnumerateLoadedModulesEx" | "EnumerateLoadedModulesExW"
        | "SymEnumerateModules64" | "SymEnumerateModulesW64" => 3,
        "SymFromAddr" | "SymFromAddrW" | "SymGetSymFromAddr64" | "SymGetLineFromAddr64" | "SymGetLineFromAddrW64"
        | "ImageDirectoryEntryToData" | "UnDecorateSymbolName" | "UnDecorateSymbolNameW" => 4,
        "ImageDirectoryEntryToDataEx" => 5,
        "SymLoadModule64" => 6,
        "SymLoadModuleEx" | "SymLoadModuleExW" => 8,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "SymGetOptions" => options(ctx).into(),
        "SymSetOptions" => {
            ctx.shared.borrow_mut().nt6.dbghelp.options = Some(arg(0) as u32);
            arg(0) & 0xFFFF_FFFF
        }
        "SymInitialize" | "SymInitializeW" => initialize(ctx, memory, arg(0), arg(1), arg(2) as u32 != 0),
        "SymCleanup" => cleanup(ctx, arg(0)),
        "SymGetModuleBase64" => module_base(ctx, memory, arg(0), arg(1)),
        "SymRefreshModuleList" => refresh(ctx, memory, arg(0)),
        "SymLoadModuleEx" | "SymLoadModuleExW" | "SymLoadModule64" => {
            load_module(ctx, memory, arg(0), arg(2), name.ends_with('W'), arg(4), arg(5) as u32)
        }
        "SymUnloadModule64" => unload_module(ctx, arg(0), arg(1)),
        "SymGetModuleInfo64" | "SymGetModuleInfoW64" => module_info(ctx, memory, arg(0), arg(1), arg(2), name.ends_with("W64")),
        "SymFromAddr" | "SymFromAddrW" => from_addr(ctx, memory, arg(0), arg(1), arg(2), arg(3), Layout::SymbolInfo { wide: name.ends_with('W') }),
        "SymGetSymFromAddr64" => from_addr(ctx, memory, arg(0), arg(1), arg(2), arg(3), Layout::ImagehlpSymbol),
        "SymFromName" | "SymFromNameW" => from_name(ctx, memory, arg(0), arg(1), arg(2), name.ends_with('W')),
        "SymGetLineFromAddr64" | "SymGetLineFromAddrW64" => line_from_addr(ctx, memory, arg(0), arg(1)),
        "EnumerateLoadedModules64" | "EnumerateLoadedModulesW64" | "EnumerateLoadedModulesEx" | "EnumerateLoadedModulesExW" => {
            enumerate_loaded(ctx, memory, arg(0), arg(1), arg(2), name.contains('W'))
        }
        "SymEnumerateModules64" | "SymEnumerateModulesW64" => enumerate_session(ctx, memory, arg(0), arg(1), arg(2), name.ends_with("W64")),
        "ImagehlpApiVersion" => versions(ctx, memory).0.into(),
        "ImagehlpApiVersionEx" => {
            let (app, own) = versions(ctx, memory);
            if let Some(given) = read(memory, arg(0), 8) {
                write(memory, app.into(), &given);
            }
            own.into()
        }
        "MakeSureDirectoryPathExists" => make_sure_directory_path_exists(ctx, memory, arg(0)),
        "UnDecorateSymbolName" | "UnDecorateSymbolNameW" => undecorate(ctx, memory, arg(0), arg(1), arg(2) as u32, arg(3) as u32, name.ends_with('W')),
        "ImageDirectoryEntryToData" => directory_entry(memory, arg(0), arg(1) as u32 != 0, arg(2) as u32, arg(3), 0),
        "ImageDirectoryEntryToDataEx" => directory_entry(memory, arg(0), arg(1) as u32 != 0, arg(2) as u32, arg(3), arg(4)),
        _ => return None,
    })
}

pub fn options(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().nt6.dbghelp.options.unwrap_or(DEFAULT_OPTIONS)
}

/// Whether SymInitialize opened a session with `handle`.
pub(super) fn has_session(ctx: &ApiContext, handle: u64) -> bool {
    ctx.shared.borrow().nt6.dbghelp.sessions.iter().any(|(h, _)| *h == handle)
}

/// Where SymFunctionTableAccess64 copies an entry (made once).
pub(super) fn entry_copy(ctx: &ApiContext) -> u32 {
    let made = ctx.shared.borrow().nt6.dbghelp.entry_copy;
    if made != 0 {
        return made;
    }
    let copy = crate::win32::nt6::alloc(ctx, 16);
    ctx.shared.borrow_mut().nt6.dbghelp.entry_copy = copy;
    copy
}

fn deferred(ctx: &ApiContext) -> bool {
    options(ctx) & DEFERRED_LOADS != 0
}

fn with_session<R>(ctx: &ApiContext, handle: u64, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    shared.nt6.dbghelp.sessions.iter_mut().find(|(h, _)| *h == handle).map(|(_, session)| f(session))
}

/// A session's modules, or ERROR_INVALID_HANDLE where none was opened.
fn session_modules(ctx: &ApiContext, handle: u64) -> Option<Vec<Module>> {
    let modules = with_session(ctx, handle, |s| s.modules.clone());
    if modules.is_none() {
        set_error(ctx, ERROR_INVALID_HANDLE);
    }
    modules
}

fn mark_loaded(ctx: &ApiContext, handle: u64, base: u64) {
    with_session(ctx, handle, |s| s.modules.iter_mut().filter(|m| m.base == base).for_each(|m| m.loaded = true));
}

fn initialize(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, path: u64, invade: bool) -> u64 {
    // Again: counted (each SymCleanup takes one), ERROR_INVALID_HANDLE.
    if with_session(ctx, handle, |s| s.refs += 1).is_some() {
        set_error(ctx, ERROR_INVALID_HANDLE);
        return 1;
    }
    let loaded = !deferred(ctx);
    let modules = if invade && own_process(ctx, handle) {
        process_images(ctx, memory).into_iter().map(|i| Module { base: i.base, size: i.size, path: i.path, loaded }).collect()
    } else {
        Vec::new()
    };
    ctx.shared.borrow_mut().nt6.dbghelp.sessions.push((handle, Session { refs: 1, modules }));
    // No search path given and no _NT_SYMBOL_PATH: ERROR_ENVVAR_NOT_FOUND
    // is left, unless the process's modules were read.
    set_error(ctx, if invade || path != 0 { 0 } else { ERROR_ENVVAR_NOT_FOUND });
    1
}

fn cleanup(ctx: &ApiContext, handle: u64) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let sessions = &mut shared.nt6.dbghelp.sessions;
    let Some(at) = sessions.iter().position(|(h, _)| *h == handle) else {
        drop(shared);
        set_error(ctx, ERROR_INVALID_HANDLE);
        return 0;
    };
    sessions[at].1.refs -= 1;
    if sessions[at].1.refs == 0 {
        sessions.remove(at);
    }
    drop(shared);
    set_error(ctx, 0);
    1
}

/// The session's module holding `address` (an address in the high view
/// of a program mapped twice, #129, as its low one), and the view's shift.
fn module_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, modules: &[Module], address: u64) -> Option<(Module, u64)> {
    let view = crate::win32::seh64::image_view(ctx, memory, address);
    let shift = address - view;
    modules.iter().find(|m| view >= m.base && view - m.base < u64::from(m.size)).map(|m| (m.clone(), shift))
}

fn module_base(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, address: u64) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    match module_at(ctx, memory, &modules, address) {
        Some((m, shift)) => m.base + shift,
        None => {
            set_error(ctx, 0);
            0
        }
    }
}

/// SymRefreshModuleList: the process's modules not yet in the session
/// added; how many (12 and 9 on Windows for the probe's own).
fn refresh(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64) -> u64 {
    if session_modules(ctx, handle).is_none() {
        return 0;
    }
    let loaded = !deferred(ctx);
    let images = if own_process(ctx, handle) { process_images(ctx, memory) } else { Vec::new() };
    let added = with_session(ctx, handle, |s| {
        let mut added = 0u64;
        for image in images {
            if !s.modules.iter().any(|m| m.base == image.base) {
                s.modules.push(Module { base: image.base, size: image.size, path: image.path, loaded });
                added += 1;
            }
        }
        added
    })
    .unwrap_or(0);
    set_error(ctx, 0);
    added.max(1)
}

fn load_module(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, image: u64, wide: bool, base: u64, size: u32) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    if base != 0 && modules.iter().any(|m| m.base == base) {
        // Loaded already: 0, and no error.
        set_error(ctx, 0);
        return 0;
    }
    // A module of the process, at the base given (one only in a file
    // somewhere is not read: as a file not found).
    let Some(found) = process_images(ctx, memory).into_iter().find(|i| base != 0 && i.base == base) else {
        set_error(ctx, ERROR_NO_MORE_FILES);
        return 0;
    };
    let path = read_string(memory, image, wide).filter(|p| !p.is_empty()).unwrap_or(found.path);
    let module = Module { base, size: if size != 0 { size } else { found.size }, path, loaded: !deferred(ctx) };
    with_session(ctx, handle, |s| s.modules.push(module));
    set_error(ctx, 0);
    base
}

fn unload_module(ctx: &ApiContext, handle: u64, base: u64) -> u64 {
    let Some(removed) = with_session(ctx, handle, |s| {
        let before = s.modules.len();
        s.modules.retain(|m| m.base != base);
        s.modules.len() != before
    }) else {
        set_error(ctx, ERROR_INVALID_HANDLE);
        return 0;
    };
    set_error(ctx, if removed { 0 } else { ERROR_INVALID_PARAMETER });
    removed as u64
}

/// IMAGEHLP_MODULE64 or IMAGEHLP_MODULEW64 of the module at `address`.
fn module_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, address: u64, info: u64, wide: bool) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    let Some((m, shift)) = module_at(ctx, memory, &modules, address) else {
        set_error(ctx, ERROR_MOD_NOT_FOUND);
        return 0;
    };
    let size = rd32(memory, info).unwrap_or(0);
    if !(if wide { MODULE_SIZES_W.contains(&size) } else { MODULE_SIZES.contains(&size) }) {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    }
    let bytes = module_info_bytes(ctx, memory, &m, shift, size, wide);
    write(memory, info, &bytes);
    set_error(ctx, 0);
    1
}

/// The structure's bytes, `size` of them: a module whose symbols are
/// deferred has no time stamp, checksum, symbols, loaded image name or
/// machine yet (as measured).
fn module_info_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, m: &Module, shift: u64, size: u32, wide: bool) -> Vec<u8> {
    let mut bytes = vec![0u8; size as usize];
    let mut put = |at: usize, value: &[u8]| {
        if at < bytes.len() {
            let n = value.len().min(bytes.len() - at);
            bytes[at..at + n].copy_from_slice(&value[..n]);
        }
    };
    put(0, &size.to_le_bytes());
    put(8, &(m.base + shift).to_le_bytes());
    put(16, &m.size.to_le_bytes());
    let h = if m.loaded { header(memory, m.base).unwrap_or_default() } else { Header::default() };
    if m.loaded {
        put(20, &h.time.to_le_bytes());
        put(24, &h.checksum.to_le_bytes());
        put(28, &(exports(ctx, memory, m.base).len() as u32).to_le_bytes());
    }
    put(32, &(if m.loaded { SYM_EXPORT } else { SYM_DEFERRED }).to_le_bytes());
    let text = |text: &str, chars: usize| -> Vec<u8> {
        let mut out = string_bytes(&text.chars().take(chars - 1).collect::<String>(), wide);
        out.truncate(chars * if wide { 2 } else { 1 });
        out
    };
    let (name, image, loaded_image, machine) = if wide { (36, 100, 612, 3252) } else { (36, 68, 324, 1672) };
    put(name, &text(&m.name(), 32));
    put(image, &text(&m.path, 256));
    if m.loaded {
        put(loaded_image, &text(&m.path, 256));
        put(machine, &u32::from(h.machine).to_le_bytes());
    }
    bytes
}

/// Which structure a symbol is written into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// SYMBOL_INFO (or SYMBOL_INFOW): Name at 84, MaxNameLen at 80.
    SymbolInfo { wide: bool },
    /// IMAGEHLP_SYMBOL64: Name at 28, MaxNameLength at 24.
    ImagehlpSymbol,
}

fn from_addr(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, address: u64, displacement: u64, out: u64, layout: Layout) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    let Some((m, shift)) = module_at(ctx, memory, &modules, address) else {
        set_error(ctx, ERROR_MOD_NOT_FOUND);
        return 0;
    };
    mark_loaded(ctx, handle, m.base);
    let found = symbol_at(&exports(ctx, memory, m.base), address - shift);
    let Some((export, size, offset)) = found else {
        // Before the first export: no symbol, the displacement 0.
        wr64(memory, displacement, 0);
        set_error(ctx, ERROR_INVALID_ADDRESS);
        return 0;
    };
    write_symbol(memory, out, layout, &export, size, shift);
    wr64(memory, displacement, offset);
    set_error(ctx, 0);
    1
}

/// A symbol into SYMBOL_INFO or IMAGEHLP_SYMBOL64: its name cut to the
/// structure's room (no terminator when it fills it; with no room two
/// zero bytes), its address and size; an export's flags and tag, and
/// ModBase 0, as measured.
fn write_symbol(memory: &mut dyn GuestMemory, out: u64, layout: Layout, export: &Export, size: u32, shift: u64) {
    let address = export.address + shift;
    let (name_at, max_at, wide) = match layout {
        Layout::SymbolInfo { wide } => (84, 80, wide),
        Layout::ImagehlpSymbol => (28, 24, false),
    };
    let max = rd32(memory, out + max_at).unwrap_or(0) as usize;
    let units: Vec<u16> = if wide { export.name.encode_utf16().collect() } else { crate::win32::unicode::string_to_cp(&export.name).into_iter().map(u16::from).collect() };
    let kept = units.len().min(max);
    let mut name: Vec<u8> = Vec::new();
    let unit_bytes = |u: u16| if wide { u.to_le_bytes().to_vec() } else { vec![u as u8] };
    for &u in &units[..kept] {
        name.extend(unit_bytes(u));
    }
    if kept < max {
        name.extend(unit_bytes(0));
    } else if max == 0 {
        name.extend([0, 0]);
    }
    match layout {
        Layout::SymbolInfo { .. } => {
            let mut fixed = vec![0u8; 80];
            fixed[0..4].copy_from_slice(&rd32(memory, out).unwrap_or(88).to_le_bytes());
            fixed[24..28].copy_from_slice(&export.index.to_le_bytes());
            fixed[28..32].copy_from_slice(&size.to_le_bytes());
            fixed[40..44].copy_from_slice(&SYMFLAG_EXPORT.to_le_bytes());
            fixed[56..64].copy_from_slice(&address.to_le_bytes());
            fixed[72..76].copy_from_slice(&TAG_PUBLIC_SYMBOL.to_le_bytes());
            fixed[76..80].copy_from_slice(&(kept as u32).to_le_bytes());
            write(memory, out, &fixed);
        }
        Layout::ImagehlpSymbol => {
            wr64(memory, out + 8, address);
            wr32(memory, out + 16, size);
            wr32(memory, out + 20, SYMFLAG_EXPORT);
        }
    }
    write(memory, out + name_at, &name);
}

/// SymFromName: `name` or `module!name`, looked for in the session's
/// modules. Windows leaves ERROR_INVALID_PARAMETER when it finds it.
fn from_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, name: u64, out: u64, wide: bool) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    let text = read_string(memory, name, wide).unwrap_or_default();
    let (module, symbol) = match text.split_once('!') {
        Some((module, symbol)) => (Some(module.to_string()), symbol.to_string()),
        None => (None, text.clone()),
    };
    for m in modules.iter().filter(|m| module.as_ref().map_or(true, |wanted| m.name().eq_ignore_ascii_case(wanted))) {
        let list = exports(ctx, memory, m.base);
        mark_loaded(ctx, handle, m.base);
        if let Some(export) = list.iter().find(|e| e.name == symbol) {
            let size = symbol_at(&list, export.address).map_or(0, |(_, size, _)| size);
            write_symbol(memory, out, Layout::SymbolInfo { wide }, export, size, 0);
            set_error(ctx, ERROR_INVALID_PARAMETER);
            return 1;
        }
    }
    set_error(ctx, ERROR_MOD_NOT_FOUND);
    0
}

/// No line numbers without a PDB: ERROR_INVALID_ADDRESS in a module,
/// ERROR_MOD_NOT_FOUND outside them; the displacement left alone.
fn line_from_addr(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, address: u64) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    let code = if module_at(ctx, memory, &modules, address).is_some() { ERROR_INVALID_ADDRESS } else { ERROR_MOD_NOT_FOUND };
    set_error(ctx, code);
    0
}

/// A string in the guest heap for a callback.
fn guest_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str, wide: bool) -> u32 {
    let bytes = string_bytes(text, wide);
    let va = crate::win32::nt6::alloc(ctx, bytes.len() as u32);
    if va != 0 {
        let _ = memory.write_bytes(va, &bytes);
    }
    va
}

fn free(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// Call a callback taking (text, DWORD64, ... ): a 32-bit one gets the
/// DWORD64 as two slots, low half first.
fn call_back(memory: &mut dyn GuestMemory, callback: u64, args: &[u64], joined: usize) -> u64 {
    if wide_process(memory) {
        return memory.call_guest_at(callback, args).unwrap_or(0);
    }
    let mut slots = Vec::new();
    for (i, &value) in args.iter().enumerate() {
        slots.push(value as u32);
        if i == joined {
            slots.push((value >> 32) as u32);
        }
    }
    u64::from(memory.call_guest(callback as u32, &slots).unwrap_or(0))
}

/// EnumerateLoadedModules64: each module of the process with its path,
/// base and size, until the callback says FALSE. The last error is left
/// as it was.
fn enumerate_loaded(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, callback: u64, user: u64, wide: bool) -> u64 {
    if !own_process(ctx, handle) {
        set_error(ctx, STATUS_INVALID_CID);
        return 0;
    }
    for image in process_images(ctx, memory) {
        let name = guest_string(ctx, memory, &image.path, wide);
        let go_on = call_back(memory, callback, &[u64::from(name), image.base, u64::from(image.size), user], 1);
        free(ctx, name);
        if go_on as u32 == 0 {
            break;
        }
    }
    1
}

/// SymEnumerateModules64: the session's modules by their module names.
fn enumerate_session(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, callback: u64, user: u64, wide: bool) -> u64 {
    let Some(modules) = session_modules(ctx, handle) else { return 0 };
    for m in modules {
        let name = guest_string(ctx, memory, &m.name(), wide);
        let go_on = call_back(memory, callback, &[u64::from(name), m.base, user], 1);
        free(ctx, name);
        if go_on as u32 == 0 {
            break;
        }
    }
    set_error(ctx, 0);
    1
}

/// UnDecorateSymbolName(W)(name, out, size, flags): the name readable,
/// cut to `size - 2` characters, terminated; its length. No name, no
/// room or a lone `?`: ERROR_INVALID_PARAMETER. Otherwise the last error
/// is left (as measured).
fn undecorate(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: u64, out: u64, size: u32, flags: u32, wide: bool) -> u64 {
    let Some(text) = read_string(memory, name, wide).filter(|_| size != 0 && out != 0) else {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    let Some(readable) = super::undname::undecorate(&text, flags) else {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    let kept = super::undname::fit(&readable, size as usize);
    write(memory, out, &string_bytes(&kept, wide));
    kept.chars().count() as u64
}

/// ImagehlpApiVersion's API_VERSION (the program's: 4.0.5 until
/// ImagehlpApiVersionEx gives another) and ImagehlpApiVersionEx's own
/// (4.0.5), as measured.
fn versions(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> (u32, u32) {
    if let Some(blocks) = ctx.shared.borrow().nt6.dbghelp.versions {
        return blocks;
    }
    let app = crate::win32::nt6::alloc(ctx, 16);
    let own = app + 8;
    for block in [app, own] {
        let _ = memory.write_bytes(block, &[4, 0, 0, 0, 5, 0, 0, 0]);
    }
    ctx.shared.borrow_mut().nt6.dbghelp.versions = Some((app, own));
    (app, own)
}

/// MakeSureDirectoryPathExists: each folder up to the last backslash
/// made (what follows it is a file's name, and `/` separates nothing),
/// as measured: TRUE when they are there; FALSE through a file (the last
/// error left), or with CreateDirectory's error.
fn make_sure_directory_path_exists(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: u64) -> u64 {
    let text = read_string(memory, path, false).unwrap_or_default();
    if text.is_empty() {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    }
    let before = last_error(ctx);
    for prefix in folders(&text) {
        let va = guest_string(ctx, memory, prefix, true);
        let attributes = crate::win32::nt6::win32(ctx, memory, "KERNEL32.dll", "GetFileAttributesW", &[va]);
        let made = if attributes != u32::MAX {
            if attributes & 0x10 == 0 {
                free(ctx, va);
                set_error(ctx, before);
                return 0;
            }
            true
        } else {
            crate::win32::nt6::win32(ctx, memory, "KERNEL32.dll", "CreateDirectoryW", &[va, 0]) != 0
        };
        free(ctx, va);
        if !made {
            if last_error(ctx) == 0 {
                set_error(ctx, ERROR_FILE_NOT_FOUND);
            }
            return 0;
        }
    }
    1
}

/// The folders MakeSureDirectoryPathExists makes, outermost first: the
/// path up to each backslash (not the drive, a share's start or the root).
pub fn folders(path: &str) -> Vec<&str> {
    path.char_indices()
        .filter(|&(_, c)| c == '\\')
        .map(|(i, _)| &path[..i])
        .filter(|prefix| !prefix.is_empty() && !prefix.ends_with(':') && !prefix.ends_with('\\'))
        .collect()
}

/// ImageDirectoryEntryToData(Ex): where data directory `entry` of the
/// image at `base` is (mapped as an image, or as its file), its size and
/// (Ex) its section's header.
fn directory_entry(memory: &mut dyn GuestMemory, base: u64, image: bool, entry: u32, size: u64, section_out: u64) -> u64 {
    if section_out != 0 {
        wr64_ptr(memory, section_out, 0);
    }
    let Some(h) = header(memory, base) else { return 0 };
    if entry >= h.count {
        return 0;
    }
    let rva = rd32(memory, h.directories + u64::from(entry) * 8).unwrap_or(0);
    let length = rd32(memory, h.directories + u64::from(entry) * 8 + 4).unwrap_or(0);
    if rva == 0 {
        return 0;
    }
    // The section holding it.
    let mut found = None;
    for i in 0..u64::from(h.section_count) {
        let at = h.sections + i * 40;
        let virtual_size = rd32(memory, at + 8).unwrap_or(0);
        let address = rd32(memory, at + 12).unwrap_or(0);
        let raw_size = rd32(memory, at + 16).unwrap_or(0);
        let raw = rd32(memory, at + 20).unwrap_or(0);
        if rva >= address && rva - address < virtual_size.max(raw_size) {
            found = Some((at, address, raw));
            break;
        }
    }
    let place = if image {
        base + u64::from(rva)
    } else {
        let Some((_, address, raw)) = found else { return 0 };
        base + u64::from(raw) + u64::from(rva - address)
    };
    wr32(memory, size, length);
    if let (Some((at, _, _)), true) = (found, section_out != 0) {
        wr64_ptr(memory, section_out, at);
    }
    place
}

/// A pointer-sized value.
fn wr64_ptr(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    if wide_process(memory) {
        wr64(memory, va, value);
    } else {
        wr32(memory, va, value as u32);
    }
}

#[cfg(test)]
#[path = "sym_tests.rs"]
mod tests;
