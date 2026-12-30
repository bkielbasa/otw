//! The windows the end of a session asks, as RmShutdown asked the windows of
//! `muse3054 windows` on Windows Server 2025 (scripts/windows-oracle/
//! muse3054.c, run 52763099750: every kind of window on two threads, each
//! writing down what it got), and what a window that went counts as (#3054).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::asked::{answer, of_process, of_top_levels, Kind};
use super::*;
use crate::win32::kobj::{Kernel, TopLevel};
use crate::win32::user::{HWND_MESSAGE, WS_CHILD};
use crate::win32::xmsg::Reply;
use crate::win32::GuestWindow;

const WS_POPUP: u32 = 0x8000_0000;
const WS_DISABLED: u32 = 0x0800_0000;
const WS_VISIBLE: u32 = 0x1000_0000;

/// The kinds of windows the probe made, and whether Windows asked each.
const KINDS: [(&str, bool); 7] = [("shown", true), ("hidden", true), ("disabled", true), ("owned", false), ("message-only", false), ("ime", false), ("child", false)];

/// A window of kind `what` as its process keeps it; `main` is the shown
/// window (the owner and the parent of the others).
fn window(hwnd: u32, what: &str, main: u32) -> GuestWindow {
    let base = GuestWindow { hwnd, class: "Probe".into(), style: WS_VISIBLE, visible: true, ..Default::default() };
    match what {
        "shown" => base,
        "hidden" => GuestWindow { style: 0, visible: false, ..base },
        "disabled" => GuestWindow { style: WS_VISIBLE | WS_DISABLED, ..base },
        "owned" => GuestWindow { style: WS_VISIBLE | WS_POPUP, owner: main, ..base },
        "message-only" => GuestWindow { style: 0, visible: false, parent: HWND_MESSAGE, ..base },
        // (`user/ime.rs`: hidden, disabled, owned by the thread's first window.)
        "ime" => GuestWindow { class: "IME".into(), style: 0x8C00_0000, visible: false, owner: main, ..base },
        "child" => GuestWindow { style: WS_VISIBLE | WS_CHILD, parent: main, ..base },
        other => panic!("{other}"),
    }
}

/// The same window as the other processes know it (`user/create.rs`; a
/// child is not among those).
fn top_level(w: &GuestWindow, pid: u32) -> Option<TopLevel> {
    let message_only = w.parent == HWND_MESSAGE;
    (w.style & WS_CHILD == 0).then(|| TopLevel { hwnd: w.hwnd, pid, class: w.class.clone(), title: String::new(), message_only, owned: w.owner != 0 && !message_only })
}

/// One window of each kind, the oldest first (0x100 is the shown one).
fn every_kind() -> Vec<GuestWindow> {
    KINDS.iter().enumerate().map(|(i, &(what, _))| window(0x100 + i as u32, what, 0x100)).collect()
}

#[test]
fn only_top_level_windows_that_no_window_owns_are_asked() {
    for (w, &(what, asked)) in every_kind().iter().zip(&KINDS) {
        assert_eq!(Kind::from(w).asked(), asked, "{what}, as its process keeps it");
        if let Some(top) = top_level(w, 1) {
            assert_eq!(Kind::from(&top).asked(), asked, "{what}, as the other processes know it");
        }
    }
}

#[test]
fn hidden_and_disabled_windows_are_asked_the_newest_first() {
    let windows = every_kind();
    assert_eq!(of_process(&windows), [0x102, 0x101, 0x100]);
}

#[test]
fn the_desktop_and_the_restart_manager_ask_the_same_windows() {
    let windows = every_kind();
    let mut k = Kernel::default();
    for top in windows.iter().filter_map(|w| top_level(w, 1)) {
        k.add_top_level(top);
    }
    // (Another process's window is not this one's.)
    k.add_top_level(TopLevel { hwnd: 0x200, pid: 2, class: "Probe".into(), ..Default::default() });
    assert_eq!(k.top_levels_of(1), of_process(&windows));
    assert_eq!(k.top_levels_of(2), [0x200]);
    let tops: Vec<TopLevel> = windows.iter().filter_map(|w| top_level(w, 1)).collect();
    assert_eq!(of_top_levels(tops.iter()), of_process(&windows));
}

/// What RmShutdown sent the probe's windows, as kept.
const SENT: &str = include_str!("../testdata/muse3054-kinds-windows.txt");

/// The probe's windows by their titles, the topmost first, as EnumWindows
/// listed them before RmShutdown.
const PROBE: [(&str, &str); 8] = [
    ("thread 2 hidden", "hidden"),
    ("disabled", "disabled"),
    ("hidden", "hidden"),
    ("owned hidden", "owned"),
    ("owned visible", "owned"),
    ("visible", "shown"),
    ("Default IME", "ime"),
    ("message-only", "message-only"),
];

/// The titles of the windows Windows sent `message` to, in its order.
fn sent(message: &str) -> Vec<&'static str> {
    SENT.lines().filter(|l| !l.starts_with('#')).filter(|l| l.split(' ').next() == Some(message)).filter_map(|l| l.split('"').nth(1)).collect()
}

#[test]
fn the_probe_s_windows_are_asked_as_windows_asked_them() {
    // (A process keeps its windows the topmost last.)
    let windows: Vec<GuestWindow> = PROBE.iter().rev().enumerate().map(|(i, &(title, what))| GuestWindow { title: title.into(), ..window(0x10 + i as u32, what, 0x12) }).collect();
    let titles = |asked: Vec<u32>| -> Vec<&str> { asked.iter().map(|hwnd| windows.iter().find(|w| w.hwnd == *hwnd).unwrap().title.as_str()).collect() };
    let asked = titles(of_process(&windows));
    assert_eq!(asked, ["thread 2 hidden", "disabled", "hidden", "visible"]);
    assert_eq!(asked, sent("0011"), "WM_QUERYENDSESSION");
    assert_eq!(asked, sent("0016"), "WM_ENDSESSION");
    let tops: Vec<TopLevel> = windows.iter().filter_map(|w| top_level(w, 1)).collect();
    assert_eq!(titles(of_top_levels(tops.iter())), sent("0011"), "the Restart Manager's list");
}

/// MuseScore Studio 4.7.8 with its first start's box open had 21 windows
/// without WS_CHILD, which OTW all asked; Windows asked 6. The like in
/// small: a main window, a box it owns, a tool tip it owns, and the
/// message-only windows of its threads.
#[test]
fn a_program_s_boxes_and_message_only_windows_are_left_alone() {
    let windows = vec![
        window(0x10, "shown", 0),
        window(0x11, "message-only", 0),
        window(0x12, "hidden", 0),
        window(0x13, "owned", 0x10),
        window(0x14, "message-only", 0),
        window(0x15, "owned", 0x13),
        window(0x16, "ime", 0x10),
    ];
    assert_eq!(of_process(&windows), [0x12, 0x10]);
}

/// A window with HWND_MESSAGE as its owner is message-only as well
/// (`user/dispatch.rs`), not an owned one, and is not asked either way.
#[test]
fn a_window_under_hwnd_message_is_message_only() {
    let w = GuestWindow { hwnd: 0x10, owner: HWND_MESSAGE, ..Default::default() };
    assert_eq!(Kind::from(&w), Kind { message_only: true, ..Kind::default() });
    assert!(!Kind::from(&w).asked());
}

#[test]
fn a_window_that_went_before_it_answered_has_not_said_no() {
    assert_eq!(answer(&Reply { gone: true, ..Reply::default() }), 1);
    assert_eq!(answer(&Reply { result: 0, ..Reply::default() }), 0, "a window that is there and says no refuses");
    assert_eq!(answer(&Reply { result: 1, ..Reply::default() }), 1);
}

/// The messages of two pretend programs: `gone` are the windows destroyed
/// before their turn; the rest answer 1.
#[derive(Default)]
struct Closes {
    replies: Vec<Reply>,
    gone: Vec<u32>,
    sent: Vec<(u32, u32, u32)>,
}

impl Messenger for Closes {
    fn send(&mut self, _pid: u32, hwnd: u32, message: u32, wparam: u32, _lparam: u32) -> u64 {
        self.sent.push((hwnd, message, wparam));
        let gone = self.gone.contains(&hwnd);
        self.replies.push(Reply { gone, result: u32::from(!gone && message == WM_QUERYENDSESSION), ..Reply::default() });
        self.replies.len() as u64 - 1
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        // As the desktop takes a reply.
        self.replies.get(id as usize).map(answer)
    }
    fn alive(&mut self, _pid: u32) -> bool {
        true
    }
    fn now_ms(&mut self) -> u64 {
        0
    }
}

/// LibreOffice handles WM_QUERYENDSESSION once: the first window asked
/// closes every document window (Desktop::terminate) and answers 1; the
/// others are gone when their turn comes. The session ends; before #3054
/// the program was listed as one that refused.
#[test]
fn a_program_that_closes_its_other_windows_as_it_agrees_does_not_refuse() {
    let mut m = Closes { gone: vec![0x11, 0x12], ..Closes::default() };
    let programs = vec![Program { pid: 1, name: "soffice.bin".into(), windows: vec![0x10, 0x11, 0x12] }];
    let mut end = EndSession::start(programs, false, false, false, &mut m);
    assert_eq!(end.step(&mut m), Progress::Ending);
    assert!(m.sent.contains(&(0x10, WM_ENDSESSION, 1)));
}
