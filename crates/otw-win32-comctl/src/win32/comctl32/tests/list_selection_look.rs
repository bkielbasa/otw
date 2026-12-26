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
use super::list_icons::{lv_position, lv_rect};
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
    // (Pictures compared; pixels: more since OTW's fonts measure as
    // Windows', #1377; and #1399's
    // long labels broken without the blank after their first line; fewer
    // since Segoe UI's letters are ClearType's and fitted, #1766: their
    // ink (left out with 2 pixels round it) a pixel wider each side.)
    assert_eq!(counts, [(17, 2230), (17, 7414), (21, 13198), (21, 26193), (79, 44939), (79, 111800)]);
}

/// A flat colour of lv1298's pictures (not a text's ink), or its dot of
/// a focus rectangle: the window's white, the backgrounds 204080 and
/// 408020, black images, the button face, the highlight (Windows' 0078d4,
/// OTW's own) and lv1066.c's o1 images (`gradient1298`: red 20, 60 or a0
/// by the image, green and blue by the row and column).
fn flat(colour: u32) -> bool {
    let ours = crate::win32::gdi::sys_color(13);
    [colour, colour ^ 0xFF_FFFF].iter().any(|&c| {
        let (r, g, b) = (c >> 16, c >> 8 & 0xFF, c & 0xFF);
        let gradient = [0x20, 0x60, 0xA0].contains(&r) && ((g % 8 == 4 && b % 8 == 4 && g < 0x80 && b < 0x80) || (g % 4 == 2 && b % 4 == 2));
        [0xFF_FFFF, 0x20_4080, 0x40_8020, 0, 0xF0_F0F0, 0x00_78D4, ours].contains(&c) || gradient
    })
}

/// #1298, #1295: what an item's label is filled with before its text,
/// replayed from Windows Server 2025 (`scripts/windows-oracle/lv1066.c`
/// round lv1298, runs 50909252860 and 50909883075,
/// `testdata/lv1298*-windows.txt`): in each view and version, with
/// LVM_SETTEXTBKCOLOR's CLR_NONE, 204080, 408020 and CLR_DEFAULT, on the
/// window's white and LVM_SETBKCOLOR's 204080 (on the screen, ps and qs),
/// selected and not, with and without the focus, version 5's large icons
/// overlapping (their labels over the next row's images), and version 5's
/// small icons 16 apart in bounds 17 high (the row under an image the
/// next item's image, o1's images telling which); #1318: the report
/// view's rows, with a second column (round lv1318, run 50929035701,
/// `testdata/lv1318*-windows.txt`: LVS_SHOWSELALWAYS,
/// LVS_EX_FULLROWSELECT, a focused item not selected, UISF_HIDEFOCUS, the
/// Explorer theme). Every pixel of item 0's
/// bounds (p) and of the client's top left (q, where the items 0 to 4 are
/// where Windows has them) that is not a text's ink in either, against
/// OTW's.
#[test]
fn a_labels_background_as_on_windows() {
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let (mut counts, mut skipped) = (Vec::new(), Vec::<String>::new());
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1298-windows.txt"), false),
        (include_str!("../../testdata/lv1298v6-windows.txt"), true),
        (include_str!("../../testdata/lv1298b-windows.txt"), false),
        (include_str!("../../testdata/lv1298bv6-windows.txt"), true),
        (include_str!("../../testdata/lv1318-windows.txt"), false),
        (include_str!("../../testdata/lv1318v6-windows.txt"), true),
    ] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let (mut pictures, mut pixels, mut elsewhere) = (0, 0, 0);
        let mut lv = 0;
        for (run, steps) in runs_of(oracle) {
            // (The bench's lists are one per size: a state list of 16
            // would be o1's small list.)
            if run.contains("o1 X16") {
                continue;
            }
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
            let background = run.split(' ').any(|s| s == "b1");
            let explorer = v6 && run.split(' ').any(|s| s == "E");
            for (name, line, _text_line, picture) in steps {
                apply(&bench, program, lv, name, fonts, tahoma);
                let Some(picture) = picture else { continue };
                // (WM_PRINTCLIENT leaves LVM_SETBKCOLOR's background out.)
                if background && !name.ends_with('s') {
                    continue;
                }
                let at = |what: &str| format!("version 6 {v6}, {run}: {name}: {what}");
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                let (client, client_height) = client_size(&ctx, lv);
                // The region compared: item 0's bounds where OTW has them
                // as Windows does, or the client's top left where OTW has
                // items 0 to 4 where Windows has them.
                let (region, layouts) = if let Some(rest) = picture.head.strip_prefix("client ") {
                    let theirs: Vec<(i32, i32)> = line.split(" at ").nth(1).unwrap().split(' ').take(5).map(|p| p.split_once(',').unwrap()).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect();
                    let ours: Vec<(i32, i32)> = (0..5).map(|i| lv_position(&ctx, program, lv, i).1).collect();
                    let size: Vec<i32> = rest.split(' ').take(2).map(|n| n.parse().unwrap()).collect();
                    ((ours == theirs).then(|| [0, 0, size[0].min(130), size[1].min(100)]), format!("{ours:?} for {theirs:?}"))
                } else {
                    // (Bounds a pixel narrower or wider, OTW's Segoe UI
                    // being Selawik: the part in both.)
                    let (theirs, b) = (four(picture.head, ""), lv_rect(&ctx, program, lv, 0, 0));
                    let same = (theirs[0], theirs[1], theirs[3]) == (b.0, b.1, b.3) && (theirs[2] - b.2).abs() <= 1;
                    (same.then(|| [theirs[0], theirs[1], theirs[2].min(b.2), theirs[3]]), format!("{b:?} for {theirs:?}"))
                };
                let Some([left, top, right, bottom]) = region else {
                    elsewhere += 1;
                    skipped.push(format!("{v6} {run}: {name} {layouts}"));
                    continue;
                };
                let colour = |x: i32, y: i32| {
                    let (_, runs) = picture.rows.iter().find(|(row, _)| *row == y)?;
                    runs.iter().find(|r| r.0 <= x && x <= r.1).map(|r| r.2)
                };
                let (left, top, right, bottom) = (left.max(0), top.max(0), right.min(client), bottom.min(client_height));
                // (Both pictures read once, a pixel round the region more.)
                let (w, h) = (right - left + 4, bottom - top + 2);
                let grid = |get: &dyn Fn(i32, i32) -> Option<u32>| (0..h * w).map(|n| get(left - 2 + n % w, top - 1 + n / w)).collect::<Vec<_>>();
                let (theirs, mine) = (grid(&colour), grid(&|x, y| (x >= 0 && y >= 0 && x < client && y < client_height).then(|| list_pixel(&ctx, lv, x, y) & 0xFF_FFFF)));
                let cell = |g: &Vec<Option<u32>>, x: i32, y: i32| {
                    let (gx, gy) = (x - left + 2, y - top + 1);
                    if gx < 0 || gy < 0 || gx >= w || gy >= h { None } else { g[(gy * w + gx) as usize] }
                };
                let colour = |x: i32, y: i32| cell(&theirs, x, y);
                let ours = |x: i32, y: i32| cell(&mine, x, y);
                // (A text's ink in either, and what is 2 pixels across and
                // 1 up and down from it, left out: its black core is
                // beside its coloured or grey edge.)
                let inked = |get: &dyn Fn(i32, i32) -> Option<u32>, x: i32, y: i32| (-1..=1).any(|dy| (-2..=2).any(|dx| get(x + dx, y + dy).is_some_and(|c| !flat(c))));
                let mut bad = Vec::new();
                for y in top..bottom {
                    for x in left..right {
                        let (Some(want), Some(got)) = (colour(x, y), ours(x, y)) else { continue };
                        if inked(&colour, x, y) || inked(&ours, x, y) {
                            continue;
                        }
                        pixels += 1;
                        // (A focus rectangle's dot on either pixel, its
                        // phase #1286's; a label a pixel wider or
                        // narrower, OTW's Segoe UI being Selawik.)
                        // (The Explorer theme's selection is its own
                        // colours, not the system's highlight.)
                        let fits = |x: i32| colour(x, y).map(|c| if explorer { c } else { system(c) }).is_some_and(|want| got == want || got == want ^ 0xFF_FFFF);
                        if !fits(x) && !fits(x - 1) && !fits(x + 1) && bad.len() < 3 {
                            bad.push(format!("({x}, {y}) {got:06x} for {want:06x}"));
                        }
                    }
                }
                if !bad.is_empty() {
                    wrong.borrow_mut().push(at(&bad.join(", ")));
                }
                pictures += 1;
            }
        }
        counts.push((pictures, pixels, elsewhere));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Pictures compared, pixels, pictures OTW lays out otherwise. Version
    // 6's "Vsmall o1 Fa q" has its items held 19 apart over Arial -20 as
    // Windows has them, #1279. None laid out otherwise since OTW's fonts
    // measure as Windows' (#1377) and labels break as on Windows (#1399).
    // Pixels moved when Segoe UI's letters became ClearType's and fitted,
    // #1766: which pixels are a text's ink (not black, white or a fill)
    // and so left out, its letters' places unchanged; and again when the
    // other faces' became ClearType's, #1775.)
    assert_eq!(counts, [(57, 214390, 0), (57, 250624, 0), (2, 19144, 0), (2, 20256, 0), (25, 38909, 0), (25, 41491, 0)], "{skipped:?}");
}

/// #1298: the order of an icon view's NM_CUSTOMDRAW notifications and
/// their rectangles, replayed from Windows Server 2025 (lv1298, run
/// 50909252860, its c steps: the parent asks for each item's and the
/// paint's post-paint stage): the large and small icon views from the
/// last item shown to the first, the list and report views from the
/// first; version 5's item stages with an empty rectangle, version 6's
/// with the item's bounds (the report view's too, #1318).
#[test]
fn an_icon_views_custom_drawing_as_on_windows() {
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT};
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1298-windows.txt"), false), (include_str!("../../testdata/lv1298v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let mut runs = 0;
        let mut lv = 0;
        // Windows' item stages of each c step, in order: stage, item,
        // rectangle.
        let mut theirs = std::collections::HashMap::<&str, Vec<(u32, i32, [i32; 4])>>::new();
        let mut run = "";
        for line in oracle.lines() {
            if let Some(name) = line.strip_prefix("lv1125: ") {
                run = name;
            } else if let Some(rest) = line.strip_prefix("    cd stage ") {
                let n: Vec<&str> = rest.split(' ').collect();
                let stage = u32::from_str_radix(n[0], 16).unwrap();
                if stage & 0x1_0000 != 0 {
                    let rect = [n[6], n[7], n[8], n[9]].map(|v| v.parse().unwrap());
                    theirs.entry(run).or_default().push((stage, n[2].parse().unwrap(), rect));
                }
            }
        }
        for (run, steps) in runs_of(oracle) {
            if !run.ends_with(" c") {
                continue;
            }
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            for (name, ..) in steps {
                apply(&bench, program, lv, name, fonts, tahoma);
            }
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT);
            program.take();
            ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
            user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
            listview_proc(&ctx, program, lv, 0x000F, 0, 0);
            program.draw_answers.clear();
            let ours: Vec<(u32, i32, [i32; 4])> = program
                .take_drawn()
                .into_iter()
                .filter(|s| s.1 as u32 & 0x1_0000 != 0)
                .map(|s| {
                    let n: Vec<i32> = s.3.as_deref().unwrap().split(' ').take(4).map(|v| v.parse().unwrap()).collect();
                    (s.1 as u32, s.2, [n[0], n[1], n[2], n[3]])
                })
                .collect();
            // (The items OTW shows where Windows shows others, its
            // layout's, are left out of both; each rectangle against
            // the item's bounds as each lays it out.)
            let want = &theirs[run];
            let items = |list: &[(u32, i32, [i32; 4])]| list.iter().map(|s| s.1).collect::<Vec<_>>();
            let shown: Vec<i32> = items(&ours).into_iter().filter(|i| items(want).contains(i)).collect();
            let order = |list: &[(u32, i32, [i32; 4])]| list.iter().filter(|s| shown.contains(&s.1)).map(|s| (s.0, s.1)).collect::<Vec<_>>();
            if order(&ours) != order(want) || shown.is_empty() {
                wrong.borrow_mut().push(format!("version 6 {v6}, {run}: {:?} for {:?}", order(&ours), order(want)));
            }
            for &(stage, item, rect) in &ours {
                let b = lv_rect(&ctx, program, lv, item as u32, 0);
                let expected = if v6 { [b.0, b.1, b.2, b.3] } else { [0; 4] };
                let windows = want.iter().find(|s| s.1 == item).map(|s| s.2);
                let windows_kind = windows.map(|r| if r == [0; 4] { [0; 4] } else { expected });
                if rect != expected || windows_kind.is_some_and(|w| w != rect) {
                    wrong.borrow_mut().push(format!("version 6 {v6}, {run}: stage {stage:x} item {item} {rect:?} for {expected:?} (Windows {windows:?})"));
                }
            }
            runs += 1;
        }
        counts.push(runs);
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(counts, [8, 8]);
}

/// #1318, #1325: a report view's NM_CUSTOMDRAW item and subitem stages
/// and a list's item state by UI state, replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c` round lv1318, runs 50928659044 and
/// 50929035701, `testdata/lv1318*-windows.txt`, its c steps: the parent
/// asks for each item's post-paint stage, and with e1 for each subitem's
/// stages): every item stage's stage, item, uItemState (with
/// CDIS_SHOWKEYBOARDCUES unless UISF_HIDEFOCUS), rectangle and iSubItem,
/// in order, against OTW's; in the large icon view the stages and states.
#[test]
fn a_report_views_custom_drawing_as_on_windows() {
    use super::super::listview_paint::{CDDS_SUBITEM, CDRF_NOTIFYSUBITEMDRAW};
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT};
    type Stage = (u32, i32, u32, [i32; 4], u32);
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1318-windows.txt"), false), (include_str!("../../testdata/lv1318v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let mut theirs = std::collections::HashMap::<&str, Vec<Stage>>::new();
        let mut run = "";
        for line in oracle.lines() {
            if let Some(name) = line.strip_prefix("lv1125: ") {
                run = name;
            } else if let Some(rest) = line.strip_prefix("    cd stage ") {
                let n: Vec<&str> = rest.split(' ').collect();
                let stage = u32::from_str_radix(n[0], 16).unwrap();
                if stage & 0x1_0000 != 0 {
                    let rect = [n[6], n[7], n[8], n[9]].map(|v| v.parse().unwrap());
                    theirs.entry(run).or_default().push((stage, n[2].parse().unwrap(), u32::from_str_radix(n[4], 16).unwrap(), rect, n[15].parse().unwrap()));
                }
            }
        }
        let (mut runs, mut stages, mut lv, mut subitems) = (0, 0, 0, false);
        for (run, steps) in runs_of(oracle) {
            if !run.ends_with(" c") {
                continue;
            }
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            for (name, ..) in steps {
                apply(&bench, program, lv, name, fonts, tahoma);
            }
            // (lv1066.c's e1 stays for the runs after it.)
            subitems |= run.split(' ').any(|s| s == "e1");
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT | if subitems { CDRF_NOTIFYSUBITEMDRAW } else { 0 });
            program.draw_answers.insert(CDDS_ITEMPREPAINT | CDDS_SUBITEM, CDRF_NOTIFYPOSTPAINT);
            program.take();
            ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
            user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
            listview_proc(&ctx, program, lv, 0x000F, 0, 0);
            program.draw_answers.clear();
            let ours: Vec<Stage> = program
                .take_drawn()
                .into_iter()
                .filter(|s| s.1 as u32 & 0x1_0000 != 0)
                .map(|s| {
                    let n: Vec<&str> = s.3.as_deref().unwrap().split(' ').collect();
                    let rect = [n[0], n[1], n[2], n[3]].map(|v| v.parse().unwrap());
                    (s.1 as u32, s.2, n[4].parse().unwrap(), rect, n.get(7).map_or(0, |v| v.parse().unwrap()))
                })
                .collect();
            // (The items both show; in the icon views each lays its
            // items out, the rectangles left out.)
            let report = run.starts_with("Vreport");
            let want = &theirs[run];
            let shown = |list: &[Stage], i: i32| list.iter().any(|s| s.1 == i);
            let both = |list: &[Stage]| list.iter().filter(|s| shown(&ours, s.1) && shown(want, s.1)).map(|s| if report { *s } else { (s.0, s.1, s.2, [0; 4], s.4) }).collect::<Vec<_>>();
            let (a, b) = (both(&ours), both(want));
            if a != b || a.is_empty() {
                let at = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
                wrong.borrow_mut().push(format!("version 6 {v6}, {run}: from stage {at}: {:?} for {:?}", &a[at..(at + 3).min(a.len())], &b[at..(at + 3).min(b.len())]));
            }
            stages += a.len();
            runs += 1;
        }
        counts.push((runs, stages));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Runs; stages compared.)
    // (With the row the client area's bottom cuts, #2326.)
    assert_eq!(counts, [(13, 446), (13, 346)]);
}

/// #1318, #1325: a report row's label fill (`report_label_fill`), its
/// custom drawing's subitem rectangles (`report_draw_rect`) and
/// CDIS_SHOWKEYBOARDCUES, as lv1318 measured them.
#[test]
fn a_report_rows_label_fill_and_custom_draw_rectangles() {
    use super::super::listview_paint::{report_draw_rect, report_label_fill, CDIS_SHOWKEYBOARDCUES};
    use crate::win32::gfx::Rect;
    let (label, text) = (Rect::new(20, 24, 100, 43), Rect::new(20, 24, 61, 43));
    // Version 5: to the column's end always.
    for (highlighted, focus) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(report_label_fill(false, false, highlighted, focus, label, text), label);
    }
    // Version 6: the highlight's rectangle when highlighted or focused,
    // but with LVS_EX_FULLROWSELECT.
    assert_eq!(report_label_fill(true, false, false, false, label, text), label);
    assert_eq!(report_label_fill(true, false, true, false, label, text), text);
    assert_eq!(report_label_fill(true, false, false, true, label, text), text);
    assert_eq!(report_label_fill(true, true, true, true, label, text), label);
    let (first, second) = (Rect::new(0, 24, 100, 43), Rect::new(100, 24, 124, 43));
    assert_eq!(report_draw_rect(false, false, first, Some(2)), Rect::new(0, 0, 100, 0));
    assert_eq!(report_draw_rect(false, true, second, None), Rect::new(100, 0, 124, 0));
    assert_eq!(report_draw_rect(true, false, first, Some(23)), Rect::new(23, 24, 100, 43));
    assert_eq!(report_draw_rect(true, false, second, None), second);
    assert_eq!(report_draw_rect(true, true, first, Some(4)), Rect::new(4, 24, 98, 43));
    assert_eq!(report_draw_rect(true, true, second, None), Rect::new(100, 24, 122, 43));
    assert_eq!(CDIS_SHOWKEYBOARDCUES, 0x200);
}

/// #1298: an icon view's label background (`label_background`), its
/// painting order (`paint_order`) and custom drawing's rectangle
/// (`custom_draw_rect`), as lv1298 measured them.
#[test]
fn an_icon_views_label_background_order_and_custom_draw_rectangle() {
    use super::super::listview_paint::{custom_draw_rect, label_background, paint_order};
    let window = crate::win32::gdi::sys_color(5);
    assert_eq!(label_background(0xFF00_0000), Some(window));
    assert_eq!(label_background(0xFFFF_FFFF), None);
    assert_eq!(label_background(0x0020_8040), Some(0x40_8020));
    assert!(paint_order(LVS_ICON) && paint_order(LVS_SMALLICON));
    assert!(!paint_order(LVS_LIST) && !paint_order(LVS_REPORT));
    let bounds = crate::win32::gfx::Rect::new(0, 0, 42, 22);
    assert_eq!(custom_draw_rect(true, bounds), bounds);
    assert_eq!(custom_draw_rect(false, bounds), crate::win32::gfx::Rect::new(0, 0, 0, 0));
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
