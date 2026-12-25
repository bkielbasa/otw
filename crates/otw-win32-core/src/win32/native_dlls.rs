//! Native DLL overrides, a diagnostic mode of the headless runner (#2124).
//!
//! As Wine's native DLL overrides: named upper-level DLLs (comctl32,
//! riched20, gdiplus, uxtheme, ...) are loaded from a folder the developer
//! fills from their own licensed Windows, in place of OTW's own versions,
//! on top of OTW's own lower layers. A program that works with the real
//! DLL has its bug in OTW's version of it; one that does not, lower down.
//!
//! Off unless both variables are set, and only in the headless runner
//! (feature `emulator`; never on the bare-metal kernel):
//!
//! * `OTW_NATIVE_DLLS=DIR`: the folder, with `x64` and `x86` subfolders
//!   (one per width; `x64/sxs/comctl32.dll` is the comctl32 a program
//!   asking for Common Controls 6 gets, else `x64/comctl32.dll`).
//! * `OTW_NATIVE=comctl32,riched20`: the DLLs to override. Nothing is
//!   overridden unless named; the core ([`PROTECTED`]) never is.
//!
//! OTW never fetches, ships or commits such files: the folder is the
//! developer's. What a native DLL imports that OTW cannot give is listed
//! when it loads, each such function called is said as it is, and a summary
//! ends the run (`docs/native-dll-overrides.md`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use crate::{
    kernel::{iat::IatEntry, loader::MappedModule, pe::{ImportName, PeImage}},
    win32::{ApiContext, GuestMemory},
};

/// The folder of the native DLLs.
pub const DIR_VAR: &str = "OTW_NATIVE_DLLS";
/// The DLLs to take from it.
pub const NAMES_VAR: &str = "OTW_NATIVE";

/// The DLLs that stay OTW's own whatever is asked: the kernel, the window
/// manager and GDI, the security core and the C runtime the programs start
/// on. (An API set name is no file: never overridden either.)
pub const PROTECTED: &[&str] = &[
    "kernel32", "kernelbase", "ntdll", "user32", "gdi32", "win32u", "advapi32", "msvcrt", "msvcrt20", "msvcrt40", "ucrtbase",
    "msvcp_win",
];

/// A DLL's name as the overrides compare it: its file name, lower case,
/// without `.dll`.
pub fn stem(dll: &str) -> String {
    let name = dll.trim().rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    name.strip_suffix(".dll").map(str::to_owned).unwrap_or(name)
}

/// Whether `dll` stays OTW's own, asked for or not.
pub fn protected(dll: &str) -> bool {
    let stem = stem(dll);
    PROTECTED.contains(&stem.as_str()) || stem.starts_with("api-ms-") || stem.starts_with("ext-ms-")
}

/// What the variables ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Natives {
    /// The folder (`x64`, `x86` under it).
    pub dir: PathBuf,
    /// The DLLs to take from it ([`stem`]s), in the order named.
    pub names: Vec<String>,
    /// `comctl32v5` was named: comctl32 version 5 (the width's own file)
    /// for every program, a Common Controls 6 one's too (#2198: version 6
    /// of Windows 11 calls USER32 functions OTW has not got).
    pub comctl32_v5: bool,
}

/// The overrides `dir` and `names` (the variables' values) ask for, None
/// when the mode is off, and what to tell the developer about them (a
/// protected name refused, a variable missing).
pub fn parse(dir: Option<PathBuf>, names: Option<&str>) -> (Option<Natives>, Vec<String>) {
    let mut said = Vec::new();
    let Some(names) = names.filter(|names| !names.trim().is_empty()) else {
        if dir.is_some() {
            said.push(format!("[native] {DIR_VAR} is set but {NAMES_VAR} names no DLL: nothing is overridden"));
        }
        return (None, said);
    };
    let Some(dir) = dir else {
        said.push(format!("[native] {NAMES_VAR} is set but {DIR_VAR} names no folder: nothing is overridden"));
        return (None, said);
    };
    let mut wanted = Vec::new();
    let mut comctl32_v5 = false;
    for name in names.split([',', ';', ' ']).map(stem).filter(|name| !name.is_empty()) {
        let name = if name == "comctl32v5" {
            comctl32_v5 = true;
            "comctl32".to_string()
        } else {
            name
        };
        if protected(&name) {
            said.push(format!(
                "[native] {name} is not overridden: kernel32, kernelbase, ntdll, user32, gdi32, win32u, advapi32, the C runtime and API set names stay OTW's own"
            ));
        } else if !wanted.contains(&name) {
            wanted.push(name);
        }
    }
    if wanted.is_empty() {
        return (None, said);
    }
    (Some(Natives { dir, names: wanted, comctl32_v5 }), said)
}

impl Natives {
    /// Whether `dll` is one to override.
    pub fn named(&self, dll: &str) -> bool {
        let stem = stem(dll);
        self.names.contains(&stem)
    }

    /// The file to load for `dll` in a process of this width, if it is
    /// named and the folder has it. `common_controls_6`: the program asks
    /// for Common Controls 6 (its manifest), which takes comctl32 from the
    /// width's `sxs` folder when there is one there.
    pub fn file(&self, dll: &str, x64: bool, common_controls_6: bool) -> Option<PathBuf> {
        if !self.named(dll) {
            return None;
        }
        let stem = stem(dll);
        let width = self.dir.join(if x64 { "x64" } else { "x86" });
        let wanted = format!("{stem}.dll");
        let find_in = |dir: &Path| {
            std::fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()).find(|path| {
                path.is_file() && path.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(&wanted))
            })
        };
        if stem == "comctl32" && common_controls_6 && !self.comctl32_v5 {
            if let Some(path) = find_in(&width.join("sxs")) {
                return Some(path);
            }
        }
        find_in(&width)
    }

    /// Whether `host` is a file of the folder.
    pub fn holds(&self, host: &Path) -> bool {
        host.starts_with(&self.dir)
    }
}

/// The API sets Windows resolves to a DLL that may be overridden: one
/// line per set, its name and the DLL its loader gives for it, as Windows
/// Server 2025 (10.0.26100) resolves it, measured (`apiset2129.c`, run
/// 51753617944, #2129): the process's API set map, each set whose host is
/// a DLL outside [`PROTECTED`] (the sets of the protected DLLs, of
/// drivers and of no DLL left out). Only the diagnostic mode reads it.
#[cfg(any(feature = "emulator", test, feature = "testing"))]
const API_SET_HOSTS: &str = include_str!("native_api_sets.txt");

/// The DLL Windows' loader gives for the API set `dll` (`api-ms-*`,
/// `ext-ms-*`), when it is one [`API_SET_HOSTS`] has: matched as
/// Windows matches it, in any case, with or without `.dll`, the last
/// number of its version left out (`-l1-1-0` and `-l1-1-9` are the
/// `-l1-1-3` the map has; `-l1-2-0` is another set).
pub fn windows_api_set_host(dll: &str) -> Option<&'static str> {
    #[cfg(any(feature = "emulator", test, feature = "testing"))]
    {
        let stem = stem(dll);
        if !(stem.starts_with("api-ms-") || stem.starts_with("ext-ms-")) {
            return None;
        }
        let key = stem.rsplit_once('-')?.0;
        API_SET_HOSTS.lines().find_map(|line| {
            let (set, host) = line.split_once(' ')?;
            (set.rsplit_once('-')?.0 == key).then_some(host)
        })
    }
    #[cfg(not(any(feature = "emulator", test, feature = "testing")))]
    {
        let _ = dll;
        None
    }
}

/// The native override an import or a load of the API set `dll` goes to
/// (#2129): the DLL Windows hosts the set in, when it is named and the
/// folder has it for a process of this width (`common_controls_6`: as
/// [`Natives::file`]). None when the mode is off, and for every set
/// whose host stays OTW's: those keep OTW's own host.
pub fn api_set_native(dll: &str, x64: bool, common_controls_6: bool) -> Option<&'static str> {
    let natives = active()?;
    let host = windows_api_set_host(dll)?;
    (!protected(host) && natives.file(host, x64, common_controls_6).is_some()).then_some(host)
}

/// The overrides in force: the variables' (read once), or a test thread's
/// own ([`for_this_thread`]). None on the bare-metal kernel and in any
/// build without the headless runner.
pub fn active() -> Option<Arc<Natives>> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(natives) = FOR_THREAD.with(|natives| natives.borrow().clone()) {
        return Some(natives);
    }
    from_environment()
}

#[cfg(feature = "emulator")]
fn from_environment() -> Option<Arc<Natives>> {
    static FROM_ENV: std::sync::OnceLock<Option<Arc<Natives>>> = std::sync::OnceLock::new();
    FROM_ENV
        .get_or_init(|| {
            let dir = std::env::var_os(DIR_VAR).map(PathBuf::from);
            let names = std::env::var(NAMES_VAR).ok();
            let (natives, said) = parse(dir, names.as_deref());
            for line in said {
                eprintln!("{line}");
            }
            if let Some(natives) = &natives {
                eprintln!("[native] diagnostic mode: {} from {} (results are for diagnosis only)", natives.names.join(", "), natives.dir.display());
            }
            natives.map(Arc::new)
        })
        .clone()
}

#[cfg(not(feature = "emulator"))]
fn from_environment() -> Option<Arc<Natives>> {
    None
}

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static FOR_THREAD: std::cell::RefCell<Option<Arc<Natives>>> = const { std::cell::RefCell::new(None) };
}

/// Overrides for this thread alone (a unit test's), until the guard is
/// dropped.
#[cfg(any(test, feature = "testing"))]
pub fn for_this_thread(natives: Natives) -> ThreadNatives {
    FOR_THREAD.with(|slot| *slot.borrow_mut() = Some(Arc::new(natives)));
    ThreadNatives
}

/// See [`for_this_thread`].
#[cfg(any(test, feature = "testing"))]
pub struct ThreadNatives;

#[cfg(any(test, feature = "testing"))]
impl Drop for ThreadNatives {
    fn drop(&mut self) {
        FOR_THREAD.with(|slot| *slot.borrow_mut() = None);
    }
}

/// Whether `dll` is to be loaded from the folder (named, the mode on).
pub fn overridden(dll: &str) -> bool {
    active().is_some_and(|natives| natives.named(dll))
}

/// Whether the program asks for Common Controls 6 (its manifest).
pub fn asks_common_controls_6(program: &PeImage) -> bool {
    crate::kernel::resources::manifest(program).as_deref().is_some_and(crate::win32::uxtheme::manifest_uses_common_controls_6)
}

/// A DLL `program` (or a DLL it brings) imports, when it is to be taken
/// from the folder: its path, its bytes and the DLLs it imports. A file of
/// the other width (or not a PE) is said and passed over.
pub fn companion(dll: &str, program: &PeImage) -> Option<(PathBuf, Vec<u8>, Vec<String>)> {
    let natives = active()?;
    let path = natives.file(dll, program.is64, asks_common_controls_6(program))?;
    let bytes = std::fs::read(&path).ok()?;
    match PeImage::parse(bytes.clone()) {
        Ok(image) if image.is64 == program.is64 && image.machine == program.machine => {
            let imports = image.imports.iter().map(|import| import.dll.clone()).collect();
            Some((path, bytes, imports))
        }
        Ok(_) => {
            eprintln!("[native] {} is not of the program's kind: passed over", path.display());
            None
        }
        Err(error) => {
            eprintln!("[native] {}: {error}: passed over", path.display());
            None
        }
    }
}

/// Where a native DLL loaded from `host` is said to live on drive C:
/// (GetModuleFileName): the system folder of its width.
pub fn guest_path_of(host: &Path) -> Option<Vec<u8>> {
    let natives = active()?;
    if !natives.holds(host) {
        return None;
    }
    let file = host.file_name()?.to_string_lossy().into_owned();
    let x86 = host.components().any(|part| part.as_os_str().to_string_lossy().eq_ignore_ascii_case("x86"));
    let folder = if x86 { crate::win32::crt::SYSWOW64 } else { "C:\\WINDOWS\\SYSTEM32" };
    Some(format!("{folder}\\{file}").into_bytes())
}

/// A native DLL loaded into a process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub pid: u32,
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub x64: bool,
    /// Its imports OTW cannot give ([`missing_of`]).
    pub missing: Vec<String>,
}

fn loaded_list() -> std::sync::MutexGuard<'static, Vec<Loaded>> {
    static LOADED: Mutex<Vec<Loaded>> = Mutex::new(Vec::new());
    LOADED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn called_set() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    static CALLED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    CALLED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// An import as the lists name it: `DLL!name` (`#n` an ordinal), with the
/// API set it came through.
pub fn import_text(dll: &str, name: &ImportName) -> String {
    let lower = dll.to_ascii_lowercase();
    match crate::win32::api_set_host(dll) {
        Some(host) if lower.starts_with("api-ms-") || lower.starts_with("ext-ms-") => format!("{host}!{} (through {dll})", name.display()),
        _ => format!("{dll}!{}", name.display()),
    }
}

/// Whether OTW has the function a native DLL imports (`x64`: of a 64-bit
/// process): one of its own, also through the API set's host.
pub fn otw_has(ctx: &ApiContext, x64: bool, dll: &str, name: &ImportName) -> bool {
    let has = |dll: &str| {
        crate::win32::has_implementation(dll, name) || (x64 && crate::win32::x64::arg_count(ctx, dll, name).is_some())
    };
    has(dll) || crate::win32::api_set_host(dll).is_some_and(has)
}

/// Of a native DLL's imports left unbound by the loader (no mapped DLL
/// exports them), those OTW cannot give either: sorted, each once.
pub fn missing_of(ctx: &ApiContext, x64: bool, unbound: &[(String, ImportName)]) -> Vec<String> {
    let set: BTreeSet<String> =
        unbound.iter().filter(|(dll, name)| !otw_has(ctx, x64, dll, name)).map(|(dll, name)| import_text(dll, name)).collect();
    set.into_iter().collect()
}

/// The line a native DLL loaded is said with, then one line per import of
/// it OTW lacks.
pub fn loaded_lines(name: &str, image: &PeImage, path: &Path, missing: &[String]) -> Vec<String> {
    let version = crate::win32::version::image_file_version(image)
        .map(|v| format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]))
        .unwrap_or_else(|| "no version resource".into());
    let width = if image.is64 { "x64" } else { "x86" };
    let mut lines = vec![format!(
        "[native] {name} {width} {version} from {}: {} of its imports OTW lacks",
        path.display(),
        missing.len()
    )];
    lines.extend(missing.iter().map(|import| format!("[native]   {name} needs {import}")));
    lines
}

/// A native DLL was loaded into the process of `ctx` at `base`: it is
/// said, with what of its imports (`unbound`: those no mapped DLL gave)
/// OTW lacks, and kept for [`missing_called`] and [`summary`].
pub fn note_loaded(ctx: &ApiContext, name: &str, image: &PeImage, base: u32, path: &Path, unbound: &[(String, ImportName)]) -> Loaded {
    let missing = missing_of(ctx, image.is64, unbound);
    for line in loaded_lines(name, image, path, &missing) {
        eprintln!("{line}");
    }
    let loaded = Loaded { pid: ctx.shared.borrow().pid, name: name.to_owned(), base, size: image.size_of_image, x64: image.is64, missing };
    loaded_list().push(loaded.clone());
    loaded
}

/// The process of `ctx` started with `modules` mapped and `entries` their
/// unbound imports: the native DLLs among them are said ([`note_loaded`]),
/// and returned.
pub fn note_start(ctx: &ApiContext, modules: &[MappedModule], entries: &[IatEntry]) -> Vec<Loaded> {
    let Some(natives) = active() else { return Vec::new() };
    let common_controls_6 = crate::win32::uxtheme::themed(ctx);
    let mut noted = Vec::new();
    for module in modules.iter().skip(1) {
        let Some(path) = natives.file(&module.name, module.image.is64, common_controls_6) else { continue };
        let (start, end) = (module.image.image_base, module.image.image_base.saturating_add(module.image.size_of_image));
        let unbound: Vec<(String, ImportName)> =
            entries.iter().filter(|entry| entry.slot_va >= start && entry.slot_va < end).map(|entry| (entry.dll.clone(), entry.name.clone())).collect();
        noted.push(note_loaded(ctx, &module.name, &module.image, module.image.image_base, &path, &unbound));
    }
    noted
}

/// The native DLL of the process of `ctx` that `address` (a return
/// address) is in.
pub fn native_at(ctx: &ApiContext, address: u64) -> Option<String> {
    let pid = ctx.shared.borrow().pid;
    loaded_list()
        .iter()
        .find(|loaded| loaded.pid == pid && address >= u64::from(loaded.base) && address < u64::from(loaded.base) + u64::from(loaded.size))
        .map(|loaded| loaded.name.clone())
}

/// A function OTW lacks (`described`: as the log names it) was called,
/// returning to `return_address`: when that is in a native DLL, it is said
/// (once) and counted.
pub fn missing_called(ctx: &ApiContext, described: &str, return_address: u64) {
    let Some(native) = native_at(ctx, return_address) else { return };
    let key = format!("{native} -> {described}");
    if called_set().insert(key) {
        eprintln!("[native] {native} called {described}, which OTW lacks");
    }
}

/// Whether the native comctl32's classes were asked for in a process.
#[derive(Default)]
struct ControlsAsked(bool);

/// INITCOMMONCONTROLSEX's every ICC_* class flag (ICC_LISTVIEW_CLASSES
/// through ICC_LINK_CLASS).
const ICC_ALL: u32 = 0xFFFF;
/// The ICC_* flags of comctl32 version 5 (all but ICC_STANDARD_CLASSES,
/// 0x4000, and ICC_LINK_CLASS, 0x8000).
const ICC_VERSION_5: u32 = 0x3FFF;

/// A window class nobody registered was asked for (CreateWindowEx), in a
/// process with a native comctl32 (#2198): its classes are registered as
/// the documented way to do so does, its InitCommonControlsEx for every
/// class, once per process. On Windows a version 6 comctl32 gets its
/// classes registered when a window of one is first made (the activation
/// context), and a program that called InitCommonControls (no Ex), as
/// 7-Zip's File Manager does, found none of them here. True when it was
/// called: look for the class again.
pub fn register_native_common_controls(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    if active().is_none() {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    let Some(base) = loaded_list().iter().find(|l| l.pid == pid && stem(&l.name) == "comctl32").map(|l| l.base) else {
        return false;
    };
    if std::mem::replace(&mut ctx.shared.borrow_mut().ext.get_mut::<ControlsAsked>().0, true) {
        return false;
    }
    let Some(init) = crate::win32::module::proc_address(ctx, memory, base, ImportName::named("InitCommonControlsEx"), 0) else {
        return false;
    };
    let block = crate::win32::user::scratch(ctx, 8);
    if block == 0 {
        return false;
    }
    let mut done = None;
    // (Version 5 refuses ICC_STANDARD_CLASSES and ICC_LINK_CLASS, version
    // 6's alone: then the rest.)
    for flags in [ICC_ALL, ICC_VERSION_5] {
        let _ = memory.write_u32(block, 8);
        let _ = memory.write_u32(block + 4, flags);
        done = memory.call_guest_at(u64::from(init), &[u64::from(block)]);
        if done.is_some_and(|ok| ok as u32 != 0) {
            break;
        }
    }
    crate::win32::user::free_scratch(ctx, block);
    let registered = done.is_some_and(|ok| ok as u32 != 0);
    eprintln!("[native] an unregistered window class: comctl32's InitCommonControlsEx(ICC_* all) asked, {}", if registered { "it registered its classes" } else { "it failed" });
    true
}

/// The summary line: which natives were loaded, how many of their imports
/// OTW lacks, how many of those were called (`called`, as
/// [`missing_called`] keeps them).
pub fn summary_of(names: &[String], loaded: &[Loaded], called: &BTreeSet<String>) -> String {
    if loaded.is_empty() {
        return format!("[native] summary: none of {} was loaded (no file for it in the folder, or nothing asked for it)", names.join(", "));
    }
    let mut seen = BTreeSet::new();
    let list: Vec<String> =
        loaded.iter().filter(|l| seen.insert((l.name.to_ascii_lowercase(), l.x64))).map(|l| format!("{} ({})", l.name, if l.x64 { "x64" } else { "x86" })).collect();
    let missing: BTreeSet<(&str, &str)> = loaded.iter().flat_map(|l| l.missing.iter().map(move |m| (l.name.as_str(), m.as_str()))).collect();
    format!(
        "[native] summary: loaded {}; {} of their imports OTW lacks; {} of those called",
        list.join(", "),
        missing.len(),
        called.len()
    )
}

/// [`summary_of`] this run, when the mode is on.
pub fn summary() -> Option<String> {
    let natives = active()?;
    Some(summary_of(&natives.names, &loaded_list(), &called_set()))
}

#[cfg(all(test, feature = "std"))]
#[path = "native_dlls_tests.rs"]
mod tests;
