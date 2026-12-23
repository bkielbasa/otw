//! Tests of who hears of a change: listeners, the viewer chain and the shell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Bytes, Guest, PROC, global, posted, process_with, user32, wide};

#[test]
fn listeners_hear_of_a_change_once_the_clipboard_is_closed() {
    let ctx = process_with(0x10);
    let mut memory = Bytes(Default::default(), 4);
    assert_eq!(user32(&ctx, &mut memory, "AddClipboardFormatListener", &[0x10]), 1);
    user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
    user32(&ctx, &mut memory, "EmptyClipboard", &[]);
    let handle = global(&ctx, &mut memory, b"one\0");
    user32(&ctx, &mut memory, "SetClipboardData", &[CF_TEXT, handle]);
    let handle = global(&ctx, &mut memory, &wide("one"));
    user32(&ctx, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, handle]);
    assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 0, "not while it is open");
    user32(&ctx, &mut memory, "CloseClipboard", &[]);
    assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 1, "once, on CloseClipboard");
    // An EDIT control's copy, OLE's: once each.
    set_text(&ctx, &mut memory, 0x10, b"two");
    assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 2);
    ole_set(&ctx, &mut memory, 0u32);
    assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 3);
    // Reading it changes nothing.
    get_text(&ctx, &mut memory);
    assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 3);
    assert_eq!(user32(&ctx, &mut memory, "RemoveClipboardFormatListener", &[0x10]), 1);
    assert_eq!(user32(&ctx, &mut memory, "RemoveClipboardFormatListener", &[0x10]), 0);
    set_text(&ctx, &mut memory, 0x10, b"three");
    assert_eq!(posted(&ctx, 0x10, WM_CLIPBOARDUPDATE), 3);
}

#[test]
fn a_change_is_whole_for_clipboard_history_only_once_the_clipboard_closes() {
    // A password manager copies the password and then its "keep it
    // out of the history" format: whoever watches must see both or
    // neither (#503).
    let ctx = process_with(0x10);
    let pid = ctx.shared.borrow().pid;
    let mut memory = Bytes(Default::default(), 4);
    let system = ctx.shared.borrow().clipboard.system.clone();
    let notified = || system.with(|s| (s.notified, s.changed_by, s.entries.len()));
    assert_eq!(notified(), (0, 0, 0));
    user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
    user32(&ctx, &mut memory, "EmptyClipboard", &[]);
    let handle = global(&ctx, &mut memory, &wide("hunter2"));
    user32(&ctx, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, handle]);
    assert_eq!(notified().0, 0, "half-way: not yet");
    let exclude = ctx.shared.borrow_mut().gui.atoms.len() as u32 + 0xC000;
    ctx.shared.borrow_mut().gui.atoms.push("ExcludeClipboardContentFromMonitorProcessing".into());
    let marker = global(&ctx, &mut memory, &[0]);
    user32(&ctx, &mut memory, "SetClipboardData", &[exclude, marker]);
    assert_eq!(notified().0, 0);
    user32(&ctx, &mut memory, "CloseClipboard", &[]);
    let (sequence, by, formats) = notified();
    assert_eq!((sequence, by), (system.with(|s| s.sequence), pid), "whole, and whose");
    assert!(formats >= 2);
    assert!(system.with(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Named("excludeclipboardcontentfrommonitorprocessing".into()))));
    // An EDIT control's copy is whole at once.
    set_text(&ctx, &mut memory, 0x10, b"two");
    assert_eq!(notified().0, system.with(|s| s.sequence));
    // The shell's own change: whole, nobody's.
    let sequence = system.with(|s| s.replace(vec![(ClipFormat::Standard(CF_TEXT), b"x\0".to_vec())]));
    assert_eq!(notified(), (sequence, 0, 1));
    assert_eq!(get_text(&ctx, &mut memory).as_deref(), Some(&b"x\0"[..]));
}

#[test]
fn a_listener_in_another_process_hears_of_a_change() {
    use crate::win32::kobj;
    let (owner, other) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let hwnd = kobj::window_slot(owner) << kobj::HWND_SLOT_SHIFT | 0x1000;
    let listener = process_with(hwnd);
    listener.shared.borrow_mut().pid = owner;
    kobj::with(|k| k.add_window(hwnd, owner));
    let changer = ApiContext::default();
    changer.shared.borrow_mut().pid = other;
    changer.shared.borrow_mut().clipboard.system = listener.shared.borrow().clipboard.system.clone();
    let mut memory = Bytes(Default::default(), 4);
    user32(&listener, &mut memory, "AddClipboardFormatListener", &[hwnd]);
    set_text(&changer, &mut Bytes(Default::default(), 4), 0, b"from the other process");
    assert!(crate::win32::xmsg::take(&listener), "a message came");
    assert_eq!(posted(&listener, hwnd, WM_CLIPBOARDUPDATE), 1);
    assert_eq!(get_text(&listener, &mut memory), Some(b"from the other process".to_vec()));
    kobj::with(|k| {
        k.end(owner, 0);
        k.end(other, 0);
    });
    // Its window gone, it is told nothing more, and dropped.
    listener.shared.borrow_mut().gui.windows.clear();
    set_text(&changer, &mut Bytes(Default::default(), 4), 0, b"again");
    assert!(listener.shared.borrow().clipboard.system.with(|s| s.listeners.is_empty()));
}

#[test]
fn the_shells_change_tells_the_old_owner_the_viewer_chain_and_the_listeners() {
    use crate::win32::xmsg::Kind;
    // 0x10 owned it (process 1), 0x20 heads the viewer chain
    // (process 2), 0x30 and 0x40 listen (processes 2 and 3); 0x50's
    // window is gone.
    let process_of = |hwnd: u32| match hwnd {
        0x10 => Some(1),
        0x20 | 0x30 => Some(2),
        0x40 => Some(3),
        _ => None,
    };
    let told = shell_messages(0x10, &[0x30, 0x40, 0x50], 0x20, process_of);
    assert_eq!(
        told,
        vec![
            (1, 0x10, WM_DESTROYCLIPBOARD, Kind::Notify),
            (2, 0x20, WM_DRAWCLIPBOARD, Kind::Notify),
            (2, 0x30, WM_CLIPBOARDUPDATE, Kind::Posted),
            (3, 0x40, WM_CLIPBOARDUPDATE, Kind::Posted),
        ]
    );
    // Nobody owning it, no chain: the listeners only.
    assert_eq!(shell_messages(0, &[0x40], 0, process_of), vec![(3, 0x40, WM_CLIPBOARDUPDATE, Kind::Posted)]);
}

#[test]
fn a_program_hears_of_the_shells_own_copy() {
    // #614: a screenshot, a clipboard history paste or the launcher's
    // Copy reach a program as another program's copy would.
    use crate::win32::kobj;
    let (pid, gone) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let slot = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT;
    let (listener, viewer, owner) = (slot | 0x1000, slot | 0x1004, slot | 0x1008);
    let stale = kobj::window_slot(gone) << kobj::HWND_SLOT_SHIFT | 0x1000;
    let program = process_with(listener);
    program.shared.borrow_mut().pid = pid;
    for hwnd in [viewer, owner] {
        program.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, wndproc: PROC, ..Default::default() });
    }
    kobj::with(|k| {
        for hwnd in [listener, viewer, owner] {
            k.add_window(hwnd, pid);
        }
    });
    let mut memory = Bytes(Default::default(), 4);
    user32(&program, &mut memory, "AddClipboardFormatListener", &[listener]);
    set_text(&program, &mut memory, owner, b"the program's");
    program.shared.borrow_mut().gui.posted.clear();
    program.shared.borrow_mut().gui.sent.clear();
    let system = program.shared.borrow().clipboard.system.clone();
    system.with(|s| {
        s.viewer = viewer;
        s.listeners.push(stale);
    });
    let before = user32(&program, &mut memory, "GetClipboardSequenceNumber", &[]);

    let sequence = system.replace_from_shell(vec![(ClipFormat::Standard(CF_TEXT), b"C:\\shot.png\0".to_vec())]);

    assert_eq!(user32(&program, &mut memory, "GetClipboardSequenceNumber", &[]), sequence);
    assert_ne!(sequence, before);
    assert!(crate::win32::xmsg::take(&program), "messages came");
    assert_eq!(posted(&program, listener, WM_CLIPBOARDUPDATE), 1);
    let sent: Vec<(u32, u32)> = program.shared.borrow().gui.sent.iter().map(|m| (m.hwnd, m.message)).collect();
    assert_eq!(sent, vec![(owner, WM_DESTROYCLIPBOARD), (viewer, WM_DRAWCLIPBOARD)]);
    assert_eq!(get_text(&program, &mut memory).as_deref(), Some(&b"C:\\shot.png\0"[..]));
    assert_eq!(user32(&program, &mut memory, "GetClipboardOwner", &[]), 0, "nobody owns the shell's copy");
    // The window that is gone is no longer a listener.
    assert_eq!(system.with(|s| s.listeners.clone()), vec![listener]);
    kobj::with(|k| {
        k.end(pid, 0);
        k.end(gone, 0);
    });
}

#[test]
fn the_viewer_chain_hears_of_changes_from_its_head() {
    use std::{cell::RefCell, rc::Rc};
    let ctx = process_with(0x10);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROC, ..Default::default() });
    let seen: Rc<RefCell<Vec<(u64, u64, u64, u64)>>> = Rc::default();
    let log = seen.clone();
    let mut memory = Guest::new(4, move |_, func, args| {
        assert_eq!(func, u64::from(PROC));
        log.borrow_mut().push((args[0], args[1], args[2], args[3]));
        0
    });
    let draw = |hwnd: u32| (u64::from(hwnd), u64::from(WM_DRAWCLIPBOARD), 0, 0);
    assert_eq!(user32(&ctx, &mut memory, "SetClipboardViewer", &[0x10]), 0);
    assert_eq!(seen.borrow().as_slice(), &[draw(0x10)], "told at once");
    assert_eq!(user32(&ctx, &mut memory, "SetClipboardViewer", &[0x20]), 0x10, "the next in the chain");
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardViewer", &[]), 0x20);
    seen.borrow_mut().clear();
    set_text(&ctx, &mut memory, 0x10, b"x");
    assert_eq!(seen.borrow().as_slice(), &[draw(0x20)], "the head only: it passes it on");
    // The second leaves: the head hears of it... it is the head, so
    // the next one heads the chain.
    seen.borrow_mut().clear();
    user32(&ctx, &mut memory, "ChangeClipboardChain", &[0x20, 0x10]);
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardViewer", &[]), 0x10);
    assert!(seen.borrow().is_empty());
    // One further down leaving: the head is told.
    user32(&ctx, &mut memory, "ChangeClipboardChain", &[0x30, 0]);
    assert_eq!(seen.borrow().as_slice(), &[(0x10, u64::from(WM_CHANGECBCHAIN), 0x30, 0)]);
}
