//! What a ComboBoxEx32 draws for the WM_DRAWITEM of its ComboBox (#2423)
//! against Windows' answers to `scripts/windows-oracle/cbex2423.c` (run
//! 51942550719, Server 2025: `testdata/cbex2423draw-windows.txt`,
//! comctl32 5.82, and `cbex2423drawv6-windows.txt`, version 6). Each kept
//! WM_DRAWITEM is sent here to a control like the probe's (a
//! CBS_DROPDOWNLIST one with a 16 x 16 image list and its five items, the
//! last all callbacks) with the DC of the program's window on a ground
//! colour, for a 32- and a 64-bit program, and what changed is compared
//! with the kept "painted" line.
//!
//! Compared, of each drawing: whether anything is painted; the left, top
//! and height of the box of all that changed (its width too where the
//! text's own width is no part of it: version 6's rows and focus
//! rectangles, and the 5.82 box of no item); which images are there and
//! where (not under a focus rectangle, whose dots change their colours).
//! Not compared: the widths and glyphs of the text (the font's), the
//! number of pixels of a colour, and of version 6's field with no image
//! (text alone, no box) only that something is painted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::combo_ex_images::{call, inner_of, insert, probe_combo, program, send, solid_list_of, SOLID};
use super::*;
use crate::win32::x64::{View, DRAWITEMSTRUCT};

const V5: &str = include_str!("../../testdata/cbex2423draw-windows.txt");
const V6: &str = include_str!("../../testdata/cbex2423drawv6-windows.txt");
/// The colour the window has before a drawing (no image's, no system
/// colour's).
const GROUND: u32 = 0x12_3456;
const BLOCK: u32 = 0x3_4000;

type Bounds = (i32, i32, i32, i32);

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap_or_else(|| panic!("no {label:?} in {line:?}")) + label.len()..].split([' ', ',', ';']).next().unwrap()
}

/// `x,y WxH` in `text`.
fn bounds(text: &str) -> Bounds {
    let (at, size) = text.trim().split_once(' ').unwrap();
    let ((x, y), (w, h)) = (at.split_once(',').unwrap(), size.split_once('x').unwrap());
    (x.parse().unwrap(), y.parse().unwrap(), w.parse().unwrap(), h.parse().unwrap())
}

/// A kept "answers 0: painted ..." line: the box of all that changed
/// (None: nothing) and the images' boxes by image number.
fn kept_painting(line: &str) -> (Option<Bounds>, Vec<(usize, Bounds)>) {
    let Some((_, rest)) = line.split_once("painted ") else { return (None, Vec::new()) };
    let mut parts = rest.split("; ");
    let all = bounds(parts.next().unwrap());
    let images = parts.filter_map(|part| {
        let (class, place) = part.split_once(' ').unwrap();
        Some((class.parse().ok()?, bounds(place.split_once(" of ").unwrap().0)))
    });
    (Some(all), images.collect())
}

/// What is not the ground colour in the program's window: the box of it
/// all, and of each image's colour.
fn painting(ctx: &ApiContext) -> (Option<Bounds>, Vec<(usize, Bounds)>) {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, PARENT, true).unwrap();
    user::ensure_surface(shared, top);
    let surface = shared.gdi.surfaces.get(&top).unwrap();
    let mut found: Vec<Option<(i32, i32, i32, i32)>> = vec![None; SOLID.len() + 1];
    for y in 0..300 {
        for x in 0..400 {
            let Some(pixel) = surface.get(ox + x, oy + y).map(|p| p & 0xFF_FFFF).filter(|&p| p != GROUND) else { continue };
            for class in core::iter::once(SOLID.len()).chain(SOLID.iter().position(|&colour| colour == pixel)) {
                let b = found[class].get_or_insert((x, y, x + 1, y + 1));
                *b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
            }
        }
    }
    let sized = |b: (i32, i32, i32, i32)| (b.0, b.1, b.2 - b.0, b.3 - b.1);
    let all = found.pop().unwrap().map(sized);
    (all, found.into_iter().enumerate().filter_map(|(n, b)| Some((n, sized(b?)))).collect())
}

/// The window's client area all the ground colour.
fn cleared(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, PARENT, true).unwrap();
    user::ensure_surface(shared, top);
    let surface = shared.gdi.surfaces.get_mut(&top).unwrap();
    for y in 0..300 {
        for x in 0..400 {
            surface.put(ox + x, oy + y, GROUND);
        }
    }
}

fn replay(data: &str, v6: bool, ptr: u32) {
    let (ctx, mut memory) = program(ptr);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    (memory.says, memory.text) = ([3, 4, 1], "called");
    let (hwnd, _) = probe_combo(&ctx, &mut memory, 0x3);
    let list = solid_list_of(&ctx, &mut memory, 0x18);
    send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
    for (index, (text, image, selected, indent)) in [(Some("a"), 0, 1, 0), (Some("bcd"), 1, 1, 1), (Some("gamma"), 2, 0, 2), (Some("nine char"), 0, 2, 0), (None, -1, -1, -1)].into_iter().enumerate() {
        assert_eq!(insert(&ctx, &mut memory, hwnd, index as i32, text, image, selected, indent), index as u32);
    }
    let inner = inner_of(&ctx, hwnd).unwrap();
    let dc = call(&ctx, &mut memory, "USER32.dll", "GetDC", &[PARENT]);
    assert_ne!(dc, 0);
    let mut lines = data.lines().skip(1);
    let mut drawn = 0;
    while let Some(line) = lines.next() {
        let what = format!("{} {ptr}: {}", if v6 { "6" } else { "5.82" }, line.trim());
        match line.trim() {
            "rows, no item selected:" | "the field, no item selected:" => {}
            "item 2 selected (CB_SETCURSEL to the combo):" => assert_eq!(send(&ctx, &mut memory, inner, 0x014E, 2, 0), 2),
            "CBES_EX_NOEDITIMAGE:" => drop(send(&ctx, &mut memory, hwnd, 0x040E, 0, 0x1)),
            "CBES_EX_NOEDITIMAGEINDENT:" => drop(send(&ctx, &mut memory, hwnd, 0x040E, 0, 0x2)),
            "no image list:" => {
                send(&ctx, &mut memory, hwnd, 0x040E, 0, 0);
                send(&ctx, &mut memory, hwnd, 0x0402, 0, 0);
            }
            "the comboex disabled:" => {
                send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
                call(&ctx, &mut memory, "USER32.dll", "EnableWindow", &[hwnd, 0]);
            }
            step => {
                assert!(step.starts_with("WM_DRAWITEM itemID "), "{what}");
                let item: i32 = word(step, "itemID ").parse().unwrap();
                let (action, state) = (word(step, "itemAction ").parse::<u32>().unwrap(), u32::from_str_radix(word(step, "itemState "), 16).unwrap());
                let rect = bounds(step.split_once("rcItem ").unwrap().1.split_once(", the selection ").unwrap().0);
                let selection: i32 = word(step, "the selection ").trim_end_matches(':').parse().unwrap();
                assert_eq!(send(&ctx, &mut memory, inner, 0x0147, 0, 0) as i32, selection, "{what}");
                let data = if item < 0 {
                    u64::MAX
                } else {
                    let low = send(&ctx, &mut memory, inner, 0x0150, item as u32, 0);
                    if ptr == 8 { crate::win32::x64::result_whole(&ctx, low) } else { u64::from(low) }
                };
                cleared(&ctx);
                memory.write_bytes(BLOCK, &[0; 64]).unwrap();
                let view = View::new(&memory, &DRAWITEMSTRUCT, BLOCK);
                for (field, value) in [3, 42, item as u32, action, state, inner, dc].into_iter().enumerate() {
                    view.set(&mut memory, field, value);
                }
                for (n, value) in [rect.0, rect.1, rect.0 + rect.2, rect.1 + rect.3].into_iter().enumerate() {
                    memory.write_u32(view.at(7) + 4 * n as u32, value as u32).unwrap();
                }
                view.set_wide(&mut memory, 8, data);
                assert_eq!(send(&ctx, &mut memory, hwnd, 0x002B, 42, BLOCK), 0, "{what}");
                let (kept_all, kept_images) = kept_painting(lines.next().unwrap());
                let (all, images) = painting(&ctx);
                let (field, focus, alone) = (state & 0x1000 != 0, state & 0x10 != 0, action == 4);
                match (kept_all, all) {
                    (None, ours) => assert_eq!(ours, None, "{what}: nothing painted"),
                    (Some(_), None) => panic!("{what}: nothing painted here"),
                    // (Version 6's field with no image: its text alone.)
                    (Some(_), Some(_)) if v6 && field && !focus && kept_images.is_empty() => {}
                    (Some(kept), Some(ours)) => {
                        let whole = if v6 { !field || focus || alone } else { item < 0 };
                        let width = |b: Bounds| if whole { b.2 } else { 0 };
                        assert_eq!((ours.0, ours.1, width(ours), ours.3), (kept.0, kept.1, width(kept), kept.3), "{what}: the box of all painted {ours:?} against {kept:?}");
                    }
                }
                if !focus && !alone {
                    assert_eq!(images, kept_images, "{what}: the images");
                }
                drawn += 1;
            }
        }
    }
    assert_eq!(drawn, 48);
}

#[test]
fn version_5_82_draws_the_image_and_a_box_round_the_text_as_windows_does() {
    for ptr in [4, 8] {
        replay(V5, false, ptr);
    }
}

#[test]
fn version_6_fills_its_rows_and_only_draws_on_its_field_as_windows_does() {
    for ptr in [4, 8] {
        replay(V6, true, ptr);
    }
}
