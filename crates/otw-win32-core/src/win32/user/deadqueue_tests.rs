//! Tests of a destroyed window's messages, replayed from Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::message_tests::HookedThread;

// ── #445: a destroyed window's messages ──────────────────────────────
//
// Replays of what Windows did (scripts/windows-oracle/deadqueue.c, run
// 49566864246 on a windows-latest runner): each scene does here what
// the oracle's case did there and prints the same lines.

const DEADQUEUE_WINDOWS: &str = include_str!("../testdata/deadqueue-windows.txt");
const DQ_MAIN: u32 = 0x5d0;
const DQ_T: u32 = 0x5d4;
const DQ_MSG: u32 = 0x10_0000;
const WM_APP: u32 = 0x8000;

/// The oracle's lines of `case` that `keep` keeps, less the messages
/// Windows' own machinery posts (DWM's 0x031f, 0x0060, registered ones):
/// the lines this test makes are those.
fn oracle_lines(case: &str, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let prefix = format!("{case} ");
    DEADQUEUE_WINDOWS
        .lines()
        .filter(|line| line.starts_with(&prefix) && keep(line) && !line.contains("-> 0x"))
        .map(str::to_string)
        .collect()
}

fn peeks_and_keys(line: &str) -> bool {
    line.contains(" Peek(") || line.contains(" pump -> WM_") || line.contains("after destroy")
}

struct Scene {
    ctx: ApiContext,
    case: &'static str,
    names: Vec<(u32, &'static str)>,
    lines: Vec<String>,
    main: HookedThread,
    t: HookedThread,
}

impl Scene {
    pub(super) fn new(case: &'static str) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().main_thread = DQ_MAIN;
        Scene {
            ctx,
            case,
            names: Vec::new(),
            lines: Vec::new(),
            main: HookedThread { thread: DQ_MAIN, ..Default::default() },
            t: HookedThread { thread: DQ_T, ..Default::default() },
        }
    }

    /// A window of thread `thread` (a child of `parent` if not 0),
    /// shown or not.
    pub(super) fn window(&mut self, hwnd: u32, name: &'static str, thread: u32, parent: u32, shown: bool) {
        let child = if parent != 0 { WS_CHILD } else { 0 };
        self.ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
            hwnd,
            thread,
            parent,
            style: child | if shown { WS_VISIBLE } else { 0 },
            visible: shown,
            class: "DQ".into(),
            wndproc: 0x40_1000,
            width: 50,
            height: 50,
            ..Default::default()
        });
        self.names.push((hwnd, name));
    }

    pub(super) fn label(&self, hwnd: u32) -> String {
        match self.names.iter().find(|(h, _)| *h == hwnd) {
            _ if hwnd == 0 => "0".into(),
            Some((_, name)) => name.to_string(),
            None => format!("?{hwnd:x}"),
        }
    }

    pub(super) fn call(&mut self, on_t: bool, name: &str, args: &[u32]) -> u32 {
        let memory = if on_t { &mut self.t } else { &mut self.main };
        dispatch(&self.ctx, memory, &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    pub(super) fn taken(&mut self, on_t: bool) -> GuestMessage {
        let memory = if on_t { &mut self.t } else { &mut self.main };
        read_message(memory, DQ_MSG)
    }

    fn message_line(&self, message: &GuestMessage) -> String {
        let name = match message.message {
            WM_KEYDOWN => "WM_KEYDOWN".to_string(),
            WM_KEYUP => "WM_KEYUP".to_string(),
            WM_CHAR => "WM_CHAR".to_string(),
            m if (WM_APP..WM_APP + 100).contains(&m) => format!("WM_APP+{}", m - WM_APP),
            m => format!("0x{m:04x}"),
        };
        let alive = is_window(&self.ctx, message.hwnd) as u32;
        format!("{name} hwnd={} wp={} alive={alive}", self.label(message.hwnd), message.wparam)
    }

    /// deadqueue.c's `drain`: PeekMessage(filter, PM_REMOVE) until
    /// nothing is left.
    pub(super) fn drain(&mut self, on_t: bool, filter: u32, filter_name: &str) {
        let who = if on_t { "T" } else { "main" };
        self.ctx.shared.borrow_mut().last_error = 0;
        for _ in 0..50 {
            if self.call(on_t, "PeekMessageA", &[DQ_MSG, filter, 0, 0, 1]) == 0 {
                let error = self.ctx.shared.borrow().last_error;
                self.lines.push(format!("{} {who} Peek({filter_name}) -> none err={error}", self.case));
                return;
            }
            let message = self.taken(on_t);
            if message.message == WM_PAINT {
                self.call(on_t, "ValidateRect", &[message.hwnd, 0]);
                continue;
            }
            let line = format!("{} {who} Peek({filter_name}) -> {}", self.case, self.message_line(&message));
            self.lines.push(line);
        }
        panic!("{who}'s queue never ran dry");
    }

    /// deadqueue.c's `pump` on the main thread: each key-down is
    /// translated, then "dispatched" to a window procedure that
    /// destroys `victim`.
    pub(super) fn pump(&mut self, victim: u32) {
        for _ in 0..50 {
            if self.call(false, "PeekMessageA", &[DQ_MSG, 0, 0, 0, 1]) == 0 {
                return;
            }
            let message = self.taken(false);
            if message.message == WM_PAINT {
                self.call(false, "ValidateRect", &[message.hwnd, 0]);
                continue;
            }
            let line = format!("{} main pump -> {}", self.case, self.message_line(&message));
            self.lines.push(line);
            self.call(false, "TranslateMessage", &[DQ_MSG]);
            if message.message == WM_KEYDOWN {
                self.call(false, "DestroyWindow", &[victim]);
                let (focus, active) = {
                    let gui = &self.ctx.shared.borrow().gui;
                    (gui.focus_hwnd, gui.active_hwnd)
                };
                let line = format!("{}   after destroy: focus={} active={}", self.case, self.label(focus), self.label(active));
                self.lines.push(line);
            }
        }
        panic!("the pump never ran dry");
    }

    /// A key pressed and (unless `held`) let go, as raw input.
    pub(super) fn key(&mut self, vk: u32, ch: u32, held: bool) {
        let mut shared = self.ctx.shared.borrow_mut();
        shared.gui.push_input(crate::win32::RawInput::Key { vk, down: true, ch: Some(ch), origin: None, given: None });
        if !held {
            shared.gui.push_input(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
        }
    }

    pub(super) fn focus(&mut self, top: u32, control: u32) {
        let mut shared = self.ctx.shared.borrow_mut();
        shared.gui.active_hwnd = top;
        shared.gui.focus_hwnd = control;
    }

    fn matches_oracle(&self, keep: impl Fn(&str) -> bool) {
        assert_eq!(self.lines, oracle_lines(self.case, keep), "case {}", self.case);
    }
}

/// Posted to a window, then the window destroyed: the messages leave
/// the queue (no Peek, with the live window's filter or none, gets
/// them); the live window's and the thread's own stay. A Peek for the
/// dead window fails with ERROR_INVALID_WINDOW_HANDLE, (HWND)-1 takes
/// the thread's messages only, and a post to the dead window fails.
#[test]
fn a_destroyed_windows_posted_messages_leave_the_queue() {
    let mut scene = Scene::new("same");
    let (w1, w2) = (0x1_0100, 0x1_0200);
    scene.window(w1, "W1", DQ_MAIN, 0, false);
    scene.window(w2, "W2", DQ_MAIN, 0, false);
    assert_eq!(scene.call(false, "PostMessageA", &[w2, WM_APP + 1, 1, 0]), 1);
    assert_eq!(scene.call(false, "PostMessageA", &[w1, WM_APP + 2, 2, 0]), 1);
    assert_eq!(scene.call(false, "PostThreadMessageA", &[DQ_MAIN, WM_APP + 3, 3, 0]), 1);
    assert_eq!(scene.call(false, "PostMessageA", &[w2, WM_APP + 4, 4, 0]), 1);
    assert_eq!(scene.call(false, "DestroyWindow", &[w2]), 1);
    assert_eq!(scene.call(false, "PostMessageA", &[w2, WM_APP + 5, 5, 0]), 0, "same post to dead W2 -> 0");
    assert_eq!(scene.ctx.shared.borrow().last_error, 1400);
    scene.drain(false, w1, "W1");
    scene.drain(false, w2, "W2dead");
    scene.drain(false, u32::MAX, "-1");
    scene.drain(false, 0, "NULL");
    scene.call(false, "DestroyWindow", &[w1]);
    scene.drain(false, 0, "NULL");
    scene.matches_oracle(|line| line.contains(" Peek("));
}

/// A message range that only the dead window's message is in: nothing.
#[test]
fn a_destroyed_windows_message_is_not_in_any_range() {
    let mut scene = Scene::new("range");
    let w = 0x1_0300;
    scene.window(w, "R", DQ_MAIN, 0, false);
    scene.call(false, "PostMessageA", &[w, WM_APP + 6, 6, 0]);
    scene.call(false, "DestroyWindow", &[w]);
    let got = scene.call(false, "PeekMessageA", &[DQ_MSG, 0, WM_APP + 6, WM_APP + 6, 1]);
    assert_eq!(got, 0);
    scene.lines.push("range main Peek(NULL,APP+6) -> none err=0".into());
    scene.drain(false, 0, "NULL");
    scene.matches_oracle(|line| line.contains(" Peek("));
}

/// Another thread's window: main posts to it, its thread destroys it;
/// neither thread gets the message. And the other way round.
#[test]
fn a_destroyed_windows_messages_are_no_threads() {
    let mut scene = Scene::new("cross");
    let w = 0x1_0400;
    scene.window(w, "T.W", DQ_T, 0, false);
    scene.call(false, "PostMessageA", &[w, WM_APP + 7, 7, 0]);
    scene.call(true, "DestroyWindow", &[w]);
    scene.drain(false, 0, "NULL");
    scene.drain(true, 0, "NULL");
    scene.matches_oracle(|line| line.contains(" Peek("));

    let mut scene = Scene::new("cross2");
    let m = 0x1_0500;
    scene.window(m, "M", DQ_MAIN, 0, false);
    assert_eq!(scene.call(true, "PostMessageA", &[m, WM_APP + 9, 9, 0]), 1);
    scene.call(false, "DestroyWindow", &[m]);
    scene.drain(true, 0, "NULL");
    scene.drain(false, 0, "NULL");
    scene.matches_oracle(|line| line.contains(" Peek("));
}

/// A child's message goes with the child when its parent is destroyed.
#[test]
fn a_child_destroyed_with_its_parent_takes_its_messages() {
    let mut scene = Scene::new("child");
    let (p, c) = (0x1_0600, 0x1_0604);
    scene.window(p, "P", DQ_MAIN, 0, false);
    scene.window(c, "P.C", DQ_MAIN, p, false);
    scene.call(false, "PostMessageA", &[c, WM_APP + 8, 8, 0]);
    scene.call(false, "DestroyWindow", &[p]);
    scene.drain(false, 0, "NULL");
    scene.matches_oracle(|line| line.contains(" Peek("));
}

/// The WM_CHAR TranslateMessage queued for a control whose key-down
/// then destroyed the form is gone with it (Escape closing a dialog).
#[test]
fn a_translated_char_goes_with_the_window_its_key_down_destroyed() {
    let mut scene = Scene::new("translate");
    let (f, c) = (0x1_0700, 0x1_0704);
    scene.window(f, "F", DQ_MAIN, 0, false);
    scene.window(c, "F.C", DQ_MAIN, f, false);
    scene.focus(f, c);
    scene.key(0x1B, 0x1B, true);
    assert_eq!(scene.call(false, "PeekMessageA", &[DQ_MSG, 0, 0, 0, 1]), 1);
    assert_eq!(scene.taken(false).message, WM_KEYDOWN);
    assert_eq!(scene.call(false, "TranslateMessage", &[DQ_MSG]), 1);
    assert!(scene.ctx.shared.borrow().gui.posted.iter().any(|m| m.message == WM_CHAR && m.hwnd == c));
    scene.call(false, "DestroyWindow", &[f]);
    scene.drain(true, 0, "NULL");
    scene.drain(false, 0, "NULL");
    scene.matches_oracle(|line| line.contains(" Peek("));
}

/// Escape's key-down destroys the shown, active form that holds the
/// focus: its WM_CHAR is gone and the key-up goes nowhere (no focus,
/// no active window). With 'A', key-down and key-up both waiting
/// before the form goes: the same.
#[test]
fn a_key_up_after_its_key_down_destroyed_the_form_is_lost() {
    for (case, top, control, vk, ch) in [("input-form", "F2", "F2.C", 0x1B, 0x1B), ("input-both", "H", "H.C", 0x41, 0x61)] {
        let mut scene = Scene::new(case);
        let (f, c) = (0x1_0800, 0x1_0804);
        scene.window(f, top, DQ_MAIN, 0, true);
        scene.window(c, control, DQ_MAIN, f, true);
        scene.focus(f, c);
        scene.key(vk, ch, false);
        scene.pump(f);
        scene.drain(true, 0, "NULL");
        if case == "input-form" {
            scene.drain(false, 0, "NULL");
        }
        scene.matches_oracle(peeks_and_keys);
    }
}

/// A control that destroys itself on a key-down hands the focus to its
/// form; the key-up goes there, and the WM_CHAR is gone.
#[test]
fn a_key_up_after_its_key_down_destroyed_the_focus_goes_to_its_parent() {
    let mut scene = Scene::new("input-self");
    let (g, c) = (0x1_0900, 0x1_0904);
    scene.window(g, "G", DQ_MAIN, 0, true);
    scene.window(c, "G.C", DQ_MAIN, g, true);
    scene.focus(g, c);
    scene.key(0x1B, 0x1B, false);
    scene.pump(c);
    scene.drain(true, 0, "NULL");
    scene.drain(false, 0, "NULL");
    scene.matches_oracle(peeks_and_keys);
}

/// The input of #440: the key-up was already routed to the control
/// (OTW routes a key when a message is looked for, not when it is
/// taken) when the control went. It goes where Windows would route it
/// then: the form that has the focus now, else nowhere. Thread B's
/// PeekMessage(NULL, PM_REMOVE) never gets it.
#[test]
fn a_key_up_routed_before_its_window_went_follows_the_focus_or_is_dropped() {
    for (destroy_form, expect) in [(false, Some(0x1_0a00)), (true, None)] {
        let mut scene = Scene::new("routed");
        let (form, control) = (0x1_0a00, 0x1_0a04);
        scene.window(form, "form", DQ_MAIN, 0, true);
        scene.window(control, "control", DQ_MAIN, form, true);
        scene.focus(form, control);
        let up = GuestMessage { hwnd: control, message: WM_KEYUP, wparam: 0x1B, lparam: 0xC001_0001 };
        scene.ctx.shared.borrow_mut().gui.queue.push_back(up);
        scene.ctx.shared.borrow_mut().gui.pending_chars.push_back(GuestMessage { message: WM_CHAR, ..up }.into());
        scene.call(false, "DestroyWindow", &[if destroy_form { form } else { control }]);
        assert_eq!(scene.call(true, "PeekMessageA", &[DQ_MSG, 0, 0, 0, 1]), 0, "not thread B's");
        let gui = &scene.ctx.shared.borrow().gui;
        assert_eq!(gui.queue.iter().map(|m| (m.hwnd, m.message)).collect::<Vec<_>>(), expect.map(|to| (to, WM_KEYUP)).into_iter().collect::<Vec<_>>());
        assert!(gui.pending_chars.is_empty(), "its character is gone");
    }
}

#[test]
fn the_oracle_saw_a_destroyed_windows_messages_leave() {
    // The cases above replay these lines; this one keeps the file
    // honest about what they claim.
    for line in ["same main Peek(W2dead) -> none err=1400", "input-self main pump -> WM_KEYUP hwnd=G wp=27 alive=1", "input-form   after destroy: focus=0 active=0"] {
        assert!(DEADQUEUE_WINDOWS.lines().any(|l| l == line), "{line}");
    }
}
