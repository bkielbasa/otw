//! A 64-bit program's tooltip (#2028): the TTTOOLINFOs, their lpszText
//! strings and buffers, TTHITTESTINFO, the margin and adjusted RECTs and
//! TTGETTITLE's buffer are read and written where the program has them,
//! above 4 GiB as below; nothing lands in the low 64 KiB.
//!
//! x64 layouts relied on: TTTOOLINFOW as `TOOLINFO` lays it out (cbSize
//! 0, uFlags 4, hwnd 8, uId 16, rect 24, hinst 40, lpszText 48, lParam
//! 56; V2 64 bytes), TTHITTESTINFOW (hwnd 0, pt 8, ti 16), TTGETTITLE
//! (dwSize 0, uTitleBitmap 4, cch 8, pszTitle 16).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::commctrl::bars_high_tests::{ints, low_and_high, send, structure, Proc};
use crate::win32::nt6::testing::High;

const TOOL_WINDOW: u32 = 0x100;

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> Vec<i64> {
    crate::win32::unicode::read_wstr_at(m, at).into_iter().map(i64::from).collect()
}

/// A V2 TTTOOLINFOW at `at` naming the tool (window, id 9), with
/// `rect` and `lpsz_text`.
fn tool(m: &mut High, at: u64, rect: [i32; 4], lpsz_text: u64) -> u64 {
    structure(m, at, v2_size(true) as usize, &[(0, u64::from(v2_size(true)), 4)]);
    let view = View::new_at(m, &TOOLINFO, at);
    view.set(m, TI_HWND, TOOL_WINDOW);
    view.set_wide(m, TI_ID, 9);
    for (k, v) in rect.into_iter().enumerate() {
        m.write_u32_at(view.at_whole(TI_RECT) + 4 * k as u64, v as u32).unwrap();
    }
    view.set_wide(m, TI_TEXT, lpsz_text);
    at
}

#[test]
fn a_tooltips_tools_texts_hit_test_and_title_above_4_gib_are_whole() {
    let tt: Proc = tooltip_proc;
    let answers = low_and_high("tooltips_class32", 0x8000_0000, (100, 20), |ctx, m, tip, base| {
        let mut out = Vec::new();
        // TTM_ADDTOOLW: its string up there.
        let hello = wide(m, base + 0x800, "Hello");
        let add = tool(m, base, [10, 10, 40, 40], hello);
        out.push(i64::from(send(ctx, m, tt, tip, TTM_ADDTOOLW, 0, add)));
        out.push(i64::from(send(ctx, m, tt, tip, TTM_GETTOOLCOUNT, 0, 0)));
        // TTM_GETTEXTW into a buffer up there.
        let buffer = structure(m, base + 0x900, 64, &[]);
        let ask = tool(m, base + 0x100, [0; 4], buffer);
        send(ctx, m, tt, tip, TTM_GETTEXTW, 0, ask);
        out.extend(text(m, buffer));
        // TTM_GETTOOLINFOW, TTM_ENUMTOOLSW: the rectangle back.
        let info = tool(m, base + 0x200, [0; 4], 0);
        out.push(i64::from(send(ctx, m, tt, tip, TTM_GETTOOLINFOW, 0, info)));
        out.extend(ints(m, info + 24, 4).into_iter().map(i64::from));
        let each = structure(m, base + 0x280, v2_size(true) as usize, &[(0, u64::from(v2_size(true)), 4)]);
        out.push(i64::from(send(ctx, m, tt, tip, TTM_ENUMTOOLSW, 0, each)));
        out.push(i64::from(ints(m, each + 16, 1)[0]));
        // TTM_NEWTOOLRECTW, TTM_HITTESTW in the new rectangle.
        let moved = tool(m, base + 0x300, [50, 0, 90, 20], 0);
        send(ctx, m, tt, tip, TTM_NEWTOOLRECTW, 0, moved);
        let hit = structure(m, base + 0x400, 16 + v2_size(true) as usize, &[(0, u64::from(TOOL_WINDOW), 8), (8, 60, 4), (12, 5, 4), (16, u64::from(v2_size(true)), 4)]);
        out.push(i64::from(send(ctx, m, tt, tip, TTM_HITTESTW, 0, hit)));
        out.push(i64::from(ints(m, hit + 16 + 16, 1)[0]));
        // TTM_SETMARGIN, TTM_GETMARGIN; TTM_ADJUSTRECT.
        let margin = structure(m, base + 0x500, 16, &[(0, 1, 4), (4, 2, 4), (8, 3, 4), (12, 4, 4)]);
        send(ctx, m, tt, tip, TTM_SETMARGIN, 0, margin);
        let back = structure(m, base + 0x520, 16, &[]);
        send(ctx, m, tt, tip, TTM_GETMARGIN, 0, back);
        out.extend(ints(m, back, 4).into_iter().map(i64::from));
        let rect = structure(m, base + 0x540, 16, &[(0, 100, 4), (4, 100, 4), (8, 200, 4), (12, 150, 4)]);
        out.push(i64::from(send(ctx, m, tt, tip, TTM_ADJUSTRECT, 1, rect)));
        out.extend(ints(m, rect, 4).into_iter().map(i64::from));
        // TTM_SETTITLEW, TTM_GETTITLE into a buffer up there.
        let title = wide(m, base + 0xA00, "Title");
        out.push(i64::from(send(ctx, m, tt, tip, TTM_SETTITLEW, 1, title)));
        let into = structure(m, base + 0xB00, 32, &[]);
        let get = structure(m, base + 0x600, 24, &[(0, 24, 4), (8, 16, 4), (16, into, 8)]);
        send(ctx, m, tt, tip, TTM_GETTITLE, 0, get);
        out.push(i64::from(ints(m, get + 4, 1)[0]));
        out.extend(text(m, into));
        // TTM_DELTOOLW.
        let gone = tool(m, base + 0x700, [0; 4], 0);
        send(ctx, m, tt, tip, TTM_DELTOOLW, 0, gone);
        out.push(i64::from(send(ctx, m, tt, tip, TTM_GETTOOLCOUNT, 0, 0)));
        out
    });
    let units = |s: &str| s.encode_utf16().map(i64::from).collect::<Vec<_>>();
    assert_eq!(answers[..2], [1, 1], "TTM_ADDTOOLW, one tool");
    assert_eq!(answers[2..7], units("Hello")[..], "TTM_GETTEXTW");
    assert_eq!(answers[7..12], [1, 10, 10, 40, 40], "TTM_GETTOOLINFOW");
    assert_eq!(answers[12..14], [1, 9], "TTM_ENUMTOOLSW: uId");
    assert_eq!(answers[14..16], [1, 9], "TTM_HITTESTW: the tool, its uId");
    assert_eq!(answers[16..20], [1, 2, 3, 4], "TTM_GETMARGIN");
    let adjusted = &answers[21..25];
    assert!(adjusted[0] < 100 && adjusted[2] > 200, "TTM_ADJUSTRECT: {adjusted:?}");
    assert_eq!(answers[25..27], [1, 1], "TTM_SETTITLEW, the icon");
    assert_eq!(answers[27..32], units("Title")[..], "TTM_GETTITLE");
    assert_eq!(answers[32], 0, "TTM_DELTOOLW");
}

/// A status bar's SB_SETTIPTEXTW and SB_GETTIPTEXTW (control_tips.rs):
/// the text and the buffer up there.
#[test]
fn a_status_bars_tip_texts_above_4_gib_are_whole() {
    let sb: Proc = crate::win32::commctrl::status_proc;
    let answers = low_and_high("msctls_statusbar32", 0x5000_0000, (300, 20), |ctx, m, bar, base| {
        let parts = structure(m, base, 8, &[(0, 100, 4), (4, u64::from(u32::MAX), 4)]);
        let mut out = vec![i64::from(send(ctx, m, sb, bar, 0x404, 2, parts))];
        let tip = wide(m, base + 0x100, "Tip");
        send(ctx, m, sb, bar, SB_SETTIPTEXTW, 1, tip);
        let buffer = structure(m, base + 0x200, 32, &[]);
        send(ctx, m, sb, bar, SB_GETTIPTEXTW, (32 << 16) | 1, buffer);
        out.extend(text(m, buffer));
        out
    });
    let mut want = vec![1];
    want.extend("Tip".encode_utf16().map(i64::from));
    assert_eq!(answers, want, "SB_SETPARTS, then the tip's text back");
}
