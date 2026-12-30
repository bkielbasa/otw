//! #3036: the "not responding" question goes by itself once the program
//! answers again, and the keyboard goes back to it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::procs;

/// A program one hold of whose lock keeps it from the desktop (#563).
fn busy(name: &str) -> u32 {
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let windows = vec![procs::Window { hwnd: 0x30_0002 + pid, thread: 1, title: format!("{name} - window"), visible: true }];
    procs::put(procs::Info { pid, path: format!("C:\\{name}"), threads: vec![1], windows, ..Default::default() });
    keeps(pid, true);
    pid
}

fn keeps(pid: u32, lock: bool) {
    procs::heartbeat_of(pid).unwrap().set_kept(lock.then(procs::now));
}

#[test]
fn the_question_goes_when_the_program_answers_and_the_keyboard_goes_back() {
    let mut f = fixture("hung-answers");
    f.shell.focus_program();
    let pid = busy("BUSY.EXE");
    assert!(f.shell.close_not_responding(pid), "Alt+F4 asks");
    f.shell.tick();
    assert!(f.shell.dialog_title().is_some() && f.shell.dialog_over_program(), "still busy");
    keeps(pid, false);
    assert!(f.shell.tick(), "the screen changes");
    assert!(f.shell.dialog_title().is_none());
    assert!(!f.shell.wants_keyboard() && !f.shell.has_focus());
    assert!(f.shell.take_hand_on());
    // Nothing was chosen for the user: not ended, not waited for.
    assert!(f.shell.waited.is_empty());
    assert_eq!(crate::win32::kobj::exit_code(pid), None);
    procs::terminate(pid, 0);
}

#[test]
fn a_question_about_a_program_that_ended_goes_too() {
    let mut f = fixture("hung-ends");
    let pid = busy("GONE.EXE");
    f.shell.program_not_responding(pid);
    assert!(f.shell.dialog_title().is_some());
    procs::forget(pid);
    f.shell.tick();
    assert!(f.shell.dialog_title().is_none());
}

#[test]
fn a_question_under_the_menu_goes_too() {
    let mut f = fixture("hung-under-menu");
    let pid = busy("UNDER.EXE");
    f.shell.program_not_responding(pid);
    f.shell.key(Key::Logo, Mods::default());
    assert!(f.shell.menu_over_dialog());
    keeps(pid, false);
    f.shell.tick();
    assert!(f.shell.dialogs_under_titles().is_empty());
    f.shell.key(Key::Escape, Mods::default());
    assert!(f.shell.dialog_title().is_none(), "it does not come back");
    procs::terminate(pid, 0);
}
