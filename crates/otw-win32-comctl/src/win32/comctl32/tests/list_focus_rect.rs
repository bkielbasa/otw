//! A focused item's focus rectangle, replayed from Windows (#1263,
//! #1273).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_columns::list_pixel;
use super::list_icon_line::Bench;
use super::list_icons::lv_rect;
use super::list_report_labels::text_width;
use super::*;

/// lv1066.c's `texts1249`, item 0's texts of the t steps.
const TEXTS: [&str; 6] = ["", "W", "iiii", "Item 0 wide WW", "A longer label of item 0", "Mm"];

/// A dotted frame found in a picture: its edges (the right one None
/// where it is past the picture's right), inclusive, and whether what is
/// under its dots is the window's white.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Frame {
    left: i32,
    top: i32,
    right: Option<i32>,
    bottom: i32,
    on_white: bool,
    /// The first dot of the top row is on a pixel whose x + y is odd
    /// (#1286: version 6 moves them by one with the view's origin).
    odd: bool,
}

/// Two pixels one the other inverted (DrawFocusRect's dot and what it is
/// drawn on).
fn inverted(a: Option<u32>, b: Option<u32>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if (a ^ b) & 0xFF_FFFF == 0xFF_FFFF)
}

/// The dotted frame in `get`'s picture over `xs` and `ys` (inclusive),
/// its edges looked for from x `from` on: the rows with eight pixels or
/// more alternating with their inverse (the top and bottom), and the
/// columns alternating so over half the rows between (the left and
/// right). A text's ink and version 5's dithered image of a selected item
/// are never a pixel and its inverse in turn.
fn frame(get: &dyn Fn(i32, i32) -> Option<u32>, xs: (i32, i32), ys: (i32, i32), from: i32) -> Option<Frame> {
    let row_dotted = |y: i32| {
        let mut run = 0;
        (xs.0..xs.1 - 1).any(|x| {
            run = if inverted(get(x, y), get(x + 1, y)) && get(x, y) == get(x + 2, y) { run + 1 } else { 0 };
            run >= 8
        })
    };
    let rows: Vec<i32> = (ys.0..=ys.1).filter(|&y| row_dotted(y)).collect();
    let (&top, &bottom) = (rows.first()?, rows.last()?);
    let column_dotted = |x: i32| {
        let (mut run, mut best) = (0, 0);
        for y in top..bottom - 1 {
            run = if inverted(get(x, y), get(x, y + 1)) && get(x, y) == get(x, y + 2) { run + 1 } else { 0 };
            best = best.max(run);
        }
        best * 2 >= bottom - top
    };
    let columns: Vec<i32> = (from.max(xs.0)..=xs.1).filter(|&x| column_dotted(x)).collect();
    let left = *columns.first()?;
    let right = columns.last().copied().filter(|&r| r > left);
    // What the top row's dots are on: a pixel of it right of the left
    // edge that is the one under it (not a dot), else the one whose x + y
    // is even (#1286: version 6 puts the dots on the even pixels at
    // times).
    let under = (left + 1..left + 5)
        .find(|&x| get(x, top).is_some() && get(x, top) == get(x, top + 1))
        .or_else(|| (left..left + 3).find(|x| (x + top) & 1 == 0))
        .and_then(|x| get(x, top));
    let first_dot = under.and_then(|u| (left + 1..left + 8).find(|&x| get(x, top).is_some_and(|c| c != u)));
    let odd = first_dot.is_some_and(|x| (x + top) & 1 == 1);
    Some(Frame { left, top, right, bottom, on_white: under.map(|u| u & 0xFF_FFFF) == Some(0xFF_FFFF), odd })
}

/// A p step of lv1263: item 0's bounds and label as it printed them,
/// its focus and UI state, each row's runs of one colour, and the text's
/// line after it.
#[derive(Default)]
pub(super) struct Picture<'a> {
    pub(super) head: &'a str,
    pub(super) rows: Vec<(i32, Vec<(i32, i32, u32)>)>,
}

/// The runs of lv1263's output: each its steps, a step its name, its
/// line, the text's line and the picture a p step took before them.
pub(super) fn runs_of(oracle: &str) -> Vec<(&str, Vec<(&str, &str, &str, Option<Picture<'_>>)>)> {
    let mut runs: Vec<(&str, Vec<(&str, &str, &str, Option<Picture<'_>>)>)> = Vec::new();
    let mut picture: Option<Picture<'_>> = None;
    for line in oracle.lines() {
        if let Some(run) = line.strip_prefix("lv1125: ") {
            runs.push((run, Vec::new()));
            continue;
        }
        let Some((_, steps)) = runs.last_mut() else { continue };
        let Some(rest) = line.strip_prefix("  ") else { continue };
        // (lv1298's q pictures of the client's top left: their head
        // "client W H ...", their rows "q at y".)
        if let Some(head) = rest.strip_prefix("p: bounds ").or_else(|| rest.strip_prefix("q: ").filter(|h| h.starts_with("client "))) {
            picture = Some(Picture { head, rows: Vec::new() });
        } else if let Some(row) = rest.strip_prefix("colour at y ").or_else(|| rest.strip_prefix("q at y ")) {
            let (y, list) = row.split_once(':').unwrap();
            let runs = list
                .split(' ')
                .filter(|r| !r.is_empty())
                .map(|r| {
                    let (span, colour) = r.split_once('=').unwrap();
                    let (a, b) = span.split_once('-').unwrap();
                    (a.parse().unwrap(), b.parse().unwrap(), u32::from_str_radix(colour, 16).unwrap())
                })
                .collect();
            picture.as_mut().unwrap().rows.push((y.parse().unwrap(), runs));
        } else if rest.starts_with("text ") {
            steps.last_mut().unwrap().2 = rest;
        } else if let Some((name, line)) = rest.split_once(": ").filter(|(_, line)| ["report ", "list ", "small ", "icon "].iter().any(|v| line.starts_with(v))) {
            steps.push((name, line, "", picture.take()));
        }
    }
    runs
}

/// One of lv1263's steps (`step1125` in lv1066.c) on OTW's list: a
/// column of 100 (O), images of a size, black (L, S, X; three each),
/// item 0's text (t), its state (x3 focused, x2 selected and focused),
/// the keyboard focus (f1), LVS_EX_FULLROWSELECT (w), LVS_SHOWSELALWAYS
/// (y), WM_UPDATEUISTATE's UISF_HIDEFOCUS (u1 set, u0 cleared), Tahoma
/// (Ft); lv1284's: the focus taken away (f0, to the parent),
/// LVM_SETBKCOLOR 204080 (b1), image lists of 16 and 32 of 133557 (m1);
/// the pictures (p, ps) nothing.
pub(super) fn apply(bench: &Bench<'_>, program: &mut Program, lv: u32, name: &str, fonts: (u32, u32), tahoma: u32) {
    let ctx = bench.ctx;
    match name.split_at(1) {
        ("O", _) => fill(ctx, program, lv, &[("Name", 100)], &[]),
        ("L" | "S" | "X", size) if size != "0" => {
            bench.step(program, lv, name, fonts);
            let size: i32 = size.parse().unwrap();
            let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![Some(0); (size * size) as usize] };
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image.into(); 3];
        }
        ("m", "1") => {
            for (step, size) in [("S16", 16), ("L32", 32)] {
                bench.step(program, lv, step, fonts);
                let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![Some(0x13_3557); (size * size) as usize] };
                ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = vec![image.into(); 3];
            }
        }
        ("b", n) => drop(listview_proc(ctx, program, lv, 0x1001, 0, if n == "1" { 0x0080_4020 } else { 0xFF00_0000 })),
        ("f", "0") => drop(user::set_focus(ctx, program, PARENT)),
        ("t", n) => drop(super::list_sort::set_item_text(ctx, program, lv, 0, 0, Some(TEXTS[n.parse::<usize>().unwrap()]))),
        ("x", n) => drop(set_item_state(ctx, program, lv, 0, [0, 2, 3, 1][n.parse::<usize>().unwrap()], 3)),
        ("f", "1") => drop(user::set_focus(ctx, program, lv)),
        ("w", n) => drop(listview_proc(ctx, program, lv, 0x1036, 0x20, if n == "1" { 0x20 } else { 0 })),
        ("y", n) => {
            let old = ctx.shared.borrow().gui.window(lv).unwrap().style;
            user::set_style(ctx, program, lv, -16, (old & !0x8) | if n == "1" { 0x8 } else { 0 });
        }
        ("u", n) => drop(listview_proc(ctx, program, lv, 0x0128, if n == "1" { 1 } else { 2 } | 1 << 16, 0)),
        // (lv1298's: LVM_SETTEXTBKCOLOR h0 CLR_NONE, h1 204080, h2 408020,
        // h3 CLR_DEFAULT; o1 images whose pixels tell their image, row and
        // column; the q pictures and c's custom drawing nothing here.)
        ("h", n) => drop(listview_proc(ctx, program, lv, 0x1026, 0, [0xFFFF_FFFF, 0x0080_4020, 0x0020_8040, 0xFF00_0000][n.parse::<usize>().unwrap()])),
        ("o", "1") => {
            for (step, size, pitch) in [("S16", 16, 8), ("L32", 32, 4)] {
                bench.step(program, lv, step, fonts);
                let image = |i: u32| crate::win32::icon::IconImage {
                    width: size,
                    height: size,
                    pixels: (0..size * size).map(|n| Some((0x20 + 0x40 * i) << 16 | ((n / size) as u32 * pitch + pitch / 2) << 8 | ((n % size) as u32 * pitch + pitch / 2))).collect(),
                };
                ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&(0x00AB_0000 + size as u32)).unwrap().images = (0..3).map(|i| image(i).into()).collect();
            }
        }
        // (lv1318's: d1 a second column of 24, "Sub" each item's subitem;
        // v1 WM_UPDATEUISTATE's UISF_HIDEACCEL set, v0 cleared; e1 the
        // parent asking for the subitems, the replay's own.)
        ("d", "1") => {
            use crate::win32::nt6::testing::wide;
            let (text, column) = (0x6_0F00, 0x5_0000);
            program.write_bytes(text, &wide("Size")).unwrap();
            let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 0x7), (1, 0), (2, 24), (3, text)] {
                view.set(program, field, value);
            }
            assert_eq!(listview_proc(ctx, program, lv, 0x1061, 1, column), 1);
            for item in 0..listview_proc(ctx, program, lv, 0x1004, 0, 0) {
                super::list_sort::set_item_text(ctx, program, lv, item, 1, Some("Sub"));
            }
        }
        ("v", n) => drop(listview_proc(ctx, program, lv, 0x0128, if n == "1" { 1 } else { 2 } | 2 << 16, 0)),
        // (lv1286: sWPP, W the list's window moved (nothing here) or 4, 5
        // and 6 the list scrolled 1 down, 1 and 2 across; PP item 0 put at
        // a point of the probe's table, 99 not.)
        ("s", n) => {
            const AT: u32 = 0x7_1000;
            const WHERE: [(i32, i32); 12] = [(2, 2), (3, 2), (2, 3), (3, 3), (100, 50), (101, 50), (100, 51), (101, 51), (22, 2), (23, 2), (21, 3), (20, 2)];
            let n: usize = n.parse().unwrap();
            match n / 100 {
                4 => drop(listview_proc(ctx, program, lv, 0x1014, 0, 1)),
                5 => drop(listview_proc(ctx, program, lv, 0x1014, 1, 0)),
                6 => drop(listview_proc(ctx, program, lv, 0x1014, 2, 0)),
                _ => {}
            }
            if let Some(&(x, y)) = WHERE.get(n % 100) {
                program.write_bytes(AT, &[x.to_le_bytes(), y.to_le_bytes()].concat()).unwrap();
                listview_proc(ctx, program, lv, 0x1031, 0, AT);
            }
        }
        ("p" | "q" | "c" | "e", _) => {}
        ("F", "t") => drop(listview_proc(ctx, program, lv, user::WM_SETFONT, tahoma, 1)),
        _ => bench.step(program, lv, name, fonts),
    }
}

/// "a b c d" after `key` in `line`.
pub(super) fn four(line: &str, key: &str) -> [i32; 4] {
    let rest = &line[line.find(key).unwrap() + key.len()..];
    let n: Vec<i32> = rest.split(' ').take(4).map(|n| n.parse().unwrap()).collect();
    [n[0], n[1], n[2], n[3]]
}

/// #1263: the focused item's focus rectangle in a report view, replayed
/// from Windows Server 2025 (Server 2022 the same but for the system's
/// highlight colour, 0078d7 for 0078d4; `scripts/windows-oracle/lv1066.c`
/// round lv1263, run 50880877267, `testdata/lv1263-windows.txt` and
/// `lv1263v6-windows.txt`): item 0 focused (x3) or selected and focused
/// (x2) in a list with the keyboard focus (f1) or not, with small images,
/// LVS_EX_FULLROWSELECT (one column and two), the Explorer theme,
/// LVS_SHOWSELALWAYS, WM_UPDATEUISTATE's UISF_HIDEFOCUS set and cleared
/// (and WM_QUERYUISTATE's answer), other texts and fonts. At each p step
/// the dotted frame found in Windows' picture of item 0's bounds and in
/// OTW's, from the bounds' left and bottom, its right less the text's
/// GetTextExtentPoint32 there and OTW's own width of it (OTW's Segoe UI
/// is Selawik) where the text ends it; whether its dots are on white or
/// on the highlight; none where Windows draws none. The other views'
/// runs: `the_icon_views_focus_rectangle_as_on_windows`.
#[test]
fn a_report_rows_focus_rectangle_as_on_windows() {
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1263-windows.txt"), false), (include_str!("../../testdata/lv1263v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let (mut frames, mut nones) = (0, 0);
        let mut lv = 0;
        for (run, steps) in runs_of(oracle) {
            if !run.starts_with("Vreport") {
                continue;
            }
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
            let full_row = run.contains("w1");
            for (name, _line, text_line, picture) in steps {
                apply(&bench, program, lv, name, fonts, tahoma);
                let Some(picture) = picture else { continue };
                let at = |what: &str| format!("version 6 {v6}, {run}: {name}: {what}");
                // WM_QUERYUISTATE's answer.
                let uistate: u32 = picture.head.split(" uistate ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let ours = listview_proc(&ctx, program, lv, 0x0129, 0, 0);
                if ours != uistate {
                    wrong.borrow_mut().push(at(&format!("WM_QUERYUISTATE {ours} for {uistate}")));
                }
                // Windows' frame, from its bounds.
                let theirs_bounds = four(picture.head, "");
                let label = four(picture.head, " label ");
                let colour = |x: i32, y: i32| {
                    let (_, runs) = picture.rows.iter().find(|(row, _)| *row == y)?;
                    runs.iter().find(|r| r.0 <= x && x <= r.1).map(|r| r.2)
                };
                let last_x = picture.rows[0].1.last().unwrap().1;
                let ys = (picture.rows[0].0, picture.rows.last().unwrap().0);
                // (Version 5 dithers a selected item's image with the
                // highlight: its frame starts at the label.)
                let from = if v6 { theirs_bounds[0] } else { label[0] };
                let theirs = frame(&colour, (theirs_bounds[0].max(0), last_x), ys, from);
                // OTW's.
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                let bounds = lv_rect(&ctx, program, lv, 0, 0);
                let our_label = lv_rect(&ctx, program, lv, 0, 2);
                let client = client_size(&ctx, lv).0;
                let pixel = |x: i32, y: i32| (x >= 0 && x < client).then(|| list_pixel(&ctx, lv, x, y) & 0xFF_FFFF);
                let to = (bounds.2 + 2).min(client - 1);
                let from = if v6 { bounds.0 } else { our_label.0 };
                let got = frame(&pixel, (bounds.0.max(0), to), (bounds.1, bounds.3 - 1), from);
                // Both from the bounds' left and top, the bottom from
                // theirs; Windows' right where the text ends it, by
                // OTW's width of the text.
                let text = text_line.split('\'').nth(1).unwrap();
                let extent: i32 = text_line.split(" extent ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let shift = if text.is_empty() { 0 } else { text_width(&ctx, lv, text) - extent };
                let text_ends = !full_row && label[0] + if text.is_empty() { 47 } else { extent + 8 } < 100;
                let place = |f: Frame, b: [i32; 4], shift: i32| Frame {
                    left: f.left - b[0],
                    top: f.top - b[1],
                    right: f.right.map(|r| r - b[0] + shift),
                    bottom: f.bottom - b[3],
                    on_white: f.on_white,
                    odd: f.odd,
                };
                let want = theirs.map(|f| place(f, theirs_bounds, if text_ends { shift } else { 0 }));
                let got = got.map(|f| place(f, [bounds.0, bounds.1, bounds.2, bounds.3], 0));
                if got != want {
                    wrong.borrow_mut().push(at(&format!("the frame {got:?} for {want:?}")));
                }
                if want.is_some() {
                    frames += 1;
                } else {
                    nones += 1;
                }
            }
        }
        counts.push((frames, nones));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Frames found; pictures with none.)
    assert_eq!(counts, [(37, 6), (37, 6)]);
}

/// #1273: the focused item's focus rectangle in the list, small icon and
/// large icon views, replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c` rounds lv1263, run 50880877267,
/// `testdata/lv1263*-windows.txt`, its "Vlist", "Vsmall" and "Vicon"
/// runs, and lv1273, run 50884900474, `testdata/lv1273*-windows.txt`): item
/// 0 focused (x3) or selected and focused (x2), in a list with the
/// keyboard focus (f1) or not, with images, state images, the Explorer
/// theme, UISF_HIDEFOCUS set and cleared, an empty, a short and a long
/// label (large icons' focused item shows the whole of it), Arial. At
/// each p step the dotted frame found in Windows' picture of item 0's
/// bounds and in OTW's, each edge from the rectangle it is drawn by:
/// version 6's Explorer theme its bounds; a list's right edge its label's
/// right where the frame ends there, else the text's end (Windows'
/// GetTextExtentPoint32 and OTW's own width, OTW's Segoe UI being
/// Selawik); every other edge the label's. None where Windows draws none.
#[test]
fn the_icon_views_focus_rectangle_as_on_windows() {
    // (A list's column stays 96 after a long label is set, with small
    // images 112, #1285.)
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    let mut under_texts = 0;
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1263-windows.txt"), false),
        (include_str!("../../testdata/lv1263v6-windows.txt"), true),
        (include_str!("../../testdata/lv1273-windows.txt"), false),
        (include_str!("../../testdata/lv1273v6-windows.txt"), true),
    ] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let (mut frames, mut nones) = (0, 0);
        let mut lv = 0;
        for (run, steps) in runs_of(oracle) {
            if run.starts_with("Vreport") {
                continue;
            }
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
            let explorer = v6 && run.split(' ').any(|s| s == "E");
            let list_view = run.starts_with("Vlist");
            for (name, _line, text_line, picture) in steps {
                apply(&bench, program, lv, name, fonts, tahoma);
                let Some(picture) = picture else { continue };
                let at = |what: &str| format!("version 6 {v6}, {run}: {name}: {what}");
                let uistate: u32 = picture.head.split(" uistate ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let ours = listview_proc(&ctx, program, lv, 0x0129, 0, 0);
                if ours != uistate {
                    wrong.borrow_mut().push(at(&format!("WM_QUERYUISTATE {ours} for {uistate}")));
                }
                // Windows' frame.
                let their_bounds = four(picture.head, "");
                let their_label = four(picture.head, " label ");
                let colour = |x: i32, y: i32| {
                    let (_, runs) = picture.rows.iter().find(|(row, _)| *row == y)?;
                    runs.iter().find(|r| r.0 <= x && x <= r.1).map(|r| r.2)
                };
                let last_x = picture.rows[0].1.last().unwrap().1;
                let ys = (picture.rows[0].0, picture.rows.last().unwrap().0);
                let theirs = frame(&colour, (their_bounds[0].max(0), last_x), ys, 0);
                // OTW's.
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                let b = lv_rect(&ctx, program, lv, 0, 0);
                let l = lv_rect(&ctx, program, lv, 0, 2);
                let (our_bounds, our_label) = ([b.0, b.1, b.2, b.3], [l.0, l.1, l.2, l.3]);
                let (client, client_height) = client_size(&ctx, lv);
                let pixel = |x: i32, y: i32| (x >= 0 && x < client && y >= 0 && y < client_height).then(|| list_pixel(&ctx, lv, x, y) & 0xFF_FFFF);
                let got = frame(&pixel, (our_bounds[0].max(0), (our_bounds[2] + 2).min(client - 1)), (our_bounds[1].max(0), (our_bounds[3] - 1).min(client_height - 1)), 0);
                // Each edge from what it is drawn by.
                let text = text_line.split('\'').nth(1).unwrap();
                let extent: i32 = text_line.split(" extent ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let place = |f: Frame, bounds: [i32; 4], label: [i32; 4], text_end: i32, ends_label: bool| {
                    let by = if explorer { bounds } else { label };
                    let right_by = if explorer || !list_view || ends_label { by[2] } else { text_end };
                    Frame { left: f.left - by[0], top: f.top - by[1], right: f.right.map(|r| r - right_by), bottom: f.bottom - by[3], on_white: f.on_white, odd: f.odd }
                };
                let ends_label = theirs.is_some_and(|f| f.right == Some(their_label[2] - 1));
                // (Version 6's large icons in Arial -20 are at 1 as in
                // Windows since #1312, the view 1 across and the dots on
                // the even pixels, #1286.)
                let want = theirs.map(|f| place(f, their_bounds, their_label, their_label[0] + extent, ends_label));
                let ours_text = if text.is_empty() { 0 } else { text_width(&ctx, lv, text) };
                let got = got.map(|f| place(f, our_bounds, our_label, our_label[0] + ours_text, ends_label));
                // (ClearType, #1766: where "Item 0" ends at the label's
                // right, Selawik's "0" is a third of a pixel wider than
                // Segoe UI's and its edge's colour reaches the frame's
                // right column, the dots inverting it; that edge alone,
                // found otherwise as Windows', is counted.)
                let under_text = got.zip(want).is_some_and(|(g, w)| g.right.is_none() && w.right.is_some() && Frame { right: w.right, ..g } == w);
                if under_text {
                    under_texts += 1;
                } else if got != want {
                    wrong.borrow_mut().push(at(&format!("the frame {got:?} for {want:?} (Windows' bounds {their_bounds:?} label {their_label:?}, OTW's {our_bounds:?} {our_label:?})")));
                }
                if want.is_some() {
                    frames += 1;
                } else {
                    nones += 1;
                }
            }
        }
        counts.push((frames, nones));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Frames found; pictures with none.)
    assert_eq!(counts, [(9, 0), (9, 0), (63, 13), (63, 13)]);
    // (Version 6's Explorer small icons, "Item 0" focused at the label's
    // right: the frame's right column under the text's edge.)
    assert_eq!(under_texts, 5);
}

/// #1286: which pixels of the focused item's frame are dotted, replayed
/// from Windows Server 2025 (`scripts/windows-oracle/lv1066.c` round
/// lv1286, run 51007940512, `testdata/lv1286*-windows.txt`; DrawFocusRect
/// alone, its first part, is `plain1286`: the dots on the device's pixels
/// whose x + y less the DC's brush origin is odd, a viewport or window
/// origin or the window's place on the screen not moving them). Version 6
/// draws them where x + y + the view's origin across (LVM_GETORIGIN's x:
/// an icon list's, a report's columns scrolled across) is odd: even where
/// the icons are 1 across ("Vicon L32 Fa f1 x3" origin -1, bounds 1 0 75
/// 62), 19 ("z0 s000": item 0 put at 2,2, the view 19 across), a report
/// scrolled 1 or 3 across (LVM_SCROLL), small icons 1 across, odd again
/// at 2 and 4; the view's origin down does not matter (origin y 1, 48, 49).
/// Version 5 the same (#1352): a report scrolled 1 across, icons with the
/// view 1 or 3 across even, an item put anywhere odd, its origin staying 0
/// there. At each p step the first dot of the frame's top row is odd or
/// even. Each step is followed by what the probe's line after it asks of
/// the list (`probes_line`).
#[test]
fn the_dots_phase_follows_the_views_origin_as_on_windows() {
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut seen = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1286-windows.txt"), false), (include_str!("../../testdata/lv1286v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let mut lv = 0;
        let (mut frames, mut odd, mut elsewhere) = (0, 0, 0);
        for (run, steps) in runs_of(oracle) {
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            with_list(&ctx, lv, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
            for (index, (name, _line, _text, picture)) in steps.into_iter().enumerate() {
                // (The line printed after the step before, #1351; a p
                // step's picture is taken before its line.)
                if index > 0 {
                    probes_line(&ctx, program, lv);
                }
                apply(&bench, program, lv, name, fonts, tahoma);
                let (true, Some(picture)) = (name == "p", picture) else { continue };
                let at = |what: &str| format!("version 6 {v6}, {run}: {name}: {what}");
                let their_bounds = four(picture.head, "");
                let colour = |x: i32, y: i32| {
                    let (_, runs) = picture.rows.iter().find(|(row, _)| *row == y)?;
                    runs.iter().find(|r| r.0 <= x && x <= r.1).map(|r| r.2)
                };
                let Some(last_x) = picture.rows.first().and_then(|r| r.1.last()).map(|r| r.1) else { continue };
                let ys = (picture.rows[0].0, picture.rows.last().unwrap().0);
                // (Version 5's frame is its label's: its edges looked for
                // from there, a large icon's image left of it not taken
                // for one.)
                let from = if v6 { 0 } else { four(picture.head, " label ")[0] };
                let Some(theirs) = frame(&colour, (their_bounds[0].max(0), last_x), ys, from) else { continue };
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
                user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
                listview_proc(&ctx, program, lv, 0x000F, 0, 0);
                let b = lv_rect(&ctx, program, lv, 0, 0);
                let (client, client_height) = client_size(&ctx, lv);
                let pixel = |x: i32, y: i32| (x >= 0 && x < client && y >= 0 && y < client_height).then(|| list_pixel(&ctx, lv, x, y) & 0xFF_FFFF);
                let from = if v6 { 0 } else { lv_rect(&ctx, program, lv, 0, 2).0 };
                let got = frame(&pixel, (b.0.max(0), (b.2 + 2).min(client - 1)), (b.1.max(0), (b.3 - 1).min(client_height - 1)), from);
                // (Where OTW's item is not where Windows' is, the layout's
                // to settle, not the dots': the bounds are compared first.)
                if [b.0, b.1, b.2, b.3] != their_bounds {
                    elsewhere += 1;
                    continue;
                }
                frames += 1;
                odd += theirs.odd as i32;
                if got.map(|f| f.odd) != Some(theirs.odd) {
                    wrong.borrow_mut().push(at(&format!("the dots odd: {:?} for {} (Windows' bounds {their_bounds:?}, OTW's {b:?})", got.map(|f| f.odd), theirs.odd)));
                }
            }
        }
        seen.push((frames, odd, elsewhere));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Frames found at Windows' place; those with the dots on the odd
    // pixels; those where OTW's item is elsewhere, #1351: since the
    // stand-in fonts measure as Windows' (#1377) 4 of version 6's small
    // icons with item 0 put at 100,50 or further, Windows' origin then 0
    // across and OTW's -2.)
    assert_eq!(seen, [(103, 88, 0), (99, 65, 4)]);
}

/// What the line lv1066.c prints after each step (`state1125`) asks of
/// the list: items 0 to 4's points (which places the items not yet
/// placed, as Windows' are when first asked for: "z0 s004" puts item 0 at
/// 100,50 with the others at 21,77 .. and the view from 48), item 0's
/// bounds, and of large and small icons SB_VERT's line: WM_VSCROLL
/// SB_TOP, SB_LINEDOWN and SB_TOP again, which leaves the view at its top
/// (LVM_SCROLL's 1 down before it undone, item 0 put at 22,2 from 100,51
/// with the origin 0,49 then at 0,0).
fn probes_line(ctx: &ApiContext, program: &mut Program, lv: u32) {
    for index in 0..5 {
        super::list_icons::lv_position(ctx, program, lv, index);
    }
    lv_rect(ctx, program, lv, 0, 0);
    if matches!(view_of(ctx, lv), LVS_ICON | LVS_SMALLICON) {
        for code in [6, 1, 6] {
            listview_proc(ctx, program, lv, 0x0115, code, 0);
        }
    }
}

/// #1263: DrawFocusRect's dots as a list draws them: every pixel of the
/// frame's edge whose x + y is odd inverted, each once (lv1263: "Vreport
/// O f1 x3" 2 19 43 35, its top row's dots at 2, 4 .. 42, its left
/// column's at 21, 23 .. 33, the bottom's at 3 .. 41).
#[test]
fn a_lists_dotted_frame_inverts_the_odd_pixels_of_its_edge() {
    // (#1286: the view's origin across moves the dots, odd or not: 1, -1,
    // 19 turn them, 0, 2, 4 do not.)
    for origin in [0, 1, 2, -1, 19, 4] {
        let (ctx, mut program, lv) = program_list(4, LVS_REPORT);
        fill(&ctx, &mut program, lv, &[("Name", 100)], &["Item 0"]);
        ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
        user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
        listview_proc(&ctx, &mut program, lv, 0x000F, 0, 0);
        let frame = crate::win32::gfx::Rect::new(2, 40, 43, 56);
        let before: Vec<u32> = (0..60).flat_map(|y| (0..50).map(move |x| (x, y))).map(|(x, y)| list_pixel(&ctx, lv, x, y)).collect();
        {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, lv, true, |p| super::super::listview_paint::dotted_frame(p, frame, origin));
        }
        for y in 0..60 {
            for x in 0..50 {
                let edge = (frame.contains(x, y)) && (x == 2 || x == 42 || y == 40 || y == 55);
                let was = before[(y * 50 + x) as usize];
                let want = if edge && (x + y + origin) & 1 == 1 { was ^ 0xFF_FFFF } else { was };
                assert_eq!(list_pixel(&ctx, lv, x, y) & 0xFF_FFFF, want & 0xFF_FFFF, "origin {origin}: ({x}, {y})");
            }
        }
    }
}
