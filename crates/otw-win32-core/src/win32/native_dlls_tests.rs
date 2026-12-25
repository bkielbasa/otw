//! The native DLL overrides (#2124), with OTW's own made-up DLLs only.

use super::*;
use crate::{
    kernel::pe::testing::pe,
    win32::{crt::TestDir, module, GuestMemory},
};

/// A process's memory with room everywhere, of either width.
struct Roomy {
    bytes: std::collections::BTreeMap<u32, u8>,
    ptr: u32,
    /// The guest functions called: each with the 8 bytes its first
    /// argument points at.
    calls: Vec<(u64, Vec<u8>)>,
    /// What the guest functions return, in turn (then 1).
    answers: std::collections::VecDeque<u64>,
}

impl Roomy {
    fn new(x64: bool) -> Self {
        Self { bytes: Default::default(), ptr: if x64 { 8 } else { 4 }, calls: Vec::new(), answers: Default::default() }
    }
}

impl GuestMemory for Roomy {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.ptr
    }
    fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
        Some(preferred)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let block = self.read_bytes(args.first().copied().unwrap_or(0) as u32, 8).unwrap();
        self.calls.push((func, block));
        Some(self.answers.pop_front().unwrap_or(1))
    }
}

/// A made-up "upper" DLL in the native folder: it exports
/// InitCommonControlsEx (which OTW's comctl32 has too), and imports what
/// OTW has (directly and through an API set), a name OTW lacks, and
/// OpenThemeData of uxtheme.
fn made_up_comctl32(x64: bool) -> Vec<u8> {
    pe(
        x64,
        true,
        &[
            ("KERNEL32.dll", &["Sleep", "Otw2124NoSuchFunction"]),
            ("api-ms-win-core-synch-l1-2-0.dll", &["Sleep"]),
            ("UxTheme.dll", &["OpenThemeData"]),
        ],
        &["InitCommonControlsEx"],
    )
}

/// A made-up DLL (`pe`'s) linked at `base` instead.
fn rebased(mut file: Vec<u8>, x64: bool, base: u32) -> Vec<u8> {
    // The optional header's ImageBase: 8 bytes at 24 (PE32+), 4 at 28.
    if x64 {
        file[0x58 + 24..0x58 + 32].copy_from_slice(&u64::from(base).to_le_bytes());
    } else {
        file[0x58 + 28..0x58 + 32].copy_from_slice(&base.to_le_bytes());
    }
    file
}

/// A folder of native DLLs with `files` (paths under it), and the
/// overrides of `names` from it.
fn folder(tag: &str, files: &[(&str, Vec<u8>)], names: &str) -> Natives {
    let dir = TestDir::new(tag).kept();
    for (path, bytes) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    parse(Some(dir), Some(names)).0.expect("the mode is on")
}

#[test]
fn the_mode_is_off_without_the_variables() {
    assert_eq!(parse(None, None), (None, Vec::new()));
    let (natives, said) = parse(Some(PathBuf::from("/natives")), None);
    assert!(natives.is_none() && said[0].contains("names no DLL"), "{said:?}");
    let (natives, said) = parse(None, Some("comctl32"));
    assert!(natives.is_none() && said[0].contains("names no folder"), "{said:?}");
    assert_eq!(parse(Some(PathBuf::from("/natives")), Some(" , ")).0, None);
    // No variables in the tests' environment: nothing is overridden.
    if std::env::var_os(DIR_VAR).is_none() || std::env::var_os(NAMES_VAR).is_none() {
        assert!(active().is_none());
        assert!(!overridden("comctl32.dll") && summary().is_none());
    }
}

#[test]
fn the_core_is_never_overridden() {
    let (natives, said) =
        parse(Some(PathBuf::from("/natives")), Some("kernel32, comctl32;USER32.DLL api-ms-win-core-synch-l1-2-0 ucrtbase,riched20,comctl32"));
    assert_eq!(natives.unwrap().names, ["comctl32", "riched20"]);
    assert_eq!(said.len(), 4, "{said:?}");
    assert!(said.iter().all(|line| line.contains("is not overridden")), "{said:?}");
    assert!(said[0].starts_with("[native] kernel32 "));
    for name in ["KERNEL32.dll", "C:\\WINDOWS\\SYSTEM32\\ntdll.dll", "kernelbase", "gdi32", "win32u", "advapi32", "msvcrt", "ext-ms-win-ntuser-window-l1-1-0"] {
        assert!(protected(name), "{name}");
    }
    assert!(!protected("comctl32.dll") && !protected("uxtheme"));
    // Nothing left to override: off.
    assert_eq!(parse(Some(PathBuf::from("/natives")), Some("kernel32,ntdll")).0, None);
}

#[test]
fn the_file_is_the_widths_and_common_controls_6_takes_the_sxs_one() {
    let natives = folder(
        "natives-files",
        &[
            ("x64/COMCTL32.DLL", pe(true, true, &[], &["v5"])),
            ("x64/sxs/comctl32.dll", pe(true, true, &[], &["v6"])),
            ("x64/sxs/comctl32.dll.manifest", b"<assembly/>".to_vec()),
            ("x86/comctl32.dll", pe(false, true, &[], &["v5"])),
        ],
        "comctl32,riched20",
    );
    let under = |path: Option<PathBuf>| path.map(|p| p.strip_prefix(&natives.dir).unwrap().to_string_lossy().replace('\\', "/"));
    assert_eq!(under(natives.file("COMCTL32.dll", true, false)).as_deref(), Some("x64/COMCTL32.DLL"));
    assert_eq!(under(natives.file("comctl32", true, true)).as_deref(), Some("x64/sxs/comctl32.dll"));
    assert_eq!(under(natives.file("comctl32.dll", false, true)).as_deref(), Some("x86/comctl32.dll"), "no sxs folder: the width's own");
    assert_eq!(natives.file("riched20.dll", true, false), None, "named, not in the folder");
    assert_eq!(natives.file("gdiplus.dll", true, false), None, "not named");
    // GetModuleFileName's answer: the system folder of its width.
    let x86 = natives.file("comctl32.dll", false, false).unwrap();
    assert!(natives.holds(&x86) && !natives.holds(Path::new("/elsewhere/comctl32.dll")));
}

/// `comctl32v5` names comctl32, version 5 (the width's own file) for a
/// Common Controls 6 program too (#2198).
#[test]
fn comctl32v5_takes_version_5_for_every_program() {
    let natives = folder(
        "natives-files-v5",
        &[("x64/comctl32.dll", pe(true, true, &[], &["v5"])), ("x64/sxs/comctl32.dll", pe(true, true, &[], &["v6"]))],
        "comctl32v5,uxtheme",
    );
    assert_eq!(natives.names, ["comctl32", "uxtheme"]);
    assert!(natives.comctl32_v5);
    let v5 = natives.dir.join("x64").join("comctl32.dll");
    assert_eq!(natives.file("comctl32.dll", true, true), Some(v5.clone()), "a Common Controls 6 program");
    assert_eq!(natives.file("comctl32.dll", true, false), Some(v5));
    let (plain, _) = parse(Some(natives.dir.clone()), Some("comctl32"));
    assert!(!plain.unwrap().comctl32_v5);
}

/// The loader skips the entry points of Windows 95 system DLL files
/// mapped with a program (comctl32, shell32, ...), but a native DLL's
/// DllMain runs (#2198: comctl32 5.82 set up nothing, found none of its
/// resources and registered none of its classes).
#[test]
fn a_native_system_dlls_entry_point_runs() {
    use crate::kernel::syscall::SystemCalls;
    let ctx = ApiContext::default();
    if active().is_none() {
        assert!(!ctx.runs_system_dll_entry("comctl32.dll"), "the mode off: skipped as before");
    }
    let _on = for_this_thread(folder("natives-entry", &[("x64/comctl32.dll", made_up_comctl32(true))], "comctl32"));
    assert!(ctx.runs_system_dll_entry("COMCTL32.dll"));
    assert!(!ctx.runs_system_dll_entry("shell32.dll"), "not named: skipped");
}

/// With the mode on, LoadLibrary of a named DLL (by name, as a delay-load
/// helper asks, and a subsystem-only one) maps the developer's file, binds
/// its imports to OTW's functions or to another named native, and
/// GetProcAddress answers from it; with it off, OTW's own module answers.
#[test]
fn load_library_and_get_proc_address_reach_the_native_file() {
    let _drive = TestDir::drive("natives-drive");
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        let mut memory = Roomy::new(x64);
        let width = if x64 { "x64" } else { "x86" };
        // Off: OTW's own comctl32, a module of the subsystem's.
        let own = module::load_library(&ctx, &mut memory, "comctl32.dll", 0).expect("OTW's comctl32");
        assert!(ctx.modules.borrow().is_empty(), "nothing mapped");

        let natives = folder(
            &format!("natives-load-{width}"),
            &[
                (&format!("{width}/comctl32.dll"), made_up_comctl32(x64)),
                (&format!("{width}/uxtheme.dll"), rebased(pe(x64, true, &[], &["OpenThemeData"]), x64, 0x1100_0000)),
            ],
            "comctl32,uxtheme",
        );
        let _on = for_this_thread(natives);
        let ctx = ApiContext::default();
        let mut memory = Roomy::new(x64);
        let handle = module::load_library(&ctx, &mut memory, "COMCTL32", 0).expect("the native comctl32");
        assert_ne!(handle, own);
        assert_eq!(handle, if x64 { 0x1800_0000 } else { 0x1000_0000 }, "at the made-up DLL's base");
        let init = module::proc_address(&ctx, &mut memory, handle, ImportName::named("InitCommonControlsEx"), 0);
        assert_eq!(init, Some(handle + 0x1000), "the file's function");
        assert_eq!(module::load_library(&ctx, &mut memory, "comctl32.dll", 0), Ok(handle), "loaded once");
        let path = String::from_utf8(ctx.modules.borrow()[0].path.clone()).unwrap();
        assert_eq!(path, if x64 { "C:\\WINDOWS\\SYSTEM32\\comctl32.dll" } else { "C:\\WINDOWS\\SysWOW64\\comctl32.dll" });

        // Its import of uxtheme (a DLL only OTW has otherwise) is the other
        // native's export; the rest OTW's, but the one it lacks.
        let theme = module::load_library(&ctx, &mut memory, "uxtheme.dll", 0).unwrap();
        assert_eq!(theme, 0x1100_0000, "the native uxtheme, though OTW's is the subsystem's alone");
        let modules = ctx.modules.borrow();
        assert_eq!(modules.len(), 2);
        drop(modules);
        let image = PeImage::parse(made_up_comctl32(x64)).unwrap();
        let uxtheme = image.imports.iter().find(|import| import.dll == "UxTheme.dll").unwrap();
        let slot = handle + uxtheme.first_thunk_rva;
        assert_eq!(memory.read_ptr(slot), Some(u64::from(theme + 0x1000)), "bound to the native uxtheme");

        let pid = ctx.shared.borrow().pid;
        let noted = loaded_list().iter().find(|l| l.pid == pid && l.name.eq_ignore_ascii_case("comctl32.dll")).cloned().expect("said");
        assert_eq!(noted.missing, ["KERNEL32.dll!Otw2124NoSuchFunction"]);
        assert_eq!(noted.x64, x64);
        // A call of it from inside the native is said, once; from
        // elsewhere, not.
        // (Named as it was asked for, as OTW names a DLL LoadLibrary maps.)
        assert_eq!(native_at(&ctx, u64::from(handle) + 0x10).as_deref(), Some("COMCTL32.dll"));
        assert_eq!(native_at(&ctx, 0x40_1000), None);
        missing_called(&ctx, &format!("KERNEL32.dll!Otw2124Called{width}"), u64::from(handle) + 0x10);
        missing_called(&ctx, &format!("KERNEL32.dll!Otw2124Called{width}"), u64::from(handle) + 0x10);
        missing_called(&ctx, "KERNEL32.dll!Otw2124NotANative", 0x40_1000);
        let called = called_set();
        assert!(called.contains(&format!("COMCTL32.dll -> KERNEL32.dll!Otw2124Called{width}")));
        assert!(!called.iter().any(|c| c.contains("Otw2124NotANative")));
    }
}

#[test]
fn an_import_through_an_api_set_is_otws_and_one_otw_lacks_names_its_set() {
    let ctx = ApiContext::default();
    let unbound = vec![
        ("api-ms-win-core-synch-l1-2-0.dll".to_owned(), ImportName::ByName("Sleep".into())),
        ("api-ms-win-core-synch-l1-2-0.dll".to_owned(), ImportName::ByName("Otw2124Nothing".into())),
        ("KERNEL32.dll".to_owned(), ImportName::Ordinal(65000)),
        ("KERNEL32.dll".to_owned(), ImportName::ByName("GetTickCount".into())),
        ("KERNEL32.dll".to_owned(), ImportName::Ordinal(65000)),
    ];
    for x64 in [false, true] {
        assert_eq!(
            missing_of(&ctx, x64, &unbound),
            ["KERNEL32.dll!#65000", "KERNEL32.dll!Otw2124Nothing (through api-ms-win-core-synch-l1-2-0.dll)"],
            "sorted, each once"
        );
    }
}

#[test]
fn a_native_is_said_with_its_width_version_path_and_what_it_lacks() {
    let mut block = crate::kernel::resources::testing::version_block(&[("FileVersion", "6.10")]);
    let at = block.windows(4).position(|w| w == 0xFEEF_04BDu32.to_le_bytes()).unwrap();
    block[at + 8..at + 12].copy_from_slice(&((6u32 << 16) | 10).to_le_bytes());
    block[at + 12..at + 16].copy_from_slice(&((22621u32 << 16) | 2506).to_le_bytes());
    let image = PeImage::parse(crate::kernel::resources::testing::image_with(true, &[(16, 1, block)])).unwrap();
    let missing = vec!["KERNEL32.dll!Otw2124NoSuchFunction".to_owned()];
    let lines = loaded_lines("comctl32.dll", &image, Path::new("/n/x64/comctl32.dll"), &missing);
    assert_eq!(
        lines,
        [
            "[native] comctl32.dll x64 6.10.22621.2506 from /n/x64/comctl32.dll: 1 of its imports OTW lacks",
            "[native]   comctl32.dll needs KERNEL32.dll!Otw2124NoSuchFunction",
        ]
    );
    let bare = PeImage::parse(pe(false, true, &[], &[])).unwrap();
    assert_eq!(loaded_lines("riched20.dll", &bare, Path::new("r.dll"), &[]), ["[native] riched20.dll x86 no version resource from r.dll: 0 of its imports OTW lacks"]);
}

#[test]
fn the_summary_says_what_was_loaded_missing_and_called() {
    let names = vec!["comctl32".to_owned(), "riched20".to_owned()];
    assert_eq!(
        summary_of(&names, &[], &BTreeSet::new()),
        "[native] summary: none of comctl32, riched20 was loaded (no file for it in the folder, or nothing asked for it)"
    );
    let loaded = |pid, name: &str, missing: &[&str]| Loaded {
        pid,
        name: name.into(),
        base: 0x1000_0000,
        size: 0x1000,
        x64: true,
        missing: missing.iter().map(|m| m.to_string()).collect(),
    };
    // Two processes loaded comctl32: one entry, its missing imports once.
    let list = [loaded(1, "comctl32.dll", &["A!x", "A!y"]), loaded(2, "comctl32.dll", &["A!x", "A!y"]), loaded(2, "riched20.dll", &["A!x"])];
    let called: BTreeSet<String> = ["comctl32.dll -> A!x".to_owned()].into();
    assert_eq!(
        summary_of(&names, &list, &called),
        "[native] summary: loaded comctl32.dll (x64), riched20.dll (x64); 3 of their imports OTW lacks; 1 of those called"
    );
}

/// The API sets' hosts as Windows resolves them (`apiset2129.c`, #2129):
/// any case, with or without `.dll`, the last version number left out.
#[test]
fn an_api_set_is_the_dll_windows_hosts_it_in() {
    for (set, host) in [
        ("ext-ms-win-uxtheme-themes-l1-1-0.dll", Some("uxtheme.dll")),
        ("ext-ms-win-uxtheme-themes-l1-1-9.dll", Some("uxtheme.dll")),
        ("EXT-MS-WIN-UXTHEME-THEMES-L1-1-0", Some("uxtheme.dll")),
        ("ext-ms-win-uxtheme-themes-l1-2-0.dll", None),
        ("ext-ms-win-uxtheme-themes.dll", None),
        ("ext-ms-win-shell-comctl32-init-l1-1-0.dll", Some("comctl32.dll")),
        ("ext-ms-win-gdi-gdiplus-l1-1-7.dll", Some("gdiplus.dll")),
        ("ext-ms-win-shell-shlwapi-l1-2-1.dll", Some("shlwapi.dll")),
        // Hosted in a protected DLL: not in the table.
        ("api-ms-win-core-synch-l1-2-0.dll", None),
        ("ext-ms-win-ntuser-window-l1-1-0.dll", None),
        ("uxtheme.dll", None),
    ] {
        assert_eq!(windows_api_set_host(set), host, "{set}");
    }
    let hosts: Vec<&str> = API_SET_HOSTS.lines().filter(|line| !line.starts_with('#')).map(|line| line.split_once(' ').unwrap().1).collect();
    assert!(hosts.len() > 400, "{}", hosts.len());
    assert!(hosts.iter().all(|host| !protected(host) && (host.ends_with(".dll") || host.ends_with(".drv"))), "no protected host, no driver");
    // Off: no set goes to a native.
    if active().is_none() {
        assert_eq!(api_set_native("ext-ms-win-uxtheme-themes-l1-1-0.dll", true, false), None);
    }
}

/// A native comctl32's import through an API set (as a Windows 11
/// comctl32 imports uxtheme) binds to the native uxtheme when uxtheme is
/// named, and to OTW's when not; a set of a protected DLL stays OTW's
/// whatever is named.
#[test]
fn an_api_set_import_binds_to_the_native_dll_that_hosts_it() {
    let _drive = TestDir::drive("natives-api-set-drive");
    for x64 in [false, true] {
        let width = if x64 { "x64" } else { "x86" };
        let comctl32 = pe(x64, true, &[("ext-ms-win-uxtheme-themes-l1-1-0.dll", &["OpenThemeData"])], &["InitCommonControlsEx"]);
        let files = [
            (format!("{width}/comctl32.dll"), comctl32.clone()),
            (format!("{width}/uxtheme.dll"), rebased(pe(x64, true, &[], &["OpenThemeData"]), x64, 0x1100_0000)),
            (format!("{width}/user32.dll"), rebased(pe(x64, true, &[], &["GetDC"]), x64, 0x1200_0000)),
        ];
        let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.clone())).collect();
        let image = PeImage::parse(comctl32).unwrap();
        let slot = image.imports[0].first_thunk_rva;
        for (names, native_theme) in [("comctl32,uxtheme", true), ("comctl32", false)] {
            let _on = for_this_thread(folder(&format!("natives-api-set-{width}-{native_theme}"), &files, names));
            let ctx = ApiContext::default();
            let mut memory = Roomy::new(x64);
            let handle = module::load_library(&ctx, &mut memory, "comctl32.dll", 0).expect("the native comctl32");
            let bound = memory.read_ptr(handle + slot).unwrap();
            let modules: Vec<String> = ctx.modules.borrow().iter().map(|m| m.name.to_ascii_lowercase()).collect();
            if native_theme {
                assert_eq!(bound, 0x1100_1000, "{width}: the native uxtheme's export");
                assert_eq!(modules, ["comctl32.dll", "uxtheme.dll"], "{width}");
                // LoadLibrary of the set's name is that DLL too.
                assert_eq!(module::load_library(&ctx, &mut memory, "EXT-MS-WIN-UXTHEME-THEMES-L1-1-0.DLL", 0), Ok(0x1100_0000));
            } else {
                assert!(!(0x1100_0000..0x1200_0000).contains(&bound), "{width}: OTW's, {bound:#x}");
                assert_eq!(modules, ["comctl32.dll"], "{width}: no uxtheme mapped");
            }
        }
        // A protected host named anyway (as `parse` never lets it be):
        // its sets stay OTW's own.
        let natives = folder(&format!("natives-api-set-{width}-user32"), &files, "comctl32");
        let _on = for_this_thread(Natives { names: vec!["user32".into()], ..natives });
        let ctx = ApiContext::default();
        let mut memory = Roomy::new(x64);
        let own = crate::win32::kernel32::process_module_handle(&ctx, "USER32.dll");
        assert_eq!(module::load_library(&ctx, &mut memory, "ext-ms-win-ntuser-window-l1-1-0.dll", 0).ok(), own);
        assert!(ctx.modules.borrow().is_empty());
    }
}

/// A window class nobody registered, in a process with a native comctl32
/// (#2198: 7-Zip's File Manager calls InitCommonControls, and a Windows 11
/// comctl32 registers nothing then): the native's InitCommonControlsEx is
/// called for every class, once; without a native comctl32, never.
#[test]
fn an_unregistered_class_asks_the_native_comctl32_for_its_classes_once() {
    let _drive = TestDir::drive("natives-classes-drive");
    for x64 in [false, true] {
        let width = if x64 { "x64" } else { "x86" };
        let files = [(format!("{width}/comctl32.dll"), made_up_comctl32(x64)), (format!("{width}/uxtheme.dll"), rebased(pe(x64, true, &[], &["OpenThemeData"]), x64, 0x1100_0000))];
        let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.clone())).collect();
        let _on = for_this_thread(folder(&format!("natives-classes-{width}"), &files, "comctl32,uxtheme"));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
        let mut memory = Roomy::new(x64);
        // No native comctl32 loaded yet: nothing to ask.
        assert!(!register_native_common_controls(&ctx, &mut memory));
        let handle = module::load_library(&ctx, &mut memory, "comctl32.dll", 0).expect("the native comctl32");
        assert!(register_native_common_controls(&ctx, &mut memory), "{width}");
        assert_eq!(memory.calls.len(), 1, "{width}");
        let (function, block) = &memory.calls[0];
        assert_eq!(*function, u64::from(handle) + 0x1000, "{width}: its InitCommonControlsEx");
        assert_eq!(block[..], [8, 0, 0, 0, 0xFF, 0xFF, 0, 0], "{width}: dwSize 8, every ICC_* class");
        assert!(!register_native_common_controls(&ctx, &mut memory), "{width}: once");
        assert_eq!(memory.calls.len(), 1);

        // Version 5 refuses version 6's flags: then the rest.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
        let mut memory = Roomy::new(x64);
        memory.answers.push_back(0);
        let handle = module::load_library(&ctx, &mut memory, "comctl32.dll", 0).expect("the native comctl32");
        assert!(register_native_common_controls(&ctx, &mut memory), "{width}");
        let asked: Vec<(u64, Vec<u8>)> = memory.calls.clone();
        let init = u64::from(handle) + 0x1000;
        assert_eq!(asked, [(init, vec![8, 0, 0, 0, 0xFF, 0xFF, 0, 0]), (init, vec![8, 0, 0, 0, 0xFF, 0x3F, 0, 0])], "{width}");
    }
}
