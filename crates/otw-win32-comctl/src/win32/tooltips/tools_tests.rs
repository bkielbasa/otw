//! Tests of tools kept and given back, the delays, and tips shown, hidden and tracked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{BUF, PARENT, PARENT_PROC, Program, TEXT, TI, TOOL, create_tip, get_text, hover, info, program, send, text_at, visible};

/// #729: tools are kept and given back as Wine's test_gettext and
/// test_ttm_gettoolinfo find them: TTM_GETTEXT gives a tool's text (cut
/// at a tab unless TTS_NOPREFIX), TTM_GETTOOLINFO its lParam and a
/// callback tool's LPSTR_TEXTCALLBACK, TTM_ENUMTOOLS by index,
/// TTM_DELTOOL takes it away; W text whole past the code page.
#[test]
fn tools_are_kept_and_given_back() {
    for ptr in [4, 8] {
        let (ctx, mut p) = program(ptr, false);
        let tip = create_tip(&ctx, &mut p, 0);
        let x64 = ptr == 8;
        let t = text_at(&mut p, TEXT, "testtip", false);
        info(&mut p, 0, 0, 0, 0x1235_ABCD, TOOL, t, 0x1ABE_11ED);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI), 1);
        assert_eq!(get_text(&ctx, &mut p, tip, 0, 0x1235_ABCD, false), "testtip");
        assert_eq!(send(&ctx, &mut p, tip, 0x000E, 0, 0), 0, "WM_GETTEXTLENGTH: nothing shown");
        // TTM_GETTOOLINFOA: lParam, and the text into the buffer.
        info(&mut p, 0, 0, 0, 0x1235_ABCD, Rect::default(), u64::from(BUF), 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLINFOA, 0, TI), 1);
        let view = View::new(&p, &TOOLINFO, TI);
        assert_eq!(view.get(&mut p, TI_LPARAM), 0x1ABE_11ED);
        assert_eq!(crate::win32::gdi::read_rect(&mut p, view.at(TI_RECT)), Some(TOOL));
        assert_eq!(view.get(&mut p, TI_RESERVED), 0xDEAD_BEEF, "lpReserved left alone");
        assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, false), "testtip");
        // Text with a tab: cut there, whole with TTS_NOPREFIX.
        let t = text_at(&mut p, TEXT, "testtip\ttest2", false);
        info(&mut p, 0, 0, 0, 0x1235_ABCE, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        assert_eq!(get_text(&ctx, &mut p, tip, 0, 0x1235_ABCE, false), "testtip");
        ctx.shared.borrow_mut().gui.window_mut(tip).unwrap().style |= TTS_NOPREFIX;
        assert_eq!(get_text(&ctx, &mut p, tip, 0, 0x1235_ABCE, false), "testtip\ttest2");
        // A W tool: its text whole through the W messages, through the
        // code page through the A ones.
        let t = text_at(&mut p, TEXT, "Zażółć 😀 漢字", true);
        info(&mut p, 0, 0, PARENT, 7, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
        assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 7, true), "Zażółć 😀 漢字");
        assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 7, false).chars().count(), "Zażółć ".chars().count() + 2 + 1 + 2);
        // A callback tool: TTM_GETTOOLINFO gives LPSTR_TEXTCALLBACK;
        // TTM_GETTEXT asks its window, in A (it answers NFR_ANSI).
        p.format = NFR_ANSI;
        info(&mut p, 0, 0, PARENT, 8, TOOL, callback_ptr(x64), 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        info(&mut p, 0, 0, PARENT, 8, Rect::default(), u64::from(BUF), 0);
        send(&ctx, &mut p, tip, TTM_GETTOOLINFOA, 0, TI);
        assert_eq!(View::new(&p, &TOOLINFO, TI).get(&mut p, TI_TEXT), callback_ptr(x64));
        p.reply = Some("callback".into());
        assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 8, false), "callback");
        assert_eq!(p.seen.last(), Some(&(PARENT, TTN_GETDISPINFOA, 8)));
        // TTM_ENUMTOOLS by index; TTM_DELTOOL; the count.
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 4);
        info(&mut p, 0, 0, 0, 0, Rect::default(), 0, 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSA, 2, TI), 1);
        assert_eq!(View::new(&p, &TOOLINFO, TI).get(&mut p, TI_ID), 7);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSA, 4, TI), 0);
        info(&mut p, 0, 0, 0, 0x1235_ABCD, Rect::default(), 0, 0);
        send(&ctx, &mut p, tip, TTM_DELTOOLA, 0, TI);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 3, "{ptr}-byte pointers");
    }
}

/// #729, #1292: the structure sizes taken: any A size adds; a W one past
/// the V2 size does not in version 5, past V3 in version 6 (tip1292.c),
/// TTM_DELTOOLW the same. The ANSI text given back is 80 bytes at most
/// (Wine's test_longtextA), the W one whole.
#[test]
fn tool_info_sizes_and_long_text_are_windows() {
    let (ctx, mut p) = program(4, false);
    let tip = create_tip(&ctx, &mut p, 0);
    info(&mut p, v1_size(false) - 1, 0, 0, 0x1234_ABCD, TOOL, 0, 0);
    assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI), 1);
    send(&ctx, &mut p, tip, TTM_DELTOOLA, 0, TI);
    assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 0);
    info(&mut p, v3_size(false) + 1, 0, 0, 0x1234_ABCD, TOOL, 0, 0);
    assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 0, "past V3");
    info(&mut p, v2_size(false) + 1, 0, 0, 0x1234_ABCD, TOOL, 0, 0);
    assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 0, "version 5: past V2");
    ctx.shared.borrow_mut().uxtheme.themed = true;
    assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 1, "version 6");
    ctx.shared.borrow_mut().uxtheme.themed = false;
    send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
    assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 1, "version 5's TTM_DELTOOLW with a size past V2");
    info(&mut p, v2_size(false), 0, 0, 0x1234_ABCD, TOOL, 0, 0);
    send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
    assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 0);
    let long = "According to MSDN, TTM_ENUMTOOLS claims that TOOLINFO's lpszText is maximum 80 characters long.";
    let t = text_at(&mut p, TEXT, long, false);
    info(&mut p, 0, 0, 0, 1, TOOL, t, 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
    let _ = p.write_bytes(BUF, &[0u8; 512]);
    info(&mut p, 0, 0, 0, 0, Rect::default(), u64::from(BUF), 0);
    assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSA, 0, TI), 1);
    assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, false).len(), 80);
    let _ = p.write_bytes(BUF, &[0u8; 512]);
    info(&mut p, 0, 0, 0, 0, Rect::default(), u64::from(BUF), 0);
    assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSW, 0, TI), 1);
    assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, true), long);
}

/// #729: TTN_GETDISPINFO in the character set the tool's window
/// answered WM_NOTIFYFORMAT in (none: as its procedure takes text);
/// with TTF_DI_SETITEM the tool keeps the text and asks no more.
#[test]
fn a_callback_asks_in_the_windows_character_set() {
    let (ctx, mut p) = program(4, true);
    let tip = create_tip(&ctx, &mut p, 0);
    p.reply = Some("Żółw 漢字".into());
    info(&mut p, 0, 0, PARENT, 1, TOOL, callback_ptr(false), 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
    assert_eq!(p.seen, vec![], "WM_NOTIFYFORMAT is no notification");
    assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 1, true), "Żółw 漢字");
    assert_eq!(p.codes(), vec![TTN_GETDISPINFOW], "a W window not answering: W");
    p.format = NFR_ANSI;
    p.reply = Some("ansi".into());
    info(&mut p, 0, 0, PARENT, 2, TOOL, callback_ptr(false), 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
    p.reply_flags = TTF_DI_SETITEM;
    assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 2, true), "ansi");
    assert_eq!(p.codes()[1], TTN_GETDISPINFOA);
    p.seen.clear();
    assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 2, true), "ansi");
    assert!(p.seen.is_empty(), "kept with TTF_DI_SETITEM");
}

/// #729: Windows' delays (TTM_SETDELAYTIME, Wine's): the initial delay
/// the double-click time, reshow a fifth, autopop ten times; all from
/// one with TTDT_AUTOMATIC, a negative time the default again;
/// TTDT_AUTOMATIC reads the initial. TTM_SETMAXTIPWIDTH gives the old.
#[test]
fn delays_and_the_maximum_width_are_windows() {
    let (ctx, mut p) = program(4, false);
    let tip = create_tip(&ctx, &mut p, 0);
    let delays = |ctx: &ApiContext, p: &mut Program| [TTDT_INITIAL, TTDT_RESHOW, TTDT_AUTOPOP, TTDT_AUTOMATIC].map(|d| send(ctx, p, tip, TTM_GETDELAYTIME, d, 0));
    assert_eq!(delays(&ctx, &mut p), [500, 100, 5000, 500]);
    send(&ctx, &mut p, tip, TTM_SETDELAYTIME, TTDT_AUTOMATIC, 1000);
    assert_eq!(delays(&ctx, &mut p), [1000, 200, 10000, 1000]);
    send(&ctx, &mut p, tip, TTM_SETDELAYTIME, TTDT_INITIAL, 0xFFFF);
    assert_eq!(delays(&ctx, &mut p)[0], 500, "-1: the default");
    send(&ctx, &mut p, tip, TTM_SETDELAYTIME, TTDT_AUTOPOP, 30);
    assert_eq!(delays(&ctx, &mut p)[2], 30);
    assert_eq!(send(&ctx, &mut p, tip, TTM_SETMAXTIPWIDTH, 0, 150) as i32, -1);
    assert_eq!(send(&ctx, &mut p, tip, TTM_GETMAXTIPWIDTH, 0, 0), 150);
}

/// #729: resting on a tool shows its tip after the initial delay:
/// TTN_SHOW to the tool's window, then topmost and visible 20 pixels
/// below the pointer, sized for its text, not activated; a move on the
/// tool keeps it, off every tool hides it (TTN_POP); a click and the
/// autopop delay hide it too.
#[test]
fn resting_on_a_tool_shows_its_tip_and_leaving_hides_it() {
    let (ctx, mut p) = program(4, false);
    let tip = create_tip(&ctx, &mut p, 0);
    assert!(!visible(&ctx, tip), "hidden as made");
    let t = text_at(&mut p, TEXT, "Open a file", false);
    info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
    hover(&ctx, &mut p, tip, 20, 20);
    assert!(has_timer(&ctx, tip, TIMER_SHOW), "the initial delay");
    assert!(!visible(&ctx, tip));
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert!(visible(&ctx, tip), "shown after it");
    assert_eq!(p.seen, vec![(PARENT, TTN_SHOW, 5)]);
    let (x, y, width, height, ex, active) = {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(tip).unwrap();
        (w.x, w.y, w.width, w.height, w.ex_style, shared.gui.active_hwnd)
    };
    assert_eq!((x, y), (120, 120 + 18), "its window at the pointer's x and 18 below it (#1009: below the arrow)");
    let (face, _) = faces();
    assert_eq!((width, height), (face.text_width(b"Open a file") + 2 * NORMAL_TEXT_MARGIN + 2, face.height + 2 + 2), "its text and 6 by a line and 4, as Windows (#885)");
    assert!(ex & crate::win32::user::WS_EX_TOPMOST != 0 && ex & WS_EX_TOOLWINDOW != 0);
    assert_eq!(active, PARENT, "not activated");
    // A 32-bit program: a pointer to the tooltip's record of the tool
    // (tip1310.c, #1311: "current(NULL) W pointer A pointer").
    let record = send(&ctx, &mut p, tip, TTM_GETCURRENTTOOLA, 0, 0);
    assert!(record >= 0x10000 && record == with_tip(&ctx, tip, |t| t.tools[0].record), "{record:#x}");
    let mut buffer = [0u8; 32];
    let _ = p.write_bytes(BUF, &buffer);
    assert_eq!(send(&ctx, &mut p, tip, 0x000D, 32, BUF), 11, "WM_GETTEXT: the text shown");
    buffer.copy_from_slice(&p.read_bytes(BUF, 32).unwrap());
    assert_eq!(&buffer[..11], b"Open a file");
    // A move on it: autopop starts again; off it: hidden.
    hover(&ctx, &mut p, tip, 25, 20);
    assert!(visible(&ctx, tip) && has_timer(&ctx, tip, TIMER_POP));
    hover(&ctx, &mut p, tip, 200, 200);
    assert!(!visible(&ctx, tip), "hidden off the tool");
    assert_eq!(p.codes(), vec![TTN_SHOW, TTN_POP]);
    assert_eq!(send(&ctx, &mut p, tip, TTM_GETCURRENTTOOLA, 0, 0), 0);
    // Again; a click hides it.
    hover(&ctx, &mut p, tip, 20, 20);
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert!(visible(&ctx, tip));
    let msg = 0x2_3000;
    crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, msg, &[PARENT, 0x0201, 1, 20 | (20 << 16)]);
    send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, msg);
    assert!(!visible(&ctx, tip), "a click hides it");
    // Again; autopop hides it.
    hover(&ctx, &mut p, tip, 200, 200);
    hover(&ctx, &mut p, tip, 20, 20);
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert!(visible(&ctx, tip));
    send(&ctx, &mut p, tip, 0x0113, TIMER_POP as u32, 0);
    assert!(!visible(&ctx, tip), "autopop");
    // The pointer gone before the delay ended: nothing shown.
    hover(&ctx, &mut p, tip, 200, 200);
    hover(&ctx, &mut p, tip, 20, 20);
    ctx.shared.borrow_mut().gui.cursor = (900, 700);
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert!(!visible(&ctx, tip));
    // What showed is kept, once a row, the tooltip gone too.
    user::destroy_window(&ctx, &mut p, tip);
    let shown = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tips_shown.clone();
    assert_eq!(shown, vec!["Open a file".encode_utf16().collect::<Vec<u16>>()]);
}

/// #729: a tooltip without TTS_ALWAYSTIP shows only for a tool in the
/// active window; TTM_ACTIVATE(FALSE) shows none; a tool without text
/// shows nothing.
#[test]
fn only_an_active_windows_tools_show_unless_always() {
    for (style, active, activated, text, shows) in [
        (0, 0, true, "tip", false),
        (TTS_ALWAYSTIP, 0, true, "tip", true),
        (0, PARENT, false, "tip", false),
        (0, PARENT, true, "", false),
    ] {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, style);
        ctx.shared.borrow_mut().gui.active_hwnd = active;
        let t = text_at(&mut p, TEXT, text, false);
        info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        send(&ctx, &mut p, tip, TTM_ACTIVATE, u32::from(activated), 0);
        hover(&ctx, &mut p, tip, 20, 20);
        assert_eq!(has_timer(&ctx, tip, TIMER_SHOW), activated, "the initial delay only while active");
        if activated {
            send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        }
        assert_eq!(visible(&ctx, tip), shows, "{style:#x} {active:#x} {activated} {text:?}");
    }
}

/// #729: TTF_SUBCLASS: the tool's window's own mouse messages reach
/// the tooltip (a subclass of it), and the subclass goes with the tool.
#[test]
fn a_subclassing_tool_sees_its_windows_mouse() {
    let (ctx, mut p) = program(4, false);
    let tip = create_tip(&ctx, &mut p, 0);
    let t = text_at(&mut p, TEXT, "whole window", false);
    info(&mut p, 0, TTF_SUBCLASS | TTF_IDISHWND, PARENT, u64::from(PARENT), Rect::default(), t, 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
    assert_eq!(ctx.shared.borrow().gui.window(PARENT).unwrap().wndproc, 0x7000_0408, "subclassed");
    ctx.shared.borrow_mut().gui.cursor = (150, 150);
    user::send(&ctx, &mut p, PARENT, WM_MOUSEMOVE, 0, 50 | (50 << 16));
    assert!(has_timer(&ctx, tip, TIMER_SHOW), "the move reached it");
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert!(visible(&ctx, tip));
    info(&mut p, 0, 0, PARENT, u64::from(PARENT), Rect::default(), 0, 0);
    send(&ctx, &mut p, tip, TTM_DELTOOLA, 0, TI);
    assert!(!visible(&ctx, tip), "hidden as its tool goes");
    assert_eq!(ctx.shared.borrow().gui.window(PARENT).unwrap().wndproc, PARENT_PROC, "the subclass gone");
}

/// #729: a tracking tip (Wine's test_track): TTF_TRACK | TTF_ABSOLUTE
/// shows at TTM_TRACKPOSITION's point, follows it, and goes with
/// TTM_TRACKACTIVATE(FALSE); without TTF_ABSOLUTE it is moved off its
/// tool.
#[test]
fn a_tracking_tip_goes_where_it_is_put() {
    for absolute in [true, false] {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        let t = text_at(&mut p, TEXT, "tracked", false);
        let flags = TTF_TRACK | if absolute { TTF_ABSOLUTE } else { 0 };
        info(&mut p, 0, flags, PARENT, 9, Rect::new(-100, -100, 100, 100), t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 10 | (10 << 16));
        info(&mut p, 0, 0, PARENT, 9, Rect::default(), 0, 0);
        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
        assert!(visible(&ctx, tip));
        let (x, y) = ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y)).unwrap();
        if absolute {
            assert_eq!((x, y), (10, 10), "its window at the point");
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (200 << 16));
            assert_eq!(ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y)), Some((300, 200)));
        } else {
            assert!((x - 10).abs() > 2, "moved off its tool: {x}");
        }
        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 0, TI);
        assert!(!visible(&ctx, tip));
        assert_eq!(p.codes(), vec![TTN_SHOW, TTN_SHOW, TTN_POP][if absolute { 0.. } else { 1.. }].to_vec());
    }
}

/// #729: NMTTDISPINFOA/W and TTTOOLINFO in both layouts.
#[test]
fn the_structures_are_laid_out_as_windows_does() {
    assert_eq!((v1_size(false), v2_size(false), v3_size(false)), (40, 44, 48));
    assert_eq!((v1_size(true), v2_size(true), v3_size(true)), (56, 64, 72));
    assert_eq!((DISPINFO_A.size(false), DISPINFO_W.size(false)), (108, 188));
    assert_eq!((DISPINFO_A.size(true), DISPINFO_W.size(true)), (136, 216));
    assert_eq!(GETINFOTIP.size(true), 48);
}
