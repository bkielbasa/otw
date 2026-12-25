//! How a text static lays out its lines, replayed from Windows Server 2022
//! (`scripts/windows-oracle/stat2004.c`, run 51744336119, kept as
//! `testdata/stat2004-windows.txt`; Server 2025 and comctl32 version 6
//! the same): which kinds break a line at LF and CR LF, which break a
//! long line at its words. 7-Zip's Copy dialog shows its summary in an
//! SS_LEFTNOWORDWRAP static, three lines parted by LF (#2004).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const ORACLE: &str = include_str!("../testdata/stat2004-windows.txt");

/// The probe's texts, by its names for them.
const TEXTS: [(&str, &str); 4] = [
    ("LF", "Folders: 1\nFiles: 2\nSize: 93 905 bytes"),
    ("CR LF", "Folders: 1\r\nFiles: 2\r\nSize: 93 905 bytes"),
    ("long, LF", "A long first line that goes on and on past the right edge of the control\nshort"),
    ("tab, LF", "Tab\there\nnext"),
];

const KINDS: [(&str, u32); 5] = [("SS_LEFT", 0), ("SS_CENTER", 1), ("SS_RIGHT", 2), ("SS_SIMPLE", 0xB), ("SS_LEFTNOWORDWRAP", 0xC)];

/// The runs of inked rows Windows printed for a case, as (top, left,
/// right) each.
fn windows_runs(case: &str) -> Vec<(i32, i32, i32)> {
    let numbers = |s: &str| -> Vec<i32> { s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    ORACLE
        .lines()
        .skip_while(|l| *l != format!("{case}:"))
        .skip(1)
        .take_while(|l| l.starts_with("    rows "))
        .map(|l| {
            let n = numbers(l);
            (n[0], n[2], n[3])
        })
        .collect()
}

/// The runs of rows with ink (darker than mid grey) a static 300 x 120 of
/// `style` draws `text` in, as (top, left, right) each.
fn otw_runs(style: u32, text: &str) -> Vec<(i32, i32, i32)> {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hwnd = 0x500;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "Static".into(),
        style: 0x1000_0000 | style,
        title: text.into(),
        width: 300,
        height: 120,
        visible: true,
        nc_override: Some((0, 0, 0, 0)),
        ..Default::default()
    });
    static_proc(&ctx, &mut memory, hwnd, WM_SETFONT, gdi::DEFAULT_GUI_FONT, 0);
    user::ensure_surface(&mut ctx.shared.borrow_mut(), hwnd);
    user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
    static_proc(&ctx, &mut memory, hwnd, WM_PAINT, 0, 0);
    let shared = ctx.shared.borrow();
    let surface = &shared.gdi.surfaces[&hwnd];
    let mut runs = Vec::new();
    let mut run: Option<(i32, i32, i32)> = None;
    for y in 0..=120 {
        let inked: Vec<i32> = if y < 120 {
            (0..300).filter(|&x| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 384)).collect()
        } else {
            Vec::new()
        };
        match (inked.first(), inked.last(), run.as_mut()) {
            (Some(&l), Some(&r), Some(run)) => {
                run.1 = run.1.min(l);
                run.2 = run.2.max(r);
            }
            (Some(&l), Some(&r), None) => run = Some((y, l, r)),
            (None, _, _) => runs.extend(run.take()),
            _ => {}
        }
    }
    runs
}

#[test]
fn a_text_static_breaks_its_lines_as_windows_does() {
    for (text_name, text) in TEXTS {
        for (kind_name, kind) in KINDS {
            for noprefix in [false, true] {
                let case = format!("{text_name}, {kind_name}{}", if noprefix { " | SS_NOPREFIX" } else { "" });
                let windows = windows_runs(&case);
                assert!(!windows.is_empty(), "{case}: in the probe's output");
                let otw = otw_runs(kind | if noprefix { 0x80 } else { 0 }, text);
                // As many lines (the fonts differ: not where each is).
                assert_eq!(otw.len(), windows.len(), "{case}: {otw:?} on Windows {windows:?}");
                // A long line runs to the right edge, clipped, not broken.
                if windows[0].2 == 299 {
                    assert_eq!(otw[0].2, 299, "{case}: the long line clipped at the right edge: {otw:?}");
                }
            }
        }
    }
}
