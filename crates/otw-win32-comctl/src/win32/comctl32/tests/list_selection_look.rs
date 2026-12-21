//! A selected item's colours, replayed from Windows: version 6's
//! Explorer theme's selection (#1284) and a selected item's image
//! blended with the highlight (#1274).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_columns::list_pixel;
use super::list_focus_rect::{apply, four, runs_of};
use super::list_icon_line::Bench;
use super::list_icons::lv_rect;
use super::*;
use super::super::listview_paint::{blended, explorer_selection, image_blend, over, ImageBlend};

/// The colours of a selection, flat (not a text's ink): the window's
/// white and lv1284's background 204080, the classic highlight and
/// button face, the Explorer theme's parts on white and on 204080; each
/// also inverted by a focus rectangle's dot.
const THEME: [u32; 14] = [0xFFFFFF, 0x204080, 0x0078D4, 0xF0F0F0, 0xCCE8FF, 0xCCE4F6, 0xD9D9D9, 0x949494, 0x9D9D9D, 0x1A4F99, 0x1A4B90, 0x1B366D, 0x13254A, 0x14274F];
/// An image's colours: lv1066.c's black and 133557 images, and blended
/// with the highlight 0078d4, by half and by a quarter.
const IMAGE: [u32; 6] = [0x000000, 0x133557, 0x095695, 0x0E4576, 0x003C6A, 0x001E35];

/// A colour of Windows' made of its highlight 0078d4 (the highlight,
/// a dot on it, an image of black or 133557 blended with it) made of
/// OTW's system highlight instead.
fn system(colour: u32) -> u32 {
    let ours = crate::win32::gdi::sys_color(13);
    match colour {
        0x00_78D4 => ours,
        0xFF_872B => ours ^ 0xFF_FFFF,
        0x00_3C6A => blended(0, 0, 0, ImageBlend::Half(ours)),
        0x09_5695 => blended(0x13_3557, 0, 0, ImageBlend::Half(ours)),
        0x00_1E35 => blended(0, 0, 0, ImageBlend::Quarter(ours)),
        0x0E_4576 => blended(0x13_3557, 0, 0, ImageBlend::Quarter(ours)),
        other => other,
    }
}

fn theme(colour: u32) -> bool {
    THEME.contains(&colour) || THEME.contains(&(colour ^ 0xFF_FFFF))
}

/// #1284 and #1274: a selected item's pixels in each view, replayed from
/// Windows Server 2025 (`scripts/windows-oracle/lv1066.c` rounds lv1263,
/// lv1273 and lv1284, runs 50880877267, 50884900474 and 50890961168,
/// `testdata/lv1263*-windows.txt`, `lv1273*`, `lv1284*`): every picture of
/// a selected item 0, in both versions, with and without the Explorer
/// theme, the list's keyboard focus, LVS_SHOWSELALWAYS, images of black
/// and of 133557, on the window's white and on LVM_SETBKCOLOR's 204080
/// (only on the screen, ps: WM_PRINTCLIENT leaves that background out).
/// Each pixel of the item's bounds from their top left against OTW's:
/// outside the label (images, state images and what is round them) every
/// pixel of a selection's or an image's colour; inside it with the
/// Explorer theme, each pixel both draw a selection's colour at (the
/// text's ink, OTW's Segoe UI being Selawik, left out); a classic label's
/// highlight is the focus rectangle's replay's.
#[test]
fn a_selected_items_colours_as_on_windows() {
    // (The runs OTW lays out otherwise: #1285.)
    const KNOWN: [&str; 2] = ["Vlist t4 f1 x3 p x2 p", "Vlist E t4 f1 x3 p"];
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1263-windows.txt"), false),
        (include_str!("../../testdata/lv1263v6-windows.txt"), true),
        (include_str!("../../testdata/lv1273-windows.txt"), false),
        (include_str!("../../testdata/lv1273v6-windows.txt"), true),
        (include_str!("../../testdata/lv1284-windows.txt"), false),
        (include_str!("../../testdata/lv1284v6-windows.txt"), true),
    ] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let (mut pictures, mut pixels) = (0, 0);
        let mut lv = 0;
        for (run, steps) in runs_of(oracle) {
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
            let explorer = v6 && run.split(' ').any(|s| s == "E");
            let background = run.split(' ').any(|s| s == "b1");
            for (name, _line, _text_line, picture) in steps {
                apply(&bench, program, lv, name, fonts, tahoma);
                let Some(picture) = picture else { continue };
                if !picture.head.contains(" item s") || KNOWN.contains(&run) || (background && name != "ps") {
                    continue;
                }
                let at = |what: &str| format!("version 6 {v6}, {run}: {name}: {what}");
                let (theirs, their_label) = (four(picture.head, ""), four(picture.head, " label "));
                let colour = |x: i32, y: i32| {
                    let (_, runs) = picture.rows.iter().find(|(row, _)| *row == y)?;
                    runs.iter().find(|r| r.0 <= x && x <= r.1).map(|r| r.2)
                };
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                let (b, l) = (lv_rect(&ctx, program, lv, 0, 0), lv_rect(&ctx, program, lv, 0, 2));
                let ours = [b.0, b.1, b.2, b.3];
                let our_label = [l.0, l.1, l.2, l.3];
                let (client, client_height) = client_size(&ctx, lv);
                let inside = |r: [i32; 4], x: i32, y: i32| r[0] <= x && x < r[2] && r[1] <= y && y < r[3];
                // (Where OTW lays the bounds out otherwise, #1208, or the text is
                // Selawik's width, only the pixels at the same place in both
                // bounds outside both labels, the images'.)
                let (width, height) = (theirs[2] - theirs[0], theirs[3] - theirs[1]);
                let same = (ours[2] - ours[0], ours[3] - ours[1]) == (width, height);
                let mut bad = Vec::new();
                for dy in 0..height {
                    for dx in 0..width {
                        let Some(want) = colour(theirs[0] + dx, theirs[1] + dy) else { continue };
                        let (x, y) = if same { (ours[0] + dx, ours[1] + dy) } else { (theirs[0] + dx, theirs[1] + dy) };
                        if x < 0 || y < 0 || x >= client || y >= client_height || !inside(ours, x, y) {
                            continue;
                        }
                        let edge = |r: [i32; 4]| x == r[0] || x == r[2] - 1 || y == r[1] || y == r[3] - 1;
                        if !same && (edge(ours) || edge(theirs)) {
                            continue;
                        }
                        // (Version 5's small images in a row of 17 have
                        // their colour on the row under them too, #1295.)
                        if !v6 && run.starts_with("Vsmall") && height == 17 && dy == 16 && dx < 16 {
                            continue;
                        }
                        let got = list_pixel(&ctx, lv, x, y) & 0xFF_FFFF;
                        let label = inside(their_label, theirs[0] + dx, theirs[1] + dy) || inside(our_label, x, y);
                        let compared = match (label, same) {
                            (true, true) => explorer && theme(want) && want != 0 && theme(got) && got != 0,
                            (true, false) => false,
                            (false, _) => theme(want) || IMAGE.contains(&want),
                        };
                        if !compared {
                            continue;
                        }
                        pixels += 1;
                        // (The classic highlight is the system's, OTW's
                        // 0078d7; a focus rectangle's dot on either pixel,
                        // its phase #1286's.)
                        let want = if explorer { want } else { system(want) };
                        if got != want && got != want ^ 0xFF_FFFF && bad.len() < 3 {
                            bad.push(format!("({dx}, {dy}) {got:06x} for {want:06x}"));
                        }
                    }
                }
                if !bad.is_empty() {
                    wrong.borrow_mut().push(at(&format!("from the bounds' top left {}; bounds {ours:?} for {theirs:?}", bad.join(", "))));
                }
                pictures += 1;
            }
        }
        counts.push((pictures, pixels));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Pictures compared; pixels.)
    assert_eq!(counts, [(17, 2178), (17, 7414), (21, 12491), (21, 24737), (79, 44083), (79, 103916)]);
}

/// #1284: the Explorer theme's selection is its colours over what is
/// under them, each channel rounded (lv1284 "Vsmall E b1 f1 x2 ps",
/// "Vsmall E b1 y1 S16 x1 ps": on the window's white and on 204080).
#[test]
fn the_explorer_selection_is_its_colours_over_the_background() {
    let focused = explorer_selection(true, false);
    let grey = explorer_selection(false, true);
    // Without the focus and LVS_SHOWSELALWAYS as with it.
    assert_eq!(explorer_selection(false, false), focused);
    assert_eq!(explorer_selection(true, true), focused);
    for (look, under, parts) in [
        (focused, 0xFF_FFFF, [0x00_78D4, 0xCC_E4F6, 0xCC_E8FF]),
        (focused, 0x20_4080, [0x00_78D4, 0x1A_4B90, 0x1A_4F99]),
        (grey, 0xFF_FFFF, [0x94_9494, 0x9D_9D9D, 0xD9_D9D9]),
        (grey, 0x20_4080, [0x13_254A, 0x14_274F, 0x1B_366D]),
    ] {
        let got = [over(under, look.border), over(under, look.corner), over(under, look.inside)];
        assert_eq!(got, parts, "{look:?} over {under:06x}");
    }
}

/// #1274: a selected item's image blended with the highlight 0078d4
/// (lv1263 and lv1284, "Vsmall S16", "Vicon m1", "Vreport O m1"):
/// version 5 with the focus a checkerboard from the image's top left,
/// version 6 half and half, without the focus with LVS_SHOWSELALWAYS a
/// quarter (version 5 not); none with the Explorer theme, without
/// LVS_SHOWSELALWAYS or not selected.
#[test]
fn a_selected_items_image_is_blended_with_the_highlight() {
    // (The system's highlight; Windows Server 2025's 0078d4 below.)
    let ours = crate::win32::gdi::sys_color(13);
    assert_eq!(image_blend(false, false, true, true, false), Some(ImageBlend::Checkered(ours)));
    assert_eq!(image_blend(true, false, true, true, false), Some(ImageBlend::Half(ours)));
    assert_eq!(image_blend(true, false, true, false, true), Some(ImageBlend::Quarter(ours)));
    let highlight = 0x00_78D4;
    assert_eq!(image_blend(false, false, true, false, true), None);
    assert_eq!(image_blend(true, false, true, false, false), None);
    assert_eq!(image_blend(true, true, true, true, false), None);
    assert_eq!(image_blend(true, false, false, true, true), None);
    assert_eq!([0, 1, 2].map(|x| blended(0x13_3557, x, 0, ImageBlend::Checkered(highlight))), [0x00_78D4, 0x13_3557, 0x00_78D4]);
    assert_eq!(blended(0x13_3557, 0, 1, ImageBlend::Checkered(highlight)), 0x13_3557);
    assert_eq!([0x13_3557, 0].map(|p| blended(p, 0, 0, ImageBlend::Half(highlight))), [0x09_5695, 0x00_3C6A]);
    assert_eq!([0x13_3557, 0].map(|p| blended(p, 0, 0, ImageBlend::Quarter(highlight))), [0x0E_4576, 0x00_1E35]);
}
