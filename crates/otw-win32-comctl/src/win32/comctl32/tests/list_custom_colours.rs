//! A report view's custom-drawn colours, replayed from Windows (#1329):
//! the colours every item and subitem stage carries, and the colours the
//! cells are drawn in.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_columns::list_pixel;
use super::list_focus_rect::{apply, runs_of};
use super::list_icon_line::Bench;
use super::list_icons::lv_rect;
use super::super::listview_paint::{CDDS_SUBITEM, CDRF_NOTIFYSUBITEMDRAW};
use super::*;
use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT};

/// What lv1066.c's r steps make the parent do (`colours1329`): r0
/// nothing; r1 clrText 1020c0 and clrTextBk 60e0e0 at every item's
/// prepaint, answering CDRF_NEWFONT; r2 at subitem 1's prepaint only; r3
/// CLR_DEFAULT at the item's, r4 CLR_NONE; r5 at subitem 0's only; r6
/// only the background at the item's; r7 at the item's without
/// CDRF_NEWFONT; r8 at the control's prepaint. `subitems`: the parent
/// asks for each item's subitem stages (e1).
fn parent(program: &mut Program, mode: u32, subitems: bool) {
    const COLOURS: (u32, u32) = (0x1020C0, 0x60E0E0);
    let item = CDDS_ITEMPREPAINT;
    let sub = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
    program.draw_answers.clear();
    program.draw_colours.clear();
    let new_font = |on: bool| if on { CDRF_NEWFONT } else { 0 };
    program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT | new_font(mode == 8));
    program.draw_answers.insert(item, CDRF_NOTIFYPOSTPAINT | if subitems || mode == 2 || mode == 5 { CDRF_NOTIFYSUBITEMDRAW } else { 0 } | new_font(matches!(mode, 1 | 3 | 4 | 6)));
    program.draw_answers.insert(sub, CDRF_NOTIFYPOSTPAINT | new_font(mode == 2 || mode == 5));
    let (stage, at, colours) = match mode {
        1 | 7 => (item, 0, COLOURS),
        2 => (sub, 1, COLOURS),
        3 => (item, 0, (0xFF00_0000, 0xFF00_0000)),
        4 => (item, 0, (0xFFFF_FFFF, 0xFFFF_FFFF)),
        5 => (sub, 0, COLOURS),
        6 => (item, 0, (KEEP, COLOURS.1)),
        8 => (CDDS_PREPAINT, 0, COLOURS),
        _ => return,
    };
    program.draw_colours.insert((stage, at), colours);
}

/// Windows' item and subitem stages of each run: stage, item, subitem,
/// clrText, clrTextBk, in order; and its cells' pictures (j): item,
/// column, the cell, its pixel 1 in and 2 down, 2 short of its right, and
/// the colours it holds most of.
type Stage = (u32, i32, u32, u32, u32);
type Cell = (i32, i32, [i32; 4], u32, u32, Vec<u32>);

fn windows(oracle: &str) -> (std::collections::HashMap<&str, Vec<Stage>>, std::collections::HashMap<&str, Vec<Cell>>) {
    let (mut stages, mut cells) = (std::collections::HashMap::<&str, Vec<Stage>>::new(), std::collections::HashMap::<&str, Vec<Cell>>::new());
    let mut run = "";
    for line in oracle.lines() {
        if let Some(name) = line.strip_prefix("lv1125: ") {
            run = name;
        } else if let Some(rest) = line.strip_prefix("    cd stage ") {
            let n: Vec<&str> = rest.split(' ').collect();
            let stage = u32::from_str_radix(n[0], 16).unwrap();
            if stage & 0x1_0000 != 0 {
                let sub = if stage & CDDS_SUBITEM != 0 { n[15].parse().unwrap() } else { 0 };
                // (Windows' highlight, 0078d4 here d47800, as OTW's own.)
                let colour = |v: &str| Some(u32::from_str_radix(v, 16).unwrap()).map(|c| if c == 0xD4_7800 { crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(13)) } else { c }).unwrap();
                stages.entry(run).or_default().push((stage, n[2].parse().unwrap(), sub, colour(n[11]), colour(n[13])));
            }
        } else if let Some(rest) = line.strip_prefix("  j item ") {
            let n: Vec<&str> = rest.split(' ').collect();
            let rect = [n[4], n[5], n[6], n[7]].map(|v| v.parse().unwrap());
            cells.entry(run).or_default().push((n[0].parse().unwrap(), n[2].parse().unwrap(), rect, u32::from_str_radix(n[9], 16).unwrap(), u32::from_str_radix(n[11], 16).unwrap(), n[13..].iter().map(|c| u32::from_str_radix(c.split_once(':').unwrap().0, 16).unwrap()).collect()));
        }
    }
    (stages, cells)
}

/// #1329: each report run of lv1066.c's lv1329 round replayed (Windows
/// Server 2025, run 50993431233, `testdata/lv1329*-windows.txt`): the
/// colours every item and subitem stage arrives with, by what the parent
/// sets, the list's colours (l, h), selection and focus, LVS_SHOWSELALWAYS,
/// LVS_EX_FULLROWSELECT and the Explorer theme; and the pixel 1 in and 2
/// down, and the one 2 short of the right, of each cell of items 0 and 1,
/// as the parent's colours and the list's draw them (the text's ink, OTW's
/// Segoe UI being Selawik, left out).
#[test]
fn a_report_views_custom_drawn_colours_as_on_windows() {
    let wrong = core::cell::RefCell::new(Vec::<String>::new());
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1329-windows.txt"), false), (include_str!("../../testdata/lv1329v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let tahoma = font_handle(&ctx, "Tahoma", -11);
        let (theirs, cells) = windows(oracle);
        let (mut runs, mut stages, mut pixels, mut inks, mut lv) = (0, 0, 0, 0, 0);
        for (run, steps) in runs_of(oracle) {
            if lv != 0 {
                ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            }
            lv = bench.start(program, run);
            let mut mode = 0;
            for (name, ..) in steps {
                let (letter, n) = name.split_at(1);
                match letter {
                    "r" => mode = n.parse().unwrap(),
                    "l" => drop(listview_proc(&ctx, program, lv, 0x1024, 0, if n == "1" { 0x00C0_6010 } else { 0xFF00_0000 })),
                    "j" => {}
                    _ => apply(&bench, program, lv, name, fonts, tahoma),
                }
            }
            parent(program, mode, run.split(' ').any(|s| s == "e1"));
            program.take();
            program.draw_seen.clear();
            ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = true;
            user::invalidate_all(&mut ctx.shared.borrow_mut().gui, lv);
            listview_proc(&ctx, program, lv, 0x000F, 0, 0);
            let at = |what: String| format!("version 6 {v6}, {run}: {what}");
            // The items both show, their stages in order.
            let ours: Vec<Stage> = program.draw_seen.iter().copied().filter(|s| s.0 & 0x1_0000 != 0).collect();
            let want = &theirs[run];
            let shown = |list: &[Stage], i: i32| list.iter().any(|s| s.1 == i);
            let both = |list: &[Stage]| list.iter().filter(|s| shown(&ours, s.1) && shown(want, s.1)).copied().collect::<Vec<_>>();
            let (a, b) = (both(&ours), both(want));
            if a != b || a.is_empty() {
                let from = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
                let hex = |l: &[Stage]| l.iter().skip(from).take(2).map(|s| format!("{:x} i{} s{} {:x}/{:x}", s.0, s.1, s.2, s.3, s.4)).collect::<Vec<_>>();
                wrong.borrow_mut().push(at(format!("stage {from}: {:?} for {:?}", hex(&a), hex(&b))));
            }
            stages += a.len();
            runs += 1;
            // The cells' pixels where OTW lays the cell out as Windows does.
            let flat = |c: u32| if c == 0x00_78D4 { crate::win32::gdi::sys_color(13) } else { c };
            for (item, column, rect, left, right, top) in cells[run].iter().map(|c| (c.0, c.1, c.2, c.3, c.4, &c.5)) {
                let b = lv_rect(&ctx, program, lv, item as u32, 0);
                if (rect[1], rect[3]) != (b.1, b.3) || (column == 0 && rect[2] != 100) {
                    continue;
                }
                // The text's colour where Windows has pixels of it whole and
                // the stage tells it: OTW's has a pixel near it (its glyphs'
                // thin strokes are all a little lighter).
                let drawn = want.iter().find(|s| s.0 == CDDS_ITEMPOSTPAINT | CDDS_SUBITEM && s.1 == item && s.2 == column as u32).map(|s| s.3).filter(|t| t & 0xFF00_0000 == 0);
                if let Some(rgb) = drawn.map(crate::win32::gfx::colorref_to_rgb).filter(|rgb| top.contains(rgb)) {
                    let near = |c: u32| (0..3).all(|shift| ((c >> (8 * shift)) & 0xFF).abs_diff((rgb >> (8 * shift)) & 0xFF) <= 0x60);
                    inks += 1;
                    if !(rect[1]..rect[3]).any(|y| (rect[0]..rect[2]).any(|x| near(list_pixel(&ctx, lv, x, y) & 0xFF_FFFF))) {
                        wrong.borrow_mut().push(at(format!("item {item} column {column}: no pixel near the text's {rgb:06x}")));
                    }
                }
                for (x, want) in [(rect[0] + 1, left), (rect[2] - 2, right)] {
                    let got = list_pixel(&ctx, lv, x, rect[1] + 2) & 0xFF_FFFF;
                    pixels += 1;
                    if got != flat(want) {
                        wrong.borrow_mut().push(at(format!("item {item} column {column} pixel {x},{}: {got:06x} for {want:06x}", rect[1] + 2)));
                    }
                }
            }
        }
        counts.push((runs, stages, pixels, inks));
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    // (Runs, stages, pixels, texts' colours looked for; version 5's text
    // has no pixel of exactly its colour.)
    // (The row the client area's bottom cuts is drawn and compared too,
    // #2326.)
    assert_eq!(counts, [(56, 2322, 448, 0), (56, 1680, 448, 118)]);
}

/// #1329: the colours a version 6 cell was drawn in
/// (`report_drawn_colours`), as lv1329 measured them.
#[test]
fn a_cells_drawn_colours() {
    use super::super::listview_paint::report_drawn_colours as drawn;
    let (default, none) = (0xFF00_0000, 0xFFFF_FFFF);
    let (highlight, highlight_text) = (crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(13)), crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(14)));
    // Nothing set: the window text and window colours; the list's text
    // colour kept; CLR_NONE kept.
    assert_eq!(drawn((default, default), None, true, false), (0x000000, 0xFFFFFF));
    assert_eq!(drawn((0xC0_6010, default), None, true, false), (0xC0_6010, 0xFFFFFF));
    assert_eq!(drawn((default, none), None, true, false), (0x000000, none));
    assert_eq!(drawn((none, none), None, true, false), (none, none));
    // A parent's colours as they are.
    assert_eq!(drawn((0x1020C0, 0x60E0E0), None, false, false), (0x1020C0, 0x60E0E0));
    // The highlighted cell, with the focus and without (the button face).
    assert_eq!(drawn((0x1020C0, 0x60E0E0), Some(crate::win32::gdi::sys_color(13)), true, false), (highlight_text, highlight));
    assert_eq!(drawn((0x1020C0, 0x60E0E0), Some(0xF0F0F0), false, false), (0x000000, 0xF0F0F0));
    // The Explorer theme's selected row: the text, no background.
    assert_eq!(drawn((0x1020C0, 0x60E0E0), None, true, true), (0x1020C0, none));
    assert_eq!(drawn((default, default), None, true, true), (0x000000, none));
}
