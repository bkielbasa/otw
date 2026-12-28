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
//!
//! `cbex2465draw-windows.txt` is the field of a control with an Edit
//! (#2465), where only the image is drawn: all of its box is compared.
//! What such a control looks like as a whole is compared with the rows of
//! pixels `scripts/windows-oracle/cbex2465.c` printed (run 52302360963,
//! otw-win32-core's `testdata/cbex2465-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::combo_ex_images::{call, inner_of, insert, probe_combo, program, send, solid_list_of, Parent, SOLID};
use super::*;
use crate::win32::x64::{View, DRAWITEMSTRUCT};

const V5: &str = include_str!("../../testdata/cbex2423draw-windows.txt");
const V6: &str = include_str!("../../testdata/cbex2423drawv6-windows.txt");
/// The field of a control with an Edit, both versions'.
const WITH_EDIT: &str = include_str!("../../testdata/cbex2465draw-windows.txt");
/// CBS_DROPDOWNLIST, and CBS_DROPDOWN | CBS_AUTOHSCROLL as File name.
const LIST_ONLY: u32 = 0x3;
const EDITED: u32 = 0x42;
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

/// The kept drawings `data`, `count` of them, by a control of style
/// `kind`.
fn replay(data: &str, v6: bool, ptr: u32, kind: u32, count: usize) {
    let (ctx, mut memory) = program(ptr);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    (memory.says, memory.text) = ([3, 4, 1], "called");
    let edited = kind == EDITED;
    let (hwnd, _) = probe_combo(&ctx, &mut memory, kind);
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
            "the control's font in the DC, no item selected:" => {
                call(&ctx, &mut memory, "USER32.dll", "EnableWindow", &[hwnd, 1]);
                send(&ctx, &mut memory, inner, 0x014E, u32::MAX, 0);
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
                let (mut kept_all, mut kept_images) = kept_painting(lines.next().unwrap());
                // (Kept of 5.82; version 6 rounds the half pixel up.)
                if edited && v6 && rect.3 == 19 {
                    kept_all.iter_mut().chain(kept_images.iter_mut().map(|(_, b)| b)).for_each(|b| b.1 -= 1);
                }
                let (all, images) = painting(&ctx);
                let (field, focus, alone) = (state & 0x1000 != 0, state & 0x10 != 0, action == 4);
                match (kept_all, all) {
                    (None, ours) => assert_eq!(ours, None, "{what}: nothing painted"),
                    (Some(_), None) => panic!("{what}: nothing painted here"),
                    // (Version 6's field with no image: its text alone.)
                    (Some(_), Some(_)) if v6 && field && !focus && kept_images.is_empty() => {}
                    (Some(kept), Some(ours)) => {
                        let whole = edited || if v6 { !field || focus || alone } else { item < 0 };
                        let width = |b: Bounds| if whole { b.2 } else { 0 };
                        assert_eq!((ours.0, ours.1, width(ours), ours.3), (kept.0, kept.1, width(kept), kept.3), "{what}: the box of all painted {ours:?} against {kept:?}");
                    }
                }
                if edited || !focus && !alone {
                    assert_eq!(images, kept_images, "{what}: the images");
                }
                drawn += 1;
            }
        }
    }
    assert_eq!(drawn, count);
}

#[test]
fn version_5_82_draws_the_image_and_a_box_round_the_text_as_windows_does() {
    for ptr in [4, 8] {
        replay(V5, false, ptr, LIST_ONLY, 48);
    }
}

#[test]
fn version_6_fills_its_rows_and_only_draws_on_its_field_as_windows_does() {
    for ptr in [4, 8] {
        replay(V6, true, ptr, LIST_ONLY, 48);
    }
}

#[test]
fn the_field_of_a_control_with_an_edit_gets_the_image_alone() {
    for (v6, ptr) in [(false, 4), (false, 8), (true, 4), (true, 8)] {
        replay(WITH_EDIT, v6, ptr, EDITED, 18);
    }
}

/// `inner`'s pixels as painted, row by row, after the control, its
/// ComboBox and its Edit (if any) were painted.
fn painted(ctx: &ApiContext, memory: &mut Parent, windows: &[u32]) -> Vec<Vec<u32>> {
    for &hwnd in windows {
        user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
        user::update_window(ctx, memory, hwnd);
    }
    let shared = ctx.shared.borrow();
    let inner = shared.gui.window(windows[1]).unwrap();
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, inner.hwnd, true).unwrap();
    let surface = shared.gdi.surfaces.get(&top).unwrap();
    (0..inner.height.min(22)).map(|y| (0..inner.width).map(|x| surface.get(ox + x, oy + y).unwrap() & 0xFF_FFFF).collect()).collect()
}

/// A control as the file dialog makes its File name: inside the border,
/// left of the button, there is the field's background and the Edit, no
/// second frame, whether it is empty, typed in or has an item, focused or
/// not (#2465; cbex2465.c's rows: ffffff there in each of these states).
/// Version 6's border is the accent while the Edit has the focus.
#[test]
fn a_control_with_an_edit_has_no_frame_round_its_text() {
    for (v6, ptr) in [(false, 4), (false, 8), (true, 4), (true, 8)] {
        let (ctx, mut memory) = program(ptr);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let (hwnd, _) = probe_combo(&ctx, &mut memory, 0x1_0000 | EDITED);
        send(&ctx, &mut memory, hwnd, 0x0153, u32::MAX, 16);
        insert(&ctx, &mut memory, hwnd, 0, Some("wynik.txt"), -1, -1, 0);
        let inner = inner_of(&ctx, hwnd).unwrap();
        let edit = ctx.shared.borrow().gui.window(hwnd).unwrap().control.combo_edit;
        let mut borders = Vec::new();
        for state in ["empty", "a text", "an item"] {
            match state {
                "empty" => {}
                "a text" => {
                    memory.write_bytes(BLOCK, b"a\0b\0c\0\0\0").unwrap();
                    send(&ctx, &mut memory, hwnd, 0x000C, 0, BLOCK);
                }
                _ => assert_eq!(send(&ctx, &mut memory, hwnd, 0x014E, 0, 0), 0),
            }
            for focused in [false, true] {
                let what = format!("version {} {ptr}: {state}, focused {focused}", if v6 { "6" } else { "5.82" });
                user::set_focus(&ctx, &mut memory, if focused { edit } else { PARENT });
                let rows = painted(&ctx, &mut memory, &[hwnd, inner, edit]);
                let (ex, ey, er, eb) = {
                    let shared = ctx.shared.borrow();
                    let (w, i) = (shared.gui.window(edit).unwrap(), shared.gui.window(inner).unwrap());
                    assert_eq!(w.parent, i.hwnd);
                    (w.x, w.y, w.x + w.width, w.y + w.height)
                };
                // (The border: a sunken frame of 2, or a line whose
                // rounded corners take 2.)
                let (width, height) = (rows[0].len() as i32, rows.len() as i32);
                assert_eq!(height, 22, "{what}");
                assert!(ex >= 3 && er <= width - 19 && eb <= height - 2, "{what}: the Edit at {ex},{ey} to {er},{eb}");
                let mut looked = 0;
                for y in 2..height - 2 {
                    for x in 2..width - 19 {
                        if (ex..er).contains(&x) && (ey..eb).contains(&y) {
                            continue;
                        }
                        looked += 1;
                        assert_eq!(rows[y as usize][x as usize], 0xFF_FFFF, "{what}: at {x},{y}, the Edit at {ex},{ey} to {er},{eb}");
                    }
                }
                assert!(looked > 500, "{what}: {looked}");
                if state != "empty" {
                    let text = (ey..eb).flat_map(|y| (ex..er).map(move |x| (x, y))).filter(|&(x, y)| rows[y as usize][x as usize] != 0xFF_FFFF).count();
                    assert!(text > 0, "{what}: the Edit's text");
                }
                borders.push(rows[0][100]);
            }
        }
        let accent = crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::ComboBox, 4, 3).unwrap().border.unwrap();
        for pair in borders.chunks(2) {
            assert_eq!(pair[1] == accent, v6, "{ptr}: the border with the focus {borders:x?}");
            assert_ne!(pair[0], accent, "{ptr}: without it {borders:x?}");
        }
        // (The ComboBox is painted again as the Edit's focus comes and
        // goes.)
        for to in [PARENT, edit, PARENT] {
            user::set_focus(&ctx, &mut memory, to);
            assert!(!ctx.shared.borrow().gui.window(inner).unwrap().update.is_empty(), "{v6} {ptr}: {to:#x}");
            painted(&ctx, &mut memory, &[hwnd, inner, edit]);
        }
    }
}

/// Version 6's other fields: a drop-down list's face is CP_READONLY, a
/// ComboBoxEx32's too, but an owner-drawn one's CP_BORDER, never the
/// focused one; a drop-down's CP_BORDER is that while its Edit has the
/// focus (cbex2465.c's rounds).
#[test]
fn version_6_draws_the_border_or_the_drop_down_lists_face() {
    use crate::win32::uxtheme::look::{look, Class};
    let part = |part: i32, state: i32| {
        let look = look(Class::ComboBox, part, state).unwrap();
        (look.border.unwrap(), look.fill.unwrap())
    };
    let (border, focused, readonly) = (part(4, 1), part(4, 3), part(5, 1));
    assert!(border != readonly && border != focused);
    for (class, style, kept) in [
        ("ComboBoxEx32", 0x3, [readonly, readonly]),
        ("ComboBox", 0x3, [readonly, readonly]),
        ("ComboBox", 0x213, [border, border]),
        ("ComboBox", 0x212, [border, focused]),
    ] {
        let (ctx, mut memory) = program(8);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let params = user::CreateParams { class: class.into(), style: 0x5021_0000 | style, parent: PARENT, menu: 42, x: 10, y: 10, width: 246, height: 200, wide: true, ..Default::default() };
        let hwnd = user::create_window(&ctx, &mut memory, params);
        let inner = inner_of(&ctx, hwnd).unwrap_or(hwnd);
        let edit = ctx.shared.borrow().gui.window(inner).unwrap().control.combo_edit;
        for (focus, kept) in [PARENT, if edit != 0 { edit } else { inner }].into_iter().zip(kept) {
            user::set_focus(&ctx, &mut memory, focus);
            let rows = painted(&ctx, &mut memory, &[hwnd, inner]);
            // (Between the border and the text or its Edit.)
            assert_eq!((rows[0][100], rows[2][2]), kept, "{class} {style:#x}, the focus at {focus:#x}");
        }
    }
}
