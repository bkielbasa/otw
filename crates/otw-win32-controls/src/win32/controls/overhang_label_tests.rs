//! A bold or italic raster font's label in a button or a static is placed
//! by its extent and tmOverhang, as DrawText's DT_CENTER and DT_RIGHT place
//! it (#1486): the "ctl" lines of hfont1255.c round ovh1486 (Windows
//! Server 2025, run 51212092545), a classic push button 100 and 101 wide
//! and statics SS_CENTER and SS_RIGHT given the font by WM_SETFONT and
//! printed by WM_PRINTCLIENT, the origin of their black "Hello".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{font_handle, made, unicode_ctx, Sparse};
use super::*;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/gdi/testdata/ovh1486-windows.txt");

/// The controls: Windows' name, class, style, width and height.
const CONTROLS: [(&str, &str, u32, i32, i32); 5] = [
    ("button", "Button", 0, 100, 24),
    ("button", "Button", 0, 101, 24),
    ("static-center", "Static", 1, 100, 20),
    ("static-center", "Static", 1, 101, 20),
    ("static-right", "Static", 2, 100, 20),
];

/// The cases whose whole cell shows in the controls (the strikes; twice
/// up the cell is taller than they are, its rows cut).
const CASES: [(&str, i32); 2] = [("MS Sans Serif", 13), ("System", 16)];

/// A font of a case in a style.
fn font(ctx: &ApiContext, face: &str, height: i32, style: &str) -> u32 {
    let handle = font_handle(ctx, face, height);
    if let Some(GdiObject::Font(lf)) = ctx.shared.borrow_mut().gdi.objects.get_mut(&handle) {
        (lf.weight, lf.italic) = (if style.starts_with("bold") { 700 } else { 400 }, style.ends_with("italic"));
    }
    handle
}

/// A memory DC with a white 250 by 40 bitmap; the bitmap.
fn white_dc(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
    let gdi_call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
    let dc = gdi_call(memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi_call(memory, "CreateBitmap", &[250, 40, 1, 32, 0]);
    gdi_call(memory, "SelectObject", &[dc, bitmap]);
    gdi_call(memory, "PatBlt", &[dc, 0, 0, 250, 40, 0x00FF_0062]);
    (dc, bitmap)
}

/// The left of the black pixels of `bitmap` in [3, w - 3) by [3, h - 3).
fn black_left(ctx: &ApiContext, bitmap: u32, (w, h): (i32, i32)) -> Option<i32> {
    let picture = ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap();
    (3..w - 3).find(|&x| (3..h - 3).any(|y| picture.get(x, y).unwrap() & 0xFF_FFFF == 0))
}

/// Each control's label starts where Windows' does, at the case's
/// strikes in all four styles: centred and right-aligned by the extent
/// and the overhang (MS Sans Serif 13 bold's "Hello", 29 and 1, from 35
/// in a button 101 wide, not 36).
#[test]
fn a_controls_raster_label_is_placed_with_its_overhang() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let (mut checked, mut wrong) = (0, Vec::new());
    for (face, height) in CASES {
        for style in ["regular", "bold", "italic", "bolditalic"] {
            let handle = font(&ctx, face, height, style);
            // The ink's left of TextOut at 8, from 8.
            let (dc, bitmap) = white_dc(&ctx, &mut memory);
            memory.write_bytes(0x2_A000, b"Hello").unwrap();
            for (name, args) in [("SelectObject", vec![dc, handle]), ("SetBkMode", vec![dc, 1]), ("TextOutA", vec![dc, 8, 8, 0x2_A000, 5])] {
                crate::win32::dispatch_with_memory(&ctx, &mut memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &args, 0);
            }
            let reference = black_left(&ctx, bitmap, (250, 40)).unwrap() - 8;
            for (kind, class, control_style, w, h) in CONTROLS {
                let head = format!("ovh {face} h {height} style {style} ctl {kind} {w} o ");
                let line = WINDOWS.lines().find_map(|l| l.strip_prefix(&head)).unwrap_or_else(|| panic!("{head}"));
                let theirs: i32 = line.split(' ').next().unwrap().parse().unwrap();
                let control = made(&ctx, &mut memory, false, class, "Hello", control_style);
                if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                    (window.width, window.height) = (w, h);
                }
                send(&ctx, &mut memory, control, 0x0030, handle, 0);
                let (dc, bitmap) = white_dc(&ctx, &mut memory);
                send(&ctx, &mut memory, control, 0x0318, dc, 0x4 | 0x8);
                let ours = black_left(&ctx, bitmap, (w, h)).map_or(-999, |left| left - reference);
                if ours != theirs {
                    wrong.push(format!("{face} {height} {style} {kind} {w}: ours {ours} windows {theirs}"));
                }
                checked += 1;
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 40);
}
