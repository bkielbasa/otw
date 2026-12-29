#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The up-down control (#635) ──

use crate::win32::updown::{
    UDM_GETACCEL, UDM_GETBASE, UDM_GETBUDDY, UDM_GETPOS, UDM_GETPOS32, UDM_GETRANGE, UDM_GETRANGE32, UDM_SETACCEL, UDM_SETBASE, UDM_SETBUDDY, UDM_SETPOS, UDM_SETPOS32, UDM_SETRANGE, UDM_SETRANGE32, UDS_ALIGNRIGHT, UDS_ARROWKEYS, UDS_AUTOBUDDY, UDS_SETBUDDYINT,
};

/// An up-down in the program's window (`style`), after an Edit at
/// (10, 10) 100 x 24 made just before it.
fn updown_with_edit(ptr_size: u32, style: u32) -> (ApiContext, Program, u32, u32) {
    let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
    user::destroy_window(&ctx, &mut program, list);
    let params = user::CreateParams { class: "Edit".into(), style: 0x5080_0000, parent: PARENT, x: 10, y: 10, width: 100, height: 24, menu: 1, ..Default::default() };
    let edit = user::create_window(&ctx, &mut program, params);
    let params = user::CreateParams { class: "msctls_updown32".into(), style: 0x5000_0000 | style, parent: PARENT, x: 120, y: 10, width: 16, height: 24, menu: 2, ..Default::default() };
    let ud = user::create_window(&ctx, &mut program, params);
    assert!(edit != 0 && ud != 0);
    program.take();
    program.commands.clear();
    (ctx, program, edit, ud)
}

/// A window's text (WM_GETTEXT).
fn text_of(ctx: &ApiContext, program: &mut Program, hwnd: u32) -> String {
    let buffer = 0x7_7A00;
    let len = send(ctx, program, hwnd, 0x000D, 64, buffer) as usize;
    String::from_utf8(program.read_bytes(buffer, len).unwrap()).unwrap()
}

fn set_text(ctx: &ApiContext, program: &mut Program, hwnd: u32, text: &str) {
    let buffer = 0x7_7B00;
    program.write_bytes(buffer, &[text.as_bytes(), b"\0"].concat()).unwrap();
    send(ctx, program, hwnd, 0x000C, 0, buffer);
}

const UDN_DELTAPOS: i32 = -722;

/// A Unicode program's own procedure of an edit: it notes the text it is
/// set, as UTF-16, and says its text is "42".
pub(super) const WIDE_EDIT_PROC: u32 = 0x40_9A00;

pub(super) fn wide_edit(memory: &mut crate::win32::nt6::testing::Sparse, log: &mut Vec<String>, args: &[u32]) -> u32 {
    match args[1] {
        0x000C => {
            log.push(crate::win32::nt6::testing::read_wide(memory, args[3]));
            1
        }
        0x000D => {
            memory.write_bytes(args[3], &crate::win32::nt6::testing::wide("42")).unwrap();
            2
        }
        _ => 0,
    }
}

/// #2765: HeidiSQL's Port field, an edit of a Unicode program with an
/// up-down beside it, showed the bytes of "3306" as two characters. The
/// up-down's text, the program's own and the text read back go through
/// the up-down's subclass of the edit as they are. Both layouts.
#[test]
fn a_unicode_programs_edit_beside_an_up_down_keeps_its_text() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_SETBUDDYINT | 0x80);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(edit).unwrap().wndproc = WIDE_EDIT_PROC;
            shared.gui.unicode_procs.insert(WIDE_EDIT_PROC);
        }
        send(&ctx, &mut program, ud, UDM_SETBUDDY, edit, 0);
        send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 65535);
        program.loop_log.clear();
        send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 3306);
        set_text(&ctx, &mut program, edit, "5432");
        assert_eq!(program.loop_log, ["3306", "5432"], "{ptr_size}");
        assert_eq!(text_of(&ctx, &mut program, edit), "42", "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS32, 0, 0), 42, "{ptr_size}: read back");
    }
}

/// #635: what an up-down answers, as Wine's tests find Windows':
/// the range 100 down to 0 at first (UDM_GETRANGE MAKELONG(max,
/// min)); UDM_SETPOS's old value, kept within the range; UDM_GETPOS's
/// HIWORD 1 without UDS_SETBUDDYINT; UDM_SETPOS32 and UDM_GETPOS32
/// (its error through the pointer); UDM_SETRANGE32 and
/// UDM_GETRANGE32; UDM_SETBASE 10 or 16 (the old one), else 0;
/// UDM_GETACCEL's three accelerations, UDM_SETACCEL's; no buddy;
/// vertical, 16 wide. Both layouts.
#[test]
fn an_up_down_answers_as_windows_does() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, _, ud) = updown_with_edit(ptr_size, 0);
        assert_eq!(ctx.shared.borrow().gui.window(ud).map(|w| w.width), Some(17), "{ptr_size}: as wide as a scroll bar is thick (#859)");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), 0);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETRANGE, 0, 0), 100 << 16, "{ptr_size}: 100 down to 0");
        send(&ctx, &mut program, ud, UDM_SETRANGE, 0, 100);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETRANGE, 0, 0), 100);
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 5), 0);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 5 | 1 << 16, "{ptr_size}: no UDS_SETBUDDYINT");
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 0), 5);
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 0xFFFF), 0, "-1");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0) & 0xFFFF, 0, "kept within");
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 101), 0);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0) & 0xFFFF, 100);
        let err = 0x7_7C00;
        send(&ctx, &mut program, ud, UDM_SETRANGE32, -10i32 as u32, 1000);
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 500), 100);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS32, 0, err), 500, "{ptr_size}");
        assert_eq!(program.read_u32(err), Some(1));
        send(&ctx, &mut program, ud, UDM_GETRANGE32, err, err + 4);
        assert_eq!((program.read_u32(err), program.read_u32(err + 4)), (Some(-10i32 as u32), Some(1000)));
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBASE, 0, 0), 10);
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETBASE, 11, 0), 0, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETBASE, 16, 0), 10);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBASE, 0, 0), 16);
        let accel = 0x7_7D00;
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETACCEL, 0, 0), 3);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETACCEL, 3, accel), 3);
        let got: Vec<u32> = (0..6).map(|i| program.read_u32(accel + 4 * i).unwrap()).collect();
        assert_eq!(got, vec![0, 1, 2, 5, 5, 20], "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETACCEL, 1, accel + 8), 1);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETACCEL, 0, 0), 1);
        assert_eq!(program.take(), vec![]);
    }
}

/// #635: a buddy (UDS_AUTOBUDDY: the Edit made just before) beside
/// it (UDS_ALIGNRIGHT: the edit 16 narrower, the up-down over its
/// border) shows the value (UDS_SETBUDDYINT); a click on the upper
/// arrow asks the parent (UDN_DELTAPOS: iPos, iDelta), shows it and
/// tells it (WM_VSCROLL SB_THUMBPOSITION, at the release
/// SB_ENDSCROLL); refused, the value stays but the parent is told
/// all the same. Up and Down on the edit step it (UDS_ARROWKEYS); its
/// text read back ("21st" or one out of the range: no value, the last
/// one and UDM_GETPOS's error); thousands
/// separators; base 16; gone with the up-down, the edit's own
/// procedure again. Both layouts.
#[test]
fn an_up_down_steps_its_buddy() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ALIGNRIGHT | UDS_ARROWKEYS);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit, "{ptr_size}");
        let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
        assert_eq!((place(edit), place(ud)), ((10, 10, 84, 24), (92, 10, 18, 24)), "{ptr_size}: to the buddy's old edge (#859)");
        send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 10);
        send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 5);
        assert_eq!(text_of(&ctx, &mut program, edit), "5");
        program.scrolls.clear();
        send(&ctx, &mut program, ud, 0x0201, 0, at(8, 5));
        assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 5, 1, None)], "{ptr_size}");
        assert_eq!(text_of(&ctx, &mut program, edit), "6");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit, "the edit takes the focus");
        send(&ctx, &mut program, ud, 0x0202, 0, at(8, 5));
        assert_eq!(core::mem::take(&mut program.scrolls), vec![(0x115, 4 | 6 << 16, ud), (0x115, 8 | 6 << 16, ud)], "{ptr_size}");
        assert_eq!(ctx.shared.borrow().gui.capture, 0);
        // Refused.
        program.answers.insert(UDN_DELTAPOS, 1);
        send(&ctx, &mut program, ud, 0x0201, 0, at(8, 20));
        send(&ctx, &mut program, ud, 0x0202, 0, at(8, 20));
        assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 6, -1, None)]);
        assert_eq!(text_of(&ctx, &mut program, edit), "6", "{ptr_size}: refused");
        assert_eq!(program.scrolls[0], (0x115, 4 | 6 << 16, ud), "told all the same");
        program.answers.clear();
        // The keys, on the edit.
        send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
        send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
        assert_eq!(text_of(&ctx, &mut program, edit), "8", "{ptr_size}: Up");
        send(&ctx, &mut program, edit, 0x0100, 0x28, 0);
        assert_eq!(text_of(&ctx, &mut program, edit), "7");
        for _ in 0..5 {
            send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
        }
        assert_eq!(text_of(&ctx, &mut program, edit), "10", "{ptr_size}: not past the top");
        // Read back.
        set_text(&ctx, &mut program, edit, "3");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 3);
        set_text(&ctx, &mut program, edit, "21st");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 3 | 1 << 16, "{ptr_size}: no value");
        set_text(&ctx, &mut program, edit, "11");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 3 | 1 << 16, "out of the range: not taken");
        send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 100_000);
        send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 12345);
        assert_eq!(text_of(&ctx, &mut program, edit), "12,345", "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS32, 0, 0), 12345);
        send(&ctx, &mut program, ud, UDM_SETBASE, 16, 0);
        assert_eq!(text_of(&ctx, &mut program, edit), "0x3039");
        // Gone: the edit's own procedure.
        user::destroy_window(&ctx, &mut program, ud);
        assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| w.wndproc), Some(ctx.builtin_proc("OTW_EditProc")), "{ptr_size}");
    }
}

/// #644: IrfanView's Print Preview (dialog 1032). Its margins: an
/// up-down with UDS_AUTOBUDDY | UDS_ARROWKEYS left of the edit made
/// before it, not aligned (both stay where the dialog put them) and
/// without UDS_SETBUDDYINT: a click asks the dialog (UDN_DELTAPOS) and
/// tells it (WM_VSCROLL), the edit's text is the dialog's to set and
/// is left alone, the edit takes the focus and, at the release, has
/// its text selected; Up on the edit asks the dialog too. Its copies:
/// UDS_SETBUDDYINT | UDS_ARROWKEYS with no buddy until UDM_SETBUDDY,
/// which subclasses the edit then: the arrow and Up and Down step the
/// number in it. Both layouts.
#[test]
fn up_downs_as_irfanviews_print_preview_has_them() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        user::destroy_window(&ctx, &mut program, list);
        let make = |program: &mut Program, class: &str, style: u32, (x, y, w, h): (i32, i32, i32, i32), id: u32| {
            let params = user::CreateParams { class: class.into(), ex_style: if class == "Edit" { 0x200 } else { 0 }, style: 0x5000_0000 | style, parent: PARENT, x, y, width: w, height: h, menu: id, ..Default::default() };
            user::create_window(&ctx, program, params)
        };
        let margin = make(&mut program, "Edit", 0x80, (133, 330, 46, 20), 0x71C);
        let ud = make(&mut program, "msctls_updown32", UDS_AUTOBUDDY | UDS_ARROWKEYS, (112, 330, 16, 20), 0x406);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), margin, "{ptr_size}");
        let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
        assert_eq!((place(margin), place(ud)), ((133, 330, 46, 20), (112, 330, 17, 20)), "{ptr_size}: not aligned, not moved");
        send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 1000);
        set_text(&ctx, &mut program, margin, "0.00");
        program.take();
        program.scrolls.clear();
        send(&ctx, &mut program, ud, 0x0201, 0, at(8, 4));
        assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 0, 1, None)], "{ptr_size}");
        send(&ctx, &mut program, ud, 0x0202, 0, at(8, 4));
        assert_eq!(core::mem::take(&mut program.scrolls), vec![(0x115, 4 | 1 << 16, ud), (0x115, 8 | 1 << 16, ud)], "{ptr_size}");
        assert_eq!(text_of(&ctx, &mut program, margin), "0.00", "{ptr_size}: the dialog's to set");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, margin);
        assert_eq!(send(&ctx, &mut program, margin, 0x00B0, 0, 0), 4 << 16, "{ptr_size}: EM_GETSEL, all of it");
        send(&ctx, &mut program, margin, 0x0100, 0x26, 0);
        assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 1, 1, None)], "{ptr_size}: Up on the edit");
        // The copies.
        let copies = make(&mut program, "Edit", 0x2000, (415, 488, 30, 20), 0x72D);
        let spin = make(&mut program, "msctls_updown32", UDS_SETBUDDYINT | UDS_ARROWKEYS, (446, 488, 16, 20), 0x405);
        assert_eq!(send(&ctx, &mut program, spin, UDM_GETBUDDY, 0, 0), 0, "{ptr_size}: no UDS_AUTOBUDDY");
        send(&ctx, &mut program, spin, UDM_SETBUDDY, copies, 0);
        send(&ctx, &mut program, spin, UDM_SETRANGE32, 1, 999);
        send(&ctx, &mut program, spin, UDM_SETPOS32, 0, 1);
        assert_eq!(text_of(&ctx, &mut program, copies), "1");
        send(&ctx, &mut program, spin, 0x0201, 0, at(8, 4));
        send(&ctx, &mut program, spin, 0x0202, 0, at(8, 4));
        assert_eq!(text_of(&ctx, &mut program, copies), "2", "{ptr_size}: the arrow");
        send(&ctx, &mut program, copies, 0x0100, 0x26, 0);
        send(&ctx, &mut program, copies, 0x0100, 0x26, 0);
        send(&ctx, &mut program, copies, 0x0100, 0x28, 0);
        assert_eq!(text_of(&ctx, &mut program, copies), "3", "{ptr_size}: Up, Up, Down");
        assert_eq!(send(&ctx, &mut program, spin, UDM_GETPOS32, 0, 0), 3);
    }
}

/// #645: beside an edit (UDS_ALIGNRIGHT) the up-down draws the
/// edit's border round itself in the edit's colours as they are: in
/// a themed program the accent while the edit has the focus, the
/// theme's line when it has not; the edit's field inside, so the two
/// look like one control. The edit's focus coming or going redraws
/// it, with or without UDS_ARROWKEYS; without it Up on the edit does
/// not step. Classic: the grey line either way. Both layouts.
#[test]
fn an_up_down_beside_an_edit_wears_the_edits_border() {
    use crate::win32::uxtheme::look;
    for ptr_size in [4, 8] {
        for themed in [true, false] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            user::destroy_window(&ctx, &mut program, list);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let params = user::CreateParams { class: "Edit".into(), ex_style: 0x200, style: 0x5000_0000, parent: PARENT, x: 10, y: 10, width: 100, height: 24, menu: 1, ..Default::default() };
            let edit = user::create_window(&ctx, &mut program, params);
            let params = user::CreateParams { class: "Button".into(), style: 0x5000_0000, parent: PARENT, x: 10, y: 60, width: 60, height: 24, menu: 3, ..Default::default() };
            let button = user::create_window(&ctx, &mut program, params);
            let params = user::CreateParams { class: "msctls_updown32".into(), style: 0x5000_0000 | UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ALIGNRIGHT, parent: PARENT, x: 120, y: 10, width: 16, height: 24, menu: 2, ..Default::default() };
            let ud = user::create_window(&ctx, &mut program, params);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit, "{ptr_size}");
            send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 10);
            send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 5);
            let (w, h) = ctx.shared.borrow().gui.window(ud).map(|w| (w.width, w.height)).unwrap();
            let draw = |program: &mut Program| {
                crate::win32::updown::updown_proc(&ctx, program, ud, 0x000F, 0, 0);
                (list_pixel(&ctx, ud, w - 1, h / 2), list_pixel(&ctx, ud, w / 2, 0), list_pixel(&ctx, ud, w - 2, h / 2), list_pixel(&ctx, ud, 1, h / 2))
            };
            let dirty = || !ctx.shared.borrow().gui.window(ud).unwrap().update.is_empty();
            user::set_focus(&ctx, &mut program, button);
            draw(&mut program);
            user::set_focus(&ctx, &mut program, edit);
            assert!(dirty(), "{ptr_size} {themed}: the edit's focus redraws it");
            let (side, top, inner, spacer) = draw(&mut program);
            let field = if themed { look::FIELD } else { crate::win32::gdi::sys_color(5) };
            if themed {
                assert_eq!((side, top), (crate::win32::theme::accent(), crate::win32::theme::accent()), "{ptr_size}: focused, the accent");
            } else {
                assert_eq!((side, top), (0x7A7A7A, 0x7A7A7A), "{ptr_size}: classic");
            }
            assert_eq!((inner, spacer), (field, field), "{ptr_size} {themed}: the edit's field");
            user::set_focus(&ctx, &mut program, button);
            assert!(dirty(), "{ptr_size} {themed}: and its losing it");
            let (side, top, _, _) = draw(&mut program);
            let line = if themed { look::LINE } else { 0x7A7A7A };
            assert_eq!((side, top), (line, line), "{ptr_size} {themed}: not focused");
            // No UDS_ARROWKEYS: Up on the edit is the edit's.
            send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
            assert_eq!(text_of(&ctx, &mut program, edit), "5", "{ptr_size}");
        }
    }
}

/// #635: UDS_SETBUDDYINT counts as it was at creation (Wine's
/// test_UDS_SETBUDDYINT): given later, the buddy shows nothing; taken
/// away later, it still does. UDM_SETBUDDY to another window shrinks
/// that one too and gives the old buddy back. Both layouts.
#[test]
fn an_up_downs_buddy_int_is_fixed_at_creation() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_AUTOBUDDY);
        let style = ctx.shared.borrow().gui.window(ud).map(user::full_style).unwrap();
        user::set_style(&ctx, &mut program, ud, -16, style | UDS_SETBUDDYINT);
        send(&ctx, &mut program, ud, UDM_SETPOS, 0, 20);
        assert_eq!(text_of(&ctx, &mut program, edit), "", "{ptr_size}");
        let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ALIGNRIGHT);
        let style = ctx.shared.borrow().gui.window(ud).map(user::full_style).unwrap();
        user::set_style(&ctx, &mut program, ud, -16, style & !UDS_SETBUDDYINT);
        send(&ctx, &mut program, ud, UDM_SETPOS, 0, 20);
        assert_eq!(text_of(&ctx, &mut program, edit), "20", "{ptr_size}");
        let params = user::CreateParams { class: "Edit".into(), style: 0x5080_0000, parent: PARENT, x: 10, y: 50, width: 100, height: 24, ..Default::default() };
        let other = user::create_window(&ctx, &mut program, params);
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETBUDDY, other, 0), edit);
        let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width)).unwrap();
        assert_eq!((place(other), place(ud)), ((10, 50, 84), (92, 50, 18)), "{ptr_size}");
    }
}

/// #635: held, an arrow repeats: after the first wait (500 ms) by the
/// first acceleration's step, then each acceleration's after its
/// seconds (1, 5, 20 a step); the wheel steps a notch. Let go, the
/// timers stop. Both layouts.
#[test]
fn a_held_up_down_arrow_speeds_up() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, _, ud) = updown_with_edit(ptr_size, 0);
        send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 1000);
        let timers = |ctx: &ApiContext| ctx.shared.borrow().gui.timers.iter().filter(|t| t.hwnd == ud).map(|t| (t.id, t.interval)).collect::<Vec<_>>();
        send(&ctx, &mut program, ud, 0x0201, 0, at(8, 3));
        assert_eq!(timers(&ctx), vec![(1, 500)], "{ptr_size}");
        assert_eq!(ctx.shared.borrow().gui.capture, ud);
        let pos = |program: &mut Program| send(&ctx, program, ud, UDM_GETPOS32, 0, 0);
        assert_eq!(pos(&mut program), 1);
        send(&ctx, &mut program, ud, 0x0113, 1, 0);
        assert_eq!((pos(&mut program), timers(&ctx)), (2, vec![(2, 2001)]), "{ptr_size}");
        send(&ctx, &mut program, ud, 0x0113, 2, 0);
        assert_eq!((pos(&mut program), timers(&ctx)), (7, vec![(2, 5001)]));
        send(&ctx, &mut program, ud, 0x0113, 2, 0);
        send(&ctx, &mut program, ud, 0x0113, 2, 0);
        assert_eq!(pos(&mut program), 47, "{ptr_size}");
        send(&ctx, &mut program, ud, 0x0202, 0, at(8, 3));
        assert_eq!((timers(&ctx), ctx.shared.borrow().gui.capture), (vec![], 0));
        send(&ctx, &mut program, ud, 0x020A, (120 << 16) as u32, 0);
        assert_eq!(pos(&mut program), 48, "{ptr_size}: the wheel");
        assert_eq!(program.take().len(), 6, "a UDN_DELTAPOS a step");
    }
}

/// #635: CreateUpDownControl makes one and sets its buddy, range
/// and value. Both layouts.
#[test]
fn create_up_down_control_sets_buddy_range_and_value() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, edit, _) = updown_with_edit(ptr_size, 0);
        let args = [0x5000_0000 | UDS_SETBUDDYINT | UDS_ALIGNRIGHT, 0, 0, 0, 0, PARENT, 7, 0, edit, 50, 0, 30];
        let ud = crate::win32::commctrl::dispatch(&ctx, &mut program, "CreateUpDownControl", &args).unwrap().value;
        assert_ne!(ud, 0, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETRANGE, 0, 0), 50);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 30);
        assert_eq!(text_of(&ctx, &mut program, edit), "30", "{ptr_size}");
        assert_eq!(ctx.shared.borrow().gui.window(ud).map(|w| w.id), Some(7));
    }
}

/// #2229: a vertical up-down's buddy taken away (UDM_SETBUDDY with
/// none) gives the old buddy back; OTW itself used to stop there (its
/// state still borrowed while the control was moved). How wide the
/// control is then is not measured on Windows, so not said here. Both
/// layouts.
#[test]
fn a_vertical_up_downs_buddy_can_be_taken_away() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, 0);
        send(&ctx, &mut program, ud, UDM_SETBUDDY, edit, 0);
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, ud, UDM_SETBUDDY, 0, 0), edit, "{ptr_size}: the old buddy");
        assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), 0, "{ptr_size}");
    }
}
