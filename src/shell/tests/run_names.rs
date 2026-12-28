//! What a bare name typed in the Run dialog starts (#2400): App Paths, then
//! the folders in Windows' order, then what the shell is itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const APP_PATHS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths";

fn program(f: &Fixture, path: &str) {
    let file = disk(f, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, b"MZ").unwrap();
}

/// The program Run starts for `typed` (its path on the drive), or the
/// title of the box it shows.
fn run_starts(f: &mut Fixture, typed: &str) -> String {
    run_dialog(f, typed, Mods::default());
    match f.shell.take_launch() {
        Some(launch) => launch.path,
        None => {
            let title = f.shell.dialog_title().unwrap_or("nothing").to_string();
            press(&mut f.shell, Key::Enter);
            title
        }
    }
}

#[test]
fn app_paths_come_first_the_users_then_the_machines_then_the_folders() {
    use crate::win32::registry;
    let mut f = fixture("run-names-order");
    for path in ["Mine/tool.exe", "All/tool.exe", "tool.exe", "WINDOWS/SYSTEM/tool.exe", "WINDOWS/tool.exe"] {
        program(&f, path);
    }
    let hkcu = f.shell.user_hkcu();
    let user = format!("{hkcu}\\{APP_PATHS}\\tool.exe");
    let machine = format!("HKEY_LOCAL_MACHINE\\{APP_PATHS}\\tool.exe");
    registry::set_string(&user, "", b"C:\\Mine\\tool.exe");
    registry::set_string(&machine, "", b"C:\\All\\tool.exe");
    assert_eq!(run_starts(&mut f, "tool"), "\\Mine\\tool.exe");
    registry::delete_key(&user);
    assert_eq!(run_starts(&mut f, "tool"), "\\All\\tool.exe");
    // A key whose program is gone: the folders.
    std::fs::remove_file(disk(&f, "All/tool.exe")).unwrap();
    for (found, file) in [("\\tool.exe", "tool.exe"), ("\\WINDOWS\\SYSTEM\\tool.exe", "WINDOWS/SYSTEM/tool.exe"), ("\\WINDOWS\\tool.exe", "WINDOWS/tool.exe")] {
        assert_eq!(run_starts(&mut f, "tool"), found);
        std::fs::remove_file(disk(&f, file)).unwrap();
    }
    assert_eq!(run_starts(&mut f, "tool"), "tool", "the error box");
}

/// The VM the issue was seen in: its drive had no NOTEPAD.EXE, and Firefox
/// copied to Program Files, not installed. Run says so, as Windows does;
/// with the file in the Windows folder, and the key the installer writes,
/// both start.
#[test]
fn notepad_and_firefox_start_when_the_file_and_the_key_are_there() {
    let mut f = fixture("run-names-vm");
    let _ = std::fs::remove_file(disk(&f, "WINDOWS/NOTEPAD.EXE"));
    program(&f, "Program Files/Mozilla Firefox/firefox.exe");
    assert_eq!(run_starts(&mut f, "notepad"), "notepad");
    assert_eq!(run_starts(&mut f, "firefox"), "firefox");
    program(&f, "WINDOWS/NOTEPAD.EXE");
    crate::win32::registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{APP_PATHS}\\firefox.exe"), "", b"C:\\Program Files\\Mozilla Firefox\\firefox.exe");
    assert_eq!(run_starts(&mut f, "notepad"), "\\WINDOWS\\NOTEPAD.EXE");
    assert_eq!(run_starts(&mut f, "firefox"), "\\Program Files\\Mozilla Firefox\\firefox.exe");
}

/// A key, or a path typed, on another drive is that drive's: the letter
/// was dropped, and drive C: looked in.
#[test]
fn a_program_on_another_drive_starts_from_there() {
    let mut f = fixture("run-names-drive");
    let other = f.root.join("D");
    std::fs::create_dir_all(other.join("Games")).unwrap();
    std::fs::write(other.join("Games/play.exe"), b"MZ").unwrap();
    crate::win32::crt::TEST_DRIVES.with(|d| *d.borrow_mut() = vec![(b'D', other, None)]);
    crate::win32::registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{APP_PATHS}\\play.exe"), "", b"D:\\Games\\play.exe");
    let from_key = run_starts(&mut f, "play");
    let typed = run_starts(&mut f, "D:\\Games\\play.exe");
    crate::win32::crt::TEST_DRIVES.with(|d| d.borrow_mut().clear());
    assert_eq!((from_key.as_str(), typed.as_str()), ("\\D:\\Games\\play.exe", "\\D:\\Games\\play.exe"));
}

#[test]
fn the_shells_own_programs_open_by_their_windows_names() {
    let mut f = fixture("run-names-own");
    run_dialog(&mut f, "taskmgr", Mods::default());
    assert!(f.shell.taskmgr.is_some() && f.shell.dialog.is_none());
    let hkcu = f.shell.user_hkcu();
    assert_eq!(run::history(&hkcu)[0], "taskmgr", "remembered");
    run_dialog(&mut f, "control", Mods::default());
    assert!(f.shell.settings.is_some() && f.shell.focus == Focus::Settings);
    run_dialog(&mut f, "explorer.exe", Mods::default());
    assert!(f.shell.foreground_explorer());
    let shown = |f: &Fixture| f.shell.explorer.as_ref().map(|e| (path_text(&e.path), e.selected.map(|i| e.entries[i].name.clone()))).unwrap();
    run_dialog(&mut f, "explorer C:\\WINDOWS", Mods::default());
    assert_eq!(shown(&f), ("\\WINDOWS".to_string(), None));
    std::fs::write(disk(&f, "My Documents/a b.txt"), b"x").unwrap();
    run_dialog(&mut f, "explorer /select,\"C:\\My Documents\\a b.txt\"", Mods::default());
    assert_eq!(shown(&f), ("\\My Documents".to_string(), Some("a b.txt".to_string())));
    // What is not there: the box that says so.
    run_dialog(&mut f, "explorer C:\\nowhere", Mods::default());
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("Cannot find the file")));
    press(&mut f.shell, Key::Enter);
    // A file of that name comes first.
    program(&f, "WINDOWS/taskmgr.exe");
    assert_eq!(run_starts(&mut f, "taskmgr"), "\\WINDOWS\\taskmgr.exe");
}

/// A `file:` URL in Run and after `explorer` is the program, document or
/// folder it names, as for ShellExecute (#2435, #2457): it was taken to a
/// program registered for `file`, of which there is none.
#[test]
fn a_file_url_opens_what_it_names() {
    let mut f = fixture("run-names-file-url");
    program(&f, "Tools/my tool.exe");
    std::fs::write(disk(&f, "My Documents/a b.txt"), b"x").unwrap();
    let launched = |f: &mut Fixture, typed: &str| {
        assert!(f.shell.runnable(typed), "{typed}");
        run_dialog(f, typed, Mods::default());
        let launch = f.shell.take_launch().unwrap_or_else(|| panic!("{typed}: {:?}", f.shell.dialog_title()));
        (launch.path, launch.arguments)
    };
    for typed in ["file:///C:/Tools/my%20tool.exe", "FILE:///c:/tools/MY TOOL.EXE", "\"file:///C:/Tools/my tool.exe\"", "file://C:\\Tools\\my%20tool.exe"] {
        assert_eq!(launched(&mut f, typed), ("\\Tools\\my tool.exe".into(), String::new()), "{typed}");
    }
    assert_eq!(launched(&mut f, "file:///C:/Tools/my%20tool.exe /a b").1, "/a b");
    let document = launched(&mut f, "file:///C:/My%20Documents/a%20b.txt");
    assert!(document.1.contains("C:\\My Documents\\a b.txt"), "{document:?}");
    assert_eq!(run::history(&f.shell.user_hkcu())[0], "file:///C:/My%20Documents/a%20b.txt", "remembered as it was typed");
    // Folders, of either; the document of `explorer URL`.
    let shown = |f: &Fixture| f.shell.explorer.as_ref().map(|e| (path_text(&e.path), e.selected.map(|i| e.entries[i].name.clone()))).unwrap();
    run_dialog(&mut f, "file:///C:/My%20Documents/", Mods::default());
    assert_eq!(shown(&f).0, "\\My Documents");
    run_dialog(&mut f, "explorer file:///C:/WINDOWS", Mods::default());
    assert_eq!(shown(&f), ("\\WINDOWS".to_string(), None));
    run_dialog(&mut f, "explorer /select,file:///C:/My%20Documents/a%20b.txt", Mods::default());
    assert_eq!(shown(&f), ("\\My Documents".to_string(), Some("a b.txt".to_string())));
    run_dialog(&mut f, "explorer file:///C:/My%20Documents/a%20b.txt", Mods::default());
    assert_eq!(f.shell.take_launch().map(|l| (l.path, l.arguments)), Some(document));
    // What is not there, or is named in a way ShellExecute does not take:
    // the box that says so, not the Open with picker.
    for typed in ["file:///C:/nowhere.txt", "file:///C:/WINDOWS/../WINDOWS", "file://server/share/a.txt", "explorer file:///C:/nowhere"] {
        run_dialog(&mut f, typed, Mods::default());
        assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("Cannot find the file")), "{typed}: {:?}", f.shell.dialog_title());
        press(&mut f.shell, Key::Enter);
    }
    assert!(!f.shell.runnable("file:///C:/nowhere.txt"));
}

/// A program's ShellExecute of one of them reaches the shell the same way.
#[test]
fn a_programs_request_for_task_manager_opens_it() {
    use crate::win32::explorer::{ask, Request};
    let mut f = fixture("run-names-ask");
    crate::win32::prompt::attach_host();
    assert!(ask(Request::Program { name: "taskmgr", arguments: String::new() }));
    f.shell.poll_prompts();
    assert!(f.shell.taskmgr.is_some());
    assert!(ask(Request::Program { name: "explorer", arguments: "C:\\WINDOWS".into() }));
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer.as_ref().map(|e| path_text(&e.path)), Some("\\WINDOWS".to_string()));
}
