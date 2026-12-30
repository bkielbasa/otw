//! Tests of the shell's switch owed to a program whose lock was busy
//! (#3027).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::Owed;
use crate::win32::foreground::Foreground;

const PID: u32 = 0x40;
const MAIN: u32 = 0x10;

fn foreground(pid: u32, hwnd: u32) -> Foreground {
    Foreground { pid, hwnd, ..Default::default() }
}

#[test]
fn a_switch_to_a_busy_program_waits_for_its_lock() {
    let owed = Owed::default();
    assert!(!owed.any() && !owed.switch_waits());
    assert_eq!(owed.take_switch(PID, foreground(PID, 0)), None, "none owed");
    owed.switch_to(MAIN);
    assert!(owed.any() && owed.switch_waits(), "the desktop looks again for it");
    // (The busy switch left the foreground with the process, no window.)
    assert_eq!(owed.take_switch(PID, foreground(PID, 0)), Some(MAIN));
    assert!(!owed.any(), "once");
    assert_eq!(owed.take_switch(PID, foreground(PID, 0)), None);
}

#[test]
fn no_window_named_is_owed_too_and_the_last_choice_counts() {
    let owed = Owed::default();
    owed.switch_to(MAIN);
    owed.switch_to(0);
    assert_eq!(owed.take_switch(PID, foreground(PID, 0)), Some(0));
    owed.switch_to(0);
    owed.switch_to(MAIN);
    assert_eq!(owed.take_switch(PID, foreground(PID, 0)), Some(MAIN));
}

#[test]
fn the_user_gone_on_meanwhile_gets_no_late_switch() {
    // Another program, the shell (no process), or a window of its own
    // that took the foreground since.
    for fg in [foreground(0x50, 0x10), foreground(0x50, 0), foreground(0, 0), foreground(PID, 0x20)] {
        let owed = Owed::default();
        owed.switch_to(MAIN);
        assert_eq!(owed.take_switch(PID, fg), None, "{fg:?}");
        assert!(!owed.any(), "{fg:?}: dropped, not kept for later");
    }
}

#[test]
fn a_switch_carried_out_at_once_cancels_the_one_owed() {
    // Busy at the first click, free at the second.
    let owed = Owed::default();
    owed.switch_to(MAIN);
    owed.switch_done();
    assert!(!owed.any());
    assert_eq!(owed.take_switch(PID, foreground(PID, 0)), None);
}
