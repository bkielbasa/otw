//! Tests of what the bar draws: headers, labels, colours and bitmaps, borders, chevrons, the frame.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{bands, bar, header_of, insert, width_of};

/// #731: the header is drawn: a gripper as a raised edge, the label
/// in button text centred in its rectangle, nothing of it on the
/// child's side.
#[test]
fn a_bands_header_is_drawn() {
    use crate::win32::gfx::{Region, Surface};
    let ctx = ApiContext::default();
    let mut rebar = Rebar::default();
    for text in ["Zażółć 😀 漢字", ""] {
        let units: Vec<u16> = text.encode_utf16().collect();
        rebar.bands.push(Band { text_width: LabelFont::default().width(&ctx, &units), text: units, min_cy: 22, min_cx: 50, style: RBBS_CHILDEDGE, ..Band::new() });
    }
    let placed = place(&rebar, 400);
    let face = crate::win32::gfx::pick_face(13, false);
    let lines: Vec<(Option<FaceLine>, Option<(i32, i32)>)> = placed.iter().map(|p| (p.header.text.then(|| FaceLine::new(&ctx, face, &rebar.bands[p.index].text)), None)).collect();
    let (w, h) = (400, 26);
    let mut surface = Surface::new(w, h, 32);
    surface.pixels = vec![sys_color(15); (w * h) as usize];
    let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    draw_headers(&mut p, &rebar, &placed, &lines, false);
    let at = |x: i32, y: i32| surface.pixels[(y * w + x) as usize] & 0xFFFFFF;
    assert_eq!((at(2, 2), at(4, 23)), (sys_color(20) & 0xFFFFFF, sys_color(16) & 0xFFFFFF), "the first gripper's edges");
    let second = placed[1].rect.left;
    assert_eq!(at(second + 2, 5), sys_color(20) & 0xFFFFFF, "the second's");
    let header = placed[0].header.width;
    let text = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == sys_color(18) & 0xFFFFFF).collect::<Vec<_>>();
    assert!(text.len() > 20, "the label drawn");
    assert!(text.iter().all(|&(x, _)| x >= 9 && x < header - 4), "inside its rectangle");
}

/// #890 (Windows, run 50469340782; `shown`): comctl32 version 5's
/// band label is TextOut's line in WM_SETFONT's font with its "&"
/// drawn, and the header is that line's extent and 13 with a gripper,
/// 8 without. In DejaVu Sans 16 "AVATAR To office" is 136 wide
/// (DrawText's kerned line would be 128) and "AVATAR &To office" 150:
/// headers of 149 and 163, 144 and 158, as on Windows.
#[test]
fn an_unthemed_rebars_label_is_text_outs_line_in_its_font_with_the_prefix_drawn() {
    let (ctx, mut memory, hwnd) = bar();
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
    let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font, 1);
    // (OTW's advances of the font are not Windows' to the pixel: the
    // headers are told by the extents here.)
    let extent = |text: &str| crate::win32::ttfont::font_text_width(&ctx, font, &text.encode_utf16().collect::<Vec<u16>>());
    let bands = [(0, "AVATAR To office", 13), (0, "AVATAR &To office", 13), (RBBS_NOGRIPPER, "AVATAR To office", 8), (RBBS_NOGRIPPER, "AVATAR &To office", 8)];
    for (style, text, _) in bands {
        insert(&ctx, &mut memory, hwnd, style, text, 0, (10, 10));
    }
    for (band, (style, text, pad)) in bands.into_iter().enumerate() {
        assert_eq!(header_of(&ctx, &mut memory, hwnd, band as u32).0, extent(text) + pad, "{text:?} {style:#x}");
    }
    assert!(extent("AVATAR &To office") > extent("AVATAR To office"), "the prefix is a character");
    let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
    assert!(crate::win32::gdi::font_draw_text_width(&ctx, font, &units).unwrap() < extent("AVATAR To office"), "DrawText's line is narrower");
}

/// #890 (Windows, run 50469340782; `shown`): comctl32 version 6's
/// band label is not in WM_SETFONT's font (WM_GETFONT still answers
/// it) but in the GUI font, with the prefix taken out and the
/// character after it underlined: "AVATAR To office" and "AVATAR &To
/// office" have one header, the label's width and 13 with a gripper,
/// 8 without. SetWindowTheme(hwnd, "", "") makes it version 5's.
#[test]
fn a_themed_rebars_label_is_in_the_gui_font_with_its_prefix_underlined() {
    let (ctx, mut memory, hwnd) = bar();
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"MS Sans Serif".to_vec() };
    let big = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1);
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), big, "WM_GETFONT");
    let plain = width_of(&ctx, "AVATAR To office");
    let bands = [(0, "AVATAR To office", 13), (0, "AVATAR &To office", 13), (RBBS_NOGRIPPER, "AVATAR &To office", 8)];
    for (style, text, _) in bands {
        insert(&ctx, &mut memory, hwnd, style, text, 0, (10, 10));
    }
    for (band, (style, text, pad)) in bands.into_iter().enumerate() {
        assert_eq!(header_of(&ctx, &mut memory, hwnd, band as u32).0, plain + pad, "{text:?} {style:#x}");
    }
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0) as i32, LabelFont::default().height().max(10 + 2 * BORDER), "the bar is a line of the GUI font tall");
    // The underlined character: the T, 7 characters in; "&&" is an
    // "&" and underlines nothing.
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(prefixed(&units("AVATAR &To office")), Some(7));
    assert_eq!(shown(true, &units("AVATAR &To office")), units("AVATAR To office"));
    assert_eq!(prefixed(&units("AVATAR To office")), None);
    assert_eq!((prefixed(&units("a && b")), shown(true, &units("a && b"))), (None, units("a & b")));
    assert_eq!(shown(false, &units("a &b")), units("a &b"));
    // Themed off: version 5's label again, in the font given.
    ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
    let face = ctx.shared.borrow().gdi.font(big).face();
    let wide = FaceLine::new(&ctx, face, &units("AVATAR &To office")).width(face);
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, wide + 13);
}

/// #779, as Wine's REBAR_EraseBkGnd: the face, then each band's
/// rectangle in its colour (the face for CLR_NONE and CLR_DEFAULT,
/// and in a themed bar), then its bitmap tiled from the bar's corner,
/// or the band's with RBBS_FIXEDBMP, themed too.
#[test]
fn a_bars_background_is_its_bands_colours_and_bitmaps() {
    let mut rebar = Rebar::default();
    for (back, bitmap, style) in [(rgb_to_colorref(0x336699), 0, 0), (CLR_DEFAULT, 7, 0), (CLR_NONE, 7, RBBS_FIXEDBMP)] {
        rebar.bands.push(Band { back, bitmap, style: style | RBBS_FIXEDSIZE, min_cx: 50, min_cy: 20, ..Band::new() });
    }
    let placed = place(&rebar, 400);
    let tiles = |b: u32| (b == 7).then(|| Fill::Solid(0x00FF00));
    let solid = |f: &Fill| match f {
        Fill::Solid(c) => *c,
        _ => panic!("solid"),
    };
    for themed in [false, true] {
        let parts = background(&rebar, &placed, (400, 24), themed, &tiles);
        let summary: Vec<(Rect, u32, (i32, i32))> = parts.iter().map(|(r, f, o)| (*r, solid(f), *o)).collect();
        let (r0, r1, r2) = (placed[0].rect, placed[1].rect, placed[2].rect);
        assert_eq!(r2.right, 400, "the last to the end");
        let first = if themed { sys_color(15) } else { 0x336699 };
        assert_eq!(
            summary,
            [
                (Rect::new(0, 0, 400, 24), sys_color(15), (0, 0)),
                (r0, first, (0, 0)),
                (r1, sys_color(15), (0, 0)),
                (r1, 0x00FF00, (0, 0)),
                (r2, sys_color(15), (0, 0)),
                (r2, 0x00FF00, (r2.left, r2.top)),
            ],
            "themed {themed}"
        );
    }
    // A bitmap GDI does not know: no tiles.
    let parts = background(&rebar, &placed, (400, 24), false, &|_| None);
    assert_eq!(parts.len(), 4);
}

/// #779: WM_ERASEBKGND draws the bands on the DC it is given, its
/// origin moved as a transparent toolbar's in a band is (#769): the
/// toolbar gets its band's colour, and the band's bitmap tiled from
/// the band's corner (RBBS_FIXEDBMP), only where the toolbar is; the
/// band's label in its clrFore.
#[test]
fn a_toolbar_in_a_band_gets_the_bands_colour_and_bitmap() {
    use crate::win32::gdi::{Bitmap, DcTarget, GdiObject};
    let (ctx, mut memory, hwnd) = bar();
    let child = 0x900;
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
    insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE, "", 0, (100, 22));
    insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE | RBBS_FIXEDBMP, "", child, (100, 22));
    // A 2 x 1 bitmap: red, blue.
    let mut surface = Surface::new(2, 1, 24);
    surface.pixels = vec![0xFF0000, 0x0000FF];
    let bitmap = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
    let info = 0x2_1000;
    let v = View::new(&memory, &REBARBANDINFO, info);
    for (field, value) in [(1, RBBIM_COLORS), (3, CLR_DEFAULT), (4, rgb_to_colorref(0x00AA00))] {
        v.set(&mut memory, field, value);
    }
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 0, info);
    let (x, y, width) = ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.width)).unwrap();
    assert!(x > 100 && width > 100, "the child in the second band: {x} {width}");
    user::ensure_surface(&mut ctx.shared.borrow_mut(), 0x800);
    let erase = |memory: &mut crate::win32::nt6::testing::Sparse| {
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Window { hwnd: child, client: true, paint: None });
        ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).unwrap().attrs.window_org = (x, y);
        assert_eq!(rebar_proc(&ctx, memory, hwnd, user::WM_ERASEBKGND, hdc, 0), 1);
        ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
        ctx.shared.borrow().gdi.surfaces[&0x800].clone()
    };
    // Its colour: the bar's (the face) here; band 0's green not on it.
    let s = erase(&mut memory);
    let at = |s: &Surface, px: i32, py: i32| s.get(px, py).unwrap() & 0xFF_FFFF;
    assert_eq!(at(&s, x + 5, y + 5), sys_color(15));
    assert_ne!(at(&s, 10, 10), 0x00AA00, "nothing outside the child");
    // Its bitmap, from the band's corner.
    v.set(&mut memory, 1, RBBIM_BACKGROUND);
    v.set(&mut memory, 12, bitmap);
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
    let band = with_rebar(&ctx, hwnd, |r| place(r, 400)[1].rect);
    let s = erase(&mut memory);
    for dx in 0..4 {
        let px = x + 5 + dx;
        let wanted = if (px - band.left) % 2 == 0 { 0xFF0000 } else { 0x0000FF };
        assert_eq!(at(&s, px, y + 3), wanted, "{px}");
    }
    // Without RBBS_FIXEDBMP, from the bar's.
    v.set(&mut memory, 1, RBBIM_STYLE);
    v.set(&mut memory, 2, RBBS_FIXEDSIZE);
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
    let s = erase(&mut memory);
    assert_eq!(at(&s, x + 5, y + 3), if (x + 5) % 2 == 0 { 0xFF0000 } else { 0x0000FF });
}

/// #779: a band's label is drawn in its clrFore (CLR_DEFAULT: the
/// button text).
#[test]
fn a_bands_label_is_drawn_in_its_colour() {
    use crate::win32::gfx::Region;
    let ctx = ApiContext::default();
    let mut rebar = Rebar::default();
    for fore in [rgb_to_colorref(0xC00000), CLR_DEFAULT] {
        let units: Vec<u16> = "Label".encode_utf16().collect();
        rebar.bands.push(Band { text_width: LabelFont::default().width(&ctx, &units), text: units, min_cy: 22, min_cx: 50, fore, style: RBBS_FIXEDSIZE, ..Band::new() });
    }
    let placed = place(&rebar, 400);
    let face = crate::win32::gfx::pick_face(13, false);
    let lines: Vec<(Option<FaceLine>, Option<(i32, i32)>)> = placed.iter().map(|p| (Some(FaceLine::new(&ctx, face, &rebar.bands[p.index].text)), None)).collect();
    let (w, h) = (400, 26);
    let mut surface = Surface::new(w, h, 32);
    surface.pixels = vec![sys_color(15); (w * h) as usize];
    let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    draw_headers(&mut p, &rebar, &placed, &lines, false);
    let count = |r: Rect, c: u32| (r.left..r.right).flat_map(|x| (0..h).map(move |y| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFFFFFF == c).count();
    assert!(count(placed[0].rect, 0xC00000) > 20, "the first in its colour");
    assert!(count(placed[1].rect, sys_color(18) & 0xFFFFFF) > 20 && count(placed[1].rect, 0xC00000) == 0, "the second in the button text");
}

/// #790, as Wine's REBAR_EraseBkGnd: with RBS_BANDBORDERS an etched
/// line (DrawEdge EDGE_ETCHED: the shadow, then the highlight) below
/// each row across the bar and left of each band not at the left
/// edge, in the 2 pixels the layout leaves; themed, one line in the
/// theme's; none without the style.
#[test]
fn a_bar_with_band_borders_draws_etched_lines_between_bands_and_rows() {
    let sizes = [(100, 20, 0), (100, 20, 0), (50, 10, RBBS_BREAK)];
    let rebar = bands(RBS_BANDBORDERS, &sizes);
    let placed = place(&rebar, 400);
    let (shadow, light, line) = (sys_color(16), sys_color(20), crate::win32::uxtheme::look::LINE_HOT);
    assert_eq!(
        separators(&rebar, &placed, 400, false),
        [
            (Rect::new(0, 24, 400, 25), shadow),
            (Rect::new(0, 25, 400, 26), light),
            (Rect::new(104, 0, 105, 24), shadow),
            (Rect::new(105, 0, 106, 24), light),
            (Rect::new(0, 50, 400, 51), shadow),
            (Rect::new(0, 51, 400, 52), light),
        ]
    );
    assert_eq!(separators(&rebar, &placed, 400, true), [(Rect::new(0, 25, 400, 26), line), (Rect::new(105, 0, 106, 24), line), (Rect::new(0, 51, 400, 52), line)], "themed");
    let plain = bands(0, &sizes);
    assert!(separators(&plain, &place(&plain, 400), 400, false).is_empty(), "no RBS_BANDBORDERS");
}

/// #790 through the messages: a bar with RBS_BANDBORDERS lays its
/// bands out in two rows (RB_GETROWCOUNT, RB_GETROWHEIGHT,
/// RB_GETBARHEIGHT, RB_GETRECT, the child centred in its row), its
/// WM_ERASEBKGND draws the lines between them, and RB_GETBANDBORDERS
/// gives Windows' cxHeader + 4, 1, 0, 1. Taking the style off
/// (WM_STYLECHANGED) lays it out again without them.
#[test]
fn a_rebar_with_band_borders_draws_them_between_its_rows_and_bands() {
    use crate::win32::gdi::DcTarget;
    let (ctx, mut memory, hwnd) = bar();
    let child = 0x900;
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000 | CCS_NODIVIDER | RBS_BANDBORDERS | RBS_VARHEIGHT;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
    insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE, "", 0, (100, 20));
    insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE, "", 0, (100, 20));
    insert(&ctx, &mut memory, hwnd, RBBS_FIXEDSIZE | RBBS_BREAK, "", child, (50, 30));
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x040D, 0, 0), 2, "RB_GETROWCOUNT");
    assert_eq!((rebar_proc(&ctx, &mut memory, hwnd, 0x040E, 0, 0), rebar_proc(&ctx, &mut memory, hwnd, 0x040E, 2, 0)), (24, 34), "RB_GETROWHEIGHT");
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0), 24 + 2 + 34, "RB_GETBARHEIGHT");
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| w.height), Some(60), "the bar sized to its rows");
    rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 1, 0x2_5000);
    assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000), Some(Rect::new(106, 0, 400, 24)), "RB_GETRECT");
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.height)), Some((BORDER, 26 + 2, 30)), "the child in the second row");
    rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
    assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000), Some(Rect::new(4, 1, 0, 1)), "RB_GETBANDBORDERS");
    user::ensure_surface(&mut ctx.shared.borrow_mut(), 0x800);
    let erase = |memory: &mut crate::win32::nt6::testing::Sparse| {
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Window { hwnd, client: true, paint: None });
        assert_eq!(rebar_proc(&ctx, memory, hwnd, user::WM_ERASEBKGND, hdc, 0), 1);
        ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
        ctx.shared.borrow().gdi.surfaces[&0x800].clone()
    };
    let s = erase(&mut memory);
    let at = |s: &Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
    let (face, shadow, light) = (sys_color(15), sys_color(16), sys_color(20));
    assert_eq!([at(&s, 103, 10), at(&s, 104, 10), at(&s, 105, 10), at(&s, 106, 10)], [face, shadow, light, face], "between the first row's bands");
    assert_eq!([at(&s, 50, 23), at(&s, 50, 24), at(&s, 300, 25), at(&s, 50, 26)], [face, shadow, light, face], "below the first row");
    assert_eq!(at(&s, 1, 40), face, "nothing left of the second row");
    // Without the style: laid out again, the bands side by side.
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = 0x5000_0000 | CCS_NODIVIDER;
    rebar_proc(&ctx, &mut memory, hwnd, user::WM_STYLECHANGED, (-16i32) as u32, 0);
    rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 1, 0x2_5000);
    assert_eq!(crate::win32::gdi::read_rect(&mut memory, 0x2_5000).map(|r| r.left), Some(104));
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0), 34 + 34, "rows of the tallest's height, none between");
    rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
    assert_eq!(memory.read_u32(0x2_5000), Some(0), "RB_GETBANDBORDERS: no header, 0 (#1008)");
    let s = erase(&mut memory);
    assert_eq!([at(&s, 104, 10), at(&s, 105, 10), at(&s, 50, 24), at(&s, 50, 25)], [face; 4], "no lines");
}

/// #790, as Wine's REBAR_DrawGripper: a themed bar's gripper is the
/// theme's (RP_GRIPPER: dots), not the raised edge.
#[test]
fn a_themed_bars_gripper_is_the_themes() {
    use crate::win32::gfx::Region;
    let mut rebar = Rebar::default();
    for _ in 0..2 {
        rebar.bands.push(Band { min_cy: 22, min_cx: 50, ..Band::new() });
    }
    let placed = place(&rebar, 400);
    assert!(placed[0].header.gripper);
    let (w, h) = (400, 26);
    let draw = |themed: bool| {
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![sys_color(15); (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        draw_headers(&mut p, &rebar, &placed, &[(None, None), (None, None)], themed);
        let count = |c: u32| (0..10).flat_map(|x| (0..h).map(move |y| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFF_FFFF == c).count();
        (count(sys_color(20)), count(crate::win32::uxtheme::look::LINE_HOT))
    };
    let (light, dots) = draw(false);
    assert!(light > 10 && dots == 0, "the raised edge: {light} {dots}");
    let (light, dots) = draw(true);
    assert!(light == 0 && dots > 8, "the theme's dots: {light} {dots}");
}

/// #800, as Wine's REBAR_DrawChevron: unthemed, the arrow alone;
/// hot, on a raised edge (highlight above and left, shadow below and
/// right); pushed, on a sunken one and a pixel down and right. Themed,
/// the theme's RP_CHEVRON in its state.
#[test]
fn a_chevron_is_drawn_in_its_state() {
    use crate::win32::gfx::Region;
    let back = 0x12_3456;
    let draw = |state: i32, themed: bool| {
        let (w, h) = (10, 24);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![back; (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        draw_chevron(&mut p, Rect::new(0, 0, 10, 20), state, themed);
        surface.pixels.iter().map(|p| p & 0xFF_FFFF).collect::<Vec<u32>>()
    };
    let at = |px: &[u32], x: usize, y: usize| px[y * 10 + x];
    let (frame, face) = (sys_color(COLOR_WINDOWFRAME) & 0xFF_FFFF, sys_color(COLOR_BTNFACE) & 0xFF_FFFF);
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW) & 0xFF_FFFF, sys_color(COLOR_BTNHIGHLIGHT) & 0xFF_FFFF);
    let normal = draw(1, false);
    assert_eq!([at(&normal, 0, 0), at(&normal, 2, 10), at(&normal, 6, 10), at(&normal, 4, 12)], [back, frame, frame, frame]);
    let hot = draw(2, false);
    assert_eq!([at(&hot, 0, 0), at(&hot, 9, 19), at(&hot, 1, 1), at(&hot, 2, 10)], [light, shadow, face, frame]);
    let pushed = draw(3, false);
    assert_eq!([at(&pushed, 0, 0), at(&pushed, 9, 19), at(&pushed, 2, 10), at(&pushed, 3, 11), at(&pushed, 5, 13)], [shadow, light, face, frame, frame]);
    let themed: Vec<u32> = (1..=3).map(|state| at(&draw(state, true), 5, 3)).collect();
    assert_eq!(themed[0], back, "normal: the arrow only");
    assert!(themed[1] != back && themed[2] != back && themed[1] != themed[2], "hot and pressed faces: {themed:x?}");
}

/// #800, as Wine's REBAR_NCPaint: WS_BORDER's etched frame; without
/// it a themed bar's top edge (DrawThemeEdge BF_TOP); an unthemed bar
/// draws nothing, CCS_NODIVIDER or not (its divider's 2 pixels are
/// above its window).
#[test]
fn a_rebars_frame_is_its_border_or_its_themed_top_edge() {
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    let border = frame(WS_BORDER, true, (100, 30));
    assert!(border.contains(&(Rect::new(0, 0, 99, 1), shadow)) && border.contains(&(Rect::new(0, 29, 100, 30), light)), "{border:?}");
    assert_eq!(frame(0, true, (100, 30)), [(Rect::new(0, 0, 100, 1), crate::win32::uxtheme::look::LINE)]);
    assert!(frame(0, false, (100, 30)).is_empty() && frame(CCS_NODIVIDER, false, (100, 30)).is_empty());
}
