//! Tests of the trackbar's tooltip: where it shows and what goes through the trackbar to its parent.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{BUF, ORACLE_1004, ORACLE_1004_V6, ORACLE_982, ORACLE_982_V6, PARENT, Parent, along, at, program, rect_of, section_of, send, track, track_at};

/// #916: TBS_TOOLTIPS. The tooltip is a tooltips_class32 popup owned
/// by the trackbar's parent ("style 84800000, ex style 88, owner its
/// parent, 1 tools"), shown only while the thumb is dragged, with the
/// position as its text ("the thumb pressed: shown, text "50"",
/// "moved 20 along: shown, text "67"", "released: hidden"; "the Right
/// key down: hidden", "the channel pressed: hidden"), centred on the
/// thumb and outside the control on the tip's side: above ("from the
/// thumb's left top -4 -21" of an 18 x 19 tip: its bottom at the
/// control's top), below with TBTS_BOTTOM or TBS_TOP, left of a
/// vertical one, right of it with TBTS_RIGHT or TBS_LEFT; a side that
/// is not the control's kind is the default.
#[test]
fn the_tip_shows_the_position_while_the_thumb_is_dragged() {
    // Style, size, TBM_SETTIPSIDE, and the side the tip is on.
    let cases = [
        (0, (150, 30), None, TBTS_TOP),
        (0, (150, 30), Some(TBTS_BOTTOM), TBTS_BOTTOM),
        (0, (150, 30), Some(TBTS_LEFT), TBTS_TOP),
        (TBS_TOP, (150, 30), None, TBTS_BOTTOM),
        (TBS_VERT, (30, 150), None, TBTS_LEFT),
        (TBS_VERT, (30, 150), Some(TBTS_RIGHT), TBTS_RIGHT),
        (TBS_VERT, (30, 150), Some(TBTS_TOP), TBTS_LEFT),
        (TBS_VERT | TBS_TOP, (30, 150), None, TBTS_RIGHT),
    ];
    for (style, size, side, where_) in cases {
        // Away from the screen's edges, which a tip keeps inside.
        let (ctx, mut m) = program(false);
        let hwnd = track_at(&ctx, &mut m, 0, TBS_TOOLTIPS | style, (100, 100), size);
        let tip = send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0) as u32;
        let window = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        assert_eq!((window(tip).class.as_str(), window(tip).owner, window(tip).visible), ("tooltips_class32", PARENT, false), "style {style:x}");
        assert_eq!(send(&ctx, &mut m, tip, crate::win32::tooltips::TTM_GETTOOLCOUNT, 0, 0), 1);
        if let Some(side) = side {
            send(&ctx, &mut m, hwnd, TBM_SETTIPSIDE, side, 0);
        }
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
        let middle = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let thumb = middle(rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT));
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(thumb.0, thumb.1));
        let text = |hwnd: u32| crate::win32::tooltips::with_tip(&ctx, hwnd, |t| String::from_utf16_lossy(&t.text));
        assert!(window(tip).visible, "style {style:x}: shown at the press");
        assert_eq!(text(tip), "50");
        // In the control's client area (at 100, 100 of the parent's).
        let placed = |tip: u32| {
            let t = window(tip);
            Rect::new(t.x - 100, t.y - 100, t.x - 100 + t.width, t.y - 100 + t.height)
        };
        let check = |m: &mut Parent, what: &str| {
            let r = placed(tip);
            let thumb = rect_of(&ctx, m, hwnd, TBM_GETTHUMBRECT);
            let (w, h) = (r.width(), r.height());
            let expected = match where_ {
                TBTS_TOP => ((thumb.left + thumb.right) / 2 - w / 2, -h),
                TBTS_BOTTOM => ((thumb.left + thumb.right) / 2 - w / 2, size.1),
                TBTS_LEFT => (-w, (thumb.top + thumb.bottom) / 2 - h / 2),
                _ => (size.0, (thumb.top + thumb.bottom) / 2 - h / 2),
            };
            assert_eq!((r.left, r.top), expected, "style {style:x} side {side:?} {what}");
        };
        check(&mut m, "at the press");
        let moved = if style & TBS_VERT != 0 { at(thumb.0, thumb.1 + 20) } else { at(thumb.0 + 20, thumb.1) };
        send(&ctx, &mut m, hwnd, 0x0200, 1, moved);
        assert_eq!((window(tip).visible, text(tip).as_str()), (true, "67"));
        check(&mut m, "moved 20 along");
        send(&ctx, &mut m, hwnd, 0x0202, 0, moved);
        assert!(!window(tip).visible, "hidden at the release");
        // The keys and the channel do not show it.
        send(&ctx, &mut m, hwnd, 0x0100, 0x27, 0);
        assert!(!window(tip).visible);
        send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
        send(&ctx, &mut m, hwnd, 0x0201, 1, along(style, 20, 15));
        assert!(!window(tip).visible);
        send(&ctx, &mut m, hwnd, 0x0202, 0, along(style, 20, 15));
        // Its tooltip goes with it.
        user::destroy_window(&ctx, &mut m, hwnd);
        assert!(ctx.shared.borrow().gui.window(tip).is_none());
    }
    // "without TBS_TOOLTIPS: TBM_GETTOOLTIPS 0"; TBM_SETTOOLTIPS gives
    // it one ("TBM_GETTOOLTIPS it").
    let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
    assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0), 0);
    send(&ctx, &mut m, hwnd, TBM_SETTOOLTIPS, 0x1234, 0);
    assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0), 0x1234);
    // A press with a tooltip that is no window: no harm.
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(10, 13));
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(10, 13));
}

/// #982: TBS_TOOLTIPS' tool and its notifications (`track982.c`,
/// "tooltip"): the tool's flags are 63 (TTF_IDISHWND | TTF_CENTERTIP
/// | TTF_TRACK | 0x40) and its text LPSTR_TEXTCALLBACK; the tooltip's
/// TTN_GETDISPINFOW goes to the trackbar, which writes the position
/// in szText and passes it on to its parent ("the parent: WM_NOTIFY
/// -530 from the tooltip, id the trackbar, wParam the trackbar ...
/// lpszText szText "50""), whose own text then shows ("text "mine"");
/// TTN_SHOW (-521) and, at the release, TTN_POP (-522) are passed on
/// too. The tip is put by the thumb all the same.
#[test]
fn the_tooltips_notifications_go_through_the_trackbar_to_its_parent() {
    for themed in [false, true] {
        for own in [None, Some("mine")] {
            let (ctx, mut m) = program(themed);
            m.own_text = own;
            let hwnd = track_at(&ctx, &mut m, 0, TBS_TOOLTIPS, (100, 100), (150, 30));
            let tip = send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0) as u32;
            let tool = crate::win32::tooltips::with_tip(&ctx, tip, |t| t.tools[0].clone());
            assert_eq!((tool.flags, &tool.text, tool.wide()), (0x63, &crate::win32::tooltips::TipText::Callback, true));
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
            let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
            let x = (thumb.left + thumb.right) / 2;
            m.take();
            send(&ctx, &mut m, hwnd, 0x0201, 1, at(x, 12));
            let log = m.take();
            let shown = own.unwrap_or("50");
            assert!(log.contains(&"WM_NOTIFY -530 from the tooltip, wParam the trackbar, lpszText szText \"50\"".to_string()), "{log:?}");
            assert!(log.contains(&"WM_NOTIFY -521 from the tooltip, wParam the trackbar".to_string()), "{log:?}");
            let text = |hwnd: u32| crate::win32::tooltips::with_tip(&ctx, hwnd, |t| String::from_utf16_lossy(&t.text));
            assert_eq!(text(tip), shown);
            // Version 5 says TB_THUMBTRACK after the tip is shown.
            let first_show = log.iter().position(|l| l.contains("-521")).unwrap();
            if !themed {
                let scrolled = log.iter().position(|l| l.starts_with("WM_HSCROLL code 5")).unwrap();
                assert!(first_show < scrolled, "{log:?}");
            }
            // Put above the thumb, its middle at the thumb's.
            let w = ctx.shared.borrow().gui.window(tip).cloned().unwrap();
            assert_eq!((w.x - 100 + w.width / 2, w.y + w.height - 100), (x, 0), "{themed} {own:?}");
            send(&ctx, &mut m, hwnd, 0x0200, 1, at(x + 20, 12));
            let log = m.take();
            assert!(log.iter().any(|l| l.contains("lpszText szText \"67\"")), "{log:?}");
            assert_eq!(text(tip), own.unwrap_or("67"));
            send(&ctx, &mut m, hwnd, 0x0202, 0, at(x + 20, 12));
            let log = m.take();
            assert_eq!(log.first().map(String::as_str), Some("WM_NOTIFY -522 from the tooltip, wParam the trackbar"), "{log:?}");
            assert!(!ctx.shared.borrow().gui.window(tip).unwrap().visible);
        }
    }
    // The probe's lines say the same.
    for oracle in [ORACLE_982, ORACLE_982_V6] {
        assert!(oracle.contains("at rest: hidden, text \"\", window 0 x 0; the tool: flags 63, text LPSTR_TEXTCALLBACK"));
        assert!(oracle.contains("    the parent: WM_NOTIFY -530 from the tooltip, id the trackbar, wParam the trackbar\n     as the parent gets it: from the tooltip, id the trackbar, flags 63, lpszText szText \"50\", szText \"50\""));
        assert!(oracle.contains("the parent: WM_NOTIFY -521 from the tooltip") && oracle.contains("the parent: WM_NOTIFY -522 from the tooltip"));
        assert!(oracle.contains("then: shown, text \"mine\""));
    }
}

/// #1004: the tooltip's NM_CUSTOMDRAW goes through the trackbar to its
/// parent (`track1004.c`, "tipdraw": "the parent: NM_CUSTOMDRAW from
/// the tooltip, wParam the trackbar, id the trackbar, PREPAINT ...;
/// answered 10", then "the trackbar answered 0"), whatever the parent
/// answers the trackbar answers 0.
#[test]
fn the_tooltips_custom_draw_goes_on_to_the_parent() {
    use crate::win32::header::{NMCD_STAGE, NMCUSTOMDRAW, NM_CUSTOMDRAW};
    for oracle in [ORACLE_1004, ORACLE_1004_V6] {
        let lines: Vec<&str> = section_of(oracle, "tipdraw");
        let passed: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("    the parent: NM_CUSTOMDRAW from the tooltip, wParam the trackbar, id the trackbar,")).collect();
        assert!(passed.len() >= 12 && passed.iter().any(|&i| lines[i].ends_with("answered 30")));
        for i in passed {
            assert_eq!(lines[i + 1], "    the trackbar answered 0");
            assert!(lines[i - 1].starts_with("    the trackbar: NM_CUSTOMDRAW from the tooltip"));
        }
    }
    for themed in [false, true] {
        for answer in [0, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT] {
            let (ctx, mut m) = program(themed);
            m.tip_answer = answer;
            let hwnd = track_at(&ctx, &mut m, 0, TBS_TOOLTIPS, (150, 120), (150, 30));
            let tip = send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0) as u32;
            let block = BUF + 0x100;
            let view = View::new(&m, &NMCUSTOMDRAW, block);
            for (field, value) in [(0, tip), (1, hwnd), (2, NM_CUSTOMDRAW), (NMCD_STAGE, CDDS_PREPAINT)] {
                view.set(&mut m, field, value);
            }
            m.take();
            assert_eq!(send(&ctx, &mut m, hwnd, WM_NOTIFY, hwnd, block), 0, "themed {themed}, answered {answer:x}");
            assert_eq!(m.take(), vec!["WM_NOTIFY -12 from the tooltip, wParam the trackbar".to_string()]);
        }
    }
}
