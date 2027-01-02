//! Tests of a band's information read back and a child's notification passed on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{bar, colours_of, insert, recorded};

/// #717: a band's label (RBBIM_TEXT) kept as UTF-16: RB_GETBANDINFOW
/// gives a W program's text back whole, RB_GETBANDINFOA in the code
/// page's form, cut to cch. REBARBANDINFO in the process's layout.
#[test]
fn a_bands_label_comes_back_whole() {
    use crate::win32::unicode;
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let hwnd = 0x600;
        let units: Vec<u16> = "Zażółć 😀 漢字".encode_utf16().collect();
        unicode::write_wide(&mut memory, 0x2_2000, &units, true);
        let info = 0x2_1000;
        let v = View::new(&memory, &REBARBANDINFO, info);
        for (field, value) in [(0, REBARBANDINFO.size(ptr == 8)), (1, RBBIM_TEXT | RBBIM_ID), (5, 0x2_2000), (13, 7)] {
            v.set(&mut memory, field, value);
        }
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x040A, u32::MAX, info), 1, "RB_INSERTBANDW");
        for (field, value) in [(1, RBBIM_TEXT), (5, 0x2_3000), (6, 64)] {
            v.set(&mut memory, field, value);
        }
        assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041C, 0, info), 1, "RB_GETBANDINFOW");
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_3000), units, "{ptr}");
        rebar_proc(&ctx, &mut memory, hwnd, 0x041D, 0, info);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x2_3000), unicode::wide_to_ansi(&units));
        v.set(&mut memory, 6, 4);
        rebar_proc(&ctx, &mut memory, hwnd, 0x041C, 0, info);
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_3000), units[..3], "cut to cch");
    }
}

/// #779, as Wine's REBAR_InsertBandT, REBAR_SetBkColor and
/// REBAR_GetBandInfoT: a band takes the bar's RB_SETBKCOLOR and
/// RB_SETTEXTCOLOR colours when added (the button face and text
/// before any); each answers the old colour, RB_GETBKCOLOR and
/// RB_GETTEXTCOLOR the new; RBBIM_COLORS and RBBIM_BACKGROUND set and
/// read a band's, CLR_DEFAULT's background reading back as the face.
#[test]
fn a_bands_colours_come_from_the_bar_and_read_back() {
    let (ctx, mut memory, hwnd) = bar();
    let (face, text) = (rgb_to_colorref(sys_color(15)), rgb_to_colorref(sys_color(18)));
    assert_eq!((rebar_proc(&ctx, &mut memory, hwnd, 0x0414, 0, 0), rebar_proc(&ctx, &mut memory, hwnd, 0x0416, 0, 0)), (CLR_NONE, CLR_NONE));
    insert(&ctx, &mut memory, hwnd, 0, "A", 0, (10, 10));
    assert_eq!(colours_of(&ctx, &mut memory, hwnd, 0), (text, face, 0), "the system's");
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0413, 0, 0x336699), CLR_NONE, "RB_SETBKCOLOR");
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0415, 0, 0x0000C0), CLR_NONE, "RB_SETTEXTCOLOR");
    assert_eq!((rebar_proc(&ctx, &mut memory, hwnd, 0x0414, 0, 0), rebar_proc(&ctx, &mut memory, hwnd, 0x0416, 0, 0)), (0x336699, 0x0000C0));
    insert(&ctx, &mut memory, hwnd, 0, "B", 0, (10, 10));
    assert_eq!(colours_of(&ctx, &mut memory, hwnd, 1), (0x0000C0, 0x336699, 0), "the bar's");
    assert_eq!(colours_of(&ctx, &mut memory, hwnd, 0), (text, face, 0), "the first as it was");
    let info = 0x2_1000;
    let v = View::new(&memory, &REBARBANDINFO, info);
    for (field, value) in [(1, RBBIM_COLORS | RBBIM_BACKGROUND), (3, CLR_DEFAULT), (4, CLR_DEFAULT), (12, 0x1234)] {
        v.set(&mut memory, field, value);
    }
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
    assert_eq!(colours_of(&ctx, &mut memory, hwnd, 1), (CLR_DEFAULT, face, 0x1234));
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0413, 0, CLR_DEFAULT), 0x336699);
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0414, 0, 0), face, "CLR_DEFAULT as the face");
}

/// #792, as Wine's REBAR_Layout: RBN_HEIGHTCHANGE when the bar's
/// height changes (its first band, a band that wraps to a new row),
/// not when it stays.
/// Notepad++'s toolbar is a band's child: what it asks its parent (the
/// rebar) with WM_NOTIFY, its tooltip's TTN_GETDISPINFOW among it
/// (#729), the rebar passes on to its own parent — turned into A when
/// the rebar's format is ANSI (#2569) and as it came when Unicode — and
/// gives the parent's answer back.
#[test]
fn a_bands_childs_notification_goes_on_to_the_rebars_parent() {
    const TTN_GETDISPINFOA: u32 = -520i32 as u32;
    const TTN_GETDISPINFOW: u32 = -530i32 as u32;
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    crate::win32::x64::write_struct(&mut p, &crate::win32::x64::NMHDR, 0x2_6000, &[0x900, 41001, TTN_GETDISPINFOW]);
    p.answers.push((TTN_GETDISPINFOA, 5));
    p.answers.push((TTN_GETDISPINFOW, 7));
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, WM_NOTIFY, 41001, 0x2_6000), 5, "ANSI parent's answer");
    assert_eq!(p.seen, [(TTN_GETDISPINFOA, -1)], "converted to A while the rebar's format is ANSI");
    p.seen.clear();
    rebar_proc(&ctx, &mut p, hwnd, 0x2005, 1, 0);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, WM_NOTIFY, 41001, 0x2_6000), 7, "Unicode parent's answer");
    assert_eq!(p.seen, [(TTN_GETDISPINFOW, -1)], "told once, the structure as the child filled it");
}
