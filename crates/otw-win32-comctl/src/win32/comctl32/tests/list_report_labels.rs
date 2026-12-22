//! A report view's label: where it is, where its text is drawn, how far
//! it is highlighted and hit, replayed from Windows (#1249).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_columns::list_pixel;
use super::list_icon_line::{hit_at, Bench};
use super::list_icons::lv_rect;
use super::*;

/// GetTextExtentPoint32 of "Item 0" in Segoe UI 9 (lfHeight -12) on
/// Windows Server 2025 and 2022 (lv1249: "text 'Item 0' extent 33").
pub(super) const WINDOWS_ITEM_0: i32 = 33;

/// OTW's width of `text` in list `lv`'s font (OTW's Segoe UI is Selawik).
pub(super) fn text_width(ctx: &ApiContext, lv: u32, text: &str) -> i32 {
    ListFont::of(ctx, lv).width(&text.encode_utf16().collect::<Vec<_>>())
}

/// lv1066.c's `texts1249`, item 0's texts of the t steps.
const TEXTS: [&str; 6] = ["", "W", "iiii", "Item 0 wide WW", "A longer label of item 0", "Mm"];

/// One step of a run as Windows printed it: its name, its line, the
/// select bounds, the hits across the row, the text's line, and the ink
/// on each row of item 0's bounds a k step printed before its line.
#[derive(Default)]
struct Step<'a> {
    name: &'a str,
    line: &'a str,
    select: [i32; 4],
    hits: Vec<(i32, i32, u32)>,
    hits_y: i32,
    text: &'a str,
    rows: Vec<(i32, Vec<(i32, i32)>)>,
}

/// "a b c d" after `key` in `line`.
fn four(line: &str, key: &str) -> [i32; 4] {
    let rest = &line[line.find(key).unwrap() + key.len()..];
    let n: Vec<i32> = rest.split(' ').take(4).map(|n| n.parse().unwrap()).collect();
    [n[0], n[1], n[2], n[3]]
}

/// "a-b c-d" runs.
fn runs_of(text: &str) -> Vec<(i32, i32)> {
    text.split(' ')
        .filter(|r| !r.is_empty())
        .map(|r| {
            let (a, b) = r.rsplit_once('-').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        })
        .collect()
}

/// The runs of lv1249's output, each its steps.
fn runs_of_oracle(oracle: &str) -> Vec<(&str, Vec<Step<'_>>)> {
    let mut runs: Vec<(&str, Vec<Step<'_>>)> = Vec::new();
    let mut rows = Vec::new();
    for line in oracle.lines() {
        if let Some(run) = line.strip_prefix("lv1125: ") {
            runs.push((run, Vec::new()));
            continue;
        }
        let Some((_, steps)) = runs.last_mut() else { continue };
        let Some(rest) = line.strip_prefix("  ") else { continue };
        if let Some(row) = rest.strip_prefix("ink at y ") {
            let (y, list) = row.split_once(':').unwrap();
            rows.push((y.parse().unwrap(), runs_of(list.trim())));
        } else if let Some(select) = rest.strip_prefix("select ") {
            steps.last_mut().unwrap().select = four(select, "");
        } else if let Some(along) = rest.strip_prefix("hits at y ") {
            let (y, list) = along.split_once(": ").unwrap();
            let step = steps.last_mut().unwrap();
            step.hits_y = y.parse().unwrap();
            step.hits = list
                .split(' ')
                .map(|p| {
                    let (x, what) = p.split_once(':').unwrap();
                    let (item, flags) = what.split_once('/').unwrap();
                    (x.parse().unwrap(), item.parse().unwrap(), u32::from_str_radix(flags, 16).unwrap())
                })
                .collect();
        } else if rest.starts_with("text ") {
            steps.last_mut().unwrap().text = rest;
        } else if let Some((name, line)) = rest.split_once(": ").filter(|(_, line)| line.starts_with("report ")) {
            steps.push(Step { name, line, rows: core::mem::take(&mut rows), ..Step::default() });
        }
    }
    runs
}

/// OTW's runs of pixels on row `y` of list `lv` that are not the
/// window's white, from x `from` to `to`.
fn row_runs(ctx: &ApiContext, lv: u32, y: i32, (from, to): (i32, i32)) -> Vec<(i32, i32)> {
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for x in from..=to {
        if list_pixel(ctx, lv, x, y) & 0xFF_FFFF != 0xFF_FFFF {
            match runs.last_mut() {
                Some(last) if last.1 + 1 == x => last.1 = x,
                _ => runs.push((x, x)),
            }
        }
    }
    runs
}

/// One label lv1259 hooked the drawing of: the font, item 0's text,
/// bounds and label, and the call's point and rectangle (ExtTextOutW's
/// in version 5, DrawTextW's in version 6, whose point is its
/// rectangle's top left).
struct Hooked<'a> {
    face: &'a str,
    height: i32,
    weight: i32,
    /// The font's tmHeight.
    tm: i32,
    text: &'a str,
    bounds: [i32; 4],
    label: [i32; 4],
    at: (i32, i32),
    rect: [i32; 4],
}

/// The labels of lv1259's output.
fn hooked_labels(oracle: &str) -> Vec<Hooked<'_>> {
    let (mut font, mut text, mut labels) = (("", 0, 0, 0), None, Vec::new());
    for line in oracle.lines() {
        if let Some(rest) = line.strip_prefix("font ") {
            let (name, metrics) = rest.split_once(':').unwrap();
            let (face_height, weight) = name.split_once(" weight ").unwrap();
            let (face, height) = face_height.rsplit_once(' ').unwrap();
            let tm = metrics.split(" height ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
            font = (face, height.parse().unwrap(), weight.parse().unwrap(), tm);
        } else if let Some(rest) = line.strip_prefix("  text '") {
            let (t, rest) = rest.split_once('\'').unwrap();
            text = Some((t, four(rest, " bounds "), four(rest, " label ")));
        } else if let Some(call) = line.strip_prefix("    ") {
            let (text, bounds, label) = text.take().unwrap();
            let rect = four(call, " rect ");
            let at = match call.strip_prefix("ExtTextOutW ") {
                Some(point) => {
                    let (x, rest) = point.split_once(',').unwrap();
                    (x.parse().unwrap(), rest.split(' ').next().unwrap().parse().unwrap())
                }
                None => (rect[0], rect[1]),
            };
            labels.push(Hooked { face: font.0, height: font.1, weight: font.2, tm: font.3, text, bounds, label, at, rect });
        }
    }
    labels
}

/// How far into its label version 5 draws "Item 0" in Tahoma -11, as
/// lv1259 hooked it.
fn tahoma_11_v5_origin() -> i32 {
    let labels = hooked_labels(include_str!("../../testdata/lv1259-windows.txt"));
    let hooked = labels.iter().find(|l| (l.face, l.height, l.weight, l.text) == ("Tahoma", -11, 400, "Item 0")).unwrap();
    hooked.at.0 - hooked.label[0]
}

/// #1259: where a report view draws item 0's label, replayed from the
/// text calls the list makes on Windows Server 2025 (Server 2022 the
/// same; `scripts/windows-oracle/lv1066.c` round lv1259, run
/// 51132114823, `testdata/lv1259-windows.txt` and
/// `lv1259v6-windows.txt`): in 27 fonts (Tahoma -8 to -20 and bold,
/// Segoe UI, Arial, Verdana, Microsoft Sans Serif, MS Sans Serif,
/// Courier New, Times New Roman) and 3 texts, 2 into the label at the
/// row's top in version 5 clipped to the label (ExtTextOutW with
/// ETO_CLIPPED), 2 into it in the row's middle in version 6 and clipped
/// to that rectangle, which ends 2 short of the column's end (DrawTextW).
/// Item 0's label is compared too; the label's bottom and the text's
/// top only where OTW's font is as high as Windows' (not OTW's stand-ins
/// for Courier New and Times New Roman, #1432).
#[test]
fn a_report_views_label_is_drawn_where_windows_draws_it_in_every_font() {
    let mut wrong = Vec::new();
    let (mut seen, mut heights) = (Vec::new(), 0);
    for (oracle, v6) in [(include_str!("../../testdata/lv1259-windows.txt"), false), (include_str!("../../testdata/lv1259v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let labels = hooked_labels(oracle);
        for hooked in &labels {
            let lv = bench.start(program, "Vreport");
            ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            fill(&ctx, program, lv, &[("Name", 100)], &[]);
            let face = hooked.face.as_bytes().to_vec();
            let lf = crate::win32::gdi::LogFont { height: hooked.height, width: 0, escapement: 0, weight: hooked.weight, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face };
            let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
            listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1);
            super::list_sort::set_item_text(&ctx, program, lv, 0, 0, Some(hooked.text));
            let bounds = lv_rect(&ctx, program, lv, 0, 0);
            let label = lv_rect(&ctx, program, lv, 0, 2);
            let columns = with_list(&ctx, lv, |list| list.columns.clone());
            let layout = report_layout(&ctx, lv, &columns);
            let item = with_list(&ctx, lv, |list| list.items.get(0)).unwrap();
            let font = ListFont::of(&ctx, lv);
            let drawn = cell_text(&layout, &font, 0, &item, 0, false, None).unwrap();
            let (left, top) = (bounds.0, bounds.1);
            let mut ours = vec![label.0 - left, label.2 - left, drawn.x - left, drawn.clip.left - left, drawn.clip.right - left];
            let [bx, by, ..] = hooked.bounds;
            let mut theirs = vec![hooked.label[0] - bx, hooked.label[2] - bx, hooked.at.0 - bx, hooked.rect[0] - bx, hooked.rect[2] - bx];
            if font.cell() == hooked.tm {
                ours.extend([label.3 - top, drawn.y - top]);
                theirs.extend([hooked.label[3] - by, hooked.at.1 - by]);
                heights += 1;
            }
            if ours != theirs {
                wrong.push(format!("version 6 {v6}, {} {} {} '{}': label left, right, text x, clip left, right (label bottom, text y) {ours:?} for {theirs:?}", hooked.face, hooked.height, hooked.weight, hooked.text));
            }
        }
        seen.push(labels.len());
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(seen, [81, 81]);
    // (Courier New -11 and -13 and Times New Roman -11 not.)
    assert_eq!(heights, 2 * 81 - 2 * 9, "labels whose heights were compared");
}

/// #1249: a report view's label, replayed from Windows Server 2025
/// (Server 2022 the same but for the ink of version 6's check boxes;
/// `scripts/windows-oracle/lv1066.c` round lv1249, runs 50869902850 and
/// 50870483110, `testdata/lv1249-windows.txt` and
/// `lv1249v6-windows.txt`): a column of 100 (two with "O O"), with and
/// without small images, item 0 selected (x1, x2 also focused) in a
/// list with the keyboard focus (f1) or not, LVS_EX_FULLROWSELECT (w1),
/// the Explorer theme, other texts (t0..t5) and fonts. After each step,
/// from item 0's bounds' top left: its icon rectangle and label, its
/// select bounds and what LVM_HITTEST finds across its row, the end of
/// the label's text taken from Windows' less the text's
/// GetTextExtentPoint32 there and OTW's own width of it (OTW's Segoe UI
/// is Selawik; the same in the other fonts) where it is not the
/// column's end. At the k steps: where the label's text is drawn
/// (Windows' first column of its ink after the label's left, less where
/// TextOut puts the text's first ink, in an item not selected), and the
/// ink on the bounds' last row, which no text reaches (the highlight;
/// not with a state list or check boxes; with a focused item its focus
/// rectangle's dots, the highlight inverted, too, #1263).
#[test]
fn a_report_views_label_text_highlight_and_hits_as_on_windows() {
    use crate::win32::{commctrl::ImageLists, icon::IconImage};
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1249-windows.txt"), false), (include_str!("../../testdata/lv1249v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (tahoma, segoe_20) = (font_handle(&ctx, "Tahoma", -11), font_handle(&ctx, "Segoe UI", -20));
        let (mut steps_seen, mut hits, mut origins, mut inks) = (0, 0, 0, 0);
        let mut lv = 0;
        for (run, steps) in runs_of_oracle(oracle) {
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
            let ink_compared = !run.contains("C1") && !run.contains("X16");
            for step in steps {
                let name = step.name;
                match name.split_at(1) {
                    ("O", _) => fill(&ctx, program, lv, &[("Name", 100)], &[]),
                    ("S", size) if size != "0" => {
                        bench.step(program, lv, name, fonts);
                        let size: i32 = size.parse().unwrap();
                        let image = IconImage { width: size, height: size, pixels: vec![Some(0); (size * size) as usize] };
                        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image; 3];
                    }
                    ("t", n) => drop(super::list_sort::set_item_text(&ctx, program, lv, 0, 0, Some(TEXTS[n.parse::<usize>().unwrap()]))),
                    ("x", n) => drop(set_item_state(&ctx, program, lv, 0, [0, 2, 3][n.parse::<usize>().unwrap()], 3)),
                    ("f", "1") => drop(user::set_focus(&ctx, program, lv)),
                    ("w", n) => drop(listview_proc(&ctx, program, lv, 0x1036, 0x20, if n == "1" { 0x20 } else { 0 })),
                    ("k", _) => {}
                    ("F", "t") => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, tahoma, 1)),
                    ("F", "s") => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, segoe_20, 1)),
                    _ => bench.step(program, lv, name, fonts),
                }
                if with_list(&ctx, lv, |list| list.columns.is_empty()) {
                    continue;
                }
                let check = |what: &str, ours: i32, theirs: i32| {
                    if ours != theirs {
                        wrong.borrow_mut().push(format!("version 6 {v6}, {run}: {name}: {what} {ours} for {theirs}"));
                    }
                };
                let theirs = four(step.line, " bounds ");
                let ours = lv_rect(&ctx, program, lv, 0, 0);
                let (icon, label) = (four(step.line, " icon "), four(step.line, " label "));
                let (our_icon, our_label, our_select) = (lv_rect(&ctx, program, lv, 0, 1), lv_rect(&ctx, program, lv, 0, 2), lv_rect(&ctx, program, lv, 0, 3));
                check("icon's left", our_icon.0 - ours.0, icon[0] - theirs[0]);
                check("icon's right", our_icon.2 - ours.0, icon[2] - theirs[0]);
                check("label's left", our_label.0 - ours.0, label[0] - theirs[0]);
                check("label's right", our_label.2 - ours.0, label[2] - theirs[0]);
                // The text, Windows' extent of it, OTW's width.
                let text = step.text.split('\'').nth(1).unwrap();
                let extent: i32 = step.text.split(" extent ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let shift = if text.is_empty() { 0 } else { text_width(&ctx, lv, text) - extent };
                // Where Windows' text ends, as far as OTW's does.
                let longer = |end: i32| if end >= label[2] || end >= theirs[2] { 0 } else { shift };
                let select = step.select;
                check("select's left", our_select.0 - ours.0, select[0] - theirs[0]);
                check("select's right", our_select.2 - ours.0, select[2] - theirs[0] + longer(select[2]));
                // The hits across the row.
                let y = step.hits_y - theirs[1] + ours.1;
                let points = &step.hits;
                // (Where the label's text ends: after a run of the label
                // past its left.)
                let text_end = |i: usize| i > 0 && points[i - 1].2 == 4 && points[i].0 > label[0];
                for (i, &(x, item, flags)) in points.iter().enumerate() {
                    let start = if text_end(i) { x + longer(x) } else { x };
                    let last = match points.get(i + 1) {
                        Some(next) if text_end(i + 1) => next.0 - 1 + longer(next.0),
                        Some(next) => next.0 - 1,
                        None => start,
                    };
                    for at in [start, last] {
                        let got = hit_at(&ctx, program, lv, at - theirs[0] + ours.0, y);
                        let want = if item == -1 { (-1, None) } else { (0, Some(flags)) };
                        if got.0 != want.0 || want.1.is_some_and(|f| f != got.1) || item == -1 && got.1 != flags {
                            wrong.borrow_mut().push(format!("version 6 {v6}, {run}: {name}: the hit at {at} found {got:?} for {item}/{flags:x}"));
                        }
                    }
                    hits += 1;
                }
                steps_seen += 1;
                if name != "k" {
                    continue;
                }
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                // Where the text is drawn, in an item not selected.
                let selected = step.text.contains(" item s");
                if !selected && !text.is_empty() {
                    let own: i32 = step.text.split(" own ink ").nth(1).unwrap().split('-').next().unwrap().parse().unwrap();
                    let ink = step.rows.iter().flat_map(|(_, runs)| runs.iter().map(|r| r.0)).filter(|&x| x >= label[0]).min().unwrap();
                    let columns = with_list(&ctx, lv, |list| list.columns.clone());
                    let layout = report_layout(&ctx, lv, &columns);
                    let item = with_list(&ctx, lv, |list| list.items.get(0)).unwrap();
                    let drawn = cell_text(&layout, &ListFont::of(&ctx, lv), 0, &item, 0, false, None).unwrap();
                    // (Version 5's Tahoma 8 "I" inks a column left of the
                    // point it is drawn at on the screen and from it in
                    // the DIB TextOut drew in: that point as lv1259
                    // hooked it, #1259.)
                    let origin = match run.contains("Ft") && !v6 {
                        true => label[0] + tahoma_11_v5_origin(),
                        false => ink - own,
                    };
                    check("text's left", drawn.x - ours.0, origin - theirs[0]);
                    origins += 1;
                }
                if ink_compared {
                    let (_, last) = step.rows.last().unwrap();
                    let want: Vec<(i32, i32)> = last.iter().map(|&(a, b)| (a - theirs[0], b - theirs[0] + if b + 1 == select[2] { longer(b + 1) } else { 0 })).collect();
                    let to = (ours.2 + 2).min(client_size(&ctx, lv).0 - 1);
                    let got: Vec<(i32, i32)> = row_runs(&ctx, lv, ours.3 - 1, (ours.0.max(0), to)).into_iter().map(|(a, b)| (a - ours.0, b - ours.0)).collect();
                    if got != want {
                        wrong.borrow_mut().push(format!("version 6 {v6}, {run}: {name}: the last row's ink {got:?} for {want:?}"));
                    }
                    inks += 1;
                }
            }
        }
        counts.push((steps_seen, hits, origins, inks));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps; parts hit; texts' places; last rows of ink.)
    assert_eq!(counts, [(186, 871, 17, 40), (186, 750, 17, 40)]);
}
