//! Drawing the bar: its bands' backgrounds, labels, grippers, chevrons, borders and frame.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A band's background colour (Wine's REBAR_DrawBandBackground): its
/// clrBack, the face for CLR_NONE or CLR_DEFAULT; a themed bar ignores
/// it.
fn back_colour(band: &Band, themed: bool) -> Rgb {
    match band.back {
        _ if themed => sys_color(COLOR_BTNFACE),
        CLR_NONE | CLR_DEFAULT => sys_color(COLOR_BTNFACE),
        colour => colorref_to_rgb(colour),
    }
}

/// A band's label colour (Wine's REBAR_DrawBand): its clrFore, the
/// button text's for CLR_NONE or CLR_DEFAULT.
fn fore_colour(band: &Band) -> Rgb {
    match band.fore {
        CLR_NONE | CLR_DEFAULT => sys_color(COLOR_BTNTEXT),
        colour => colorref_to_rgb(colour),
    }
}

/// A bitmap as a brush's tiles: its colours, a monochrome one's bits in
/// the DC's colours.
fn bitmap_fill(surface: &Surface) -> Fill {
    let mono = surface.is_mono();
    let pixels = surface.pixels.iter().map(|&p| if mono { PatternPixel::Mono(p & 0xFF_FFFF == 0xFF_FFFF) } else { PatternPixel::Color(p & 0xFF_FFFF) }).collect();
    Fill::Pattern { width: surface.width, height: surface.height, pixels }
}

/// What the bar's background is, in its client coordinates (Wine's
/// REBAR_EraseBkGnd): the face over all of it, then each visible band's
/// rectangle in its colour and, with a bitmap, tiled with it from the
/// bar's corner, or the band's with RBBS_FIXEDBMP (a themed bar keeps
/// the bitmap). Each part: its rectangle, its fill, the tiles' origin.
pub(super) fn background(rebar: &Rebar, placed: &[Placed], size: (i32, i32), themed: bool, bitmaps: &dyn Fn(u32) -> Option<Fill>) -> Vec<(Rect, Fill, (i32, i32))> {
    let mut parts = vec![(Rect::new(0, 0, size.0, size.1), Fill::Solid(sys_color(COLOR_BTNFACE)), (0, 0))];
    for placed in placed {
        let band = &rebar.bands[placed.index];
        let r = placed.rect;
        parts.push((r, Fill::Solid(back_colour(band, themed)), (0, 0)));
        if let Some(fill) = (band.bitmap != 0).then(|| bitmaps(band.bitmap)).flatten() {
            let origin = if band.style & RBBS_FIXEDBMP != 0 { (r.left, r.top) } else { (0, 0) };
            parts.push((r, fill, origin));
        }
    }
    parts
}

/// Draw the bar's background on `hdc` (WM_ERASEBKGND), or on the bar
/// itself when the DC is not one GDI knows.
pub(super) fn erase(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let (width, height) = ctx.shared.borrow().gui.window(hwnd).map(user::client_size).unwrap_or((0, 0));
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let placed = placed(&rebar);
    // (Each bitmap once, a DIB section's as the program's bits are now.)
    let mut fills: Vec<(u32, Fill)> = Vec::new();
    for bitmap in rebar.bands.iter().map(|band| band.bitmap).filter(|&bitmap| bitmap != 0) {
        if fills.iter().all(|(known, _)| *known != bitmap) {
            fills.extend(crate::win32::gdi::bitmap_argb(ctx, memory, bitmap).map(|surface| (bitmap, bitmap_fill(&surface))));
        }
    }
    let mut parts = background(&rebar, &placed, (width, height), themed, &|bitmap| fills.iter().find(|(known, _)| *known == bitmap).map(|(_, fill)| fill.clone()));
    parts.extend(separators(&rebar, &placed, rebar.calc.0, themed).into_iter().map(|(r, c)| (r, Fill::Solid(c), (0, 0))));
    let drawn = crate::win32::gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        for (rect, fill, origin) in &parts {
            let (ox, oy) = dctx.pt(origin.0, origin.1);
            target.fill_rect(dctx.rect(rect.left, rect.top, rect.right, rect.bottom), fill, crate::win32::gfx::R2_COPYPEN, (ox, oy), dctx.mono);
        }
    });
    if drawn.is_none() {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            let mono = crate::win32::gfx::MonoColors { foreground: 0, background: 0xFF_FFFF };
            // (Mirrored in a mirrored window, #821.)
            let (ox, oy) = (p.ox, p.oy);
            let places: Vec<crate::win32::gfx::Rect> = parts.iter().map(|part| p.device(part.0)).collect();
            let mut target = crate::win32::gfx::Target { surface: &mut *p.surface, clip: &p.clip };
            for ((_, fill, origin), place) in parts.iter().zip(places) {
                target.fill_rect(place, fill, crate::win32::gfx::R2_COPYPEN, (origin.0 + ox, origin.1 + oy), mono);
            }
        });
    }
}

/// The bar drawn again (its background too).
pub(super) fn redraw(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// A band's label as the bar shows it. Version 5 draws every character,
/// an "&" too; version 6 (a themed bar) takes the prefix out as DrawText
/// does and underlines the character after it (`prefixed`).
///
/// Windows, #890 (run 50469340782, DejaVu Sans 16 given with WM_SETFONT,
/// bands of "AVATAR To office" and "AVATAR &To office"). Version 5: the
/// label is in that font and TextOut's line, 135 and 147 pixels of ink
/// where DrawText's kerned line is 127, and the header is
/// GetTextExtentPoint32W's 136 and 150 and 13 with a gripper (149, 163),
/// 8 without (144, 158). Version 6: the label is not in that font
/// (WM_GETFONT still answers it) but in the theme's, Segoe UI 9, and
/// DrawText's line, the same 90 pixels with and without the "&" and an
/// underline under the T; the header is DT_CALCRECT's 90 and 13 or 8
/// (103, 98).
pub(super) fn shown(themed: bool, text: &[u16]) -> Vec<u16> {
    if themed { crate::win32::commctrl::shown_label(text, false) } else { text.to_vec() }
}

/// How many characters of a themed bar's shown label are before the one
/// its "&" underlines.
pub(super) fn prefixed(text: &[u16]) -> Option<usize> {
    let amp = u16::from(b'&');
    let (mut i, mut out, mut found) = (0, 0, None);
    while i < text.len() {
        if text[i] == amp {
            i += 1;
            if i < text.len() && text[i] != amp {
                found = Some(out);
            }
        }
        if i < text.len() {
            out += 1;
        }
        i += 1;
    }
    found
}

/// A label's width as the bar draws it.
pub(super) fn text_width(ctx: &ApiContext, hwnd: u32, text: &[u16]) -> i32 {
    let (font, themed) = with_rebar(ctx, hwnd, |r| (r.font, r.themed));
    font.width(ctx, &shown(themed, text))
}

/// The labels' font and widths, by whether the bar draws themed and by
/// WM_SETFONT's font: taken again when either changed.
pub(super) fn relabel(ctx: &ApiContext, hwnd: u32) {
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let texts: Vec<Vec<u16>> = with_rebar(ctx, hwnd, |r| {
        r.themed = themed;
        r.font = if themed { LabelFont::default().drawn() } else { r.given };
        r.bands.iter().map(|b| b.text.clone()).collect()
    });
    let widths: Vec<i32> = texts.iter().map(|t| text_width(ctx, hwnd, t)).collect();
    with_rebar(ctx, hwnd, |r| {
        for (band, width) in r.bands.iter_mut().zip(widths) {
            band.text_width = width;
        }
    });
}

/// Where a band's label goes in its text rectangle: DT_CENTER |
/// DT_VCENTER | DT_SINGLELINE.
fn label_origin(font: &LabelFont, text: Rect, width: i32) -> (i32, i32) {
    (text.left + (text.width() - width) / 2, text.top + (text.height() - font.height()) / 2)
}

/// Draw the bands' headers: the gripper (a raised edge), the label
/// centred in its rectangle in the bar's face with what it lacks linked,
/// then the images; WS_BORDER's etched frame.
pub(super) fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let rebar = with_rebar(ctx, hwnd, |r| r.clone());
    let placed = placed(&rebar);
    // Each label's line, and where a themed bar's prefix underlines it
    // (from the label's start, and how wide).
    let lines: Vec<(Option<FaceLine>, Option<(i32, i32)>)> = placed
        .iter()
        .map(|p| {
            let text = &rebar.bands[p.index].text;
            if !p.header.text {
                return (None, None);
            }
            let label = shown(rebar.themed, text);
            let underline = prefixed(text).filter(|_| rebar.themed).map(|before| {
                let from = rebar.font.width(ctx, &label[..before]);
                (from, rebar.font.width(ctx, &label[..=before]) - from)
            });
            (rebar.font.line(ctx, &label), underline)
        })
        .collect();
    {
        let mut shared = ctx.shared.borrow_mut();
        let themed = shared.uxtheme.window_themed(hwnd);
        user::with_painter(&mut shared, hwnd, true, |p| draw_headers(p, &rebar, &placed, &lines, themed));
    }
    // Labels in a TrueType font, on the DC.
    if matches!(rebar.font, LabelFont::TrueType { .. }) {
        for placed in placed.iter().filter(|p| p.header.text) {
            let band = &rebar.bands[placed.index];
            let text = parts(&rebar, placed).text;
            let (x, y) = label_origin(&rebar.font, text, band.text_width);
            rebar.font.draw_on_dc(ctx, memory, hdc, x, y, &shown(rebar.themed, &band.text), fore_colour(band), text);
        }
    }
    for placed in placed.iter().filter(|p| p.header.image) {
        let band = &rebar.bands[placed.index];
        let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&rebar.image_list).and_then(|l| l.images.get(band.image.max(0) as usize).cloned());
        if let Some(image) = image {
            let r = parts(&rebar, placed).image;
            crate::win32::commctrl::draw_list_image(ctx, memory, hdc, r.left, r.top, &image, false);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
    draw_frame(ctx, hwnd);
}

/// What the bar's frame is (Wine's REBAR_NCPaint), in its window's
/// coordinates: WS_BORDER's etched edge (DrawEdge EDGE_ETCHED, BF_RECT);
/// else a themed bar's top edge (DrawThemeEdge BDR_RAISEDINNER, BF_TOP:
/// one line, as OTW's theme draws edges); else nothing. Without
/// CCS_NODIVIDER the bar sits 2 pixels below where it would (Wine's
/// REBAR_ForceResize): that "two-pixel highlight" of Microsoft's
/// CCS_NODIVIDER is the parent's, outside the bar's window, whose client
/// area is all of it (Wine's test_resize), so the bar draws no divider.
pub(super) fn frame(style: u32, themed: bool, (w, h): (i32, i32)) -> Vec<(Rect, Rgb)> {
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    if style & WS_BORDER != 0 {
        // EDGE_ETCHED: the shadow, then the highlight inside it, on all
        // four sides.
        return vec![
            (Rect::new(0, 0, w - 1, 1), shadow),
            (Rect::new(0, 0, 1, h - 1), shadow),
            (Rect::new(1, 1, w - 2, 2), light),
            (Rect::new(1, 1, 2, h - 2), light),
            (Rect::new(0, h - 1, w, h), light),
            (Rect::new(w - 1, 0, w, h), light),
            (Rect::new(1, h - 2, w - 1, h - 1), shadow),
            (Rect::new(w - 2, 1, w - 1, h - 1), shadow),
        ];
    }
    if themed {
        return vec![(Rect::new(0, 0, w, 1), crate::win32::uxtheme::look::LINE)];
    }
    Vec::new()
}

pub(super) fn draw_frame(ctx: &ApiContext, hwnd: u32) {
    let Some((style, w, h)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width, w.height)) else { return };
    let themed = ctx.shared.borrow().uxtheme.window_themed(hwnd);
    let lines = frame(style, themed, (w, h));
    if lines.is_empty() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, false, |p| {
        for (r, c) in &lines {
            p.fill(*r, *c);
        }
    });
}

/// A themed bar's gripper is the theme's (Wine's REBAR_DrawGripper:
/// DrawThemeBackground RP_GRIPPER), else a raised edge; a chevron's
/// arrow (Wine's REBAR_DrawFlatChevron).
pub(super) fn draw_headers(p: &mut user::Painter<'_>, rebar: &Rebar, placed: &[Placed], lines: &[(Option<FaceLine>, Option<(i32, i32)>)], themed: bool) {
    use crate::win32::uxtheme::look;
    for (placed, (line, underline)) in placed.iter().zip(lines) {
        let parts = parts(rebar, placed);
        let (gripper, text) = (parts.gripper, parts.text);
        // RP_GRIPPER.
        if let Some((g, gripper_look)) = gripper.zip(themed.then(|| look::look(look::Class::Rebar, 1, 0)).flatten()) {
            crate::win32::uxtheme::draw::draw(p, &gripper_look, g);
        } else if let Some(g) = gripper {
            // DrawEdge(BDR_RAISEDINNER, BF_RECT | BF_MIDDLE).
            p.fill(g, sys_color(15));
            p.hline(g.left, g.right - 1, g.top, sys_color(20));
            p.vline(g.left, g.top, g.bottom - 1, sys_color(20));
            p.hline(g.left, g.right, g.bottom - 1, sys_color(16));
            p.vline(g.right - 1, g.top, g.bottom, sys_color(16));
        }
        if let Some(c) = parts.chevron {
            draw_chevron(p, c, chevron_state(rebar, placed.index), themed);
        }
        if let (Some(line), LabelFont::Face(face)) = (line, &rebar.font) {
            // DT_CENTER | DT_VCENTER | DT_SINGLELINE, cut at the rectangle.
            let (x, y) = label_origin(&rebar.font, text, line.width(face));
            let saved = p.clip.clone();
            p.clip = saved.intersect_rect(&p.device(text));
            let colour = fore_colour(&rebar.bands[placed.index]);
            p.line_in(face, x, y, line, colour);
            // A themed bar's prefix: a line under the character.
            if let Some((from, width)) = underline {
                p.hline(x + from, x + from + width, y + face.ascent + 1, colour);
            }
            p.clip = saved;
        }
    }
}

/// A chevron's state, as the theme's RP_CHEVRON numbers them:
/// CHEVS_NORMAL, CHEVS_HOT (the pointer over it), CHEVS_PRESSED (its
/// RBN_CHEVRONPUSHED being handled).
fn chevron_state(rebar: &Rebar, index: usize) -> i32 {
    if rebar.chevron_pushed == Some(index) {
        3
    } else if rebar.chevron_hot == Some(index) {
        2
    } else {
        1
    }
}

/// Draw a chevron (Wine's REBAR_DrawChevron): a themed bar's is the
/// theme's RP_CHEVRON in its state; else the arrow (REBAR_DrawFlatChevron),
/// on a raised edge when hot, on a sunken one and a pixel down and right
/// when pushed (DrawEdge BDR_RAISEDINNER, BDR_SUNKENOUTER, BF_MIDDLE).
pub(super) fn draw_chevron(p: &mut user::Painter<'_>, c: Rect, state: i32, themed: bool) {
    use crate::win32::uxtheme::look;
    if let Some(chevron_look) = themed.then(|| look::look(look::Class::Rebar, 4, state)).flatten() {
        crate::win32::uxtheme::draw::draw(p, &chevron_look, c);
        return;
    }
    let (shadow, light) = (sys_color(COLOR_BTNSHADOW), sys_color(COLOR_BTNHIGHLIGHT));
    let (top_left, bottom_right) = match state {
        3 => (shadow, light),
        2 => (light, shadow),
        _ => (0, 0),
    };
    if state != 1 {
        p.fill(c, sys_color(COLOR_BTNFACE));
        p.hline(c.left, c.right - 1, c.top, top_left);
        p.vline(c.left, c.top, c.bottom - 1, top_left);
        p.hline(c.left, c.right, c.bottom - 1, bottom_right);
        p.vline(c.right - 1, c.top, c.bottom, bottom_right);
    }
    let colour = sys_color(COLOR_WINDOWFRAME);
    let nudge = i32::from(state == 3);
    let (x, y) = (c.left + 2 + nudge, c.top + 10 + nudge);
    p.hline(x, x + 5, y, colour);
    p.hline(x + 1, x + 4, y + 1, colour);
    p.hline(x + 2, x + 3, y + 2, colour);
}
