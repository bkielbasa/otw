//! OTW's own icons alone (#1815): every one at every size it is drawn at
//! is there, anti-aliased, and inside the set's margin; the shapes' tests.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::panel::Scale;

/// The sizes the set is drawn at: the taskbar's buttons (24 at 100 %),
/// the Menu's tiles (32), its lists (16) and band (20), at 100, 125 and
/// 150 %.
fn drawn_sizes() -> Vec<i32> {
    let mut sizes: Vec<i32> = [24, 32, 16, 20].iter().flat_map(|&n| [100, 125, 150].map(|s| Scale(s).px(n))).collect();
    sizes.sort();
    sizes.dedup();
    sizes
}

#[test]
fn every_icon_is_there_at_every_size_it_is_drawn_at_and_is_not_blank() {
    assert_eq!(drawn_sizes(), [16, 20, 24, 25, 30, 32, 36, 40, 48]);
    for art in ALL {
        for size in drawn_sizes() {
            let image = render(art, size, 0xFFFFFF);
            assert_eq!((image.size, image.pixels.len()), (size, (size * size) as usize), "{art:?} {size}");
            let covered: u32 = image.pixels.iter().map(|&(_, a)| u32::from(a)).sum();
            let area = (size * size) as u32 * 255;
            // At least a sixth of the square is drawn, and something is
            // left clear.
            assert!(covered * 6 >= area && covered < area, "{art:?} at {size}: {covered} of {area}");
            assert!(image.pixels.iter().any(|&(_, a)| a == 255), "{art:?} at {size}: nothing solid");
        }
    }
}

#[test]
fn icons_are_anti_aliased() {
    for art in ALL {
        for size in drawn_sizes() {
            let image = render(art, size, 0xFFFFFF);
            let partial = image.pixels.iter().filter(|&&(_, a)| a > 0 && a < 255).count();
            assert!(partial >= 4, "{art:?} at {size}: {partial} edge pixels");
        }
    }
}

#[test]
fn icons_keep_the_sets_margin_free() {
    for art in ALL {
        for size in drawn_sizes() {
            let image = render(art, size, 0xFFFFFF);
            // The margin's pixels wholly outside the drawing's box.
            let first = (MARGIN * size as f32 / UNITS) as i32;
            let last = size - first;
            for y in 0..size {
                for x in 0..size {
                    if image.at(x, y).1 > 0 {
                        assert!(x >= first && x < last && y >= first && y < last, "{art:?} at {size}: ({x}, {y}) outside {first}..{last}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_symbol_takes_the_ink_and_a_picture_keeps_its_colours() {
    let white = render(Art::Power, 24, 0xFFFFFF);
    let black = render(Art::Power, 24, 0x000000);
    let solid = |i: &Image| i.pixels.iter().filter(|p| p.1 == 255).map(|p| p.0).collect::<Vec<_>>();
    assert!(solid(&white).iter().all(|&c| c == 0xFFFFFF) && solid(&black).iter().all(|&c| c == 0));
    assert_eq!(render(Art::Folder, 24, 0xFFFFFF), render(Art::Folder, 24, 0));
}

#[test]
fn shapes_hold_the_points_they_should() {
    let rounded = Shape::Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0, r: 4.0 };
    assert!(rounded.contains(5.0, 5.0) && rounded.contains(0.0, 5.0));
    assert!(!rounded.contains(0.3, 0.3), "the corner is rounded");
    let ring = Shape::Ring { cx: 0.0, cy: 0.0, r: 5.0, w: 2.0 };
    assert!(ring.contains(5.0, 0.0) && !ring.contains(0.0, 0.0) && !ring.contains(7.0, 0.0));
    // The top half: 0 degrees (right) anticlockwise to 180 (left).
    let top = Shape::Arc { cx: 0.0, cy: 0.0, r: 5.0, w: 1.0, from: 0.0, sweep: 180.0 };
    assert!(top.contains(0.0, -5.0) && !top.contains(0.0, 5.0));
    // All but the top: a gap from 55 to 125 degrees.
    let power = Shape::Arc { cx: 0.0, cy: 0.0, r: 5.0, w: 1.0, from: 125.0, sweep: 290.0 };
    assert!(power.contains(0.0, 5.0) && power.contains(5.0, 0.0) && !power.contains(0.0, -5.0));
    let line = Shape::Line { x0: 0.0, y0: 0.0, x1: 10.0, y1: 0.0, w: 2.0 };
    assert!(line.contains(5.0, 0.9) && line.contains(10.9, 0.0) && !line.contains(5.0, 1.1));
    let triangle = Shape::Poly(vec![(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]);
    assert!(triangle.contains(2.0, 2.0) && !triangle.contains(8.0, 8.0));
}

#[test]
fn a_cut_makes_a_hole_and_a_clip_keeps_a_layer_inside() {
    let layers = [
        Layer { shape: Shape::Rect { x0: 0.0, y0: 0.0, x1: 32.0, y1: 32.0, r: 0.0 }, paint: Paint::Fill(0xFF0000), clip: None },
        Layer { shape: Shape::Circle { cx: 16.0, cy: 16.0, r: 4.0 }, paint: Paint::Cut, clip: None },
        Layer { shape: Shape::Rect { x0: 0.0, y0: 0.0, x1: 32.0, y1: 32.0, r: 0.0 }, paint: Paint::Fill(0x0000FF), clip: Some(Shape::Rect { x0: 0.0, y0: 0.0, x1: 8.0, y1: 8.0, r: 0.0 }) },
    ];
    let image = rasterise(&layers, 32, 0);
    assert_eq!(image.at(16, 16).1, 0, "the hole");
    assert_eq!(image.at(2, 2), (0x0000FF, 255));
    assert_eq!(image.at(20, 2), (0xFF0000, 255));
    // The hole's edge is partly covered.
    assert!(image.pixels.iter().any(|p| (1..255).contains(&p.1)));
}

#[test]
fn the_older_bitmaps_stand_in_where_only_a_bitmap_can_show() {
    for art in ALL {
        let legacy = crate::shell::icons::builtin(art.legacy());
        assert_eq!(legacy.width, 16, "{art:?}");
    }
    assert_eq!(Art::of(Builtin::Computer), Some(Art::Computer));
    assert_eq!(Art::of(Builtin::Bluetooth), None);
    let bitmap = bitmap(Art::Folder, 32, 0);
    assert_eq!((bitmap.width, bitmap.pixels.len()), (32, 1024));
    assert_eq!(Picture::of_bitmap(crate::shell::icons::builtin(Builtin::Program)), Picture::Art(Art::Program));
    assert!(matches!(Picture::of_bitmap(crate::shell::icons::builtin(Builtin::Folder)), Picture::Bitmap(_)));
}

/// With `OTW_ICON_SHEET` set, every icon at 16, 20, 24, 32 and 48 on the
/// dark and the light surfaces, as a PPM file there (to look at them).
#[test]
fn icon_sheet() {
    let Ok(path) = ::std::env::var("OTW_ICON_SHEET") else { return };
    let sizes = [16, 20, 24, 32, 48];
    let cell = 56;
    let (w, h) = (cell * ALL.len() as i32, cell * sizes.len() as i32 * 2);
    let mut out = vec![0u32; (w * h) as usize];
    for (band, bg) in [0x1F1F23u32, 0xF3F3F5].iter().enumerate() {
        for (row, &size) in sizes.iter().enumerate() {
            for (col, &art) in ALL.iter().enumerate() {
                let ink = if band == 0 { 0xE8E8EB } else { 0x1B1B1F };
                let image = render(art, size, ink);
                let (ox, oy) = (col as i32 * cell + (cell - size) / 2, (band * sizes.len() + row) as i32 * cell + (cell - size) / 2);
                for y in 0..cell {
                    for x in 0..cell {
                        out[(((band * sizes.len() + row) as i32 * cell + y) * w + col as i32 * cell + x) as usize] = *bg;
                    }
                }
                for y in 0..size {
                    for x in 0..size {
                        let (rgb, a) = image.at(x, y);
                        out[((oy + y) * w + ox + x) as usize] = blend(rgb, *bg, a);
                    }
                }
            }
        }
    }
    let mut bytes = format!("P6\n{w} {h}\n255\n").into_bytes();
    for c in out {
        bytes.extend([(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
    ::std::fs::write(path, bytes).unwrap();
}
