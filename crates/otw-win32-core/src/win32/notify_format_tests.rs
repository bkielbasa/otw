//! WM_NOTIFYFORMAT against Windows' answers to
//! `scripts/windows-oracle/nf2240.c` (#2240, testdata/nf2240-windows.txt).
//! The controls themselves: `comctl32/tests/notify_format.rs` of
//! otw-win32-comctl.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const DEF: &str = include_str!("testdata/nf2240-windows.txt");
const PARENT_PROC: u32 = 0x40_9000;
const DEF_PROC: u32 = 0x7F00_0400;
const PARENT: u32 = 0x110;
const CONTROL: u32 = 0x120;
const CHILD: u32 = 0x130;

/// A program whose window answers WM_NOTIFYFORMAT with `answer`, and what
/// it was asked: (window asking, lParam).
struct Program {
    memory: Sparse,
    answer: u32,
    asked: Vec<(u32, u32)>,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        if func != PARENT_PROC || args[1] != WM_NOTIFYFORMAT {
            return Some(0);
        }
        self.asked.push((args[2], args[3]));
        Some(self.answer)
    }
}

fn context() -> ApiContext {
    ApiContext {
        procs: std::rc::Rc::new([(DEF_PROC, "DefWindowProcA".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("DefWindowProcA".to_string(), DEF_PROC)].into_iter().collect()),
        ..ApiContext::default()
    }
}

fn window(ctx: &ApiContext, hwnd: u32, class: &str, parent: u32, wndproc: u32, wide_created: bool) {
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), parent, wndproc, wide_created, width: 100, height: 100, ..Default::default() });
}

/// The program, its window made by A or W, answering `answer`, and a
/// control in it that has asked nothing yet.
fn program(ptr: u32, wide: bool, answer: u32) -> (ApiContext, Program) {
    let ctx = context();
    window(&ctx, PARENT, "Probe", 0, PARENT_PROC, wide);
    window(&ctx, CONTROL, "ReBarWindow32", PARENT, DEF_PROC, false);
    (ctx, Program { memory: Sparse::new(ptr), answer, asked: Vec::new() })
}

fn number(line: &str, label: &str) -> u32 {
    line.split(label).nth(1).unwrap_or_else(|| panic!("{label} in {line}")).split([' ', ':']).next().unwrap().parse().unwrap()
}

/// DefWindowProc: by how the window was made, whether its text is ANSI
/// or Unicode ("unicode" in the kept line, `unicode_procs` here).
#[test]
fn def_window_proc_answers_as_the_window_was_made() {
    let lines: Vec<&str> = DEF.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines.len(), 8);
    for ptr in [4, 8] {
        for line in &lines {
            let (ctx, mut p) = program(ptr, line.contains("CreateWindowExW"), 0);
            if number(line, "unicode ") == 1 {
                ctx.shared.borrow_mut().gui.unicode_procs.insert(PARENT_PROC);
            }
            let mut ask = |wparam, lparam| user::def_window_proc(&ctx, &mut p, PARENT, WM_NOTIFYFORMAT, wparam, lparam);
            assert_eq!(ask(CONTROL, NF_QUERY), number(line, "query "), "{line}");
            assert_eq!(ask(CONTROL, NF_REQUERY), number(line, "requery "), "{line}");
            assert_eq!(ask(CONTROL, 0), 0, "{line}");
        }
    }
}

/// Only NFR_UNICODE makes the W ones; the window's class does not matter.
#[test]
fn a_control_keeps_what_its_parent_answered_as_it_was_made() {
    for ptr in [4, 8] {
        for wide_parent in [false, true] {
            for answer in [0, NFR_ANSI, NFR_UNICODE, 5] {
                let (ctx, mut p) = program(ptr, wide_parent, answer);
                ask_format(&ctx, &mut p, CONTROL);
                assert_eq!(p.asked, [(CONTROL, NF_QUERY)]);
                assert_eq!(sends_wide(&ctx, CONTROL), answer == NFR_UNICODE, "parent W {wide_parent}, answers {answer}");
                // Another answer changes nothing until NF_REQUERY.
                p.answer = NFR_ANSI + NFR_UNICODE - if answer == NFR_UNICODE { NFR_UNICODE } else { NFR_ANSI };
                assert_eq!(sends_wide(&ctx, CONTROL), answer == NFR_UNICODE);
                assert_eq!(format_message(&ctx, &mut p, CONTROL, WM_NOTIFYFORMAT, PARENT, NF_REQUERY), Some(p.answer));
                assert_eq!(p.asked.len(), 2);
                assert_eq!(sends_wide(&ctx, CONTROL), p.answer == NFR_UNICODE);
            }
        }
    }
}

#[test]
fn ccm_setunicodeformat_answers_the_format_before_and_changes_it() {
    let (ctx, mut p) = program(4, false, NFR_ANSI);
    ask_format(&ctx, &mut p, CONTROL);
    let mut send = |msg, wparam| format_message(&ctx, &mut p, CONTROL, msg, wparam, 0);
    assert_eq!(send(CCM_GETUNICODEFORMAT, 0), Some(0));
    assert_eq!(send(CCM_SETUNICODEFORMAT, 7), Some(0));
    assert_eq!(send(CCM_GETUNICODEFORMAT, 0), Some(1));
    assert!(sends_wide(&ctx, CONTROL));
    assert_eq!(send(CCM_SETUNICODEFORMAT, 0), Some(1));
    assert!(!sends_wide(&ctx, CONTROL));
    assert_eq!(p.asked.len(), 1);
}

/// A control answers its child NFR_UNICODE, so the child sends the W
/// notifications to it whatever the outer control's parent asked for
/// (#2569: the outer control turns W into A as it hands WM_NOTIFY on).
#[test]
fn a_control_in_another_control_sends_unicode_to_it() {
    for answer in [NFR_ANSI, NFR_UNICODE] {
        let (ctx, mut p) = program(4, false, answer);
        ask_format(&ctx, &mut p, CONTROL);
        window(&ctx, CHILD, "SysListView32", CONTROL, DEF_PROC, false);
        assert_eq!(format_message(&ctx, &mut p, CONTROL, WM_NOTIFYFORMAT, CHILD, NF_QUERY), Some(NFR_UNICODE));
        // (Not asked, in a control: as that would have answered.)
        assert_eq!(format_message(&ctx, &mut p, CHILD, CCM_GETUNICODEFORMAT, 0, 0), Some(1));
        assert!(sends_wide(&ctx, CHILD));
        // The child told A: A whatever the rebar's parent wants.
        format_message(&ctx, &mut p, CHILD, CCM_SETUNICODEFORMAT, 0, 0);
        assert!(!sends_wide(&ctx, CHILD));
    }
}

/// A popup control asks its owner; one of no window sends the A ones.
#[test]
fn a_popup_asks_its_owner() {
    let (ctx, mut p) = program(4, false, NFR_UNICODE);
    {
        let mut shared = ctx.shared.borrow_mut();
        let control = shared.gui.window_mut(CONTROL).unwrap();
        control.parent = 0;
        control.owner = PARENT;
    }
    ask_format(&ctx, &mut p, CONTROL);
    assert_eq!(p.asked, [(CONTROL, NF_QUERY)]);
    assert!(sends_wide(&ctx, CONTROL));
    ctx.shared.borrow_mut().gui.window_mut(CONTROL).unwrap().owner = 0;
    ask_format(&ctx, &mut p, CONTROL);
    assert_eq!(p.asked.len(), 1);
    assert!(!sends_wide(&ctx, CONTROL));
}

/// TB_SETPARENT, RB_SETPARENT: the new window is not asked, NF_REQUERY
/// asks it.
#[test]
fn a_control_told_whom_to_notify_asks_that_window_at_nf_requery() {
    const OTHER: u32 = 0x140;
    let (ctx, mut p) = program(4, false, NFR_ANSI);
    ask_format(&ctx, &mut p, CONTROL);
    window(&ctx, OTHER, "Other", 0, DEF_PROC, true);
    set_format_target(&ctx, CONTROL, OTHER);
    assert!(!sends_wide(&ctx, CONTROL));
    assert_eq!(format_message(&ctx, &mut p, CONTROL, WM_NOTIFYFORMAT, 0, NF_REQUERY), Some(NFR_UNICODE));
    assert!(sends_wide(&ctx, CONTROL));
    assert_eq!(p.asked.len(), 1, "the parent is asked no more");
}

/// A window's handle used again has nothing kept from the last one.
#[test]
fn the_format_goes_with_the_window() {
    let (ctx, mut p) = program(4, false, NFR_UNICODE);
    ask_format(&ctx, &mut p, CONTROL);
    assert_eq!(format_message(&ctx, &mut p, CONTROL, user::WM_NCDESTROY, 0, 0), None);
    assert!(!sends_wide(&ctx, CONTROL), "as DefWindowProc answers for a window made by A");
}
