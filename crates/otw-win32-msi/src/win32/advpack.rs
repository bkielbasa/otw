//! ADVPACK, the "Advanced INF" installer library that Internet Explorer's
//! DLLs and setup programs use: `RegInstall` registers a DLL from the INF
//! text in its `REGINST` resource; `LaunchINFSection` and
//! `RunSetupCommand` install INF sections from files; and small helpers
//! (file versions, `DelNode`, reboot checks).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use crate::{
    kernel::pe::ImportName,
    win32::{cab::CabSet, crt, inf::Inf, module, read_cstr_at, security::FileOp, user, write_cstr_at, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_ACCESSDENIED: u32 = 0x8007_0005;
const E_INVALIDARG: u32 = 0x8007_0057;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NeedRebootInit" => 0,
        "NeedReboot" => 1,
        "IsNTAdmin" | "DelNode" => 2,
        "DelNodeRunDLL32" => 4,
        "RegInstall" | "ExecuteCab" => 3,
        "GetVersionFromFile" | "GetVersionFromFileEx" | "LaunchINFSection" | "LaunchINFSectionEx" => 4,
        // (window, file list, folder, base name, flags)
        "FileSaveRestore" => 5,
        // (window, title, backup key, root key, subkey, value name, flags)
        "RegSaveRestore" => 7,
        "AdvInstallFile" => 7,
        "RunSetupCommand" | "TranslateInfString" => 8,
        "SetPerUserSecValues" => 1,
        "FileSaveMarkNotExist" => 3,
        "AddDelBackupEntry" | "UserInstStubWrapper" | "UserUnInstStubWrapper" => 4,
        "RegSaveRestoreOnINF" => 7,
        "ExtractFiles" => 6,
        _ => return None,
    })
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

fn text(memory: &mut dyn GuestMemory, va: impl Into<u64>) -> String {
    let va = va.into();
    if va == 0 {
        String::new()
    } else {
        read_cstr_at(memory, va).iter().map(|&b| b as char).collect()
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_SETUP").is_some()
}

/// Read an INF file from drive C:.
fn read_inf(ctx: &ApiContext, path: &str) -> Option<Inf> {
    let host = crt::host_path_in(ctx, path.as_bytes())?;
    let bytes = std::fs::read(host).ok()?;
    let text: String = bytes.iter().map(|&b| b as char).collect();
    let mut inf = Inf::parse(&text);
    let full = String::from_utf8_lossy(&crt::absolute(ctx, path.as_bytes())).into_owned();
    inf.dir = full.rsplit_once('\\').map(|(dir, _)| dir.to_owned()).unwrap_or_default();
    Some(inf)
}

/// Whether a guest folder is there, on the process's drive.
fn folder_exists(ctx: &ApiContext, path: &str) -> bool {
    crt::host_path_in(ctx, path.as_bytes()).is_some_and(|host| host.is_dir())
}

/// A path made whole against the current folder, as GetFullPathName does.
fn full_path(ctx: &ApiContext, path: &str) -> String {
    String::from_utf8_lossy(&crt::full_path_name_for(ctx, path.as_bytes())).into_owned()
}

/// Install a section: registry changes, then the DLLs it registers.
///
/// A custom folder that fails (`CustomDestination`) installs nothing and
/// is the answer: RunSetupCommand and LaunchINFSectionEx, quiet, return
/// its error and write none of the section's AddReg lines, not even the
/// ones that name no custom folder (scripts/windows-oracle/adv431.c,
/// #1200); so do RegInstall and ExecuteCab with ALINF_QUIET, and
/// LaunchINFSection with flag 1 answers 1 (#1222).
pub fn install_section(ctx: &ApiContext, memory: &mut dyn GuestMemory, inf: &Inf, section: &str) -> Result<(), u32> {
    if trace() {
        eprintln!("[setup] install section [{section}]");
    }
    let mut inf = inf.clone();
    inf.apply_custom_destinations(section, &|path| folder_exists(ctx, path), &|path| full_path(ctx, path))?;
    let inf = &inf;
    for command in inf.directive_lines(section, "RunPreSetupCommands") {
        run_command(ctx, memory, &command);
    }
    copy_files(ctx, inf, section);
    inf.install_registry(section);
    inf.install_per_user(section);
    // Lines are `path[,flags[,DllInstall argument]]`: flag I calls
    // DllInstall, N skips DllRegisterServer.
    for dll in inf.directive(section, "RegisterOCXs") {
        for line in inf.section(&dll).unwrap_or_default().to_vec() {
            let fields = inf.fields(&line);
            let path = fields.first().cloned().unwrap_or_default();
            let flags = fields.get(1).cloned().unwrap_or_default().to_ascii_uppercase();
            if !flags.contains('N') {
                register_dll(ctx, memory, &path, "DllRegisterServer");
            }
            if flags.contains('I') {
                let argument = fields.get(2).cloned().unwrap_or_default();
                dll_install(ctx, memory, &path, &argument);
            }
        }
    }
    for command in inf.directive_lines(section, "RunPostSetupCommands") {
        run_command(ctx, memory, &command);
    }
    Ok(())
}

/// The cabinets a section's files come out of, each opened once and each
/// of its folders unpacked once (DXMINI.CAB's one Quantum folder holds
/// all ten of its files).
#[derive(Default)]
struct Cabinets {
    /// By the cabinet's host path: the set, and its folders unpacked so far.
    open: HashMap<PathBuf, Option<(CabSet, HashMap<usize, Vec<u8>>)>>,
}

impl Cabinets {
    /// A file's contents out of the cabinet at `path` (its name compared
    /// without case), or None when the cabinet cannot be read or lacks it.
    fn file(&mut self, path: &Path, name: &str) -> Option<Vec<u8>> {
        let entry = self.open.entry(path.to_path_buf()).or_insert_with(|| match CabSet::open(path) {
            Ok(set) => Some((set, HashMap::new())),
            Err(error) => {
                if trace() {
                    eprintln!("[setup] {}: {error}", path.display());
                }
                None
            }
        });
        let (set, folders) = entry.as_mut()?;
        let file = set.files.iter().find(|f| f.name.rsplit(['\\', '/']).next().is_some_and(|n| n.eq_ignore_ascii_case(name)))?;
        if !folders.contains_key(&file.folder) {
            folders.insert(file.folder, set.folder_data(file.folder).ok()?);
        }
        let start = file.offset as usize;
        folders.get(&file.folder)?.get(start..start + file.size as usize).map(<[u8]>::to_vec)
    }
}

/// Find a file in a host folder by name, ignoring case.
fn find_ignoring_case(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
    })
}

/// A file to copy out of `cabinet`, in the file's source folder (`folder`).
fn from_cabinet(cabinets: &mut Cabinets, cabinet: Option<&str>, folder: Option<&Path>, source: &str, from: &str) -> Option<Vec<u8>> {
    let cabinet = cabinet?;
    let cab_host = find_ignoring_case(folder?, cabinet)?;
    let bytes = cabinets.file(&cab_host, source);
    if trace() {
        eprintln!("[setup] copy {from}: from {cabinet}: {}", if bytes.is_some() { "found" } else { "not in it" });
    }
    bytes
}

/// Copy the files of a section's `CopyFiles` lists from their source
/// folder under the INF's (`Inf::file_source`: the disk's path and the
/// file's subfolder, #1129), or out of the cabinet there that the INF's
/// `[SourceDisksNames]` names for the file (#1114). The file itself wins
/// over the cabinet's copy, as on Windows.
fn copy_files(ctx: &ApiContext, inf: &Inf, section: &str) {
    let x64 = ctx.shared.borrow().x64;
    let mut cabinets = Cabinets::default();
    for list in inf.directive(section, "CopyFiles") {
        let Some(dir) = inf.destination(&list) else {
            if trace() {
                eprintln!("[setup] {list}: no destination");
            }
            continue;
        };
        for (target, source) in inf.copy_list(&list) {
            let origin = inf.file_source(&source, x64);
            let folder = [inf.dir.trim_end_matches('\\'), &origin.folder].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("\\");
            let from = format!("{folder}\\{source}");
            let to = format!("{}\\{target}", dir.trim_end_matches('\\'));
            let (Some(from_host), Ok(to_host)) = (crt::host_path_in(ctx, from.as_bytes()), crt::resolve(ctx, to.as_bytes(), FileOp::Write)) else {
                if trace() {
                    eprintln!("[setup] copy {from} to {to}: not allowed");
                }
                continue;
            };
            // The file itself (its name may differ in case), else the
            // cabinet the INF names for it, both in the source folder.
            let folder = from_host.parent().map(Path::to_path_buf);
            let loose = folder.as_deref().and_then(|dir| find_ignoring_case(dir, &source));
            let contents = match loose {
                Some(file) => std::fs::read(file).ok(),
                None => from_cabinet(&mut cabinets, origin.cabinet.as_deref(), folder.as_deref(), &source, &from),
            };
            let Some(contents) = contents else {
                if trace() {
                    eprintln!("[setup] copy {from}: missing");
                }
                continue;
            };
            if let Some(parent) = to_host.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let result = std::fs::write(&to_host, contents);
            if trace() {
                eprintln!("[setup] copy {from} -> {to}: {}", if result.is_ok() { "ok" } else { "failed" });
            }
        }
    }
}

/// Run a setup command line (a program started as CreateProcess would).
fn run_command(ctx: &ApiContext, memory: &mut dyn GuestMemory, command: &str) {
    if trace() {
        eprintln!("[setup] run {command:?}");
    }
    let text = ctx.shared.borrow_mut().heap.alloc(command.len() as u32 + 1).unwrap_or(0);
    let _ = memory.write_bytes(text, &[command.as_bytes(), &[0]].concat());
    let info = ctx.shared.borrow_mut().heap.alloc(16 + 68).unwrap_or(0);
    let _ = memory.write_bytes(info, &[0; 84]);
    let _ = crate::win32::dispatch_with_memory(
        ctx,
        memory,
        "KERNEL32.dll",
        &ImportName::ByName("CreateProcessA".into()),
        &[0, text, 0, 0, 0, 0, 0, 0, info + 16, info],
        0,
    );
    ctx.shared.borrow_mut().heap.free(text);
    ctx.shared.borrow_mut().heap.free(info);
}

/// Load a DLL and call one of its registration entry points.
pub fn register_dll(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, entry: &str) -> u32 {
    let Ok(handle) = module::load_library(ctx, memory, path, 0) else {
        if trace() {
            eprintln!("[setup] {path}: not loaded");
        }
        return E_FAIL;
    };
    let result = match module::proc_address(ctx, memory, handle, &ImportName::ByName(entry.into()), 0) {
        Some(function) => memory.call_guest(function, &[]).unwrap_or(E_FAIL),
        None => E_FAIL,
    };
    // (Its file may be replaced and deleted again, #2451.)
    crate::win32::modrefs::release(ctx, memory, handle);
    if trace() {
        eprintln!("[setup] {path} {entry} -> {result:#010x}");
    }
    result
}

/// Call a DLL's `DllInstall(TRUE, argument)`.
pub fn dll_install(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, argument: &str) -> u32 {
    let Ok(handle) = module::load_library(ctx, memory, path, 0) else {
        return E_FAIL;
    };
    let Some(function) = module::proc_address(ctx, memory, handle, &ImportName::ByName("DllInstall".into()), 0) else {
        crate::win32::modrefs::release(ctx, memory, handle);
        return E_FAIL;
    };
    let wide: Vec<u8> = argument.bytes().flat_map(|b| [b, 0]).chain([0, 0]).collect();
    let text = ctx.shared.borrow_mut().heap.alloc(wide.len() as u32).unwrap_or(0);
    let _ = memory.write_bytes(text, &wide);
    let result = memory.call_guest(function, &[1, text]).unwrap_or(E_FAIL);
    ctx.shared.borrow_mut().heap.free(text);
    crate::win32::modrefs::release(ctx, memory, handle);
    if trace() {
        eprintln!("[setup] {path} DllInstall({argument:?}) -> {result:#010x}");
    }
    result
}

/// The INF text in a module's `REGINST` resource.
fn reginst(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32) -> Option<String> {
    let name = user::ResName::Name("REGINST".into());
    let (va, size) = user::find_resource_any(ctx, memory, module, &name, &name)?;
    let bytes = memory.read_bytes(va, size as usize)?;
    Some(bytes.iter().map(|&b| b as char).collect())
}

/// A file's version (most and least significant DWORDs) from its
/// VS_FIXEDFILEINFO.
fn file_version(bytes: &[u8]) -> Option<(u32, u32)> {
    let signature = 0xFEEF_04BDu32.to_le_bytes();
    let at = bytes.windows(4).position(|w| w == signature)?;
    let read = |offset: usize| {
        bytes
            .get(at + offset..at + offset + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    Some((read(8)?, read(12)?))
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // A 64-bit program's strings, structures and outs whole (#2080), and
    // its structures' pointers 8 bytes.
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let ptr = u64::from(memory.ptr_size());
    let value = match name {
        "RegInstall" => {
            // (module, section, STRTABLE*): STRTABLE { count, STRENTRY* },
            // STRENTRY { name, value }; in a 64-bit process the table's
            // pointer at 8 and each entry 16 bytes.
            let section = text(memory, whole(1));
            let Some(source) = reginst(ctx, memory, args[0]) else {
                return Some(ApiOutcome::new(E_FAIL, count));
            };
            let mut inf = Inf::parse(&source);
            if whole(2) != 0 {
                let entries = memory.read_u32_at(whole(2)).unwrap_or(0);
                let table = memory.read_ptr_at(whole(2) + ptr).unwrap_or(0);
                for index in 0..u64::from(entries.min(4096)) {
                    let name_va = memory.read_ptr_at(table + index * 2 * ptr).unwrap_or(0);
                    let value_va = memory.read_ptr_at(table + index * 2 * ptr + ptr).unwrap_or(0);
                    let (key, value) = (text(memory, name_va), text(memory, value_va));
                    inf.define(&key, &value);
                }
            }
            let path_va = ctx.shared.borrow_mut().heap.alloc(260).unwrap_or(0);
            call(ctx, memory, "KERNEL32.dll", "GetModuleFileNameA", &[args[0], path_va, 260]); // guard: values (the module's handle)
            let path = text(memory, path_va);
            ctx.shared.borrow_mut().heap.free(path_va);
            inf.define("_SYS_MOD_PATH", &path);
            inf.define("_MOD_PATH", &path);
            if !inf.has_section(&section) {
                return Some(ApiOutcome::new(E_INVALIDARG, count));
            }
            // A custom folder that fails is the answer, with no window
            // (#1222).
            install_section(ctx, memory, &inf, &section).err().unwrap_or(S_OK)
        }
        "LaunchINFSection" | "LaunchINFSectionEx" => {
            // (window, instance, "file.inf,section,flags", show)
            let command = text(memory, whole(2));
            let parts = crate::win32::inf::fields(&command);
            let (file, section) = (parts.first().cloned().unwrap_or_default(), parts.get(1).cloned());
            let section = section.filter(|s| !s.is_empty()).unwrap_or_else(|| "DefaultInstall".into());
            // LaunchINFSection's third field: flag 1 is quiet (#1222).
            let quiet = parts.get(2).and_then(|f| f.trim().parse::<u32>().ok()).is_some_and(|f| f & 1 != 0);
            match read_inf(ctx, &file) {
                Some(inf) => match install_section(ctx, memory, &inf, &section) {
                    // LaunchINFSectionEx answers a custom folder's failure
                    // (#1200); LaunchINFSection, quiet, answers 1 (#1222).
                    // Not quiet, Windows says why in a window (#1221).
                    Err(error) if name == "LaunchINFSectionEx" => error,
                    Err(_) if quiet => 1,
                    _ => S_OK,
                },
                None => E_FAIL,
            }
        }
        "RunSetupCommand" => {
            // (window, exe or INF, section, directory, title, &process, flags, reserved)
            const RSC_FLAG_INF: u32 = 1;
            let file = text(memory, whole(1));
            let directory = text(memory, whole(3));
            if trace() {
                eprintln!("[setup] RunSetupCommand {file:?} [{}] in {directory:?} flags {:#x}", text(memory, whole(2)), args[6]);
            }
            // (The process handle out: a HANDLE, 8 bytes in a 64-bit
            // process.)
            if whole(5) != 0 {
                let _ = memory.write_ptr_at(whole(5), 0);
            }
            if args[6] & RSC_FLAG_INF != 0 {
                let path = if file.contains('\\') || directory.is_empty() {
                    file.clone()
                } else {
                    format!("{}\\{file}", directory.trim_end_matches('\\'))
                };
                let section = text(memory, whole(2));
                let section = if section.is_empty() { "DefaultInstall".to_owned() } else { section };
                match read_inf(ctx, &path) {
                    Some(inf) => install_section(ctx, memory, &inf, &section).err().unwrap_or(S_OK),
                    None => E_FAIL,
                }
            } else {
                eprintln!("[setup] RunSetupCommand {file:?} (programs cannot be started yet)");
                E_FAIL
            }
        }
        "TranslateInfString" => {
            // (inf, install section, translate section, key, buffer, size, &needed, reserved)
            let file = text(memory, whole(0));
            let (section, key) = (text(memory, whole(2)), text(memory, whole(3)));
            let install = text(memory, whole(1));
            let mut failed = None;
            let value = read_inf(ctx, &file).and_then(|mut inf| {
                if !install.is_empty() {
                    failed = inf.apply_custom_destinations(&install, &|path| folder_exists(ctx, path), &|path| full_path(ctx, path)).err();
                }
                inf.value(&section, &key)
            });
            // A custom folder that fails fails the call (#1178).
            if let Some(error) = failed {
                return Some(ApiOutcome::new(error, count));
            }
            let Some(value) = value else {
                return Some(ApiOutcome::new(0x8007_0002, count)); // file or key not found
            };
            let needed = value.len() as u32 + 1;
            if whole(6) != 0 {
                let _ = memory.write_u32_at(whole(6), needed);
            }
            if whole(4) == 0 {
                S_OK
            } else if args[5] < needed {
                0x8007_007A // ERROR_INSUFFICIENT_BUFFER
            } else {
                let _ = write_cstr_at(memory, whole(4), value.as_bytes());
                S_OK
            }
        }
        "GetVersionFromFile" | "GetVersionFromFileEx" => {
            // (path, &major, &minor, version or language)
            let path = text(memory, whole(0));
            let bytes = crt::host_path_in(ctx, path.as_bytes()).and_then(|host| std::fs::read(host).ok());
            let (major, minor) = if args[3] != 0 {
                bytes.as_deref().and_then(file_version).unwrap_or((0, 0))
            } else {
                (0x0409, 1252) // language and code page
            };
            let _ = memory.write_u32_at(whole(1), major);
            let _ = memory.write_u32_at(whole(2), minor);
            S_OK
        }
        "DelNode" => {
            let path = text(memory, whole(0));
            match crt::resolve(ctx, path.as_bytes(), FileOp::Delete) {
                Ok(host) if host.is_dir() => {
                    let _ = std::fs::remove_dir_all(host);
                    S_OK
                }
                Ok(host) => {
                    let _ = std::fs::remove_file(host);
                    S_OK
                }
                Err(_) => E_ACCESSDENIED,
            }
        }
        "ExtractFiles" => {
            // (cabinet, folder, flags, "file:file" or NULL, reserved, reserved)
            let cabinet = text(memory, whole(0));
            let folder = text(memory, whole(1));
            let wanted: Option<Vec<String>> = (whole(3) != 0).then(|| {
                text(memory, whole(3)).split(':').filter(|n| !n.is_empty()).map(str::to_owned).collect()
            });
            let (Some(cab_host), Ok(dir_host)) = (crt::host_path_in(ctx, cabinet.as_bytes()), crt::resolve(ctx, folder.as_bytes(), FileOp::Write)) else {
                return Some(ApiOutcome::new(E_FAIL, count));
            };
            let _ = std::fs::create_dir_all(&dir_host);
            match crate::win32::cab::CabSet::open(&cab_host).and_then(|set| set.extract(&dir_host, wanted.as_deref())) {
                Ok(names) => {
                    if trace() {
                        eprintln!("[setup] extracted {} files from {cabinet} to {folder} (asked for {wanted:?}): {names:?}", names.len());
                    }
                    S_OK
                }
                Err(error) => {
                    eprintln!("[setup] {cabinet}: {error}");
                    E_FAIL
                }
            }
        }
        "DelNodeRunDLL32" => {
            // rundll32 form: (window, instance, "path,flags", show)
            let command = text(memory, whole(2));
            let path = command.split(',').next().unwrap_or("").trim().to_owned();
            match crt::resolve(ctx, path.as_bytes(), FileOp::Delete) {
                Ok(host) if host.is_dir() => {
                    let _ = std::fs::remove_dir_all(host);
                    S_OK
                }
                Ok(host) => {
                    let _ = std::fs::remove_file(host);
                    S_OK
                }
                Err(_) => E_ACCESSDENIED,
            }
        }
        "IsNTAdmin" => u32::from(ctx.shared.borrow().token.is_admin()),
        "NeedRebootInit" | "NeedReboot" => 0,
        // Backups for uninstalling are not kept.
        "RegSaveRestore" | "FileSaveRestore" | "FileSaveMarkNotExist" | "AddDelBackupEntry"
        | "RegSaveRestoreOnINF" | "SetPerUserSecValues" | "UserInstStubWrapper" | "UserUnInstStubWrapper" => S_OK,
        "ExecuteCab" => {
            // CABINFO { cab, inf, section, source path[260], flags }: in a
            // 64-bit process three 8-byte pointers, the path at 24 and the
            // flags at 284 (it was read at 32-bit offsets, #2080).
            let info = whole(1);
            let pointers: Vec<u64> = (0..3).map(|i| memory.read_ptr_at(info + i * ptr).unwrap_or(0)).collect();
            let cab = text(memory, pointers[0]);
            let inf_name = text(memory, pointers[1]);
            let section = text(memory, pointers[2]);
            let source = text(memory, info + 3 * ptr);
            let section = if section.is_empty() { "DefaultInstall".to_owned() } else { section };
            let inf_path = if inf_name.contains('\\') || source.is_empty() {
                inf_name.clone()
            } else {
                format!("{}\\{inf_name}", source.trim_end_matches('\\'))
            };
            if trace() {
                eprintln!("[setup] ExecuteCab {cab:?} {inf_path:?} [{section}]");
            }
            // The INF may still be in the cabinet.
            let missing = crt::host_path_in(ctx, inf_path.as_bytes()).is_none_or(|host| !host.is_file());
            if missing && !cab.is_empty() {
                if let (Some(cab_host), Ok(dir)) = (crt::host_path_in(ctx, cab.as_bytes()), crt::resolve(ctx, source.as_bytes(), FileOp::Write)) {
                    let wanted = [inf_name.rsplit('\\').next().unwrap_or(&inf_name).to_owned()];
                    let _ = crate::win32::cab::CabSet::open(&cab_host).and_then(|set| set.extract(&dir, Some(&wanted)));
                }
            }
            match read_inf(ctx, &inf_path) {
                Some(inf) => {
                    // With ALINF_QUIET a custom folder that fails is the
                    // answer (#1222); without, Windows says why in a
                    // window (#1221).
                    const ALINF_QUIET: u32 = 4;
                    let quiet = memory.read_u32_at(info + 3 * ptr + 260).unwrap_or(0) & ALINF_QUIET != 0;
                    match install_section(ctx, memory, &inf, &section) {
                        Err(error) if quiet => error,
                        _ => S_OK,
                    }
                }
                None => E_FAIL,
            }
        }
        "AdvInstallFile" => E_FAIL,
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::{msi::testing::cabinet, nt6::testing::Sparse, read_cstr, registry};

    /// A program's side: its strings at addresses of their own.
    struct Program {
        ctx: ApiContext,
        memory: Sparse,
        next: u32,
    }

    impl Program {
        fn new() -> Self {
            Self { ctx: ApiContext::default(), memory: Sparse::new(4), next: 0x1000 }
        }
        fn text(&mut self, text: &str) -> u32 {
            let at = self.next;
            let _ = self.memory.write_bytes(at, &[text.as_bytes(), &[0]].concat());
            self.next += text.len() as u32 + 16;
            at
        }
        fn call(&mut self, name: &str, args: &[u32]) -> u32 {
            dispatch(&self.ctx, &mut self.memory, name, args).unwrap().value
        }
    }

    const INF: &str = "[Version]\r\nSignature=\"$CHICAGO$\"\r\n\
        [DefaultInstall]\r\nAddReg=Default.Reg\r\n\
        [Install]\r\nCopyFiles=Sys.Files\r\nAddReg=Reg\r\n\
        [DestinationDirs]\r\nSys.Files=11\r\n\
        [Sys.Files]\r\nshdocvw.dll,shdocvw.dl_\r\nmissing.dll\r\n\
        [Reg]\r\nHKLM,\"Software\\T\",\"Installed\",0x10001,1\r\n\
        [Default.Reg]\r\nHKLM,\"Software\\T\",\"Default\",,\"%NAME%\"\r\n\
        [Strings]\r\nNAME=\"Internet Explorer\"\r\n";

    /// Internet Explorer 5's install engine installs its components'
    /// INF sections through ADVPACK: LaunchINFSection, RunSetupCommand
    /// with RSC_FLAG_INF and ExecuteCab copy the section's files from the
    /// INF's folder and write its registry lines.
    #[test]
    fn an_inf_section_is_installed_from_its_file_its_folder_or_its_cabinet() {
        let drive = crate::win32::crt::TestDir::drive("advpack-inf");
        let root = drive.to_path_buf();
        std::fs::create_dir_all(root.join("IE5")).unwrap();
        std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
        std::fs::write(root.join("IE5/TEST.INF"), INF).unwrap();
        std::fs::write(root.join("IE5/shdocvw.dl_"), b"MZ shdocvw").unwrap();
        let mut p = Program::new();

        // (window, instance, "file,section,flags", show)
        let command = p.text("C:\\IE5\\TEST.INF,Install,4");
        assert_eq!(p.call("LaunchINFSection", &[0, 0, command, 0]), S_OK);
        // Under its target's name; a file the source lacks is passed over.
        assert_eq!(std::fs::read(root.join("WINDOWS/SYSTEM/shdocvw.dll")).unwrap(), b"MZ shdocvw");
        assert!(!root.join("WINDOWS/SYSTEM/missing.dll").exists());
        assert_eq!(registry::query("HKEY_LOCAL_MACHINE\\Software\\T", "Installed"), Some((4, vec![1, 0, 0, 0])));
        assert_eq!(registry::query("HKEY_LOCAL_MACHINE\\Software\\T", "Default"), None);

        // (window, file, section, directory, title, &process, flags, 0):
        // a bare name is in the directory, no section is DefaultInstall,
        // and there is no process to wait for.
        let (file, empty, directory) = (p.text("test.inf"), p.text(""), p.text("C:\\IE5"));
        let _ = p.memory.write_u32(0x800, 0xDEAD);
        assert_eq!(p.call("RunSetupCommand", &[0, file, empty, directory, 0, 0x800, 1, 0]), S_OK);
        assert_eq!(p.memory.read_u32(0x800), Some(0));
        assert_eq!(registry::query("HKEY_LOCAL_MACHINE\\Software\\T", "Default"), Some((1, b"Internet Explorer".to_vec())));
        let absent = p.text("absent.inf");
        assert_eq!(p.call("RunSetupCommand", &[0, absent, empty, directory, 0, 0, 1, 0]), E_FAIL);
        let absent = p.text("C:\\IE5\\ABSENT.INF,Install");
        assert_eq!(p.call("LaunchINFSection", &[0, 0, absent, 0]), E_FAIL);

        // ExecuteCab(window, CABINFO { cab, inf, section, path[260], flags }, 0):
        // the INF is still in the cabinet, and comes out into the folder.
        std::fs::create_dir_all(root.join("PACK")).unwrap();
        let packed = INF.replace("\"Installed\"", "\"FromCab\"");
        std::fs::write(root.join("PACK/PACK.CAB"), cabinet(&[("PACKED.INF", packed.as_bytes()), ("other.bin", b"x")])).unwrap();
        let (cab, inf, section) = (p.text("C:\\PACK\\PACK.CAB"), p.text("PACKED.INF"), p.text("Install"));
        let info = 0x4000;
        for (index, value) in [cab, inf, section].into_iter().enumerate() {
            let _ = p.memory.write_u32(info + index as u32 * 4, value);
        }
        let _ = p.memory.write_bytes(info + 12, b"C:\\PACK\0");
        assert_eq!(p.call("ExecuteCab", &[0, info, 0]), S_OK);
        assert!(root.join("PACK/PACKED.INF").is_file());
        assert!(!root.join("PACK/other.bin").exists(), "only the INF is taken out");
        assert_eq!(registry::query("HKEY_LOCAL_MACHINE\\Software\\T", "FromCab"), Some((4, vec![1, 0, 0, 0])));
    }

    /// IE5's install engine takes only the INF out of DXMINI.CAB and
    /// DXDDEX.CAB (the CIF's `URL1="DXMINI.CAB",3,MSDXMINI.INF`) and runs
    /// it with RunSetupCommand: the INF's `[SourceDisksNames]` names the
    /// cabinet, still in the INF's folder, that its files are copied out
    /// of, names compared without case (`Ddrawex.dll` in the cabinet,
    /// `ddrawex.dll` in the INF). A file already in the folder is taken as
    /// it is (#1114).
    #[test]
    fn an_infs_files_are_copied_out_of_the_cabinet_its_source_disks_name() {
        let drive = crate::win32::crt::TestDir::drive("advpack-source-cab");
        let root = drive.to_path_buf();
        std::fs::create_dir_all(root.join("TMP/AS1")).unwrap();
        std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
        let inf = "[version]\r\nSignature=\"$CHICAGO$\"\r\n\
            [SourceDisksNames]\r\n1 = %DiskName%,DX.CAB,0\r\n\
            [SourceDisksFiles]\r\nddraw.dll=1\r\ndsound.dll=1\r\nddhelp.exe=1\r\nloose.dll=1\r\nabsent.dll=1\r\ndx.inf=1\r\n\
            [DestinationDirs]\r\ncopy.inf=17\r\ncopy.files=11\r\n\
            [DefaultInstall]\r\nCopyFiles=copy.files,copy.inf\r\n\
            [copy.files]\r\nddraw.dll,,,33\r\ndsound.dll,,,33\r\nddhelp.exe,,,33\r\nloose.dll,,,33\r\nabsent.dll,,,33\r\nunlisted.dll,,,33\r\n\
            [copy.inf]\r\ndx.inf,,,33\r\n\
            [Strings]\r\nDiskName=\"Disk\"\r\n";
        std::fs::write(root.join("TMP/AS1/dx.inf"), inf).unwrap();
        std::fs::write(root.join("TMP/AS1/loose.dll"), b"MZ loose").unwrap();
        std::fs::write(root.join("TMP/AS1/dx.cab"), cabinet(&[
            ("dx.inf", inf.as_bytes()),
            ("Ddraw.dll", b"MZ ddraw"),
            ("DSOUND.DLL", b"MZ dsound"),
            ("ddhelp.exe", b"MZ ddhelp"),
            ("loose.dll", b"MZ packed"),
            ("unlisted.dll", b"MZ unlisted"),
        ])).unwrap();
        let mut p = Program::new();
        // (window, file, section, directory, title, &process, flags, 0)
        let (file, empty) = (p.text("C:\\TMP\\AS1\\dx.inf"), p.text(""));
        assert_eq!(p.call("RunSetupCommand", &[0, file, empty, empty, 0, 0, 0x20d, 0]), S_OK);
        let system = root.join("WINDOWS/SYSTEM");
        assert_eq!(std::fs::read(system.join("ddraw.dll")).unwrap(), b"MZ ddraw");
        assert_eq!(std::fs::read(system.join("dsound.dll")).unwrap(), b"MZ dsound");
        assert_eq!(std::fs::read(system.join("ddhelp.exe")).unwrap(), b"MZ ddhelp");
        assert_eq!(std::fs::read(system.join("loose.dll")).unwrap(), b"MZ loose", "the folder's own file");
        assert!(!system.join("absent.dll").exists(), "in neither: passed over");
        assert!(!system.join("unlisted.dll").exists(), "no source disk: not looked for in the cabinet");
        assert_eq!(std::fs::read(root.join("WINDOWS/INF/dx.inf")).unwrap(), inf.as_bytes());
        // Nothing is left in the folder but what was there.
        let mut left: Vec<String> = std::fs::read_dir(root.join("TMP/AS1")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["dx.cab", "dx.inf", "loose.dll"]);
    }

    /// Files come from their disk's path and their own subfolder under
    /// the INF's folder, by the process's platform sections, and not from
    /// the INF's folder itself; the cabinet is looked for there too, and a
    /// file there wins over the cabinet's copy (what Windows' ADVPACK did,
    /// scripts/windows-oracle/adv1129.c, #1129).
    #[test]
    fn an_infs_files_come_from_their_disks_path_and_subfolder() {
        let drive = crate::win32::crt::TestDir::drive("advpack-source-path");
        let root = drive.to_path_buf();
        let inf = "[Version]\r\nSignature=\"$CHICAGO$\"\r\n\
            [SourceDisksNames]\r\n1=\"Disk1\",,,sub1\r\n3=\"Disk3\",,,plain\r\n5=\"Disk5\",cab5.cab,0,cabdir\r\n\
            [SourceDisksNames.x86]\r\n3=\"Disk3\",,,x86dir\r\n\
            [SourceDisksNames.amd64]\r\n3=\"Disk3\",,,amd64dir\r\n\
            [SourceDisksFiles]\r\na.txt=1\r\nh.txt=1,subh\r\nc.txt=3\r\ne.txt=5\r\ne2.txt=5\r\ng.txt=5,gsub\r\n\
            [DestinationDirs]\r\nDefaultDestDir=24,OUT\r\n\
            [DefaultInstall]\r\nCopyFiles=Files\r\n\
            [Files]\r\na.txt\r\nh.txt\r\nc.txt\r\ne.txt\r\ne2.txt\r\ng.txt\r\nj.txt\r\n";
        let src = root.join("SRC");
        for (path, text) in [
            ("adv.inf", inf),
            ("a.txt", "root"),
            ("sub1/a.txt", "sub1"),
            ("h.txt", "root"),
            ("sub1/subh/h.txt", "sub1\\subh"),
            ("plain/c.txt", "plain"),
            ("x86dir/c.txt", "x86dir"),
            ("amd64dir/c.txt", "amd64dir"),
            ("e.txt", "root"),
            ("cabdir/e2.txt", "cabdir"),
            ("j.txt", "root"),
        ] {
            std::fs::create_dir_all(src.join(path).parent().unwrap()).unwrap();
            std::fs::write(src.join(path), text).unwrap();
        }
        let packed = cabinet(&[("e.txt", b"cab5"), ("e2.txt", b"cab5"), ("g.txt", b"cab5")]);
        std::fs::write(src.join("cabdir/cab5.cab"), packed).unwrap();
        let read = |name: &str| std::fs::read_to_string(root.join("OUT").join(name)).ok();
        for (x64, c) in [(false, "x86dir"), (true, "amd64dir")] {
            let _ = std::fs::remove_dir_all(root.join("OUT"));
            let mut p = Program::new();
            p.ctx.shared.borrow_mut().x64 = x64;
            // (window, file, section, directory, title, &process, flags, 0)
            let (file, empty) = (p.text("C:\\SRC\\adv.inf"), p.text(""));
            assert_eq!(p.call("RunSetupCommand", &[0, file, empty, empty, 0, 0, 0x20d, 0]), S_OK);
            assert_eq!(read("a.txt").as_deref(), Some("sub1"));
            assert_eq!(read("h.txt").as_deref(), Some("sub1\\subh"));
            assert_eq!(read("c.txt").as_deref(), Some(c));
            assert_eq!(read("e.txt").as_deref(), Some("cab5"), "the cabinet in the disk's folder");
            assert_eq!(read("e2.txt").as_deref(), Some("cabdir"), "the file there before the cabinet's copy");
            assert_eq!(read("g.txt"), None, "with a subfolder, not out of the disk folder's cabinet");
            assert_eq!(read("j.txt").as_deref(), Some("root"), "not listed: the INF's folder");
        }
    }

    /// TranslateInfString(inf, install section, section, key, buffer,
    /// size, &needed, 0): the key's value with its strings and the
    /// install section's custom folders, the size it needs first.
    #[test]
    fn translate_inf_string_gives_a_keys_value_and_the_size_it_needs() {
        let drive = crate::win32::crt::TestDir::drive("advpack-translate");
        let root = drive.to_path_buf();
        std::fs::create_dir_all(root.join("IE5")).unwrap();
        std::fs::write(
            root.join("IE5/T.INF"),
            "[Install]\r\nCustomDestination=Dirs\r\n[Dirs]\r\n49000=IE.Dir,5\r\n\
             [IE.Dir]\r\nHKLM,\"Software\\T\\Setup\",\"Path\",,\"C:\\IE\"\r\n\
             [Names]\r\nTitle=\"%NAME% 5\"\r\nWhere=\"%49000%\\Plugins\"\r\n[Strings]\r\nNAME=\"Explorer\"\r\n",
        )
        .unwrap();
        let mut p = Program::new();
        let (file, install, names, title, place, none) = (p.text("C:\\IE5\\T.INF"), p.text("Install"), p.text("Names"), p.text("Title"), p.text("Where"), p.text("None"));
        let (buffer, needed) = (0x6000, 0x800);
        // No buffer: the size alone.
        assert_eq!(p.call("TranslateInfString", &[file, install, names, title, 0, 0, needed, 0]), S_OK);
        assert_eq!(p.memory.read_u32(needed), Some(11));
        assert_eq!(p.call("TranslateInfString", &[file, install, names, title, buffer, 10, needed, 0]), 0x8007_007A);
        assert_eq!(p.call("TranslateInfString", &[file, install, names, title, buffer, 11, needed, 0]), S_OK);
        assert_eq!(read_cstr(&mut p.memory, buffer), b"Explorer 5");
        assert_eq!(p.call("TranslateInfString", &[file, install, names, place, buffer, 260, needed, 0]), S_OK);
        assert_eq!(read_cstr(&mut p.memory, buffer), b"C:\\IE\\Plugins");
        // The registry's folder under flags 5: taken when it is there on
        // the drive, the default when not (#1115).
        registry::set("HKEY_LOCAL_MACHINE\\Software\\T\\Setup", "Path", 1, b"C:\\IE5\\");
        assert_eq!(p.call("TranslateInfString", &[file, install, names, place, buffer, 260, needed, 0]), S_OK);
        assert_eq!(read_cstr(&mut p.memory, buffer), b"C:\\IE5\\Plugins");
        registry::set("HKEY_LOCAL_MACHINE\\Software\\T\\Setup", "Path", 1, b"C:\\Gone");
        assert_eq!(p.call("TranslateInfString", &[file, install, names, place, buffer, 260, needed, 0]), S_OK);
        assert_eq!(read_cstr(&mut p.memory, buffer), b"C:\\IE\\Plugins");
        assert_eq!(p.call("TranslateInfString", &[file, install, names, none, buffer, 260, needed, 0]), 0x8007_0002);
        // Flag 2 fails the call when the registry's folder is not taken;
        // flag 1 alone with flag 0x10 fails on an empty value (#1178).
        let flagged = |flags: &str| {
            format!(
                "[Install]\r\nCustomDestination=Dirs\r\n[Dirs]\r\n49000=IE.Dir,{flags}\r\n\
                 [IE.Dir]\r\nHKLM,\"Software\\T\\Setup\",\"Path\",,\"C:\\IE\"\r\n[Names]\r\nWhere=\"%49000%\\Plugins\"\r\n"
            )
        };
        std::fs::write(root.join("IE5/T.INF"), flagged("3")).unwrap();
        assert_eq!(p.call("TranslateInfString", &[file, install, names, place, buffer, 260, needed, 0]), 0x8000_4005);
        std::fs::write(root.join("IE5/T.INF"), flagged("17")).unwrap();
        registry::set("HKEY_LOCAL_MACHINE\\Software\\T\\Setup", "Path", 1, b"");
        assert_eq!(p.call("TranslateInfString", &[file, install, names, place, buffer, 260, needed, 0]), 0x8007_007B);
        let absent = p.text("C:\\IE5\\ABSENT.INF");
        assert_eq!(p.call("TranslateInfString", &[absent, install, names, title, buffer, 260, needed, 0]), 0x8007_0002);
    }

    /// A section whose custom folder fails installs nothing, and
    /// RunSetupCommand (RSC_FLAG_INF | RSC_FLAG_QUIET | RSC_FLAG_NGCONV)
    /// and LaunchINFSectionEx (quiet) answer its error, as Windows Server
    /// 2022 and 2025 did (scripts/windows-oracle/adv431.c, run 50832756647,
    /// #1200); so do RegInstall, ExecuteCab with ALINF_QUIET and
    /// LaunchINFSection with flag 1 (which answers 1), and a line with
    /// no flags field reads as flag 1 (run 50841204789, #1222). Its AddReg
    /// writes `Plain` (no custom folder) and `Where` (one); replayed line
    /// by line, the registry keys renamed.
    #[test]
    fn a_failing_custom_folder_installs_nothing_replay_windows() {
        let drive = crate::win32::crt::TestDir::drive("advpack-1200");
        let root = drive.to_path_buf();
        // (Spelled as the registry's folder, or there may be two, #2248.)
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        let (dir_key, reg_key) = ("HKEY_CURRENT_USER\\Software\\Otw1200i", "HKEY_CURRENT_USER\\Software\\Otw1200r");
        let mut p = Program::new();
        let (file, section, directory) = (p.text("C:\\adv1200.inf"), p.text("Install"), p.text("C:\\"));
        let command = p.text("C:\\adv1200.inf,Install,,4,N");
        let (quiet, loud) = (p.text("C:\\adv1200.inf,Install,1"), p.text("C:\\adv1200.inf,Install,4"));
        // ExecuteCab's CABINFO { cab, inf, section, path[260], flags }.
        let info = 0x4000;
        let _ = p.memory.write_u32(info + 4, file);
        let _ = p.memory.write_u32(info + 8, section);
        let _ = p.memory.write_bytes(info + 12, b"C:\\\0");
        let (module, name) = (0x40_0000, p.text("Install"));
        let mut replayed = 0;
        let rounds = [(include_str!("testdata/adv1200-windows.txt"), "#1200"), (include_str!("testdata/adv1222-windows.txt"), "#1222")];
        let lines = rounds.into_iter().flat_map(|(kept, round)| {
            let cwd = kept.lines().next().unwrap().strip_prefix(round).unwrap().strip_prefix(" cwd=[").unwrap().trim_end_matches(']');
            kept.lines().skip_while(move |l| *l != format!("{round} install")).skip(1).map(move |line| (cwd, line))
        });
        for (cwd, line) in lines {
            p.ctx.shared.borrow_mut().current_dir = cwd.as_bytes().to_vec();
            // Not quiet, Windows asks (the line's prompt) or says what
            // failed, in a window (#1221): not replayed.
            let Some((call, rest)) = line.split_once(" flags ").filter(|(call, _)| *call != "loud") else { continue };
            if rest.contains(": timeout") {
                continue;
            }
            let (flags, rest) = rest.split_once(' ').unwrap();
            let (value, answer) = rest.split_once(": hr=0x").unwrap();
            let (hr, values) = answer.split_once(' ').unwrap();
            match value {
                "there" => registry::set(dir_key, "Path", 1, b"C:\\Windows\0"),
                "missing" => registry::set(dir_key, "Path", 1, b"C:\\otw1178\\none\0"),
                "empty" => registry::set(dir_key, "Path", 1, b"\0"),
                _ => registry::delete_value(dir_key, "Path"),
            }
            registry::delete_key(reg_key);
            // #1200 wrote the flags in hexadecimal, #1222 in decimal or
            // NONE for a line without the field.
            let field = match flags.strip_prefix("0x") {
                Some(hex) => format!(",{}", u32::from_str_radix(hex, 16).unwrap()),
                None if flags == "NONE" => String::new(),
                None => format!(",{flags}"),
            };
            let text = format!(
                "[Version]\r\nSignature=\"$CHICAGO$\"\r\n[Install]\r\nCustomDestination=Dirs\r\nAddReg=Reg\r\n[Dirs]\r\n49000=Dir{field}\r\n\
                 [Dir]\r\nHKCU,\"Software\\Otw1200i\",\"Path\",\"Prompt1178\",\"C:\\default1178\"\r\n\
                 [Reg]\r\nHKCU,\"Software\\Otw1200r\",\"Plain\",,\"x\"\r\nHKCU,\"Software\\Otw1200r\",\"Where\",,\"%49000%\\sub\"\r\n"
            );
            std::fs::write(root.join("adv1200.inf"), &text).unwrap();
            let result = match call {
                "run" => p.call("RunSetupCommand", &[0, file, section, directory, 0, 0, 1 | 4 | 8, 0]),
                "launch" => p.call("LaunchINFSectionEx", &[0, 0, command, 0]),
                "lis1" => p.call("LaunchINFSection", &[0, 0, quiet, 0]),
                "lis4" => p.call("LaunchINFSection", &[0, 0, loud, 0]),
                "cab" | "cab0" => {
                    let _ = p.memory.write_u32(info + 12 + 260, if call == "cab" { 4 } else { 0 });
                    p.call("ExecuteCab", &[0, info, 0])
                }
                "reginstall" => {
                    reginst_module(&mut p.memory, module, text.as_bytes());
                    p.call("RegInstall", &[module, name, 0])
                }
                _ => panic!("{line}"),
            };
            assert_eq!(result, u32::from_str_radix(hr, 16).unwrap(), "{line}");
            let shown = |name: &str| match registry::query(reg_key, name) {
                Some((_, data)) => format!("[{}]", String::from_utf8_lossy(&data).trim_end_matches('\0')),
                None if registry::query(reg_key, "Plain").is_none() && registry::query(reg_key, "Where").is_none() => "<no key>".into(),
                None => "<none>".into(),
            };
            let got = format!("Plain={} Where={}", shown("Plain"), shown("Where"));
            let want = values.split(" Path=").next().unwrap().replace("\\Software\\Otw1178\\", "\\Software\\Otw1200i\\");
            assert_eq!(got, want, "{line}");
            replayed += 1;
        }
        // #1200: run and launch; #1222: five calls, 24 lines in a window.
        assert_eq!(replayed, 2 * 5 * 4 + 5 * 6 * 4 - 24);
        registry::delete_key(dir_key);
        registry::delete_key(reg_key);
    }

    /// A module at `base` whose only resource is `REGINST`/`REGINST`
    /// holding `inf`, as RegInstall reads it.
    fn reginst_module(memory: &mut Sparse, base: u32, inf: &[u8]) {
        let (root, data) = (base + 0x1000, base + 0x2000);
        let _ = memory.write_u32(base + 0x3c, 0x80);
        let _ = memory.write_bytes(base + 0x80, b"PE\0\0");
        let _ = memory.write_bytes(base + 0x98, &0x10bu16.to_le_bytes()); // PE32
        let _ = memory.write_u32(base + 0x98 + 92, 16); // data directories
        let _ = memory.write_u32(base + 0x98 + 96 + 16, 0x1000); // resources
        // A string "REGINST", then type and name directories of one named
        // entry each, a language directory and its data entry.
        let name: Vec<u8> = [7u16].into_iter().chain("REGINST".encode_utf16()).flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(root + 0x100, &name);
        for (directory, next) in [(0u32, 0x8000_0020u32), (0x20, 0x8000_0040)] {
            let _ = memory.write_bytes(root + directory + 12, &[1, 0, 0, 0]);
            let _ = memory.write_u32(root + directory + 16, 0x8000_0100);
            let _ = memory.write_u32(root + directory + 20, next);
        }
        let _ = memory.write_bytes(root + 0x40 + 12, &[0, 0, 1, 0]);
        let _ = memory.write_u32(root + 0x40 + 16, 0);
        let _ = memory.write_u32(root + 0x40 + 20, 0x60);
        let _ = memory.write_u32(root + 0x60, 0x2000);
        let _ = memory.write_u32(root + 0x64, inf.len() as u32);
        let _ = memory.write_bytes(data, inf);
    }

    /// The helpers IE5's setup calls round its INFs: files out of a
    /// cabinet (all, or those named), a file's version from its version
    /// resource, a folder or a file deleted, and no restart asked for.
    #[test]
    fn files_come_out_of_a_cabinet_versions_are_read_and_folders_go() {
        let drive = crate::win32::crt::TestDir::drive("advpack-files");
        let root = drive.to_path_buf();
        std::fs::create_dir_all(root.join("IE5")).unwrap();
        std::fs::write(root.join("IE5/A.CAB"), cabinet(&[("one.txt", b"one"), ("two.txt", b"two"), ("three.txt", b"three")])).unwrap();
        let mut p = Program::new();
        // (cabinet, folder, flags, "file:file" or NULL, 0, 0)
        let (cab, some, all, wanted) = (p.text("C:\\IE5\\A.CAB"), p.text("C:\\OUT\\SOME"), p.text("C:\\OUT\\ALL"), p.text("ONE.TXT:three.txt"));
        assert_eq!(p.call("ExtractFiles", &[cab, some, 0, wanted, 0, 0]), S_OK);
        assert_eq!(std::fs::read(root.join("OUT/SOME/one.txt")).unwrap(), b"one");
        assert_eq!(std::fs::read(root.join("OUT/SOME/three.txt")).unwrap(), b"three");
        assert!(!root.join("OUT/SOME/two.txt").exists());
        assert_eq!(p.call("ExtractFiles", &[cab, all, 0, 0, 0, 0]), S_OK);
        assert_eq!(std::fs::read(root.join("OUT/ALL/two.txt")).unwrap(), b"two");
        let absent = p.text("C:\\IE5\\ABSENT.CAB");
        assert_eq!(p.call("ExtractFiles", &[absent, all, 0, 0, 0, 0]), E_FAIL);

        // VS_FIXEDFILEINFO: signature, structure version, then the file
        // version's two DWORDs (5.0.2314.1003).
        let mut dll = b"MZ......".to_vec();
        for value in [0xFEEF_04BDu32, 0x0001_0000, 0x0005_0000, 0x090A_03EB] {
            dll.extend_from_slice(&value.to_le_bytes());
        }
        std::fs::write(root.join("IE5/V.DLL"), dll).unwrap();
        let (file, plain) = (p.text("C:\\IE5\\V.DLL"), p.text("C:\\IE5\\A.CAB"));
        assert_eq!(p.call("GetVersionFromFile", &[file, 0x800, 0x804, 1]), S_OK);
        assert_eq!((p.memory.read_u32(0x800), p.memory.read_u32(0x804)), (Some(0x0005_0000), Some(0x090A_03EB)));
        // A file without one: 0.0; asked for the language: US English, 1252.
        assert_eq!(p.call("GetVersionFromFileEx", &[plain, 0x800, 0x804, 1]), S_OK);
        assert_eq!((p.memory.read_u32(0x800), p.memory.read_u32(0x804)), (Some(0), Some(0)));
        assert_eq!(p.call("GetVersionFromFile", &[file, 0x800, 0x804, 0]), S_OK);
        assert_eq!((p.memory.read_u32(0x800), p.memory.read_u32(0x804)), (Some(0x0409), Some(1252)));

        // DelNode(path, flags) and its rundll32 form ("path,flags").
        assert_eq!(p.call("DelNode", &[some, 0]), S_OK);
        assert!(!root.join("OUT/SOME").exists());
        let command = p.text("C:\\OUT\\ALL\\two.txt,1");
        assert_eq!(p.call("DelNodeRunDLL32", &[0, 0, command, 0]), S_OK);
        assert!(!root.join("OUT/ALL/two.txt").exists());
        assert!(root.join("OUT/ALL/one.txt").exists());
        assert_eq!(p.call("NeedRebootInit", &[]), 0);
        assert_eq!(p.call("NeedReboot", &[0]), 0);
    }
}

#[cfg(test)]
mod high_tests;
