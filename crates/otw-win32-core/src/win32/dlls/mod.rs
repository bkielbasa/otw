//! Which DLLs a program may use without a file, and what happens when one
//! it needs is not there, as Windows decides.
//!
//! The DLLs of Windows itself (KERNEL32, USER32, the universal C runtime
//! and its `api-ms-win-*` sets, and the other system DLLs) are OTW's own:
//! the subsystem provides them, even where it has not got every function
//! (a function it lacks stops the program when called). Every other DLL —
//! a program's own, and the redistributable runtimes such as Microsoft's
//! Visual C++ runtime (VCRUNTIME140, MSVCP140, …) — must be on disk: in
//! the program's folder, the system folders or another folder Windows
//! searches. A program that needs one that is missing does not start
//! (Windows: "The code execution cannot proceed because MSVCP140.dll was
//! not found", status `STATUS_DLL_NOT_FOUND`); nor does one that needs a
//! function a DLL on disk does not export ("The procedure entry point …
//! could not be located", `STATUS_ENTRYPOINT_NOT_FOUND`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashSet;
use std::sync::Arc;

use crate::kernel::pe::{ImportName, PeImage};

pub mod console_hooks;
pub mod crt_hooks;
pub mod menu_hooks;
pub mod registry;
pub mod state;
#[cfg(test)]
mod console_hooks_tests;
#[cfg(test)]
mod controls_hooks_tests;
#[cfg(test)]
mod crt_hooks_tests;

#[cfg(test)]
mod dialogs_hooks_tests;

pub use console_hooks::{ConsoleHooks, NoConsoleHooks};
pub use crt_hooks::{crt, program_call, register_crt, CrtHooks, NoCrtHooks, ProgramCallMark};
pub use menu_hooks::{MenuHooks, NoMenuHooks};
pub use registry::{bind_to_port, bound_to_port, dlls, port_elsewhere, register, Answer, Dll};
pub use state::Ext;

/// `STATUS_DLL_NOT_FOUND`: a process whose DLL is missing ends with it.
pub const STATUS_DLL_NOT_FOUND: u32 = 0xC000_0135;
/// `STATUS_ENTRYPOINT_NOT_FOUND`: a DLL lacks a function the process needs.
pub const STATUS_ENTRYPOINT_NOT_FOUND: u32 = 0xC000_0139;
/// `ERROR_MOD_NOT_FOUND`, what LoadLibrary reports for a missing DLL.
pub const ERROR_MOD_NOT_FOUND: u32 = 126;
/// `ERROR_PROC_NOT_FOUND`, for a DLL that lacks an imported function.
pub const ERROR_PROC_NOT_FOUND: u32 = 127;

/// What may be asked of the user when a process cannot start (#2969).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartQuestions {
    /// A service's process, or one such a process started: nobody is
    /// there to ask.
    pub unattended: bool,
    /// Started again after a setup: it is not offered a second time.
    pub asked: bool,
    /// It did not start, and every DLL it lacks is the Visual C++
    /// runtime's: the program's machine type.
    pub missing_runtime: Option<u16>,
}

/// The file name's stem, lower case: `C:\X\MSVCP140.dll` is `msvcp140`.
fn stem(dll: &str) -> String {
    let name = dll.rsplit(['\\', '/']).next().unwrap_or(dll).to_ascii_lowercase();
    match name.rsplit_once('.') {
        Some((stem, "dll" | "drv")) => stem.to_owned(),
        _ => name,
    }
}

/// DLLs Microsoft ships for programs to bring along or install (the
/// Visual C++, MFC and ATL runtimes of Visual Studio): never part of
/// Windows, and never OTW's, whatever functions of theirs it may know.
pub fn is_redistributable(dll: &str) -> bool {
    let stem = stem(dll);
    // Windows' own C runtimes and MFC 3.0 keep such names.
    if WINDOWS_DLLS.contains(&stem.as_str()) || crate::win32::crt_base::is_msvcrt(&stem) || stem == "msvcrt20" {
        return false;
    }
    let versioned = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    stem.starts_with("vcruntime")
        || stem.starts_with("concrt")
        || stem.starts_with("vccorlib")
        || stem.starts_with("vcomp")
        || stem.starts_with("ucrtbased")
        || versioned("msvcp")
        || versioned("msvcr")
        || versioned("mfc")
        || versioned("atl")
}

/// System DLLs of Windows besides those the subsystem has functions of
/// (`kernel32::system_module_handle`): a program that imports them still
/// starts, as on Windows, where they are always there; calling a function
/// of theirs OTW lacks stops it.
const WINDOWS_DLLS: &[&str] = &[
    // Windows' own C runtimes, and MFC 3.0, which came with Windows 95.
    "msvcp_win", "msvcp60", "msvcirt", "mfc30", "mfco30", "mfcans32", "mfcuia32", "mfcd30", "mfcn30",
    "authz", "avicap32", "avifil32", "bcp47langs", "bluetoothapis", "cabinet", "clbcatq", "comsvcs", "coremessaging",
    "cryptnet", "cryptui", "ctl3d32", "d3d10", "d3d10_1", "d3d10core", "d3d12", "d3d8", "dciman32", "ddraw",
    "dinput", "dinput8", "dpapi", "dxcore", "dxva2", "esent", "evr", "faultrep", "fontsub", "fwpuclnt",
    "gdi32full", "glu32", "hlink", "httpapi", "icm32", "icmp", "ieframe", "iertutil", "imagehlp", "inetmib1", "ksuser",
    "mapi32", "mfplay", "mlang", "mmdevapi", "msacm32", "msasn1", "mscms", "msdelta", "msdmo", "msftedit", "mshtml", "msls31", "msvfw32",
    "netutils", "newdev", "ninput", "normaliz", "ntdsapi", "odbc32", "olecli32", "oledlg", "olepro32", "olesvr32",
    "olethk32", "opengl32", "pdh", "prntvpt", "rasapi32", "rasman", "resutils", "riched20", "rometadata", "rsaenh", "samlib",
    "schannel", "sechost", "sfc", "sfc_os", "shdocvw", "slc", "srvcli", "sxs", "tapi32", "tbs", "tdh",
    "twinapi", "url", "vssapi", "wbemprox", "wimgapi", "windows.data.pdf", "windowscodecs", "winnsi", "winscard", "winsta",
    "wintypes", "winusb", "wkscli", "wlanapi", "wldap32", "ws2help", "wsnmp32", "xaudio2_8", "xaudio2_9",
    "xinput9_1_0",
];

/// Whether OTW provides `dll` as part of the system, so a program needs no
/// file of it. A real copy on disk is still used where Windows would load
/// one (the subsystem's core DLLs excepted: `module::subsystem_only`).
pub fn builtin_dll(dll: &str) -> bool {
    if is_redistributable(dll) {
        return false;
    }
    let stem = stem(dll);
    let file = format!("{stem}.dll");
    crate::win32::kernel32::system_module_handle(&stem).is_some()
        || crate::win32::api_set_host(&file).is_some()
        || crate::win32::crt_base::is_msvcrt(&stem)
        || crate::win32::is_rust_backed_dll(&file)
        || crate::win32::module::subsystem_only(&stem)
        || WINDOWS_DLLS.contains(&stem.as_str())
}

/// Why a program (or a DLL being loaded) cannot start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// A DLL that is neither on disk nor the system's.
    Dll(String),
    /// A DLL on disk that does not export a function needed of it.
    EntryPoint { dll: String, name: String },
    /// A side-by-side assembly its manifest depends on, or the manifest of
    /// a DLL it imports (`sxs`).
    SideBySide,
}

impl Missing {
    /// The status the process ends with.
    pub fn status(&self) -> u32 {
        match self {
            Self::SideBySide => crate::win32::sxs::STATUS_SXS_CANT_GEN_ACTCTX,
            Self::Dll(_) => STATUS_DLL_NOT_FOUND,
            Self::EntryPoint { .. } => STATUS_ENTRYPOINT_NOT_FOUND,
        }
    }

    /// The Win32 error LoadLibrary sets.
    pub fn error(&self) -> u32 {
        match self {
            Self::SideBySide => crate::win32::sxs::ERROR_SXS_CANT_GEN_ACTCTX,
            Self::Dll(_) => ERROR_MOD_NOT_FOUND,
            Self::EntryPoint { .. } => ERROR_PROC_NOT_FOUND,
        }
    }

    /// The message Windows shows.
    pub fn text(&self) -> String {
        match self {
            Self::SideBySide => "The application has failed to start because its side-by-side configuration is incorrect.".to_string(),
            Self::Dll(dll) => format!(
                "The code execution cannot proceed because {dll} was not found. Reinstalling the program may fix this problem."
            ),
            Self::EntryPoint { dll, name } => {
                format!("The procedure entry point {name} could not be located in the dynamic link library {dll}.")
            }
        }
    }

    /// The message box's title: the program's file name, and what went
    /// wrong.
    pub fn caption(&self, program: &str) -> String {
        let program = program.rsplit(['\\', '/']).next().unwrap_or(program);
        match self {
            Self::SideBySide => program.to_string(),
            Self::Dll(_) => format!("{program} - System Error"),
            Self::EntryPoint { .. } => format!("{program} - Entry Point Not Found"),
        }
    }
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

/// How an import's function is named in messages.
pub fn import_text(name: &ImportName) -> String {
    match name {
        ImportName::ByName(name) => name.clone(),
        ImportName::Ordinal(ordinal) => format!("Ordinal{ordinal}"),
    }
}

/// Whether a DLL's export table has `name` (a forwarder counts).
pub fn exports(image: &PeImage, name: &ImportName) -> bool {
    let Some(directory) = image.export_directory.as_ref() else {
        return false;
    };
    match name {
        ImportName::ByName(name) => directory.rva_for_name(name).is_some(),
        ImportName::Ordinal(ordinal) => directory.rva_for_ordinal(*ordinal).is_some(),
    }
}

/// The first import of a process's modules (the program, then the DLLs
/// mapped with it) that cannot be satisfied: a DLL that is neither among
/// `modules` nor the system's, or a function a DLL from disk lacks.
pub fn missing_import(modules: &[(&str, &PeImage)]) -> Option<Missing> {
    for (_, image) in modules {
        for import in &image.imports {
            let dll = import.dll.as_str();
            // The system's DLLs answer what a genuine copy of theirs lacks.
            if builtin_dll(dll) {
                continue;
            }
            let Some((_, target)) = modules.iter().find(|(name, _)| stem(name) == stem(dll)) else {
                return Some(Missing::Dll(dll.to_owned()));
            };
            if let Some(name) = import.names.iter().find(|name| !exports(target, name)) {
                return Some(Missing::EntryPoint { dll: dll.to_owned(), name: import_text(name) });
            }
        }
    }
    None
}

/// What LoadLibrary finds for a DLL that a DLL it loads needs.
pub enum Found<'a> {
    /// Loaded already: whether it exports a function.
    Loaded(Box<dyn Fn(&ImportName) -> bool + 'a>),
    /// A file, to be loaded with it, and the number `find` knows it by.
    File(Arc<PeImage>, usize),
    /// A file whose own manifest depends on an assembly that is missing.
    SideBySide,
}

/// A DLL about to be loaded at run time (LoadLibrary), before anything of
/// it is mapped: the first DLL it needs (or those need) that is missing,
/// or the first function one of them lacks. `find` looks for a DLL as the
/// loader would for the DLL that needs it (0, or the number it gave that
/// one): loaded already, or a file.
pub fn missing_dependency<'a>(image: &PeImage, find: &mut dyn FnMut(&str, usize) -> Option<Found<'a>>) -> Option<Missing> {
    let mut seen = HashSet::new();
    let mut pending: Vec<(Arc<PeImage>, usize)> = Vec::new();
    if let Some(missing) = needs(image, 0, find, &mut seen, &mut pending) {
        return Some(missing);
    }
    while let Some((image, number)) = pending.pop() {
        if let Some(missing) = needs(&image, number, find, &mut seen, &mut pending) {
            return Some(missing);
        }
    }
    None
}

/// One DLL's imports, for [`missing_dependency`]: the DLLs from disk it
/// needs go on `pending`.
fn needs<'a>(
    image: &PeImage,
    number: usize,
    find: &mut dyn FnMut(&str, usize) -> Option<Found<'a>>,
    seen: &mut HashSet<String>,
    pending: &mut Vec<(Arc<PeImage>, usize)>,
) -> Option<Missing> {
    {
        for import in &image.imports {
            let dll = import.dll.as_str();
            if builtin_dll(dll) {
                continue;
            }
            let lacking = |exported: &dyn Fn(&ImportName) -> bool| {
                import
                    .names
                    .iter()
                    .find(|name| !exported(name))
                    .map(|name| Missing::EntryPoint { dll: dll.to_owned(), name: import_text(name) })
            };
            match find(dll, number) {
                None => return Some(Missing::Dll(dll.to_owned())),
                Some(Found::SideBySide) => return Some(Missing::SideBySide),
                Some(Found::Loaded(exported)) => {
                    if let Some(missing) = lacking(&*exported) {
                        return Some(missing);
                    }
                }
                Some(Found::File(target, its)) => {
                    if let Some(missing) = lacking(&|name: &ImportName| exports(&target, name)) {
                        return Some(missing);
                    }
                    if seen.insert(stem(dll)) {
                        pending.push((target, its));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::pe::testing::pe;

    fn image(imports: &[(&str, &[&str])], exports: &[&str]) -> PeImage {
        PeImage::parse(pe(true, true, imports, exports)).unwrap()
    }

    #[test]
    fn the_visual_cpp_runtime_is_never_the_systems() {
        for dll in [
            "VCRUNTIME140.dll", "vcruntime140_1.dll", "MSVCP140.dll", "MSVCP140_1.dll", "MSVCP140_2.dll",
            "msvcp140_atomic_wait.dll", "CONCRT140.dll", "VCOMP140.DLL", "MSVCR100.dll", "MSVCR120.dll",
            "mfc140u.dll", "atl110.dll", "vccorlib140.dll", "ucrtbased.dll", "C:\\WINDOWS\\SYSTEM\\msvcp140.dll",
        ] {
            assert!(is_redistributable(dll), "{dll}");
            assert!(!builtin_dll(dll), "{dll}");
        }
    }

    #[test]
    fn windows_own_dlls_stay_built_in() {
        for dll in [
            "KERNEL32.dll", "user32", "ntdll.dll", "WINSPOOL.DRV", "ucrtbase.dll", "api-ms-win-crt-runtime-l1-1-0.dll",
            "api-ms-win-core-synch-l1-2-0.dll", "msvcrt.dll", "MSVCRT20.DLL", "msvcp_win.dll", "combase.dll",
            "wsock32.dll", "AUTHZ.dll", "WindowsCodecs.dll", "WLDAP32.dll", "MFC30.DLL", "MFCUIA32.dll", "dwrite.dll",
        ] {
            assert!(builtin_dll(dll), "{dll}");
            assert!(!is_redistributable(dll), "{dll}");
        }
        // A program's own DLLs are not.
        assert!(!builtin_dll("Qt6Core.dll"));
        assert!(!builtin_dll("libcrypto-1_1-x64.dll"));
    }

    /// #482: the system DLLs LibreOffice 26.8's soffice.bin and the DLLs
    /// it loads with it (mergedlo.dll's 81 among them) import: all
    /// Windows', so it starts.
    #[test]
    fn libreoffices_system_dlls_are_the_systems() {
        let missing: Vec<&str> = [
            "advapi32.dll", "api-ms-win-crt-convert-l1-1-0.dll", "api-ms-win-crt-environment-l1-1-0.dll",
            "api-ms-win-crt-filesystem-l1-1-0.dll", "api-ms-win-crt-heap-l1-1-0.dll", "api-ms-win-crt-locale-l1-1-0.dll",
            "api-ms-win-crt-math-l1-1-0.dll", "api-ms-win-crt-multibyte-l1-1-0.dll", "api-ms-win-crt-runtime-l1-1-0.dll",
            "api-ms-win-crt-stdio-l1-1-0.dll", "api-ms-win-crt-string-l1-1-0.dll", "api-ms-win-crt-time-l1-1-0.dll",
            "api-ms-win-crt-utility-l1-1-0.dll", "bcrypt.dll", "crypt32.dll", "d2d1.dll", "d3d9.dll", "dbghelp.dll",
            "fontsub.dll", "gdi32.dll", "gdiplus.dll", "httpapi.dll", "iphlpapi.dll", "kernel32.dll", "mfplat.dll",
            "mfplay.dll", "mfreadwrite.dll", "mpr.dll", "ncrypt.dll", "netapi32.dll", "ole32.dll", "oleaut32.dll",
            "oledlg.dll", "propsys.dll", "secur32.dll", "setupapi.dll", "shell32.dll", "shlwapi.dll", "user32.dll",
            "userenv.dll", "usp10.dll", "version.dll", "wer.dll", "winhttp.dll", "winmm.dll", "ws2_32.dll",
        ]
        .into_iter()
        .filter(|dll| !builtin_dll(dll))
        .collect();
        assert!(missing.is_empty(), "not the system's: {missing:?}");
    }

    /// #1875: qBittorrent 5.3.1 (Qt 6 built against Windows' ICU) imports
    /// icuuc.dll and dbgeng.dll, both in System32 of Windows 10 and later
    /// (icu.dll is the combined ICU of 1903 on). The MariaDB 11.4 server
    /// imports icuin.dll too (#2877).
    #[test]
    fn windows_icu_and_the_debugger_engine_are_the_systems() {
        for dll in ["icuuc.dll", "ICUUC.DLL", "icuin.dll", "dbgeng.dll"] {
            assert!(builtin_dll(dll), "{dll}");
        }
        assert!(!builtin_dll("icu.dll"), ".NET would take a partial icu.dll for the whole of ICU");
        assert!(!builtin_dll("icuuc72.dll"), "a program's own ICU is its own");
    }

    /// #2131: VS Code's copilot-runtime.exe loads runtime.node (a Rust
    /// Node addon), which imports TdhGetEventInformation of tdh.dll (ETW's
    /// event decoding, in System32: `pipe2131.c dlls`); without it the
    /// addon's LoadLibraryExW failed with ERROR_MOD_NOT_FOUND.
    #[test]
    fn the_event_tracing_decoder_is_the_systems() {
        for dll in ["tdh.dll", "TDH.DLL"] {
            assert!(builtin_dll(dll), "{dll}");
        }
    }

    /// #2771: calibre's winutil.pyd imports four functions of the Restart
    /// Manager, which it calls only to name who holds a file of a book it
    /// cannot change; without the DLL calibre did not start. Inno Setup's
    /// installers load it by name (#1866, `rstrtmgr`).
    #[test]
    fn the_restart_manager_is_the_systems() {
        for dll in ["RstrtMgr.DLL", "C:\\WINDOWS\\SYSTEM32\\Rstrtmgr.dll"] {
            assert!(builtin_dll(dll), "{dll}");
        }
        let program = image(&[("RstrtMgr.DLL", &["RmStartSession", "RmRegisterResources", "RmGetList", "RmEndSession"])], &[]);
        assert_eq!(missing_import(&[("winutil.pyd", &program)]), None);
    }

    /// #2010: WordCraft, VectorCraft and DesignCraft import seven
    /// functions of prntvpt.dll (the print ticket API), GridCraft
    /// PdfCreateRenderer of Windows.Data.Pdf.dll; both load by name on
    /// Windows, 32- and 64-bit (scripts/windows-oracle/notes/dll2010.md),
    /// so the programs start and only printing or a PDF would need them.
    #[test]
    fn the_print_ticket_and_pdf_dlls_are_the_systems() {
        for dll in ["prntvpt.dll", "PRNTVPT.DLL", "Windows.Data.Pdf.dll", "C:\\WINDOWS\\SYSTEM32\\windows.data.pdf.dll"] {
            assert!(builtin_dll(dll), "{dll}");
        }
        let program = image(&[("KERNEL32.dll", &["Sleep"]), ("prntvpt.dll", &["PTOpenProvider"]), ("Windows.Data.Pdf.dll", &["PdfCreateRenderer"])], &[]);
        assert_eq!(missing_import(&[("wordcraft.exe", &program)]), None);
        assert!(!builtin_dll("windows.data.pdfx.dll"));
    }

    #[test]
    fn a_program_whose_dll_is_nowhere_does_not_start() {
        let program = image(&[("KERNEL32.dll", &["Sleep"]), ("MSVCP140.dll", &["_Thrd_yield"])], &[]);
        let missing = missing_import(&[("app.exe", &program)]).unwrap();
        assert_eq!(missing, Missing::Dll("MSVCP140.dll".into()));
        assert_eq!(missing.status(), 0xC000_0135);
        assert_eq!(missing.error(), 126);
        assert_eq!(
            missing.text(),
            "The code execution cannot proceed because MSVCP140.dll was not found. Reinstalling the program may fix this problem."
        );
        assert_eq!(missing.caption("C:\\Program Files\\Notepad Next\\NotepadNext.exe"), "NotepadNext.exe - System Error");
    }

    #[test]
    fn a_real_copy_on_disk_answers_for_the_dll() {
        let program = image(&[("MSVCP140.dll", &["_Thrd_yield"])], &[]);
        let runtime = image(&[("VCRUNTIME140.dll", &["memcpy"])], &["_Thrd_yield"]);
        let vcruntime = image(&[("api-ms-win-crt-runtime-l1-1-0.dll", &["_initterm"])], &["memcpy"]);
        assert_eq!(missing_import(&[("app.exe", &program), ("msvcp140.dll", &runtime), ("VCRUNTIME140.dll", &vcruntime)]), None);
        // A DLL a DLL needs counts as much as the program's own.
        assert_eq!(missing_import(&[("app.exe", &program), ("msvcp140.dll", &runtime)]), Some(Missing::Dll("VCRUNTIME140.dll".into())));
    }

    #[test]
    fn a_function_a_dll_on_disk_lacks_stops_the_program() {
        let program = image(&[("Qt6Core.dll", &["?qVersion@@YAPEBDXZ", "qt_new"])], &[]);
        let qt = image(&[], &["?qVersion@@YAPEBDXZ"]);
        let missing = missing_import(&[("app.exe", &program), ("Qt6Core.dll", &qt)]).unwrap();
        assert_eq!(missing, Missing::EntryPoint { dll: "Qt6Core.dll".into(), name: "qt_new".into() });
        assert_eq!(missing.status(), 0xC000_0139);
        assert_eq!(missing.error(), 127);
        assert_eq!(missing.text(), "The procedure entry point qt_new could not be located in the dynamic link library Qt6Core.dll.");
        assert_eq!(missing.caption("app.exe"), "app.exe - Entry Point Not Found");
    }

    #[test]
    fn the_systems_dlls_answer_for_what_they_lack() {
        // No file, or a genuine copy without the function: the subsystem's
        // (a function it lacks stops the program only when called).
        let program = image(&[("KERNEL32.dll", &["NoSuchFunction"]), ("comctl32.dll", &["InitCommonControlsEx"])], &[]);
        let comctl = image(&[], &["InitCommonControls"]);
        assert_eq!(missing_import(&[("app.exe", &program)]), None);
        assert_eq!(missing_import(&[("app.exe", &program), ("COMCTL32.DLL", &comctl)]), None);
    }

    #[test]
    fn a_library_loaded_later_needs_its_dlls_too() {
        let plugin = image(&[("KERNEL32.dll", &["Sleep"]), ("Qt6Gui.dll", &["gui"]), ("MSVCP140.dll", &["_Thrd_yield"])], &[]);
        let msvcp = image(&[("VCRUNTIME140.dll", &["memcpy"])], &["_Thrd_yield"]);
        let vcruntime = image(&[], &["memcpy"]);
        // Qt6Gui is loaded (exporting `gui_has`); MSVCP140 is a file, and
        // so (or not) is what it needs, VCRUNTIME140.
        let find = |with_vcruntime: bool, gui_has: &'static str| {
            let (msvcp, vcruntime) = (msvcp.clone(), vcruntime.clone());
            move |dll: &str, _by: usize| -> Option<Found<'static>> {
                match dll.to_ascii_lowercase().as_str() {
                    "qt6gui.dll" => Some(Found::Loaded(Box::new(move |name: &ImportName| name.as_str() == Some(gui_has)))),
                    "msvcp140.dll" => Some(Found::File(Arc::new(msvcp.clone()), 1)),
                    "vcruntime140.dll" if with_vcruntime => Some(Found::File(Arc::new(vcruntime.clone()), 2)),
                    "vcruntime140.dll" => None,
                    other => panic!("{other} looked for"),
                }
            }
        };
        assert_eq!(missing_dependency(&plugin, &mut find(true, "gui")), None);
        assert_eq!(missing_dependency(&plugin, &mut find(false, "gui")), Some(Missing::Dll("VCRUNTIME140.dll".into())));
        assert_eq!(
            missing_dependency(&plugin, &mut find(true, "other")),
            Some(Missing::EntryPoint { dll: "Qt6Gui.dll".into(), name: "gui".into() })
        );
        let lacking = image(&[("MSVCP140.dll", &["_Mtx_lock"])], &[]);
        assert_eq!(
            missing_dependency(&lacking, &mut find(true, "gui")),
            Some(Missing::EntryPoint { dll: "MSVCP140.dll".into(), name: "_Mtx_lock".into() })
        );
    }

    #[test]
    fn functions_imported_by_ordinal_are_named_as_windows_names_them() {
        assert_eq!(import_text(&ImportName::Ordinal(12)), "Ordinal12");
        assert_eq!(import_text(&ImportName::ByName("f".into())), "f");
    }
}
