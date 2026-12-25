//! A status bar part's icon (SB_SETICON) drawn by the planes OTW keeps of
//! its handle (#2141), as Windows draws it (DrawIconEx's DI_NORMAL), where
//! the icon always went (`statusbar_icon_tests.rs`). Measured by
//! `scripts/windows-oracle/icon2141.c` (run 51767466918, Windows Server
//! 2025 and 2022, comctl32 5 and 6 alike; kept as
//! `otw-win32-core/src/win32/testdata/icon2141-windows.txt`): a 16 x 16
//! icon of 0x123456 whose AND mask is 1 in its right half draws 0x123456
//! on the left and what is under XOR 0x123456 on the right (0x12CB56 over
//! 0x00FF00); one of 0x123456 at alpha 0x80 is blended (0x09992B).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const MEASURED: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/icon2141-windows.txt");
const SB_SETPARTS: u32 = 0x404;
const SB_SETICON: u32 = 0x40F;
const XOR_ICON: u32 = 0x50_0016;
const ALPHA_ICON: u32 = 0x50_0017;
const LIT: u32 = 0x12_3456;

/// The probe's row of part `part`'s icon (from 1 before it), comctl32 6.
fn measured_row(part: u32) -> Vec<u32> {
    let line = MEASURED.lines().find(|line| line.starts_with(&format!("  part {part} "))).unwrap();
    line.split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap()).collect()
}

/// What 0x123456 at alpha 0x80 draws over `under`, as icon2106.c
/// measured it (straight, premultiplied rounded down).
fn blended(under: u32) -> u32 {
    let channel = |c: u32| ((LIT >> c & 0xFF) * 0x80 / 255 + ((under >> c & 0xFF) * 0x7F + 127) / 255) << c;
    channel(16) | channel(8) | channel(0)
}

#[test]
fn a_parts_icon_with_planes_draws_as_windows_draws_it() {
    use crate::win32::user::icon_planes::{remember_icon_planes, IconPlanes};
    // Over the probe's 0x00FF00: its XOR and its blend, as measured.
    let windows = (measured_row(0), measured_row(1));
    assert_eq!((windows.0[1], windows.0[9], windows.1[1]), (LIT, LIT ^ 0x00_FF00, blended(0x00_FF00)));
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let hwnd = 0x400;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_statusbar32".into(), style: SBARS_SIZEGRIP, width: 784, height: 22, visible: true, ..Default::default() });
        // The images OTW decodes of them: the left half shown; all of the
        // alpha one (0x80 or more).
        let image = |all: bool| crate::win32::icon::IconImage { width: 16, height: 16, pixels: (0..256).map(|at| (all || at % 16 < 8).then_some(LIT)).collect() };
        shared.gui.icons.insert(XOR_ICON, crate::win32::icon::Icon { large: image(false), small: image(false) });
        shared.gui.icons.insert(ALPHA_ICON, crate::win32::icon::Icon { large: image(true), small: image(true) });
    }
    for (i, edge) in [200i32, -1].iter().enumerate() {
        memory.write_u32(0x2_1000 + i as u32 * 4, *edge as u32).unwrap();
    }
    assert_eq!(status_proc(&ctx, &mut memory, hwnd, SB_SETPARTS, 2, 0x2_1000), 1);
    status_proc(&ctx, &mut memory, hwnd, SB_SETICON, 0, XOR_ICON);
    status_proc(&ctx, &mut memory, hwnd, SB_SETICON, 1, ALPHA_ICON);
    // The icons at (2, 4) and (204, 4), as Windows places them; row 6.
    let drawn = |ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse| {
        paint_status(ctx, memory, hwnd);
        let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
        [1, 6, 14, 203, 206].map(|x| surface.get(x, 6).unwrap() & 0xFF_FFFF)
    };
    let [bar, left, right, _, alpha] = drawn(&ctx, &mut memory);
    assert_eq!((left, alpha), (LIT, LIT));
    assert_ne!(right, LIT, "the image alone: nothing where the mask is 1");
    assert_eq!(right, bar);
    let planes = |alpha: bool| IconPlanes {
        width: 16,
        height: 16,
        and: (0..256).map(|at| !alpha && at % 16 >= 8).collect(),
        image: vec![if alpha { 0x8000_0000 | LIT } else { LIT }; 256],
        alpha,
        premultiplied: false,
        mono: false,
        hot: None,
    };
    remember_icon_planes(&ctx, XOR_ICON, planes(false));
    remember_icon_planes(&ctx, ALPHA_ICON, planes(true));
    let [bar, left, right, bar_1, alpha] = drawn(&ctx, &mut memory);
    assert_eq!([left, right, alpha], [LIT, bar ^ LIT, blended(bar_1)], "by the planes, over the bar");
}
