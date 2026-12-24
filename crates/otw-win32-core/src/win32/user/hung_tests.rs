//! #2005: which looks for messages keep a thread's windows answering
//! (IsHungAppWindow FALSE), as Windows answered (hung2005.c, runs
//! 51665993361 and 51666617823, Server 2025, x64 and x86 alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::user::windowpos_tests::Program;
use crate::win32::{GuestMessage, GuestWindow};

const ORACLE: &str = include_str!("../testdata/hung2005-windows.txt");

const WM_APP: u32 = 0x8000;
const PM_QS_INPUT: u32 = 0x0407 << 16;
const PM_QS_POSTMESSAGE: u32 = 0x0098 << 16;
const PM_QS_SENDMESSAGE: u32 = 0x0040 << 16;

/// Whether Windows took the window for not responding in case `name`.
fn windows_hung(name: &str) -> bool {
    let line = ORACLE.lines().find(|l| l.split_whitespace().next() == Some(name)).unwrap_or_else(|| panic!("{name} in the oracle"));
    !line.contains("hung=never")
}

/// The probe's PeekMessage cases: (case, window filter, range, flags).
const PEEKS: [(&str, u32, u32, u32, u32); 9] = [
    ("peek-noremove", 0, 0, 0, 0),
    ("peek-noremove-posted", 0, 0, 0, 0),
    ("peek-remove", 0, 0, 0, 1),
    ("peek-hwnd", 0x10, 0, 0, 0),
    ("peek-input-kind", 0, 0, 0, 1 | PM_QS_INPUT),
    ("peek-filter", 0, WM_APP + 5, WM_APP + 5, 1),
    ("peek-filter-empty", 0, WM_APP + 5, WM_APP + 5, 1),
    ("peek-filter-match", 0, WM_APP, WM_APP, 0),
    ("peek-posted-kind", 0, 0, 0, 1 | PM_QS_POSTMESSAGE),
];

#[test]
fn a_peek_answers_without_a_range_and_with_input_among_its_kinds() {
    for (name, hwnd, min, max, flags) in PEEKS {
        let answers = look_answers(MessageFilter { hwnd, min, max }, peek_kinds(flags));
        assert_eq!(answers, !windows_hung(name), "{name}");
    }
    assert!(windows_hung("peek-sent"));
    assert!(!look_answers(MessageFilter::default(), peek_kinds(1 | PM_QS_SENDMESSAGE)));
    // What else the probe saw: a thread doing these does not answer after
    // 5 s (none of them looks for messages in OTW either), and one
    // waiting for a message does.
    for name in ["busy", "busy-posted", "sleep", "wait", "getqueuestatus", "sending", "msgwait-posted", "busy-input"] {
        assert!(windows_hung(name), "{name}");
    }
    for name in ["msgwait", "waitmessage", "peek-once"] {
        assert!(!windows_hung(name), "{name}");
    }
    assert!(ORACLE.contains("hung=from-step-10 "), "after 5.0 to 5.5 s");
}

fn one_window() -> (ApiContext, Program) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, class: "Main".into(), visible: true, width: 300, height: 200, ..Default::default() });
    (ctx, Program::default())
}

/// A filtered PeekMessage leaves the thread's heartbeat as it was (a
/// thread that only peeks for WM_APP is not responding after 5 s), an
/// unfiltered one, PM_NOREMOVE and all, notes it looked.
#[test]
fn only_a_look_that_counts_on_windows_beats_the_heart() {
    let (ctx, mut program) = one_window();
    let thread = program.current_thread();
    let beat = ctx.shared.borrow().procs.heartbeat.clone();
    ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage { hwnd: 0x10, message: WM_APP, wparam: 0, lparam: 0 });
    let got = fetch_filtered(&ctx, &mut program, MessageFilter { hwnd: 0, min: WM_APP, max: WM_APP }, QS_ALL_KINDS, false, false);
    assert_eq!(got.map(|m| m.message), Some(WM_APP), "the message is there to be seen");
    assert_eq!(beat.pump(thread), None, "a look with a range does not count");
    fetch_filtered(&ctx, &mut program, MessageFilter::default(), peek_kinds(PM_QS_POSTMESSAGE), false, false);
    assert_eq!(beat.pump(thread), None, "nor one for posted messages alone");
    fetch_filtered(&ctx, &mut program, MessageFilter::default(), QS_ALL_KINDS, false, false);
    assert!(beat.pump(thread).is_some_and(|p| !p.waiting), "PM_NOREMOVE without a range counts");
}
