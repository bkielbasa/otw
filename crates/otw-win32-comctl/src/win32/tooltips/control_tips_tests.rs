//! Tests of the tooltips toolbars and status bars make.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{BUF, PARENT, Program, TEXT, program, text_at, visible};

/// A toolbar (TBSTYLE_TOOLTIPS) in the program's window, with buttons
/// of commands 101 and 102.
fn toolbar(ctx: &ApiContext, p: &mut Program) -> u32 {
    let params = user::CreateParams { class: "ToolbarWindow32".into(), style: 0x5000_0000 | TBSTYLE_TOOLTIPS, parent: PARENT, width: 300, height: 30, ..Default::default() };
    let bar = user::create_window(ctx, p, params);
    assert_ne!(bar, 0);
    let buttons = 0x2_4000;
    for (i, command) in [101u32, 102].iter().enumerate() {
        let at = buttons + 20 * i as u32;
        for (offset, value) in [(0, i as u32), (4, *command), (8, 0x04), (12, 0x5555), (16, 0)] {
            let _ = p.write_u32(at + offset, value);
        }
    }
    user::send(ctx, p, bar, 0x414, 2, buttons);
    bar
}

/// #729: a toolbar with TBSTYLE_TOOLTIPS makes its tooltip at the
/// first mouse move (NM_TOOLTIPSCREATED to its parent, TB_GETTOOLTIPS
/// gives it) with a tool for each button, and asks an ANSI parent
/// TTN_GETDISPINFOA with the button's command for its text.
#[test]
fn a_toolbars_tooltip_asks_its_parent_for_the_buttons_text() {
    let (ctx, mut p) = program(4, false);
    let bar = toolbar(&ctx, &mut p);
    assert_eq!(user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0) != 0, true);
    let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
    assert!(is_tooltip(&ctx, tip));
    assert_eq!(p.codes(), vec![NM_TOOLTIPSCREATED]);
    // The toolbar's own tool first (#1229).
    assert_eq!(with_tip(&ctx, tip, |t| t.tools.iter().map(|t| t.id).collect::<Vec<_>>()), vec![u64::from(bar), 101, 102]);
    let second = crate::win32::commctrl::tip_buttons(&ctx, bar)[1].rect;
    let (x, y) = (second.left + 3, second.top + 3);
    let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
    ctx.shared.borrow_mut().gui.cursor = (origin.0 + x, origin.1 + y);
    user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, x as u32 | ((y as u32) << 16));
    assert!(has_timer(&ctx, tip, TIMER_SHOW));
    p.reply = Some("Save".into());
    user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert!(visible(&ctx, tip));
    assert!(p.seen.contains(&(PARENT, TBN_GETINFOTIPA, 0)), "TBN_GETINFOTIP first: {:?}", p.seen);
    assert!(p.seen.contains(&(PARENT, TTN_GETDISPINFOA, 102)), "{:?}", p.seen);
    assert_eq!(with_tip(&ctx, tip, |t| String::from_utf16_lossy(&t.text)), "Save");
}

/// #729: to a Unicode parent the toolbar's tooltip asks
/// TBN_GETINFOTIPW, whose text it takes whole; TB_SETTOOLTIPS sets it.
#[test]
fn a_toolbars_unicode_parent_gives_the_tip_whole() {
    let (ctx, mut p) = program(4, true);
    let bar = toolbar(&ctx, &mut p);
    let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
    p.info_tip = Some("Żółw 😀 漢字".into());
    let first = crate::win32::commctrl::tip_buttons(&ctx, bar)[0].rect;
    let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
    ctx.shared.borrow_mut().gui.cursor = (origin.0 + first.left + 2, origin.1 + first.top + 2);
    user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, (first.left + 2) as u32 | (((first.top + 2) as u32) << 16));
    user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    assert_eq!(with_tip(&ctx, tip, |t| String::from_utf16_lossy(&t.text)), "Żółw 😀 漢字");
    assert!(!p.codes().contains(&TTN_GETDISPINFOW), "TBN_GETINFOTIPW was enough");
    assert_eq!(user::send(&ctx, &mut p, bar, TB_SETTOOLTIPS, 0x1234, 0), 0);
    assert_eq!(user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0), 0x1234);
}

/// #729: a status bar with SBT_TOOLTIPS: SB_SETTIPTEXTW and
/// SB_GETTIPTEXTW keep a part's tip whole; it shows for a part whose
/// text does not fit, not for one whose text does.
#[test]
fn a_status_bars_part_shows_its_tip_when_cut() {
    let (ctx, mut p) = program(4, true);
    let params = user::CreateParams { class: "msctls_statusbar32".into(), style: 0x5000_0000 | SBT_TOOLTIPS, parent: PARENT, ..Default::default() };
    let bar = user::create_window(&ctx, &mut p, params);
    // Made at the first mouse move (#1267; sb1267.c, run 50888810708).
    assert_eq!(control_tip(&ctx, bar).map_or(0, |c| c.tip), 0);
    user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, 0);
    let tip = control_tip(&ctx, bar).map(|c| c.tip).unwrap();
    assert!(is_tooltip(&ctx, tip));
    let edges = 0x2_5000;
    let _ = p.write_u32(edges, 40);
    let _ = p.write_u32(edges + 4, -1i32 as u32);
    user::send(&ctx, &mut p, bar, 0x404, 2, edges);
    for (part, text) in [(0, "A long part's text that cannot fit"), (1, "ok")] {
        let at = text_at(&mut p, TEXT + 0x100 * part, text, true) as u32;
        user::send(&ctx, &mut p, bar, 0x40B, part, at);
        let at = text_at(&mut p, TEXT + 0x400 + 0x100 * part, "Pełny tekst 漢字", true) as u32;
        user::send(&ctx, &mut p, bar, SB_SETTIPTEXTW, part, at);
    }
    let _ = p.write_bytes(BUF, &[0u8; 128]);
    user::send(&ctx, &mut p, bar, SB_GETTIPTEXTW, 64 << 16, BUF);
    assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, true), "Pełny tekst 漢字");
    let parts = crate::win32::commctrl::status_parts(&ctx, bar);
    let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
    for (part, shows) in [(0usize, true), (1, false)] {
        let r = parts[part].0;
        let (x, y) = (r.left + 5, r.top + 5);
        ctx.shared.borrow_mut().gui.cursor = (origin.0 + x, origin.1 + y);
        user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, x as u32 | ((y as u32) << 16));
        user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert_eq!(visible(&ctx, tip), shows, "part {part}");
        if shows {
            assert_eq!(with_tip(&ctx, tip, |t| String::from_utf16_lossy(&t.text)), "Pełny tekst 漢字");
            hide(&ctx, &mut p, tip);
        }
    }
}
