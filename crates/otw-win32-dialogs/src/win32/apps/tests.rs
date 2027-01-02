//! OTW's own programs on the drive: their files, the names that start
//! them, and the file types Notepad opens.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::PeImage;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{assoc, registry};

const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
const CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";

/// A process with the built-in window procedures, a screen, and a drive
/// C: of the test's own with OTW's programs installed.
pub(super) fn context(name: &str) -> (ApiContext, Sparse, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive(name);
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    // (A process of its own: the programs keep their windows by process.)
    ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
    std::fs::create_dir_all(drive.join("WINDOWS/SYSTEM")).unwrap();
    install(&drive.join(""));
    ui::SCRIPT.with(|script| *script.borrow_mut() = Default::default());
    (ctx, Sparse::new(4), drive)
}

/// The function a program file starts: its one import.
fn entry_of(bytes: Vec<u8>) -> String {
    let image = PeImage::parse(bytes).expect("a program file");
    assert_eq!(image.imports.len(), 1);
    assert!(image.imports[0].dll.eq_ignore_ascii_case("KERNEL32.dll"));
    image.imports[0].names[0].as_str().unwrap().to_string()
}

#[test]
fn the_programs_are_program_files_where_windows_has_them() {
    let (_ctx, _memory, drive) = context("apps-files");
    for (file, function) in [
        ("WINDOWS/NOTEPAD.EXE", "OTW_Notepad"),
        ("WINDOWS/SYSTEM/notepad.exe", "OTW_Notepad"),
        ("WINDOWS/system32/notepad.exe", "OTW_Notepad"),
        ("WINDOWS/SysWOW64/notepad.exe", "OTW_Notepad"),
        ("WINDOWS/SYSTEM/calc.exe", "OTW_Calc"),
        ("WINDOWS/system32/calc.exe", "OTW_Calc"),
        ("WINDOWS/CALC.EXE", "OTW_Calc"),
        ("WINDOWS/SysWOW64/calc.exe", "OTW_Calc"),
    ] {
        let bytes = std::fs::read(drive.join(file)).unwrap_or_else(|_| panic!("{file} is there"));
        assert_eq!(entry_of(bytes.clone()), function, "{file}");
        // A program for windows, not a console.
        assert_eq!(crate::win32::procs::input_idle::program_is_gui(format!("C:\\{}", file.replace('/', "\\")).as_bytes()), Some(true), "{file}");
        assert!(arg_count(function).is_some());
    }
    // SysWOW64's is a 32-bit program for Windows NT (under WOW64).
    let wow = PeImage::parse(std::fs::read(drive.join("WINDOWS/SysWOW64/notepad.exe")).unwrap()).unwrap();
    assert!(crate::win32::unicode::needs_nt(&wow));
}

#[test]
fn a_program_of_that_name_already_on_the_drive_stays() {
    let drive = crate::win32::crt::TestDir::drive("apps-kept");
    std::fs::create_dir_all(drive.join("WINDOWS/SYSTEM")).unwrap();
    std::fs::write(drive.join("WINDOWS/NOTEPAD.EXE"), b"MZ another Notepad").unwrap();
    registry::set_string(&format!("{CLASSES}\\.md"), "", b"markdown_file");
    registry::set_string(&format!("{CLASSES}\\txtfile\\shell\\open\\command"), "", b"C:\\EDIT.EXE %1");
    install(&drive.join(""));
    install(&drive.join(""));
    assert_eq!(std::fs::read(drive.join("WINDOWS/NOTEPAD.EXE")).unwrap(), b"MZ another Notepad");
    // Nor is OTW's put where a name finds it before the drive's own.
    for file in ["WINDOWS/SYSTEM/notepad.exe", "WINDOWS/system32/notepad.exe", "WINDOWS/SysWOW64/notepad.exe"] {
        assert!(!drive.join(file).exists(), "{file}");
    }
    assert!(drive.join("WINDOWS/SYSTEM/calc.exe").exists(), "the drive has no calculator: OTW's");
    assert_eq!(assoc::default_handler(".md", HKCU).map(|h| h.prog_id), None, "its class has no program: nothing opens it");
    assert_eq!(assoc::default_handler(".txt", HKCU).unwrap().program(), "C:\\EDIT.EXE");
    // (.ini's class was not there: Notepad's.)
    assert_eq!(assoc::default_handler(".ini", HKCU).unwrap().program(), "C:\\WINDOWS\\NOTEPAD.EXE");
}

#[test]
fn notepad_opens_text_files_when_nothing_else_is_registered() {
    let (_ctx, _memory, _drive) = context("apps-types");
    for (extension, class) in [(".txt", "txtfile"), (".log", "txtfile"), (".ini", "inifile"), (".cfg", "txtfile"), (".md", "txtfile")] {
        let handler = assoc::default_handler(extension, HKCU).unwrap_or_else(|| panic!("{extension} opens"));
        assert_eq!((handler.prog_id.as_str(), handler.program().as_str(), handler.name.as_str()), (class, "C:\\WINDOWS\\NOTEPAD.EXE", "Notepad"), "{extension}");
        let file = format!("C:\\My Documents\\a b{extension}");
        assert_eq!(assoc::open_command(&file, "open", "", HKCU).unwrap(), ("C:\\WINDOWS\\NOTEPAD.EXE".to_string(), format!("\"{file}\"")), "{extension}");
        assert_eq!(assoc::open_command(&file, "print", "", HKCU).unwrap(), ("C:\\WINDOWS\\NOTEPAD.EXE".to_string(), format!("/p \"{file}\"")), "{extension}");
    }
    // Each kind Windows also names in `shfileinfo::WINDOWS_KINDS` keeps
    // Windows' exact type name once `apps::install` has registered its
    // class (`inifile` is "Configuration settings", #3015, #3072).
    for &(extension, windows_name, _) in crate::win32::shfileinfo::WINDOWS_KINDS {
        let got = crate::win32::shfileinfo::kind_of(&format!("C:\\x{extension}"), false, HKCU);
        assert_eq!(got.name, windows_name, "{extension}");
    }
    // Another program registered for .txt takes it from then on.
    registry::set_string(&format!("{CLASSES}\\.txt"), "", b"Other_file");
    registry::set_string(&format!("{CLASSES}\\Other_file\\shell\\open\\command"), "", b"\"C:\\Other\\other.exe\" \"%1\"");
    assert_eq!(assoc::default_handler(".txt", HKCU).unwrap().program(), "C:\\Other\\other.exe");
}

#[test]
fn every_name_people_use_finds_the_program() {
    let (ctx, _memory, drive) = context("apps-names");
    let is_file = |guest: &str| crate::win32::crt::host_path(guest.as_bytes()).is_some_and(|host| host.is_file());
    // Run and ShellExecute's folders, in their order.
    let dirs: Vec<String> = assoc::search_order("C:\\", &["C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSTEM"], "C:\\WINDOWS;C:\\WINDOWS\\COMMAND");
    for (name, leaf) in [("notepad", "notepad.exe"), ("notepad.exe", "notepad.exe"), ("NOTEPAD.EXE", "notepad.exe"), ("Notepad", "notepad.exe"), ("calc", "calc.exe"), ("calc.exe", "calc.exe"), ("CALC", "calc.exe")] {
        let found = assoc::find_program(name, &dirs, Some(HKCU), &is_file).unwrap_or_else(|| panic!("{name} is found"));
        assert!(found.program.to_ascii_lowercase().ends_with(leaf), "{name}: {}", found.program);
        assert!(is_file(&found.program), "{name}: {}", found.program);
    }
    // The whole paths programs and installers write.
    // (For a 32-bit program for Windows NT System32 is SysWOW64.)
    for (x64, needs_nt) in [(true, true), (false, true), (false, false)] {
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().needs_nt = needs_nt;
        for path in ["C:\\Windows\\System32\\notepad.exe", "C:\\Windows\\notepad.exe", "c:\\windows\\system32\\NOTEPAD.EXE", "C:\\Windows\\System32\\calc.exe"] {
            let host = crate::win32::crt::host_path_in(&ctx, path.as_bytes()).unwrap_or_else(|| panic!("{path} resolves"));
            assert!(host.is_file(), "{path} for a {} program", if x64 { "64-bit" } else { "32-bit" });
        }
    }
    ctx.shared.borrow_mut().x64 = false;
    ctx.shared.borrow_mut().needs_nt = false;
    // CreateProcess reads it as a program it can start.
    assert_eq!(crate::win32::spawn::image_is64(b"C:\\WINDOWS\\NOTEPAD.EXE"), Ok(false));
    // ShellExecute of the bare name is the program's file.
    let (program, _) = assoc::for_shell_execute(&ctx, b"open", b"notepad", b"C:\\a.txt", b"");
    assert!(String::from_utf8_lossy(&program).to_ascii_lowercase().ends_with("notepad.exe"), "{}", String::from_utf8_lossy(&program));
    assert!(is_file(&String::from_utf8_lossy(&program)));
    // ShellExecute of a text file is Notepad with the file.
    std::fs::write(drive.join("a.txt"), b"x").unwrap();
    let (program, arguments) = assoc::for_shell_execute(&ctx, b"open", b"C:\\a.txt", b"", b"");
    assert_eq!((String::from_utf8_lossy(&program).as_ref(), String::from_utf8_lossy(&arguments).as_ref()), ("C:\\WINDOWS\\NOTEPAD.EXE", "\"C:\\a.txt\""));
}
