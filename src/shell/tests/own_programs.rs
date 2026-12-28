//! OTW's own Notepad and Calculator (#2505) are listed as installed
//! programs are: by the launcher and in the Menu, on a drive as the
//! desktop first starts it (`prepare_drive`, then the first account) and
//! on one an older OTW made.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::launcher::model::Kind;

const PROGRAMS: &str = "ProgramData/Microsoft/Windows/Start Menu/Programs/Accessories";

/// What the desktop does at a start: the drive prepared, then the shell.
fn start(f: &mut Fixture) {
    crate::win32::security::store::end_session();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(f.root.join("C")));
    crate::win32::crt::prepare_drive();
    f.shell = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    f.shell.set_screen(1024, 700);
    with_accounts(f);
}

/// A drive with nothing on it yet, started, its first account made.
fn fresh(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    std::fs::remove_dir_all(f.root.join("C")).unwrap();
    std::fs::create_dir_all(f.root.join("C")).unwrap();
    start(&mut f);
    create_first(&mut f, "ada", "pw");
    assert!(!f.shell.login_shown(), "logged on");
    f
}

/// Open the launcher and type `text`: the first result.
fn launcher_first(f: &mut Fixture, text: &str) -> (Kind, String) {
    if !f.shell.launcher_open() {
        assert!(f.shell.key(Key::Char(' '), Mods { alt: true, ..Mods::default() }));
    }
    f.shell.launcher.open.as_mut().unwrap().set_query("");
    type_text(&mut f.shell, text);
    let entry = f.shell.launcher().unwrap().selected_entry().expect("a result");
    (entry.kind, entry.title.clone())
}

fn launcher_finds_both(f: &mut Fixture) {
    for (typed, name) in [("notep", "Notepad"), ("notepad", "Notepad"), ("calc", "Calculator"), ("calculator", "Calculator")] {
        assert_eq!(launcher_first(f, typed), (Kind::Program, name.to_string()), "{typed}");
    }
}

fn menu_lists_both(f: &mut Fixture) {
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "All programs");
    let labels = f.shell.grid_labels();
    for name in ["Calculator", "Notepad"] {
        assert_eq!(labels.iter().filter(|l| *l == name).count(), 1, "{name} once in {labels:?}");
    }
    press(&mut f.shell, Key::Logo);
}

#[test]
fn a_fresh_drives_launcher_and_menu_have_both_and_picking_one_starts_it() {
    let mut f = fresh("own-fresh");
    launcher_finds_both(&mut f);
    for (typed, file) in [("notep", "\\WINDOWS\\NOTEPAD.EXE"), ("calc", "\\WINDOWS\\CALC.EXE")] {
        launcher_first(&mut f, typed);
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.take_launch().unwrap().path, file, "{typed}");
    }
    menu_lists_both(&mut f);
    for (name, file) in [("Notepad", "\\WINDOWS\\NOTEPAD.EXE"), ("Calculator", "\\WINDOWS\\CALC.EXE")] {
        press(&mut f.shell, Key::Logo);
        click_item(&mut f.shell, "All programs");
        click_item(&mut f.shell, name);
        assert_eq!(f.shell.take_launch().unwrap().path, file, "{name}");
    }
    end_accounts();
}

#[test]
fn a_drive_an_older_otw_made_gains_them_at_start() {
    let mut f = fresh("own-older");
    // As an older OTW left it: the account, no shortcuts, no programs.
    std::fs::remove_dir_all(disk(&f, PROGRAMS)).unwrap();
    for file in ["WINDOWS/NOTEPAD.EXE", "WINDOWS/SYSTEM/notepad.exe", "WINDOWS/CALC.EXE", "WINDOWS/SYSTEM/calc.exe"] {
        std::fs::remove_file(disk(&f, file)).unwrap();
    }
    start(&mut f);
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown(), "logged on");
    launcher_finds_both(&mut f);
    press(&mut f.shell, Key::Escape);
    menu_lists_both(&mut f);
    end_accounts();
}

#[test]
fn the_drives_own_notepad_is_listed_and_a_changed_shortcut_stays() {
    let f = fresh("own-kept");
    std::fs::write(disk(&f, "WINDOWS/NOTEPAD.EXE"), b"MZ the drive's own").unwrap();
    std::fs::remove_file(disk(&f, &format!("{PROGRAMS}/Notepad.lnk"))).unwrap();
    std::fs::write(disk(&f, &format!("{PROGRAMS}/Calculator.lnk")), b"the user's").unwrap();
    crate::win32::crt::prepare_drive();
    let link = std::fs::read(disk(&f, &format!("{PROGRAMS}/Notepad.lnk"))).unwrap();
    assert_eq!(crate::win32::lnk::read(&link).unwrap().target, "C:\\WINDOWS\\NOTEPAD.EXE");
    assert_eq!(std::fs::read(disk(&f, &format!("{PROGRAMS}/Calculator.lnk"))).unwrap(), b"the user's");
    end_accounts();
}
