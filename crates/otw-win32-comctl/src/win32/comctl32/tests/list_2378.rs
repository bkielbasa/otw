//! #2378: a list view's overlay images (LVIS_OVERLAYMASK), its cut items
//! (LVIS_CUT) and its drop target (LVIS_DROPHILITED), against Windows'
//! lines (`scripts/windows-oracle/lv2378.c`, run 51927488933, Windows
//! Server 2025 x64; `testdata/lv2378-windows.txt` and
//! `lv2378v6-windows.txt`).
//!
//! The kept lines are replayed as they are: each "create" makes the
//! probe's list of that style and name, each "picture" paints it with
//! or without the keyboard focus, and under it each "stage" is a custom
//! draw stage's uItemState, each "pix" the colours of an item's
//! LVIR_ICON rectangle from its top (the rows kept), each "fill" the
//! commonest colours of its label (of a row with
//! LVS_EX_FULLROWSELECT), of which the flat ones are compared (a text's
//! ink is the font's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{lv_rect, sized_list};
use super::*;
use super::super::listview_looks::{blending, cut_background, item_blend, lit_colour, overlay_of, Blending};
use super::super::listview_paint::{blended, faded, ImageBlend};

const V5: &str = include_str!("../../testdata/lv2378-windows.txt");
const V6: &str = include_str!("../../testdata/lv2378v6-windows.txt");

const LVS_OWNERDATA: u32 = 0x1000;
/// The probe's items' states: overlay 1 (100), overlay 2 (200), cut
/// (4), a drop target (8), selected (2), an overlay without an image
/// (300).
const STATES: [u32; 13] = [0, 0x100, 0x200, 4, 8, 0x104, 0x300, 0x102, 6, 0xA, 4, 0x100, 0x20C];
/// The probe's callback mask: the overlay, the cut and the drop target.
const CALLBACK_BITS: u32 = 0xF0C;
/// A label's colours that are no text's ink: the window, the
/// highlight, the button face, the Explorer theme's selection with and
/// without the focus.
const FLAT: [u32; 5] = [0xFF_FFFF, 0x00_78D4, 0xF0_F0F0, 0xCC_E8FF, 0xD9_D9D9];

/// One "picture" of the kept lines.
#[derive(Debug, Default)]
struct Picture<'a> {
    section: &'a str,
    name: &'a str,
    style: u32,
    focused: bool,
    stages: Vec<(i32, u32)>,
    /// An item's LVIR_ICON rectangle and its rows from the top.
    pix: Vec<(u32, [i32; 4], Vec<Vec<u32>>)>,
    /// An item's label (false) or row (true), its rectangle and its
    /// commonest colours.
    fills: Vec<(bool, u32, [i32; 4], Vec<u32>)>,
}

fn rect_of<'a>(words: &mut impl Iterator<Item = &'a str>) -> [i32; 4] {
    core::array::from_fn(|_| words.next().unwrap().trim_end_matches(':').parse().unwrap())
}

/// A "pix" row: runs of a count and a colour's letter, and how many
/// rows are it.
fn rows_of(text: &str, palette: &[u32]) -> Vec<Vec<u32>> {
    let (run, times) = match text.split_once(" *") {
        Some((run, times)) => (run, times.parse().unwrap()),
        None => (text, 1),
    };
    let (mut row, mut count) = (Vec::new(), 0usize);
    for c in run.chars() {
        match c.to_digit(10) {
            Some(digit) => count = count * 10 + digit as usize,
            None => {
                row.extend(core::iter::repeat(palette[c as usize - 'a' as usize]).take(count.max(1)));
                count = 0;
            }
        }
    }
    vec![row; times]
}

fn pictures(oracle: &str) -> Vec<Picture<'_>> {
    let (mut out, mut section, mut name, mut style) = (Vec::<Picture>::new(), "", "", 0);
    let mut palette = Vec::new();
    for line in oracle.lines().filter(|l| !l.starts_with('#')) {
        let hex = |text: &str| u32::from_str_radix(text, 16).unwrap();
        if !line.starts_with(' ') {
            section = line.trim_end_matches(':');
        } else if let Some(rest) = line.strip_prefix("  create ") {
            let words: Vec<&str> = rest.split(' ').collect();
            (name, style) = (words[0], hex(words[3]));
        } else if let Some(rest) = line.strip_prefix("  picture ") {
            out.push(Picture { section, name, style, focused: rest.contains(" with the focus "), ..Default::default() });
        } else if let Some(rest) = line.strip_prefix("    stage item ") {
            let words: Vec<&str> = rest.split(' ').collect();
            out.last_mut().unwrap().stages.push((words[0].parse().unwrap(), hex(words[2])));
        } else if let Some(rest) = line.strip_prefix("    pix icon") {
            let mut words = rest.split(' ');
            let item = words.next().unwrap().parse().unwrap();
            let rect = rect_of(&mut words);
            palette = words.map(|w| hex(w.split_once('=').unwrap().1)).collect();
            out.last_mut().unwrap().pix.push((item, rect, Vec::new()));
        } else if let Some(rest) = line.strip_prefix("      ") {
            out.last_mut().unwrap().pix.last_mut().unwrap().2.extend(rows_of(rest, &palette));
        } else if let Some(rest) = line.strip_prefix("    fill ") {
            let mut words = rest.split(' ');
            let what = words.next().unwrap();
            let (row, item) = match what.strip_prefix("row") {
                Some(item) => (true, item),
                None => (false, what.strip_prefix("label").unwrap()),
            };
            let rect = rect_of(&mut words);
            let colours: Vec<u32> = words.take_while(|w| *w != "of").step_by(2).map(hex).collect();
            out.last_mut().unwrap().fills.push((row, item.parse().unwrap(), rect, colours));
        } else {
            panic!("{line}");
        }
    }
    out
}

/// The probe's image list of four images `size` square, made with the
/// ILC_* `flags`: a square of 133557; e04020 in the lower left quarter
/// (overlay 1); 20c060 in the upper right (overlay 2); 80a0c0 in the
/// right half. (A list of 8 bits keeps 133557 as 006699 and e04020 as
/// cc6633: the picture "depth8".)
pub(super) fn images(ctx: &ApiContext, handle: u32, size: i32, flags: u32) -> u32 {
    use crate::win32::{commctrl::{ImageList, ImageLists}, icon::IconImage};
    let (ink, red) = if flags & 0xFE == 8 { (0x00_6699, 0xCC_6633) } else { (0x13_3557, 0xE0_4020) };
    let shape = |which: i32, x: i32, y: i32| match which {
        0 => Some(ink),
        1 => (x < size / 2 && y >= size / 2).then_some(red),
        2 => (x >= size * 5 / 8 && y < size * 3 / 8).then_some(0x20_C060),
        _ => (x >= size / 2).then_some(0x80_A0C0),
    };
    let mut list = ImageList::new(size, size, flags, 4, 1);
    list.push((0..4).map(|which| IconImage { width: size, height: size, pixels: (0..size * size).map(|at| shape(which, at % size, at / size)).collect() }).collect::<Vec<_>>());
    list.overlays = [1, 2, -1, -1];
    ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(handle, list);
    handle
}

/// The probe's list `name` of `style` (lv2378.c `look`): 420 x 330 with
/// a client edge, a report's columns of 150 and 80, small and large
/// images, thirteen items "Item N" of `STATES` (items 10 and 11 of image
/// 3); `masked`: under the callback mask f0c, the parent keeping those
/// bits.
pub(super) fn look(ptr_size: u32, v6: bool, name: &str, style: u32, masked: bool) -> (ApiContext, Program, u32) {
    let view = style & 3;
    let (ctx, mut program, first) = program_list(ptr_size, view);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.window_mut(first).unwrap().visible = false;
        let parent = shared.gui.window_mut(PARENT).unwrap();
        (parent.width, parent.height) = (460, 370);
    }
    let list = sized_list(&ctx, &mut program, style & 0xFFFF, 420, 330);
    let columns: &[(&str, i32)] = if view == LVS_REPORT { &[("Name", 150), ("More", 80)] } else { &[] };
    fill(&ctx, &mut program, list, columns, &[]);
    let flags = match name {
        "deep" | "deep-always" | "deep-explorer" => 0x21,
        "depth8" => 0x09,
        "ddb" => 0xFF,
        _ => 0x19,
    };
    listview_proc(&ctx, &mut program, list, 0x1003, 1, images(&ctx, 0x00A1_0010, 16, flags));
    listview_proc(&ctx, &mut program, list, 0x1003, 0, images(&ctx, 0x00A1_0020, 32, flags));
    if name == "fullrow" {
        listview_proc(&ctx, &mut program, list, 0x1036, 0x20, 0x20);
    }
    if name == "bk" {
        // (The COLORREF of 204080.)
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1001, 0, 0x80_4020), 1);
    }
    if name.contains("explorer") {
        assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, list, Some("Explorer".to_string()), None), 0);
    }
    let owner = style & LVS_OWNERDATA != 0;
    if owner {
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x102F, STATES.len() as u32, 0), 1);
        program.dispinfo = ("cb".into(), 0, 0);
    }
    if masked {
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100B, CALLBACK_BITS, 0), 1);
    }
    for (index, &state) in STATES.iter().enumerate() {
        let index = index as u32;
        let mut kept = state;
        if !owner {
            let (at, buffer) = (0x5_1000, 0x5_2000);
            program.write_bytes(buffer, &crate::win32::nt6::testing::wide(&format!("Item {index}"))).unwrap();
            let item = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, at);
            for (field, value) in [(0, 3), (1, index), (2, 0), (5, buffer), (7, if index == 10 || index == 11 { 3 } else { 0 })] {
                item.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, at), index);
        }
        // What the parent keeps (of its eight items the test's
        // `Program` answers).
        if masked && index < 8 {
            program.item_states[index as usize] = state & CALLBACK_BITS;
            kept &= !CALLBACK_BITS;
        }
        if owner && index < 8 {
            program.item_states[index as usize] = state & !2;
            kept &= 2;
        }
        if kept != 0 {
            set_item_state(&ctx, &mut program, list, index, kept, 0xFFFF);
        }
    }
    (ctx, program, list)
}

/// The list's client pixels of a rectangle, as painted, row by row.
pub(super) fn painted(ctx: &ApiContext, list: u32, [left, top, right, bottom]: [i32; 4]) -> Vec<Vec<u32>> {
    let mut shared = ctx.shared.borrow_mut();
    let (ox, oy) = user::with_painter(&mut shared, list, true, |p| (p.ox, p.oy)).unwrap();
    let surface = shared.gdi.surfaces.get(&PARENT).unwrap();
    (top..bottom).map(|y| (left..right).map(|x| surface.get(x + ox, y + oy).map_or(0xFF_00FF, |p| p & 0xFF_FFFF)).collect()).collect()
}

/// The two commonest colours of a rectangle, the flat ones of them.
fn grounds(ctx: &ApiContext, list: u32, rect: [i32; 4]) -> Vec<u32> {
    let mut counts: Vec<(u32, usize)> = Vec::new();
    for pixel in painted(ctx, list, rect).into_iter().flatten() {
        match counts.iter_mut().find(|c| c.0 == pixel) {
            Some(count) => count.1 += 1,
            None => counts.push((pixel, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    counts.into_iter().take(2).map(|c| c.0).filter(|c| FLAT.contains(c)).collect()
}

fn hexes(row: &[u32]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while at < row.len() {
        let run = row[at..].iter().take_while(|&&c| c == row[at]).count();
        out.push_str(&format!("{run}x{:06x} ", row[at]));
        at += run;
    }
    out
}

/// One picture against OTW's list: what differs, in words. `items`:
/// which of its items are looked at.
fn compare(picture: &Picture, ptr_size: u32, v6: bool, masked: bool, items: impl Fn(u32) -> bool) -> Vec<String> {
    let (ctx, mut program, list) = look(ptr_size, v6, picture.name, picture.style, masked);
    let program = &mut program;
    if picture.focused {
        ctx.shared.borrow_mut().gui.focus_hwnd = list;
        send(&ctx, program, list, 0x0007, 0, 0);
    }
    // (CDRF_NOTIFYITEMDRAW: each item's stage.)
    program.draw_answers.insert(1, 0x20);
    program.seen.clear();
    listview_proc(&ctx, program, list, 0x000F, 0, 0);
    let what = format!("{} {} {} {} focus {}{}", if v6 { "v6" } else { "v5" }, ptr_size, picture.section, picture.name, picture.focused, if masked { " masked" } else { "" });
    let mut wrong = Vec::new();
    let stages: Vec<(i32, u32)> = core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|Seen(code, stage, item, more)| (code == -12 && stage == 0x1_0001).then(|| (item, more.unwrap().split(' ').nth(4).unwrap().parse::<u32>().unwrap())))
        .collect();
    for &(item, state) in picture.stages.iter().filter(|s| items(s.0 as u32)) {
        match stages.iter().find(|s| s.0 == item) {
            Some(&(_, ours)) if ours == state => {}
            ours => wrong.push(format!("{what}: stage item {item} state {state:x}, OTW's {:x?}", ours.map(|s| s.1))),
        }
    }
    for (item, rect, rows) in picture.pix.iter().filter(|p| items(p.0)) {
        let (l, t, r, b) = lv_rect(&ctx, program, list, *item, 1);
        if [l, t, r, b] != *rect {
            wrong.push(format!("{what}: icon {item} at {rect:?}, OTW's {:?}", [l, t, r, b]));
            continue;
        }
        let ours = painted(&ctx, list, *rect);
        for (row, (theirs, ours)) in rows.iter().zip(&ours).enumerate() {
            if theirs != ours {
                wrong.push(format!("{what}: icon {item} row {row}: {}, OTW's {}", hexes(theirs), hexes(ours)));
                break;
            }
        }
    }
    for (row, item, rect, colours) in picture.fills.iter().filter(|f| items(f.1)) {
        let (l, t, r, b) = lv_rect(&ctx, program, list, *item, if *row { 0 } else { 2 });
        let theirs: Vec<u32> = colours.iter().take(2).copied().filter(|c| FLAT.contains(c)).collect();
        let ours = grounds(&ctx, list, [l, t, r, b]);
        // (A label is as wide as its text in the font: its top left and
        // its height are compared, a report's and a row's the whole.)
        let same_place = if *row || picture.style & 3 == LVS_REPORT { [l, t, r, b] == *rect } else { b - t == rect[3] - rect[1] };
        if !same_place {
            wrong.push(format!("{what}: {} {item} at {rect:?}, OTW's {:?}", if *row { "row" } else { "label" }, [l, t, r, b]));
        } else if theirs != ours {
            wrong.push(format!("{what}: {} {item} of {theirs:06x?}, OTW's {ours:06x?}", if *row { "row" } else { "label" }));
        }
    }
    wrong
}

fn report(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
}

/// Every kept picture, of both versions and both layouts: the overlay
/// image over the item's image, a cut item's image blended with the
/// list's background, a drop target's with the highlight and its label
/// highlighted, in the four views, with and without the focus, with
/// LVS_SHOWSELALWAYS, LVS_EX_FULLROWSELECT, LVM_SETBKCOLOR, version 6's
/// Explorer theme, image lists of 24, 32 and 8 bits and of the
/// screen's, and a list of LVS_OWNERDATA with no callback mask (version
/// 5 draws none of the three, version 6 the overlay alone).
#[test]
fn the_overlay_the_cut_and_the_drop_target_are_drawn_as_on_windows() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for picture in pictures(oracle) {
            for ptr_size in [4, 8] {
                wrong.extend(compare(&picture, ptr_size, v6, false, |_| true));
                count += picture.pix.len();
            }
        }
    }
    assert_eq!(count, 2 * (38 + 42), "the icons compared");
    report(wrong);
}

/// The states under a callback mask (f0c: the parent keeps the overlay,
/// the cut and the drop target) draw as the kept ones: lv2378.c's
/// pictures "callback" are the pictures "kept" line for line but for
/// the rows' counts, so the kept ones are replayed against a list whose
/// parent answers those bits (the first eight items: the ones the
/// test's parent keeps a state of).
#[test]
fn the_parents_states_under_a_callback_mask_are_drawn_as_kept_ones() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for picture in pictures(oracle).iter().filter(|p| p.name == "kept") {
            wrong.extend(compare(picture, 4, v6, true, |item| item < 8));
            count += 1;
        }
    }
    assert_eq!(count, 8, "the four views' pictures of both versions");
    report(wrong);
}

/// How an image is blended goes by its image list's colours and the
/// version (the lists "kept", "deep", "depth0" to "depth16" and "ddb").
#[test]
fn the_blending_goes_by_the_image_lists_colours() {
    // ILC_COLOR24, ILC_COLORDDB: a pattern in both versions.
    for flags in [0x18, 0x19, 0xFE, 0xFF] {
        assert_eq!((blending(flags, false), blending(flags, true)), (Blending::Dither, Blending::Dither), "{flags:x}");
    }
    // ILC_COLOR32: version 5's a pattern, version 6's by its alpha.
    assert_eq!((blending(0x21, false), blending(0x21, true)), (Blending::Dither, Blending::Alpha));
    // ILC_COLOR, 4, 8, 16: each pixel mixed.
    for flags in [0x00, 0x01, 0x04, 0x08, 0x10, 0x11] {
        assert_eq!((blending(flags, false), blending(flags, true)), (Blending::Mix, Blending::Mix), "{flags:x}");
    }
}

/// What an item's image is blended with, by its state.
#[test]
fn an_items_image_is_blended_by_its_state() {
    let highlight = crate::win32::gdi::sys_color(13);
    let white = 0xFF_FFFF;
    let blend = |v6, explorer, flags, state, focused, show_always| item_blend(v6, explorer, flags, state, state & 2 != 0, focused, show_always, white);
    for v6 in [false, true] {
        for focused in [false, true] {
            // Neither cut, selected nor a drop target; an overlay alone.
            assert_eq!(blend(v6, false, 0x19, 0x100, focused, true), None);
            // Cut: the background, selected or a drop target or not,
            // with the Explorer theme too.
            for state in [4, 6, 0xC, 0xE, 0x104] {
                for explorer in [false, true] {
                    assert_eq!(blend(v6, explorer, 0x19, state, focused, false), Some(ImageBlend::Checkered(white)), "{v6} {state:x}");
                    assert_eq!(blend(v6, explorer, 0x09, state, focused, false), Some(ImageBlend::Half(white)), "{v6} {state:x}");
                }
            }
            // A drop target: the highlight by half, with or without the
            // focus; with the Explorer theme the image as it is.
            for state in [8, 0xA] {
                assert_eq!(blend(v6, false, 0x19, state, focused, false), Some(ImageBlend::Checkered(highlight)));
                assert_eq!(blend(v6, false, 0x09, state, focused, true), Some(ImageBlend::Half(highlight)));
                assert_eq!(blend(v6, true, 0x19, state, focused, true), None);
            }
        }
        // A selected item's with the focus: the highlight by half.
        assert_eq!(blend(v6, false, 0x19, 2, true, false), Some(ImageBlend::Checkered(highlight)));
        assert_eq!(blend(v6, false, 0x10, 2, true, false), Some(ImageBlend::Half(highlight)));
        assert_eq!(blend(v6, false, 0x19, 2, false, false), None);
    }
    // Lists of 32 bits: version 5's a pattern, version 6's mixed, a cut
    // image faded over what is under it.
    assert_eq!(blend(false, false, 0x21, 4, true, false), Some(ImageBlend::Checkered(white)));
    assert_eq!(blend(true, false, 0x21, 4, true, false), Some(ImageBlend::Faded));
    assert_eq!(blend(true, true, 0x21, 0x20C, true, false), Some(ImageBlend::Faded));
    assert_eq!(blend(false, false, 0x21, 2, true, false), Some(ImageBlend::Checkered(highlight)));
    assert_eq!(blend(true, false, 0x21, 2, true, false), Some(ImageBlend::Half(highlight)));
    // Without the focus, with LVS_SHOWSELALWAYS: version 5's as it is,
    // version 6's by a quarter (a list of 24 bits: every other pixel of
    // every other row).
    assert_eq!(blend(false, false, 0x19, 2, false, true), None);
    assert_eq!(blend(true, false, 0x19, 2, false, true), Some(ImageBlend::Sparse(highlight)));
    assert_eq!(blend(true, false, 0x21, 2, false, true), Some(ImageBlend::Quarter(highlight)));
    assert_eq!(blend(true, false, 0x09, 2, false, true), Some(ImageBlend::Quarter(highlight)));
}

/// The blends' pixels, as Windows': 133557 (of 8 bits: 006699) with
/// the window's white and the highlight 0078d4.
#[test]
fn the_blends_pixels_are_windows() {
    // "depth8": cut 7fb2cc, a drop target 006fb6, version 6's quarter
    // 006aa7.
    assert_eq!(blended(0x00_6699, 0, 0, ImageBlend::Half(0xFF_FFFF)), 0x7F_B2CC);
    assert_eq!(blended(0x00_6699, 0, 0, ImageBlend::Half(0x00_78D4)), 0x00_6FB6);
    assert_eq!(blended(0x00_6699, 0, 0, ImageBlend::Quarter(0x00_78D4)), 0x00_6AA7);
    // "deep" of version 6: a drop target 095695, the quarter 0e4576.
    assert_eq!(blended(0x13_3557, 3, 5, ImageBlend::Half(0x00_78D4)), 0x09_5695);
    assert_eq!(blended(0x13_3557, 3, 5, ImageBlend::Quarter(0x00_78D4)), 0x0E_4576);
    // A cut image of it: 899aab on white, 708fab on the Explorer
    // theme's selection, 0a5796 on its border.
    assert_eq!(faded(0x13_3557, 0xFF_FFFF), 0x89_9AAB);
    assert_eq!(faded(0x13_3557, 0xCC_E8FF), 0x70_8FAB);
    assert_eq!(faded(0x13_3557, 0x00_78D4), 0x0A_5796);
    // The patterns: every other pixel; every other pixel of every other
    // row.
    let row = |y: i32, blend: ImageBlend| (0..4).map(|x| blended(1, x, y, blend)).collect::<Vec<_>>();
    assert_eq!((row(0, ImageBlend::Checkered(9)), row(1, ImageBlend::Checkered(9))), (vec![9, 1, 9, 1], vec![1, 9, 1, 9]));
    assert_eq!((row(0, ImageBlend::Sparse(9)), row(1, ImageBlend::Sparse(9))), (vec![9, 1, 9, 1], vec![1, 1, 1, 1]));
}

/// A label's highlight: a selected item's as the list shows it, else a
/// drop target's the highlight.
#[test]
fn a_drop_targets_label_is_highlighted() {
    let highlight = crate::win32::gdi::sys_color(13);
    assert_eq!(lit_colour(None, 0), None);
    assert_eq!(lit_colour(None, 0x104), None);
    assert_eq!(lit_colour(None, 8), Some(highlight));
    assert_eq!(lit_colour(None, 0x20C), Some(highlight));
    // (Selected in a list without the focus, with LVS_SHOWSELALWAYS:
    // the button face stays.)
    assert_eq!(lit_colour(Some(0xF0_F0F0), 0xA), Some(0xF0_F0F0));
    assert_eq!(lit_colour(Some(highlight), 2), Some(highlight));
}

/// The overlay a state names, and the background a cut image goes to.
#[test]
fn a_states_overlay_is_its_image_lists() {
    let (ctx, _program, _) = program_list(4, 0);
    let handle = images(&ctx, 0x00A1_0010, 16, 0x19);
    let image = |index: usize| ctx.shared.borrow().ext.find::<crate::win32::commctrl::ImageLists>().unwrap().get(&handle).unwrap().images[index].clone();
    assert_eq!(overlay_of(&ctx, handle, 0), (0x19, None));
    assert_eq!(overlay_of(&ctx, handle, 0x10E), (0x19, Some(image(1))));
    assert_eq!(overlay_of(&ctx, handle, 0x200), (0x19, Some(image(2))));
    // Overlays 3 and 4 have no image; 5 to 15 are none.
    for state in [0x300, 0x400, 0x500, 0xF00] {
        assert_eq!(overlay_of(&ctx, handle, state), (0x19, None), "{state:x}");
    }
    // No such image list.
    assert_eq!(overlay_of(&ctx, 0x1234, 0x100), (0, None));
    // LVM_SETBKCOLOR's colour (a COLORREF), else the window's.
    assert_eq!(cut_background(Some(0x80_4020)), 0x20_4080);
    assert_eq!(cut_background(None), crate::win32::gdi::sys_color(5));
    assert_eq!(cut_background(Some(0xFFFF_FFFF)), crate::win32::gdi::sys_color(5));
}
