//! #2741: TB_GETIDEALSIZE's width against Windows' lines
//! (`scripts/windows-oracle/bcdboot2741.c`, run 52495572892;
//! `testdata/tb2741-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{add_buttons, labelled_toolbar};
use super::*;

const WINDOWS: &str = include_str!("../testdata/tb2741-windows.txt");

type Memory = crate::win32::nt6::testing::Sparse;

const SIZE: u32 = 0x2_9000;

/// The probe's toolbar of a line's name: its ideal width, the SIZE's
/// other field left as it was.
fn ideal_width_of(name: &str) -> (u32, i32, i32) {
    let style = TBSTYLE_FLAT | if name.contains("list") { TBSTYLE_LIST } else { 0 };
    let (ctx, mut memory, hwnd): (ApiContext, Memory, u32) = labelled_toolbar(8, style);
    ctx.shared.borrow_mut().uxtheme.themed = true;
    ctx.shared.borrow_mut().x64 = true;
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
    if name != "none" {
        let button = |command| (0, command, 0, "");
        let separator = (0, 0, BTNS_SEP, "");
        let buttons = match name {
            "separator in the middle" => vec![button(100), button(101), separator, button(102), button(103)],
            "separator last" => vec![button(100), button(101), button(102), button(103), separator],
            _ => vec![button(100), button(101), button(102), button(103)],
        };
        add_buttons(&ctx, &mut memory, hwnd, &buttons);
    }
    match name {
        // TB_HIDEBUTTON, TB_SETINDENT, TB_SETBUTTONSIZE, TB_SETPADDING.
        "last hidden" => toolbar_proc(&ctx, &mut memory, hwnd, 0x404, 103, 1),
        "indent 10" => toolbar_proc(&ctx, &mut memory, hwnd, 0x42F, 10, 0),
        "size 40x30" => toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 40 | 30 << 16),
        "padding 10x8 after" => toolbar_proc(&ctx, &mut memory, hwnd, 0x457, 0, 10 | 8 << 16),
        _ => 0,
    };
    if name.contains("narrow") {
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().width = 50;
    }
    memory.write_u32(SIZE, -7i32 as u32).unwrap();
    memory.write_u32(SIZE + 4, -7i32 as u32).unwrap();
    let answer = toolbar_proc(&ctx, &mut memory, hwnd, 0x463, 0, SIZE);
    (answer, memory.read_u32(SIZE).unwrap() as i32, memory.read_u32(SIZE + 4).unwrap() as i32)
}

#[test]
fn the_ideal_width_is_windows() {
    let mut lines = 0;
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        let (name, rest) = line.split_once(": width ").expect("a line");
        let windows = rest.split(';').next().unwrap();
        let (answer, cx, cy) = ideal_width_of(name);
        assert_eq!(format!("{answer} {cx},{cy}"), windows, "{name}");
        lines += 1;
    }
    assert_eq!(lines, 11);
}
