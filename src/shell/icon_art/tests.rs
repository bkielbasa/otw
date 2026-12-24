//! OTW's own icons alone (#1815, #1822): every one at every size it is
//! drawn at is there, anti-aliased, inside the set's margin and readable on
//! both looks; the notification area's states their own symbols; the
//! shapes' tests.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::panel::Scale;

/// The sizes the set is drawn at: the taskbar's buttons (24 at 100 %),
/// the Menu's tiles (32), its lists, a menu's items, the notification
/// area's and Explorer's (16), the band (20), the desktop's (48), at 100,
/// 125 and 150 %.
fn drawn_sizes() -> Vec<i32> {
    let mut sizes: Vec<i32> = [24, 32, 16, 20, 48].iter().flat_map(|&n| [100, 125, 150].map(|s| Scale(s).px(n))).collect();
    sizes.sort();
    sizes.dedup();
    sizes
}

#[test]
fn every_icon_is_there_at_every_size_it_is_drawn_at_and_is_not_blank() {
    assert_eq!(drawn_sizes(), [16, 20, 24, 25, 30, 32, 36, 40, 48, 60, 72]);
    for art in all() {
        // A symbol all dimmed (Wi-Fi looking, Bluetooth off) is never solid.
        let dim = set::layers(art).iter().all(|l| matches!(l.paint, Paint::Faint | Paint::Cut));
        for size in drawn_sizes() {
            let image = render(art, size, 0xFFFFFF);
            assert_eq!((image.size, image.pixels.len()), (size, (size * size) as usize), "{art:?} {size}");
            let covered: u32 = image.pixels.iter().map(|&(_, a)| u32::from(a)).sum();
            let area = (size * size) as u32 * 255;
            // At least a sixth of the square is drawn (a line symbol's,
            // or a dimmed one's: a sixteenth), and something is left clear.
            let least = if dim { 16 } else if art.is_symbol() { 12 } else { 6 };
            assert!(covered * least >= area && covered < area, "{art:?} at {size}: {covered} of {area}");
            let solid = if dim { 90 } else { 255 };
            assert!(image.pixels.iter().any(|&(_, a)| a >= solid), "{art:?} at {size}: nothing solid");
        }
    }
}

#[test]
fn icons_are_anti_aliased() {
    for art in all() {
        for size in drawn_sizes() {
            let image = render(art, size, 0xFFFFFF);
            let partial = image.pixels.iter().filter(|&&(_, a)| a > 0 && a < 255).count();
            assert!(partial >= 4, "{art:?} at {size}: {partial} edge pixels");
        }
    }
}

#[test]
fn icons_keep_the_sets_margin_free() {
    for art in all() {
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

/// The two looks: the surface and the ink (the text's colour) on it.
const LOOKS: [(Rgb, Rgb); 2] = [(0x1F1F23, 0xE8E8EB), (0xF3F3F5, 0x1B1B1F)];

#[test]
fn every_icon_reads_on_both_looks() {
    for art in all() {
        for (bg, ink) in LOOKS {
            for size in [16, 24, 48] {
                let image = render(art, size, ink);
                // The pixels that stand apart from the surface.
                let apart = image
                    .pixels
                    .iter()
                    .filter(|&&(rgb, a)| {
                        let shown = blend(rgb, bg, a);
                        [16, 8, 0].iter().any(|s| ((shown >> s) & 0xFF).abs_diff((bg >> s) & 0xFF) >= 48)
                    })
                    .count() as i32;
                assert!(apart * 24 >= size * size, "{art:?} at {size} on {bg:06X}: {apart} pixels apart");
            }
        }
    }
}

#[test]
fn every_icon_is_its_own() {
    let images: Vec<(Art, Arc<Image>)> = all().into_iter().map(|art| (art, render(art, 24, 0xE8E8EB))).collect();
    for (i, (a, image)) in images.iter().enumerate() {
        for (b, other) in &images[i + 1..] {
            assert_ne!(image, other, "{a:?} and {b:?} look the same");
        }
    }
}

#[test]
fn a_symbol_follows_the_ink_and_a_page_keeps_its_tile() {
    for art in all() {
        let (dark, light) = (render(art, 24, 0xE8E8EB), render(art, 24, 0x1B1B1F));
        assert_eq!(art.is_symbol(), dark != light, "{art:?}");
    }
    for page in PAGES {
        let image = render(Art::Page(page), 24, 0);
        // The tile is filled to its edge in the middle of each side, the
        // symbol is white on it.
        let tile = image.at(12, 2).0;
        assert!(image.at(2, 12).1 == 255 && image.at(12, 2).1 == 255, "{page:?}");
        assert!(image.pixels.iter().any(|&(rgb, a)| a == 255 && rgb == set::PAPER) && tile != set::PAPER, "{page:?}");
    }
}

#[test]
fn the_pages_of_settings_each_have_their_own_icon() {
    let icons: Vec<Art> = crate::shell::settings::SECTIONS.iter().map(|s| s.icon()).collect();
    for (i, a) in icons.iter().enumerate() {
        assert!(matches!(a, Art::Page(_)), "{a:?}");
        assert!(!icons[i + 1..].contains(a), "{a:?} twice");
    }
}

#[test]
fn the_notification_areas_states_are_each_their_own_symbol() {
    use crate::shell::icons::network;
    use crate::shell::wlan::{Reach, Shown};
    assert_eq!(network(Shown::Cable(Reach::Internet), false), Art::Wired(Badge::None));
    assert_eq!(network(Shown::Cable(Reach::Unknown), false), Art::Wired(Badge::None));
    assert_eq!(network(Shown::Cable(Reach::NoInternet), false), Art::Wired(Badge::NoInternet));
    assert_eq!(network(Shown::Cable(Reach::SignIn), true), Art::Wired(Badge::NoInternet));
    assert_eq!(network(Shown::Wifi { bars: 3, reach: Reach::Internet }, true), Art::Wifi { bars: 3, badge: Badge::None });
    assert_eq!(network(Shown::Wifi { bars: 0, reach: Reach::Internet }, true), Art::Wifi { bars: 1, badge: Badge::None }, "joined shows one bar at least");
    assert_eq!(network(Shown::Wifi { bars: 4, reach: Reach::NoInternet }, true), Art::Wifi { bars: 4, badge: Badge::NoInternet });
    assert_eq!(network(Shown::Connecting, true), Art::Wifi { bars: 0, badge: Badge::None });
    assert_eq!(network(Shown::Disconnected, true), Art::Wifi { bars: 0, badge: Badge::Off });
    assert_eq!(network(Shown::Disconnected, false), Art::Wired(Badge::Off));
    assert_eq!(network(Shown::Airplane, true), Art::Airplane);
    // The volume by its waves, the microphone and the bell struck through.
    use crate::shell::sound::tray_icon;
    let levels: Vec<Art> = [0.9, 0.5, 0.2, 0.0].iter().map(|&v| tray_icon(v, false)).collect();
    assert_eq!(levels, [Art::Speaker, Art::SpeakerMid, Art::SpeakerLow, Art::SpeakerMuted]);
    assert_eq!(tray_icon(0.9, true), Art::SpeakerMuted);
    // More waves, more drawn.
    let ink = |art: Art| -> u32 { render(art, 16, 0xFFFFFF).pixels.iter().map(|p| u32::from(p.1)).sum() };
    assert!(ink(Art::SpeakerLow) < ink(Art::SpeakerMid) && ink(Art::SpeakerMid) < ink(Art::Speaker));
    // The radio off is the rune dimmed: less of it shows.
    assert!(ink(Art::BluetoothOff) < ink(Art::Bluetooth) && ink(Art::Bluetooth) < ink(Art::BluetoothConnected));
    // The no-internet badge is amber on either look.
    let badge = render(Art::Wifi { bars: 4, badge: Badge::NoInternet }, 32, 0xFFFFFF);
    assert_eq!(badge.at(21, 28).0, set::AMBER);
}
/// With `OTW_ICON_SHEET` set, every icon at 16, 20, 24, 32 and 48 on the
/// dark and the light surfaces, 16 icons a block, as a PPM file there (to
/// look at them).
#[test]
fn icon_sheet() {
    let Ok(path) = ::std::env::var("OTW_ICON_SHEET") else { return };
    let sizes = [16, 20, 24, 32, 48];
    let (cell, cols) = (56, 16);
    let arts = all();
    let blocks = arts.len().div_ceil(cols);
    let rows_a_block = sizes.len() * 2;
    let (w, h) = (cell * cols as i32, cell * (blocks * rows_a_block) as i32);
    let mut out = vec![0x808080u32; (w * h) as usize];
    for (index, &art) in arts.iter().enumerate() {
        let (block, col) = (index / cols, (index % cols) as i32);
        for (band, (bg, ink)) in LOOKS.iter().enumerate() {
            for (row, &size) in sizes.iter().enumerate() {
                let top = ((block * rows_a_block + band * sizes.len() + row) as i32) * cell;
                let image = render(art, size, *ink);
                let (ox, oy) = (col * cell + (cell - size) / 2, top + (cell - size) / 2);
                for y in 0..cell {
                    for x in 0..cell {
                        out[((top + y) * w + col * cell + x) as usize] = *bg;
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
