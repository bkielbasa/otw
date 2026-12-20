//! Tests of dragging, maximizing and minimizing bands, hit tests and the chevron under the pointer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Recorder, add, add_styled, child_window, mouse, recorded, spans, three, width_of, window_rect};

/// #791, as Wine's REBAR_LButtonDown, REBAR_MouseMove,
/// REBAR_HandleLRDrag and REBAR_LButtonUp: a band's gripper dragged
/// left widens it and shrinks the band before it; dragged right the
/// band before it widens. Nothing moves until the pointer is more
/// than SM_CXDRAG away; RBN_BEGINDRAG first (its band), then
/// RBN_LAYOUTCHANGED and RBN_ENDDRAG when it is let go. The child
/// follows its band.
#[test]
fn a_band_dragged_by_its_gripper_resizes_its_row() {
    let (ctx, mut p, hwnd) = three(0, 200);
    assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)]);
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (277, 10));
    assert_eq!(ctx.shared.borrow().gui.capture, hwnd, "the mouse captured");
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (273, 12));
    assert!(p.seen.is_empty() && spans(&ctx, hwnd)[1].0 == 274, "within SM_CXDRAG: nothing");
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (227, 10));
    assert_eq!(p.seen, [(RBN_BEGINDRAG, 1)]);
    assert_eq!(spans(&ctx, hwnd), [(0, 224, 0x41), (224, 337, 0x42), (337, 400, 0x43)], "dragged left");
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (297, 10));
    assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)], "dragged right: the band before widens");
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (297, 10));
    assert_eq!(p.seen, [(RBN_BEGINDRAG, 1), (RBN_LAYOUTCHANGED, -1), (RBN_ENDDRAG, 1)]);
    assert_eq!(ctx.shared.borrow().gui.capture, 0, "let go");
    // RBN_BEGINDRAG answered nonzero: no drag.
    p.seen.clear();
    p.answers.push((RBN_BEGINDRAG, 1));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (277, 10));
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (227, 10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (227, 10));
    assert_eq!(p.seen, [(RBN_BEGINDRAG, 1)]);
    assert_eq!(spans(&ctx, hwnd)[1].0, 274, "refused");
}

/// #791: a band's child moves with its band when it is dragged.
#[test]
fn a_dragged_bands_child_follows_it() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    let child = 0x900;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
    add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 200, 0, 1);
    add(&ctx, &mut p, hwnd, 0, "", child, (50, 20), 0, 0, 2);
    let x = |ctx: &ApiContext| ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)).unwrap();
    assert_eq!(x(&ctx), (337 + 9, 400 - 337 - 9 - POST_CHILD));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (340, 10));
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (240, 10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (240, 10));
    assert_eq!(x(&ctx), (237 + 9, 400 - 237 - 9 - POST_CHILD));
}

/// #791, as Wine's REBAR_HandleUDDrag: a band dragged out of its row
/// into another goes in it where the pointer is, its RBBS_BREAK
/// gone; below the last row it starts a row of its own at the end,
/// above the first at the start. The bar's height follows
/// (RBN_HEIGHTCHANGE).
#[test]
fn a_band_dragged_to_another_row_moves_there() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    for (id, style) in [(0x41, 0), (0x42, 0), (0x43, RBBS_BREAK)] {
        add(&ctx, &mut p, hwnd, style, "", 0, (50, 20), 0, 0, id);
    }
    p.seen.clear();
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2, "two rows");
    assert_eq!(window_rect(&ctx, hwnd).height(), 48);
    // The third band's gripper, up into the first row past the second.
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 30));
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (300, 10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (300, 10));
    assert_eq!(p.seen, [(RBN_BEGINDRAG, 2), (RBN_HEIGHTCHANGE, -1), (RBN_LAYOUTCHANGED, -1), (RBN_ENDDRAG, 2)]);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 1, "one row");
    assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 126, 0x42), (126, 400, 0x43)]);
    assert_eq!(window_rect(&ctx, hwnd).height(), 24, "the bar as tall as the row");
    // The first band below the row: a row of its own, last.
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 10));
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (3, 40));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (3, 40));
    let ids: Vec<u32> = with_rebar(&ctx, hwnd, |r| r.bands.iter().map(|b| b.id).collect());
    assert_eq!(ids, [0x42, 0x43, 0x41]);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2);
    assert_eq!(with_rebar(&ctx, hwnd, |r| r.bands[2].style & RBBS_BREAK), RBBS_BREAK);
    // And above the first row: a row of its own, first.
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 30));
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (3, -10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (3, -10));
    let bands: Vec<(u32, u32)> = with_rebar(&ctx, hwnd, |r| r.bands.iter().map(|b| (b.id, b.style & RBBS_BREAK)).collect());
    assert_eq!(bands, [(0x41, 0), (0x42, RBBS_BREAK), (0x43, 0)]);
}

/// #791: dragging a row's first band moves it to where the pointer
/// is in the row (Wine's REBAR_MoveBandToRowOffset), but not with
/// RBS_FIXEDORDER (Microsoft's "Rebar Control Styles").
#[test]
fn a_rows_first_band_moves_along_it_unless_the_order_is_fixed() {
    for (style, wanted) in [(0, [0x42, 0x43, 0x41]), (RBS_FIXEDORDER, [0x41, 0x42, 0x43])] {
        let (ctx, mut p, hwnd) = three(style, 0);
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (3, 10));
        mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (200, 10));
        mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (200, 10));
        assert_eq!(spans(&ctx, hwnd).iter().map(|s| s.2).collect::<Vec<_>>(), wanted, "{style:#x}");
    }
}

/// #791: RB_BEGINDRAG, RB_DRAGMOVE and RB_ENDDRAG drag a band as the
/// mouse does but send neither RBN_BEGINDRAG nor RBN_ENDDRAG
/// (Microsoft's RB_BEGINDRAG); (DWORD)-1 is where the pointer is.
#[test]
fn rb_begindrag_drags_a_band_without_notifications() {
    let (ctx, mut p, hwnd) = three(0, 200);
    rebar_proc(&ctx, &mut p, hwnd, 0x0418, 1, (10 << 16) | 277);
    rebar_proc(&ctx, &mut p, hwnd, 0x0419, 0, (10 << 16) | 227);
    assert_eq!(spans(&ctx, hwnd)[1].0, 224);
    ctx.shared.borrow_mut().gui.cursor = (247, 10);
    rebar_proc(&ctx, &mut p, hwnd, 0x0419, 0, u32::MAX);
    assert_eq!(spans(&ctx, hwnd)[1].0, 244, "the pointer's place");
    rebar_proc(&ctx, &mut p, hwnd, 0x041A, 0, 0);
    assert!(p.seen.is_empty(), "{:?}", p.seen);
    assert!(with_rebar(&ctx, hwnd, |r| r.drag.is_none()));
}

/// #791, as Wine's REBAR_MaximizeBand and REBAR_MinimizeBand:
/// RB_MAXIMIZEBAND widens a band as far as its row lets it (the bands
/// before, then after, at their smallest), or to its ideal width
/// (lParam); RB_MINIMIZEBAND makes it its smallest, the band before
/// it taking the room, a row's first band by maximizing the second.
#[test]
fn rb_maximizeband_and_rb_minimizeband_resize_a_band() {
    let (ctx, mut p, hwnd) = three(0, 0);
    with_rebar(&ctx, hwnd, |r| r.bands[2].ideal = 100);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x041F, 0, 0), 1);
    assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)]);
    rebar_proc(&ctx, &mut p, hwnd, 0x041E, 0, 0);
    assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 337, 0x42), (337, 400, 0x43)], "the first by maximizing the second");
    rebar_proc(&ctx, &mut p, hwnd, 0x041F, 2, 1);
    assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 287, 0x42), (287, 400, 0x43)], "its ideal: 100 + the header + 4");
    rebar_proc(&ctx, &mut p, hwnd, 0x041E, 2, 0);
    assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 337, 0x42), (337, 400, 0x43)]);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x041F, 9, 0), 0, "no such band");
}

/// #791: a click on a band's header that does not move maximizes the
/// band, a second minimizes it (Microsoft's "Rebar Control
/// Styles"), each after RBN_MINMAX (a nonzero answer stops it) and
/// followed by RBN_LAYOUTCHANGED; with RBS_DBLCLKTOGGLE a click does
/// nothing and a double click toggles.
#[test]
fn a_click_on_a_bands_header_maximizes_and_minimizes_it() {
    let (ctx, mut p, hwnd) = three(0, 0);
    let click = |p: &mut Recorder, msg: u32| {
        mouse(&ctx, p, hwnd, msg, (66, 10));
        mouse(&ctx, p, hwnd, WM_LBUTTONUP, (66, 10));
    };
    click(&mut p, WM_LBUTTONDOWN);
    assert_eq!(p.seen, [(RBN_MINMAX, -1), (RBN_LAYOUTCHANGED, -1)]);
    assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 337, 0x42), (337, 400, 0x43)], "maximized");
    click(&mut p, WM_LBUTTONDOWN);
    assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)], "minimized: the band before takes the room");
    p.seen.clear();
    p.answers.push((RBN_MINMAX, 1));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (277, 10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (277, 10));
    assert_eq!(p.seen, [(RBN_MINMAX, -1)]);
    assert_eq!(spans(&ctx, hwnd)[1], (274, 337, 0x42), "refused");
    // RBS_DBLCLKTOGGLE: the double click.
    let (ctx, mut p, hwnd) = three(RBS_DBLCLKTOGGLE, 0);
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (66, 10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (66, 10));
    assert!(p.seen.is_empty() && spans(&ctx, hwnd)[1] == (63, 126, 0x42), "a click: nothing");
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDBLCLK, (66, 10));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (66, 10));
    assert_eq!(p.seen, [(RBN_MINMAX, -1), (RBN_LAYOUTCHANGED, -1)]);
    assert_eq!(spans(&ctx, hwnd)[1], (63, 337, 0x42), "a double click: maximized");
}

/// #791, as Wine's REBAR_InternalHitTest and REBAR_PushChevron:
/// RB_HITTEST finds a band's gripper (RBHT_GRABBER), its label
/// (RBHT_CAPTION), its child (RBHT_CLIENT) and the chevron an
/// RBBS_USECHEVRON band narrower than cxIdeal has (RBHT_CHEVRON);
/// nothing elsewhere (RBHT_NOWHERE, -1). A click on the chevron sends
/// RBN_CHEVRONPUSHED with the band and the chevron's rectangle.
#[test]
fn rb_hittest_finds_a_bands_parts_and_its_chevron_is_pushed() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    let child = 0x900;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
    add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 300, 0, 1);
    add(&ctx, &mut p, hwnd, RBBS_USECHEVRON, "", child, (50, 20), 0, 300, 2);
    assert_eq!(spans(&ctx, hwnd), [(0, 300, 1), (300, 400, 2)]);
    let hit = |p: &mut Recorder, x: i32, y: i32| {
        let _ = p.write_u32(0x2_7000, x as u32);
        let _ = p.write_u32(0x2_7004, y as u32);
        let band = rebar_proc(&ctx, p, hwnd, 0x0408, 0, 0x2_7000) as i32;
        (p.read_u32(0x2_7008).unwrap(), p.read_u32(0x2_700C).unwrap() as i32, band)
    };
    let label = 9 + width_of(&ctx, "Aa");
    assert_eq!(hit(&mut p, 3, 10), (RBHT_GRABBER, 0, 0));
    assert_eq!(hit(&mut p, 12, 10), (RBHT_CAPTION, 0, 0));
    assert_eq!(hit(&mut p, label + 10, 10), (RBHT_CLIENT, 0, 0), "past the header");
    assert_eq!(hit(&mut p, 350, 12), (RBHT_CLIENT, 1, 1));
    // The child from 309, cut 4 before the chevron (#1008): the
    // band's last 12 columns, its whole height (Windows').
    assert_eq!(hit(&mut p, 392, 12), (RBHT_CHEVRON, 1, 1));
    assert_eq!(hit(&mut p, 399, 1), (RBHT_CHEVRON, 1, 1));
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)), Some((309, 388 - 4 - 309)));
    assert_eq!(hit(&mut p, 500, 10), (RBHT_NOWHERE, -1, -1), "outside");
    assert_eq!(hit(&mut p, 10, 27), (RBHT_NOWHERE, -1, -1), "below the bar's 24 pixels");
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (392, 12));
    assert_eq!(p.seen.last(), Some(&(RBN_CHEVRONPUSHED, 1)));
    assert_eq!(p.chevron, Some(Rect::new(388, 0, 400, 24)));
    // Wide enough for its ideal size: no chevron.
    with_rebar(&ctx, hwnd, |r| r.bands[1].ideal = 50);
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
    assert_eq!(hit(&mut p, 392, 12).0, RBHT_CLIENT);
}

/// #985: RB_HITTEST along every row of a bar as Windows Server 2025
/// answers it, comctl32 version 5 (`scripts/windows-oracle/bars985.c`,
/// run 50504366329, kept as `testdata/bars985-windows.txt`; Server
/// 2022 the same): the MIRROR guest's "leftovers" bar (380 x 26, two
/// bands 150 wide with RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, children
/// 40 x 20 at least, the first RBBS_USECHEVRON and 300 ideally: "0:4,0
/// 6:2,0 10:3,0 138:8,0 150:3,0 151:1,-1 152:4,1 158:2,1 162:3,1"),
/// without RBS_BANDBORDERS, with the label "Ab" (in the bar's own
/// font, Segoe UI 9: 15 wide) with and without a gripper. The bar is
/// made through WM_CREATE, which gives it that font.
#[test]
fn rb_hittest_answers_along_the_bands_as_windows_does() {
    const ORACLE: &str = include_str!("../testdata/bars985-windows.txt");
    let cases: [(&str, u32, u32, &str); 6] = [
        ("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, ""),
        ("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS, ""),
        ("RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE", 0, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, ""),
        ("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, text \"Ab\"", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, "Ab"),
        ("RBS_BANDBORDERS, RBBS_NOGRIPPER | RBBS_CHILDEDGE, text \"Ab\"", RBS_BANDBORDERS, RBBS_NOGRIPPER | RBBS_CHILDEDGE, "Ab"),
        ("RBS_BANDBORDERS, RBBS_NOGRIPPER", RBS_BANDBORDERS, RBBS_NOGRIPPER, ""),
    ];
    let mut checked = 0;
    for (name, bar_style, band_style, text) in cases {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE | bar_style, (10, 190), (380, 26));
        rebar_proc(&ctx, &mut p, hwnd, 0x0001, 0, 0);
        let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0031, 0, 0), segoe, "WM_GETFONT: the bars' font");
        if !text.is_empty() && !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), segoe).is_some_and(|f| f.face.win_family == "Selawik") {
            eprintln!("skipping {name}: Segoe UI is not Selawik here");
            continue;
        }
        for i in 0..2u32 {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x900 + i, parent: hwnd, style: 0x4000_0000, width: 60, height: 20, visible: true, class: "Button".into(), ..Default::default() });
            add_styled(&ctx, &mut p, hwnd, band_style | if i == 0 { RBBS_USECHEVRON } else { 0 }, text, 0x900 + i, (40, 20), 150, if i == 0 { 300 } else { 0 }, 7 + i);
        }
        let head = format!("  rebar, {name}:");
        // #1008: each band's rectangle (RB_GETRECT), RB_GETBANDBORDERS
        // and its child's rectangle: "band 0 rect 0 0 150 24 borders
        // 13 1 0 1 child 9 2 134 22; band 1 ...; client 380 x 26".
        let summary = ORACLE.lines().find_map(|l| l.strip_prefix(&head)).unwrap();
        let numbers: Vec<i32> = summary.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
        for i in 0..2usize {
            let w = &numbers[i * 13..i * 13 + 13];
            assert_eq!(w[0] as usize, i);
            assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0409, i as u32, 0x2_5000), 1, "RB_GETRECT");
            let band = crate::win32::gdi::read_rect(&mut p, 0x2_5000).unwrap();
            rebar_proc(&ctx, &mut p, hwnd, 0x0422, i as u32, 0x2_5000);
            let borders = crate::win32::gdi::read_rect(&mut p, 0x2_5000).unwrap();
            let child = ctx.shared.borrow().gui.window(0x900 + i as u32).map(|c| Rect::new(c.x, c.y, c.x + c.width, c.y + c.height)).unwrap();
            assert_eq!(
                (band, borders, child),
                (Rect::new(w[1], w[2], w[3], w[4]), Rect::new(w[5], w[6], w[7], w[8]), Rect::new(w[9], w[10], w[11], w[12])),
                "{name}: band {i}'s rectangle, borders and child"
            );
        }
        let lines: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with(&head)).skip(1).take_while(|l| l.starts_with("    RB_HITTEST")).collect();
        assert_eq!(lines.len(), 11, "{name}");
        for line in lines {
            let rest = line.trim_start().strip_prefix("RB_HITTEST along x at y ").unwrap();
            let (y, windows) = rest.split_once(" (x:flags,band):").unwrap();
            let y: i32 = y.parse().unwrap();
            let mut ours = String::new();
            let mut last = (u32::MAX, i32::MIN);
            for x in -2..382 {
                let (flags, band) = hit_at(&ctx, hwnd, (x, y));
                let now = (flags, band.map_or(-1, |b| b as i32));
                if now != last {
                    ours += &format!(" {x}:{:x},{}", now.0, now.1);
                    last = now;
                }
            }
            assert_eq!(ours, windows, "{name}, y {y}");
            checked += 1;
        }
    }
    assert!(checked >= 44, "{checked}");
}

/// #791, as Wine's REBAR_SetCursor: over a gripper the sizing arrow
/// (left and right; up and down in a CCS_VERT bar), elsewhere the
/// arrow.
#[test]
fn the_pointer_over_a_gripper_is_the_sizing_arrow() {
    use crate::win32::cursor::{Shape, IDC_ARROW, IDC_SIZENS, IDC_SIZEWE};
    let cursor_at = |style: u32, at: (i32, i32)| {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | style, (0, 0), (400, 30));
        for id in 0..2 {
            add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, id);
        }
        ctx.shared.borrow_mut().gui.cursor = at;
        assert_eq!(rebar_proc(&ctx, &mut p, hwnd, WM_SETCURSOR, hwnd, 1), 1);
        let handle = ctx.shared.borrow().gui.shown.cursor_handle();
        handle
    };
    let shape = |id: u32| Shape::from_id(id).unwrap().handle();
    assert_eq!(cursor_at(0, (3, 10)), shape(IDC_SIZEWE));
    assert_eq!(cursor_at(0, (7, 10)), shape(IDC_ARROW), "between the gripper and the child");
    assert_eq!(cursor_at(CCS_VERT, (10, 3)), shape(IDC_SIZENS));
}

/// #800, as Wine's REBAR_MouseMove, REBAR_MouseLeave and
/// REBAR_PushChevron: the chevron under the pointer is hot and the bar
/// watches for the pointer leaving; elsewhere, or once it left, none
/// is. Pressed, it is drawn pushed while RBN_CHEVRONPUSHED is handled
/// and not after.
#[test]
fn a_chevron_is_hot_under_the_pointer_and_pushed_while_handled() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    let child = 0x900;
    child_window(&ctx, child, "Static", 10);
    add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 300, 0, 1);
    add(&ctx, &mut p, hwnd, RBBS_USECHEVRON, "", child, (50, 20), 0, 300, 2);
    let hot = |ctx: &ApiContext| with_rebar(ctx, hwnd, |r| r.chevron_hot);
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (392, 12));
    assert_eq!(hot(&ctx), Some(1));
    assert_eq!(ctx.shared.borrow().gui.mouse_leave, hwnd, "WM_MOUSELEAVE wanted");
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (350, 12));
    assert_eq!(hot(&ctx), None, "over the child");
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (392, 12));
    rebar_proc(&ctx, &mut p, hwnd, WM_MOUSELEAVE, 0, 0);
    assert_eq!(hot(&ctx), None, "the pointer left");
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (392, 12));
    assert_eq!(p.seen.last(), Some(&(RBN_CHEVRONPUSHED, 1)));
    assert_eq!(p.pushed, Some(Some(1)), "pushed while the parent handles it");
    assert_eq!(with_rebar(&ctx, hwnd, |r| r.chevron_pushed), None, "and not after");
    // RB_PUSHCHEVRON too.
    p.pushed = None;
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x042B, 1, 0), 1);
    assert_eq!(p.pushed, Some(Some(1)));
}
