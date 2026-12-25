//! WaitForInputIdle as Windows answers it (scripts/windows-oracle/
//! idle1786.c, run 51817081048, Windows Server 2025;
//! testdata/idle1786-windows.txt), #1786.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const MEASURED: &str = include_str!("../testdata/idle1786-windows.txt");
/// The probe's mark for a last error the call left alone.
const LEFT_ALONE: u32 = 99999;

/// What OTW knows of each measured case's process at the call (`first`)
/// and later while the call waits (`later`), as the probe's child did.
fn case(tag: &str) -> (Option<Target>, Option<Target>) {
    let gui = |idle, ended| Some(Target { gui: Some(true), idle, ended });
    let console = Some(Target { gui: Some(false), ..Target::default() });
    match tag {
        // A console program's process (the probe's own copy, and itself).
        "con-gui1500-inf" | "con-exit-t1000" | "self-nowindow-t0" | "self-window-t0" => (console, console),
        // It waits in GetMessage, MsgWaitForMultipleObjects, or looks with
        // PeekMessage, after a while; or made a window and spun first.
        "gui1500-inf" | "gui1500-again" | "busy1500-inf" | "peek1500-t5000" | "msgwait1500-t5000" | "resumed-t5000" => (gui(false, false), gui(true, false)),
        // Looking at once.
        "gui0-t5000" => (gui(true, false), gui(true, false)),
        // Not within the time: still asleep, never calling USER, suspended.
        "gui3000-t500" | "none1500-t1000" | "none0-t2000" | "suspended-t1000" => (gui(false, false), gui(false, false)),
        // It ended while the call waited.
        "exit-inf" => (gui(false, false), gui(false, true)),
        // It had ended before (the second wait on the same child too).
        "ended-t1000" | "gui1500-again2" => (gui(true, true), gui(true, true)),
        // NULL, a bad value, a thread's handle.
        "null-t0" | "bad-t0" | "thread-handle-t1000" => (None, None),
        _ => panic!("a case the test does not know: {tag}"),
    }
}

/// The call's answer for those two looks: (return value, last error,
/// whether it returned at the first look).
fn answer(first: Option<Target>, later: Option<Target>) -> (u32, u32, bool) {
    if let Some((value, error)) = first_answer(look(first)) {
        return (value, error.unwrap_or(LEFT_ALONE), true);
    }
    match later_answer(look(later)) {
        Some(value) => (value, LEFT_ALONE, false),
        None => (WAIT_TIMEOUT, LEFT_ALONE, false),
    }
}

#[test]
fn wait_for_input_idle_answers_each_measured_case_as_windows_does() {
    let mut cases = 0;
    for line in MEASURED.lines() {
        // `TAG ret=R err=E took=T child=C`
        let tag = line.split_whitespace().next().unwrap();
        let field = |name: &str| line.split_whitespace().find_map(|f| f.strip_prefix(name)).unwrap();
        let ret = field("ret=").parse::<i64>().unwrap() as u32;
        let err = field("err=").parse::<u32>().unwrap();
        let (first, later) = case(tag);
        let (value, error, first_look) = answer(first, later);
        assert_eq!((value, error), (ret, err), "{tag}");
        // What took a second or more on Windows waited here too.
        if !matches!(field("took="), "<0.3s") {
            assert!(!first_look, "{tag}: Windows waited");
        }
        cases += 1;
    }
    assert_eq!(cases, 21);
}

#[test]
fn a_programs_headers_say_whether_it_is_a_gui_one() {
    let program = |subsystem: u16, magic: u16| {
        let mut bytes = vec![0u8; 0x200];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x98..0x9A].copy_from_slice(&magic.to_le_bytes());
        bytes[0x98 + 68..0x98 + 70].copy_from_slice(&subsystem.to_le_bytes());
        bytes
    };
    // PE32 and PE32+ keep it at the same place.
    for magic in [0x10B, 0x20B] {
        assert_eq!(headers_say_gui(&program(2, magic)), Some(true));
        assert_eq!(headers_say_gui(&program(3, magic)), Some(false));
        assert_eq!(headers_say_gui(&program(1, magic)), None, "a native program");
    }
    assert_eq!(headers_say_gui(b"MZ"), None, "cut short");
    assert_eq!(headers_say_gui(b"#!/bin/sh"), None);
}

/// Through USER32's import: a GUI child that has not looked for input yet
/// keeps the call waiting (WAIT_TIMEOUT with no time); once its thread
/// waited for a message, 0; a console child's process is no GUI process;
/// one that ended, WAIT_FAILED with the last error left alone.
#[test]
fn wait_for_input_idle_waits_for_a_gui_child_to_look_for_input() {
    use crate::win32::nt6::testing::{call32, x86};
    let (parent, mut memory) = x86();
    let [parent_pid, child_pid, console_pid] = [(); 3].map(|()| crate::win32::kobj::with(|k| k.new_pid(0, false)));
    parent.shared.borrow_mut().pid = parent_pid;
    crate::win32::kobj::with(|k| {
        k.processes.get_mut(&child_pid).unwrap().gui = Some(true);
        k.processes.get_mut(&console_pid).unwrap().gui = Some(false);
    });
    let child = crate::win32::sync::open_process(&parent, child_pid);
    let console = crate::win32::sync::open_process(&parent, console_pid);
    let idle = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u32| {
        parent.shared.borrow_mut().last_error = LEFT_ALONE;
        let value = call32(&parent, memory, "USER32.dll", "WaitForInputIdle", &[handle, 0]) as u32;
        (value, parent.shared.borrow().last_error)
    };
    assert_eq!(idle(&mut memory, child), (WAIT_TIMEOUT, LEFT_ALONE), "it has not looked yet");
    // Its thread waits in GetMessage.
    let child_ctx = ApiContext::default();
    child_ctx.shared.borrow_mut().pid = child_pid;
    crate::win32::procs::waits(&child_ctx, crate::win32::tid::next_id());
    assert_eq!(idle(&mut memory, child), (0, LEFT_ALONE));
    assert_eq!(idle(&mut memory, console), (WAIT_FAILED, ERROR_NOT_GUI_PROCESS));
    assert_eq!(idle(&mut memory, 0), (WAIT_FAILED, ERROR_INVALID_HANDLE));
    crate::win32::kobj::with(|k| k.end(child_pid, 0));
    assert_eq!(idle(&mut memory, child), (WAIT_FAILED, LEFT_ALONE), "it had ended");
    // A process OTW knows no program of (one the desktop started): at once.
    let unknown = crate::win32::sync::open_process(&parent, parent_pid);
    assert_eq!(idle(&mut memory, unknown), (0, LEFT_ALONE));
    crate::win32::procs::forget(child_pid);
}
