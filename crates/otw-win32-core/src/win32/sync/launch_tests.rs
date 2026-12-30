//! Tests of starting programs: where they are found, STARTUPINFO and the command prompt.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::thread_tests::context;

#[test]
fn a_program_that_does_not_start_says_why() {
    assert_eq!(start_error_code("not on a drive"), 2);
    assert_eq!(start_error_code("The system cannot find the file specified. (os error 2)"), 2);
    assert_eq!(start_error_code("Access is denied."), 5);
    assert_eq!(start_error_code("memory allocation of 180000000 bytes failed"), 8);
    assert_eq!(start_error_code("invalid PE image: no PE signature"), 193);
    // A program for another processor (#1315): ERROR_BAD_EXE_FORMAT from
    // CreateProcess, ShellExecute's ERROR_BAD_FORMAT (11).
    use crate::win32::spawn::{other_machine_error, Cpu};
    for (machine, cpu) in [(0x8664, Cpu::Arm64), (0x14C, Cpu::Arm64), (0xAA64, Cpu::X64)] {
        let code = start_error_code(&other_machine_error(b"C:\\Downloads\\setup.exe", machine, cpu));
        assert_eq!(code, 193);
        assert_eq!(crate::win32::security::elevation::shell_execute_result(Err(code)), (11, 193));
    }
}

/// Firefox's 32-bit installer turns its file system redirector off and
/// runs `$SYSDIR\regsvr32.exe` to reach the 64-bit regsvr32 (#37):
/// a 32-bit program under WOW64 finds the program by its System32
/// path with the redirector on or off, and by its SysWOW64 path; OTW's
/// built-in programs' files are in SYSTEM.
#[test]
fn a_wow64_program_finds_system_programs_by_its_system_folders() {
    let root = crate::win32::crt::TestDir::drive("wow64-programs").kept();
    for dir in ["WINDOWS/SYSTEM", "WINDOWS/SysWOW64", "WINDOWS/SYSTEM32"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("WINDOWS/SYSTEM/regsvr32.exe"), b"MZ OTW").unwrap();
    std::fs::write(root.join("WINDOWS/SYSTEM32/tool64.exe"), b"MZ").unwrap();
    std::fs::write(root.join("WINDOWS/SYSTEM32/both64.exe"), b"MZ").unwrap();
    std::fs::write(root.join("WINDOWS/SYSTEM/both64.exe"), b"MZ").unwrap();
    std::fs::write(root.join("WINDOWS/SysWOW64/tool32.exe"), b"MZ").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().needs_nt = true;
    let found = |ctx: &ApiContext, line: &str| program_path(ctx, b"", line.as_bytes()).map(|p| String::from_utf8(p).unwrap());
    assert_eq!(crate::win32::system_directory(&ctx), "C:\\WINDOWS\\SYSTEM32");
    let regsvr32 = Some("C:\\WINDOWS\\SYSTEM\\regsvr32.exe");
    assert_eq!(found(&ctx, r#""C:\WINDOWS\SYSTEM32\regsvr32.exe" /s "C:\Firefox\x.dll""#).as_deref(), regsvr32);
    assert_eq!(found(&ctx, r#""C:\WINDOWS\SysWOW64\regsvr32.exe" /s x.dll"#).as_deref(), regsvr32);
    assert_eq!(found(&ctx, "tool32.exe /x").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\tool32.exe"));
    assert_eq!(found(&ctx, r"C:\WINDOWS\System32\tool32.exe").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\tool32.exe"));
    // Sysnative (#2548): SYSTEM32 first, then SYSTEM, never SysWOW64.
    assert_eq!(found(&ctx, r"C:\WINDOWS\Sysnative\tool64.exe").as_deref(), Some("C:\\WINDOWS\\SYSTEM32\\tool64.exe"));
    assert_eq!(found(&ctx, r"C:\WINDOWS\Sysnative\both64.exe").as_deref(), Some("C:\\WINDOWS\\SYSTEM32\\both64.exe"));
    assert_eq!(found(&ctx, r"C:\WINDOWS\Sysnative\regsvr32.exe").as_deref(), regsvr32);
    assert_eq!(found(&ctx, r"C:\WINDOWS\Sysnative\tool32.exe"), None);
    // The redirector off: the 64-bit System32, which is SYSTEM32 first and
    // SYSTEM for OTW's own programs; SysWOW64 is not found, and Sysnative is
    // not redirected.
    let thread = ctx.shared.borrow().current_thread;
    ctx.shared.borrow_mut().fs_redirection_off.insert(thread);
    assert_eq!(found(&ctx, r#""C:\WINDOWS\SYSTEM32\regsvr32.exe" /s x.dll"#).as_deref(), regsvr32);
    assert_eq!(found(&ctx, r"C:\WINDOWS\System32\tool64.exe").as_deref(), Some("C:\\WINDOWS\\System32\\tool64.exe"));
    assert_eq!(found(&ctx, r"C:\WINDOWS\System32\tool32.exe"), None);
    assert_eq!(found(&ctx, "tool32.exe /x"), None);
    assert_eq!(found(&ctx, r"C:\WINDOWS\Sysnative\tool64.exe"), None);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

/// What a child's GetModuleFileNameW gave on Windows Server 2025 when its
/// parent named it with forward slashes, `.`, `..`, `//`, a small drive
/// letter, as its application name or relative to the current directory
/// (`path2117.c`, x64; the x86 run gave the same). The runner's program
/// was on D:, the test drive is C:.
const PATH_2117: &str = include_str!("../testdata/path2117-x64.txt");

/// OBS Studio starts its QSV probe as
/// `"C:/Program Files/obs-studio/bin/64bit/obs-qsv-test.exe" LUID...`; the
/// probe's libvpl cuts the path GetModuleFileNameW gives at its last
/// backslash and threw std::out_of_range when there was none (#2117). The
/// program found is spelled as Windows spells the child's module path:
/// backslashes, `.` and `..` gone, its drive letter as given.
#[test]
fn a_program_named_with_forward_slashes_is_found_at_its_full_path() {
    let root = crate::win32::crt::TestDir::drive("forward-slash-programs").kept();
    let bin = "a/otw/otw/scripts/windows-oracle/bin";
    std::fs::create_dir_all(root.join(bin)).unwrap();
    std::fs::write(root.join(bin).join("path2117.exe"), b"MZ").unwrap();
    let on_c = |text: &str| text.replace("D:", "C:").replace("d:", "c:");
    let quoted = |text: &str| text[text.find('"').unwrap() + 1..text.rfind('"').unwrap()].to_string();
    let mut cases = 0;
    let mut lines = PATH_2117.lines();
    while let Some(case) = lines.next() {
        let Some(rest) = case.strip_prefix("case ") else { continue };
        let (name, rest) = rest.split_once(": application ").unwrap();
        let (application, line) = rest.split_once(", line ").unwrap();
        let application = if application == "NULL" { String::new() } else { on_c(&quoted(application)) };
        let line = on_c(&quoted(line));
        let module = lines.next().unwrap().trim().strip_prefix("GetModuleFileNameW=").unwrap();
        let (length, module) = module.split_once(' ').unwrap();
        let module = on_c(&quoted(module));
        assert_eq!(module.len(), length.parse::<usize>().unwrap());
        let ctx = ApiContext::default();
        if name == "i-relative" {
            ctx.shared.borrow_mut().current_dir = on_c(r"D:\a\otw\otw\scripts\windows-oracle\bin").into_bytes();
        }
        let found = program_path(&ctx, application.as_bytes(), line.as_bytes()).map(|p| String::from_utf8(p).unwrap());
        assert_eq!(found.as_deref(), Some(module.as_str()), "case {name}: {line}");
        cases += 1;
    }
    assert_eq!(cases, 9);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn programs_started_through_explorer_start_themselves() {
    let npp = br#""C:\WINDOWS\explorer.exe" "C:\Program Files\Notepad++\notepad++.exe""#;
    assert_eq!(through_explorer(b"", npp).as_deref(), Some(br#""C:\Program Files\Notepad++\notepad++.exe""#.as_slice()));
    assert_eq!(through_explorer(b"", br"explorer.exe C:\Tools\tool.exe").as_deref(), Some(br#""C:\Tools\tool.exe""#.as_slice()));
    assert_eq!(through_explorer(br"C:\WINDOWS\EXPLORER.EXE", br#"explorer "C:\a b\x.exe""#).as_deref(), Some(br#""C:\a b\x.exe""#.as_slice()));
    // Explorer alone, on a folder, or another program: as asked.
    assert_eq!(through_explorer(b"", br"C:\WINDOWS\explorer.exe"), None);
    assert_eq!(through_explorer(b"", br#"explorer.exe "C:\Program Files""#), None);
    assert_eq!(through_explorer(b"", br#""C:\x\setup.exe" "C:\y\z.exe""#), None);
}

#[test]
fn shell_execute_starts_programs_only() {
    assert!(is_program(b"C:\\My Documents\\Downloads\\iview476_x64_setup.exe"));
    assert!(is_program(b"\"C:\\Setup.EXE\""));
    assert!(is_program(b"command.com"));
    assert!(!is_program(b"C:\\My Documents\\readme.txt"));
    assert!(!is_program(b"https://example.com/"));
}

#[test]
fn startupinfo_gives_the_standard_handles_it_names() {
    // STARTUPINFO: dwFlags at 44 (60), hStdInput at 56 (80) in a 32-bit
    // (64-bit) program; only with STARTF_USESTDHANDLES.
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    memory.write_u32(0x100 + 56, 0x11).unwrap();
    memory.write_u32(0x100 + 60, 0x22).unwrap();
    memory.write_u32(0x100 + 64, 0x33).unwrap();
    assert_eq!(startup_std_handles(&mut memory, 0x100), None);
    memory.write_u32(0x100 + 44, 0x101).unwrap();
    assert_eq!(startup_std_handles(&mut memory, 0x100), Some([0x11, 0x22, 0x33]));
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    memory.write_u32(0x100 + 60, 0x100).unwrap();
    for (index, handle) in [0x44u64, 0x55, 0x66].iter().enumerate() {
        memory.write_u64(0x100 + 80 + 8 * index as u32, *handle).unwrap();
    }
    assert_eq!(startup_std_handles(&mut memory, 0x100), Some([0x44, 0x55, 0x66]));
}

/// #511: a 32-bit program under WOW64 that starts a built-in System32
/// program (cmd, regsvr32, rundll32, msiexec) gets its 32-bit kind from
/// SysWOW64 through its file system redirector (by path or bare name);
/// with the redirector off, or through Sysnative, System32's, which
/// for cmd, rundll32 and msiexec is the x86-64 kind (#535), as for a
/// 64-bit caller. A Windows 95 program gets the 32-bit kind told
/// Windows 95 from SYSTEM.
#[test]
fn a_wow64_callers_system32_programs_follow_its_redirector() {
    let _drive = crate::win32::crt::TestDir::drive("wow64-builtins");
    crate::win32::crt::prepare_drive();
    // The program CreateProcess finds, and what kind it is: a WOW64
    // one (32-bit, told Windows NT), a 64-bit one, or neither.
    #[derive(Debug, PartialEq)]
    enum Kind {
        Wow64,
        X64,
        Windows95,
    }
    let started = |ctx: &ApiContext, line: &str| -> (String, Kind) {
        let path = program_path(ctx, b"", line.as_bytes()).expect("found");
        let by_nt = { let shared = ctx.shared.borrow(); shared.x64 || shared.needs_nt };
        let bytes = crate::win32::spawn::builtin_program_for(&path, line.as_bytes(), b"C:\\", by_nt).expect("built in");
        // CreateProcess's probe says the same.
        let probed = crate::win32::spawn::probe(&path, false, line.as_bytes(), b"C:\\", by_nt).is64.unwrap();
        let image = crate::kernel::pe::PeImage::parse(bytes).unwrap();
        assert_eq!(image.is64, probed, "{line}");
        let kind = if image.is64 {
            Kind::X64
        } else if crate::win32::unicode::needs_nt(&image) {
            Kind::Wow64
        } else {
            Kind::Windows95
        };
        (String::from_utf8_lossy(&path).to_ascii_uppercase(), kind)
    };
    let wow64 = |file: &str| (format!("C:\\WINDOWS\\SYSWOW64\\{file}"), Kind::Wow64);
    // System32's: regsvr32 is as wide as its DLL (none here: 32-bit).
    let native = |file: &str| {
        let kind = if file == "REGSVR32.EXE" { Kind::Windows95 } else { Kind::X64 };
        (format!("C:\\WINDOWS\\SYSTEM\\{file}"), kind)
    };
    let windows_95 = |file: &str| (format!("C:\\WINDOWS\\SYSTEM\\{file}"), Kind::Windows95);
    let ctx = context(false, true);
    for file in ["CMD.EXE", "REGSVR32.EXE", "RUNDLL32.EXE", "MSIEXEC.EXE"] {
        assert_eq!(started(&ctx, &format!("C:\\Windows\\System32\\{file} /?")), wow64(file));
        assert_eq!(started(&ctx, &format!("\"C:\\WINDOWS\\system32\\{file}\" /?")), wow64(file));
        assert_eq!(started(&ctx, &format!("C:\\Windows\\Sysnative\\{file} /?")), native(file));
    }
    assert_eq!(started(&ctx, "cmd /c exit"), wow64("CMD.EXE"));
    assert_eq!(started(&ctx, "C:\\WINDOWS\\SysWOW64\\cmd.exe /c exit"), wow64("CMD.EXE"));
    // Wow64DisableWow64FsRedirection: the thread's redirector is off.
    let thread = ctx.shared.borrow().current_thread;
    ctx.shared.borrow_mut().fs_redirection_off.insert(thread);
    assert_eq!(started(&ctx, "C:\\Windows\\System32\\cmd.exe /c exit"), native("CMD.EXE"));
    assert_eq!(started(&ctx, "C:\\Windows\\System32\\msiexec.exe /i x.msi"), native("MSIEXEC.EXE"));
    ctx.shared.borrow_mut().fs_redirection_off.remove(&thread);
    assert_eq!(started(&ctx, "C:\\Windows\\System32\\cmd.exe /c exit"), wow64("CMD.EXE"));
    // A 64-bit caller: the x86-64 kind (#535); a Windows 95 program
    // (no WOW64): the 32-bit kind told Windows 95.
    for (ctx, kind) in [(context(true, false), native as fn(&str) -> (String, Kind)), (context(false, false), windows_95)] {
        assert_eq!(started(&ctx, "C:\\Windows\\System32\\cmd.exe /c exit"), kind("CMD.EXE"));
        assert_eq!(started(&ctx, "cmd /c exit"), kind("CMD.EXE"));
        assert_eq!(started(&ctx, "rundll32 shell32.dll,Control_RunDLL"), kind("RUNDLL32.EXE"));
        assert_eq!(started(&ctx, "msiexec /i x.msi"), kind("MSIEXEC.EXE"));
    }
}

/// #659: `%ComSpec%` started by CreateProcess is the command prompt of
/// the caller's kind: SysWOW64's 32-bit one (a WOW64 process) for a
/// 32-bit program for Windows NT, through its file system redirector;
/// System32's x86-64 one for a 64-bit program; the 32-bit one told
/// Windows 95 for a Windows 95 program.
#[test]
fn comspec_starts_the_command_prompt_of_the_callers_kind() {
    let _drive = crate::win32::crt::TestDir::drive("comspec-kind");
    crate::win32::crt::prepare_drive();
    for (x64, needs_nt, folder, is64, nt) in [
        (false, true, "C:\\WINDOWS\\SYSWOW64\\CMD.EXE", false, true),
        (true, false, "C:\\WINDOWS\\SYSTEM\\CMD.EXE", true, true),
        (false, false, "C:\\WINDOWS\\SYSTEM\\CMD.EXE", false, false),
    ] {
        let ctx = context(x64, needs_nt);
        let line = crate::win32::env::expand(&ctx, "%ComSpec% /c exit 3");
        let path = program_path(&ctx, b"", line.as_bytes()).expect("found");
        assert_eq!(String::from_utf8_lossy(&path).to_ascii_uppercase(), folder, "{line} (64-bit {x64})");
        let by_nt = { let shared = ctx.shared.borrow(); shared.x64 || shared.needs_nt };
        let bytes = crate::win32::spawn::builtin_program_for(&path, line.as_bytes(), b"C:\\", by_nt).expect("built in");
        let image = crate::kernel::pe::PeImage::parse(bytes).unwrap();
        assert_eq!(image.is64, is64, "{line}");
        assert_eq!(image.is64 || crate::win32::unicode::needs_nt(&image), nt, "{line}");
    }
}

#[test]
fn startup_info_gives_the_console_title() {
    use crate::win32::nt6::testing::Sparse;
    let mut memory = Sparse::new(4);
    // STARTUPINFOA's lpTitle (offset 12) points at "My App".
    let _ = memory.write_u32(0x1000 + 12, 0x2000);
    let _ = memory.write_bytes(0x2000, b"My App\0");
    assert_eq!(startup_title(&mut memory, 0x1000, false).as_deref(), Some("My App"));
    // STARTUPINFOW's: UTF-16 text.
    let _ = memory.write_u32(0x1000 + 12, 0x3000);
    let _ = memory.write_bytes(0x3000, &crate::win32::nt6::testing::wide("Zażółć"));
    assert_eq!(startup_title(&mut memory, 0x1000, true).as_deref(), Some("Zażółć"));
    // None given.
    let _ = memory.write_u32(0x1000 + 12, 0);
    assert_eq!(startup_title(&mut memory, 0x1000, true), None);
}

thread_local! {
    /// What `ShowRecorder` was asked: the program and its show command.
    static SHOWN: std::cell::RefCell<Vec<(String, Option<u16>, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The shortcut each start named (STARTF_TITLEISLINKNAME, #1845).
    static LINKED: std::cell::RefCell<Vec<Option<String>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records the program it is asked to start and the show command and
/// hiding its STARTUPINFO gives it.
struct ShowRecorder;

impl crate::win32::Launcher for ShowRecorder {
    fn start(&self, _parent: &ApiContext, path: &[u8], _command_line: &[u8], _directory: &[u8], options: crate::win32::LaunchOptions) -> Result<u32, String> {
        SHOWN.with(|s| s.borrow_mut().push((String::from_utf8_lossy(path).into_owned(), options.show, options.hidden)));
        LINKED.with(|l| l.borrow_mut().push(options.link.clone()));
        Ok(0x7A8)
    }
}

/// #1829: ShellExecute(Ex)'s nShow reaches the program it starts as its
/// STARTUPINFO's show command (STARTF_USESHOWWINDOW, wShowWindow), and a
/// shortcut's own show command when the caller passes SW_SHOWNORMAL, as
/// Windows does (measured: pic1015.cpp `lnk`, notes/pic1015-1820.md);
/// CreateProcess's STARTUPINFO's the same; the child's GetStartupInfo
/// says it, in a 32-bit and a 64-bit program's layout.
#[test]
fn shell_execute_gives_the_program_its_show_command() {
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::Sparse;
    let root = crate::win32::crt::TestDir::drive("show1829").kept();
    std::fs::create_dir_all(root.join("Apps")).unwrap();
    std::fs::write(root.join("Apps/tool.exe"), b"MZ").unwrap();
    let link = crate::win32::lnk::ShellLink { target: "C:\\Apps\\tool.exe".into(), show_command: 3, ..Default::default() };
    std::fs::write(root.join("Apps/big.lnk"), crate::win32::lnk::write(&link)).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(std::rc::Rc::new(ShowRecorder)));
    SHOWN.with(|s| s.borrow_mut().clear());
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x1000, b"C:\\Apps\\tool.exe\0");
    let _ = memory.write_bytes(0x1100, b"C:\\Apps\\big.lnk\0");
    let _ = memory.write_bytes(0x1200, b"open\0");
    let mut shell_execute = |file: u32, n_show: u32| {
        crate::win32::dispatch_with_memory(&ctx, &mut memory, "SHELL32.dll", &ImportName::ByName("ShellExecuteA".into()), &[0, 0x1200, file, 0, 0, n_show], 0);
        SHOWN.with(|s| s.borrow_mut().pop()).expect("started")
    };
    let tool = "C:\\Apps\\tool.exe".to_string();
    assert_eq!(shell_execute(0x1000, 1), (tool.clone(), Some(1), false));
    assert_eq!(shell_execute(0x1000, 7), (tool.clone(), Some(7), false));
    assert_eq!(shell_execute(0x1000, 0), (tool.clone(), Some(0), true), "SW_HIDE hides it");
    assert_eq!(shell_execute(0x1100, 1), (tool.clone(), Some(3), false), "the shortcut's SW_SHOWMAXIMIZED");
    assert_eq!(shell_execute(0x1100, 7), (tool, Some(7), false), "the caller's");
    // CreateProcess's STARTUPINFO: wShowWindow only with
    // STARTF_USESHOWWINDOW (dwFlags at 44, wShowWindow at 48).
    let _ = memory.write_u32(0x2000 + 48, 3);
    assert_eq!(startup_show(&mut memory, 0x2000), None);
    let _ = memory.write_u32(0x2000 + 44, STARTF_USESHOWWINDOW);
    assert_eq!(startup_show(&mut memory, 0x2000), Some(3));
    // The child started so: its GetStartupInfo.
    for (x64, flags_at, show_at) in [(false, 44, 48), (true, 60, 64)] {
        let options = crate::win32::LaunchOptions { show: Some(3), ..Default::default() };
        let mut child = crate::win32::spawn::prepare(&ctx, b"C:\\Apps\\tool.exe", b"tool.exe", b"", options, false);
        let child = ApiContext { shared: child.state(), ..ApiContext::default() };
        assert_eq!(child.shared.borrow().startup_show, Some(3));
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        write_startup_info(&child, &mut memory, 0x3000, false);
        assert_eq!(memory.read_u32(0x3000), Some(if x64 { 104 } else { 68 }), "cb");
        assert_eq!(memory.read_u32(0x3000 + flags_at), Some(STARTF_USESHOWWINDOW));
        assert_eq!(memory.read_bytes(0x3000 + show_at, 2), Some(vec![3, 0]));
        // Started with none: none.
        let none = ApiContext::default();
        write_startup_info(&none, &mut memory, 0x3000, false);
        assert_eq!(memory.read_u32(0x3000 + flags_at), Some(0));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

/// #1845: a program started from a shortcut gets STARTF_TITLEISLINKNAME
/// with the shortcut's whole path as lpTitle, besides its show command, as
/// Windows' shell starts it (measured: pic1015.cpp `lnk`, notes/
/// pic1015-1820.md: flags STARTF_USESHOWWINDOW | STARTF_TITLEISLINKNAME);
/// ShellExecute of a shortcut hands it on, of a program's file not;
/// GetStartupInfoA and W say it in a 32-bit and a 64-bit program's layout.
#[test]
fn a_program_started_from_a_shortcut_is_told_the_shortcuts_path() {
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::Sparse;
    let root = crate::win32::crt::TestDir::drive("link1845").kept();
    std::fs::create_dir_all(root.join("Apps")).unwrap();
    std::fs::write(root.join("Apps/tool.exe"), b"MZ").unwrap();
    let link = crate::win32::lnk::ShellLink { target: "C:\\Apps\\tool.exe".into(), show_command: 3, ..Default::default() };
    std::fs::write(root.join("Apps/Tool.lnk"), crate::win32::lnk::write(&link)).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(std::rc::Rc::new(ShowRecorder)));
    LINKED.with(|l| l.borrow_mut().clear());
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x1000, b"C:\\Apps\\tool.exe\0");
    let _ = memory.write_bytes(0x1100, b"C:\\Apps\\Tool.lnk\0");
    let mut shell_execute = |file: u32| {
        crate::win32::dispatch_with_memory(&ctx, &mut memory, "SHELL32.dll", &ImportName::ByName("ShellExecuteA".into()), &[0, 0, file, 0, 0, 1], 0);
        LINKED.with(|l| l.borrow_mut().pop()).expect("started")
    };
    assert_eq!(shell_execute(0x1100).as_deref(), Some("C:\\Apps\\Tool.lnk"));
    assert_eq!(shell_execute(0x1000), None, "a program's file");
    // CreateProcess with STARTF_TITLEISLINKNAME hands its lpTitle on.
    let _ = memory.write_u32(0x2000 + 12, 0x1100);
    let _ = memory.write_u32(0x2000 + 44, STARTF_TITLEISLINKNAME);
    let args = [0, 0, 0, 0, 0, 0, 0, 0, 0x2000, 0];
    assert_eq!(launch_options(&ctx, &mut memory, &args, false).link.as_deref(), Some("C:\\Apps\\Tool.lnk"));
    let _ = memory.write_u32(0x2000 + 44, 0);
    assert_eq!(launch_options(&ctx, &mut memory, &args, false).link, None);
    // The child's GetStartupInfoA and W.
    for (x64, title_at, flags_at) in [(false, 12, 44), (true, 24, 60)] {
        let options = crate::win32::LaunchOptions { show: Some(3), link: Some("C:\\Apps\\Tool.lnk".into()), ..Default::default() };
        let mut child = crate::win32::spawn::prepare(&ctx, b"C:\\Apps\\tool.exe", b"tool.exe", b"", options, false);
        let child = ApiContext { shared: child.state(), ..ApiContext::default() };
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        for wide in [false, true] {
            write_startup_info(&child, &mut memory, 0x3000, wide);
            assert_eq!(memory.read_u32(0x3000 + flags_at), Some(STARTF_USESHOWWINDOW | STARTF_TITLEISLINKNAME));
            let title = memory.read_u32(0x3000 + title_at).unwrap();
            assert_ne!(title, 0);
            let text = if wide { String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, title)) } else { String::from_utf8_lossy(&crate::win32::read_cstr(&mut memory, title)).into_owned() };
            assert_eq!(text, "C:\\Apps\\Tool.lnk", "wide: {wide}");
            write_startup_info(&child, &mut memory, 0x3000, wide);
            assert_eq!(memory.read_u32(0x3000 + title_at), Some(title), "the same text each time");
        }
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

/// Windows' rundll32 run in place, in the caller (no programs can be
/// started), stands for a process and thread whose ids are drawn as any
/// other's (#1218): not made up from a handle, which could be a live
/// process's id. What is done through its handles (its end, suspending
/// its first thread, closing them) leaves another live process alone.
#[test]
fn rundll32_run_in_place_names_a_process_of_its_own() {
    use super::run_tests::Flat;
    let call = |ctx: &ApiContext, memory: &mut Flat, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0)
            .unwrap_or_else(|| panic!("{name}"))
            .value
    };
    let other = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let held = crate::win32::kobj::with(|k| k.create(other, crate::win32::kobj::Object::Event { manual: true, signaled: false }).unwrap());
    let ctx = context(false, false);
    assert!(ctx.shared.borrow().launcher.0.is_none(), "rundll32 runs in place");
    // (A whole page, as a program's memory is mapped.)
    let mut memory = Flat(vec![0; 0x1000], 1, 0);
    let _ = memory.write_bytes(0x100, b"rundll32.exe otw-no-such-1218.dll,Entry\0");
    let (info, code) = (0x80, 0x40);
    assert_eq!(call(&ctx, &mut memory, "CreateProcessA", &[0, 0x100, 0, 0, 0, 0, 0, 0, 0, info]), 1);
    let after = crate::win32::tid::next_id();
    let (process, thread) = (memory.read_u32(info).unwrap(), memory.read_u32(info + 8).unwrap());
    let (pid, tid) = (memory.read_u32(info + 16).unwrap(), memory.read_u32(info + 20).unwrap());
    // Drawn from the system's ids, after the other process's: neither
    // is the other's, nor each other's.
    for id in [pid, tid] {
        assert!(other < id && id < after && id % 4 == 0, "{id:#x} drawn between {other:#x} and {after:#x}");
    }
    assert_ne!(pid, tid);
    // Its thread handle names that thread (#1220), which has ended with
    // it: OpenThread of the id finds nothing.
    let nt = |memory: &mut Flat, name: &str| crate::win32::nt::call(&ctx, memory, name, &[u64::from(thread)]).map(|o| o.value);
    assert_eq!(nt(&mut memory, "GetThreadId"), Some(tid));
    assert_eq!(nt(&mut memory, "GetProcessIdOfThread"), Some(pid));
    assert!(!crate::win32::tid::alive(tid));
    assert_eq!(call(&ctx, &mut memory, "OpenThread", &[0x0010_0000, 0, tid]), 0);
    // (GetProcessId's and CloseHandle's own parts, which `ipc` calls.)
    let got = crate::win32::ipc::call(&ctx, &mut memory, "GetProcessId", &[u64::from(process)]).map(|o| o.value);
    assert_eq!(got, Some(pid), "GetProcessId");
    // It has ended, with rundll32's code (no such DLL: 1).
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, "GetExitCodeProcess", &[process, code]), 1);
    assert_eq!(memory.read_u32(code), Some(1));
    // What a program does with the handles reaches no other process.
    call(&ctx, &mut memory, "TerminateProcess", &[process, 9]);
    call(&ctx, &mut memory, "SuspendThread", &[thread]);
    assert!(close(&ctx, thread) && close(&ctx, process), "CloseHandle");
    crate::win32::kobj::with(|k| {
        let alive = k.processes.get(&other).unwrap();
        assert!(alive.exit.is_none() && !alive.suspended && !alive.terminated);
        assert!(k.get(other, held).is_some(), "its handle stays");
        assert!(!k.processes.contains_key(&pid), "no process of the system has its id");
    });
    assert!(crate::win32::kobj::end(other, 0), "it had not ended");
    crate::win32::kobj::with(|k| k.close_all(other));
}
