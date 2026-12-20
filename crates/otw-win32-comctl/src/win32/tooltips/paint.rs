//! A tip painted, and what NM_CUSTOMDRAW tells its tool's window of its measuring and drawing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// NMTTCUSTOMDRAW: NMCUSTOMDRAW and uDrawFlags.
pub(super) const NMTTCUSTOMDRAW: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P, F::D]);
pub(super) const NMTT_DRAWFLAGS: usize = 10;
pub(super) const DT_SINGLELINE: u32 = 0x20;
pub(super) const DT_CALCRECT: u32 = 0x400;
const DT_NOPREFIX: u32 = 0x800;
/// DT_WORDBREAK | DT_EXPANDTABS | DT_EXTERNALLEADING.
const DT_LINES: u32 = 0x250;

/// The DrawText flags a tip tells its tool's window (uDrawFlags, #1013):
/// one line, or with TTM_SETMAXTIPWIDTH lines, DT_NOPREFIX with
/// TTS_NOPREFIX (`draw1013.c`: 0x20, 0x250, 0x820 as it draws, and
/// DT_CALCRECT besides as it measures).
fn draw_flags(ctx: &ApiContext, hwnd: u32) -> u32 {
    let lines = if with_tip(ctx, hwnd, |t| t.max_width) > -1 { DT_LINES } else { DT_SINGLELINE };
    lines | if style_of(ctx, hwnd) & TTS_NOPREFIX != 0 { DT_NOPREFIX } else { 0 }
}

/// NM_CUSTOMDRAW (an NMTTCUSTOMDRAW) to the tool's window, from the tip,
/// idFrom the tool's id: `stage` of `rect` in `hdc` with `flags`; no
/// item, state or lParam. Its answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn custom_draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, tool: &Tool, stage: u32, hdc: u32, rect: Rect, flags: u32) -> u32 {
    use crate::win32::header::{NMCD_HDC, NMCD_RECT, NMCD_STAGE, NM_CUSTOMDRAW};
    let size = NMTTCUSTOMDRAW.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &NMTTCUSTOMDRAW, block);
    view.set(memory, 0, hwnd);
    view.set_wide(memory, 1, tool.id);
    for (field, value) in [(2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, hdc), (NMTT_DRAWFLAGS, flags)] {
        view.set(memory, field, value);
    }
    let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
    let answer = user::send(ctx, memory, tool.hwnd, WM_NOTIFY, tool.id as u32, block);
    user::free_scratch(ctx, block);
    answer
}

/// The tip's size for its text as it is shown, measured as Windows
/// measures it (#1013; `scripts/windows-oracle/draw1013.c`, run
/// 50516098386, "tip", comctl32 5 and 6 on Server 2025 and 2022): first
/// NM_CUSTOMDRAW CDDS_PREPAINT to the tool's window in a DC of the
/// tip's with its font, the text's size as the rectangle ("rc 0 0 25
/// 15" for "A tip") and DT_CALCRECT among the flags; CDDS_POSTPAINT the
/// same when it answers CDRF_NOTIFYPOSTPAINT (not with
/// CDRF_SKIPDEFAULT). Version 5 measures in the font the DC holds after
/// a CDRF_NEWFONT answer (a 30-pixel Arial makes the window 63 x 39);
/// version 6 in its own whatever the answer, and after CDRF_SKIPDEFAULT
/// 2 less each way (36 x 18 for 38 x 20).
pub(super) fn measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, tool: &Tool) -> (i32, i32) {
    let (text, own) = with_tip(ctx, hwnd, |t| (t.text.clone(), t.font));
    let (_, width, height) = layout_text(ctx, hwnd, &text);
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), crate::win32::gdi::DcTarget::Window { hwnd, client: true, paint: None });
    if own != 0 {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = own;
        }
    }
    let flags = draw_flags(ctx, hwnd) | DT_CALCRECT;
    let rect = Rect::new(0, 0, width, height);
    let dc_font = |ctx: &ApiContext| ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.font);
    let given = dc_font(ctx);
    let answer = custom_draw(ctx, memory, hwnd, tool, CDDS_PREPAINT, hdc, rect, flags);
    let themed = ctx.shared.borrow().uxtheme.themed;
    let font = dc_font(ctx);
    let size = if answer & CDRF_NEWFONT != 0 && !themed && font != given {
        tip_size_for(ctx, hwnd, LabelFont::of(ctx, font), 0)
    } else if answer & CDRF_SKIPDEFAULT != 0 && themed {
        tip_size_for(ctx, hwnd, tip_font(ctx, hwnd), 2)
    } else {
        tip_size(ctx, hwnd)
    };
    if answer & CDRF_NOTIFYPOSTPAINT != 0 && answer & CDRF_SKIPDEFAULT == 0 {
        custom_draw(ctx, memory, hwnd, tool, CDDS_POSTPAINT, hdc, rect, flags);
    }
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    size
}

/// WM_PAINT: the background in its colour (a balloon's region framed),
/// a title in bold, the text's lines in the face with the fonts linked to
/// it for what it lacks.
///
/// The tool's window is told (#1013; `draw1013.c`, run 50516098386,
/// "tip", comctl32 5 and 6): NM_CUSTOMDRAW CDDS_PREPAINT before the text
/// is drawn, in the paint DC holding the tip's font and text colour, the
/// rectangle the text is drawn in (version 5's "2 1 27 16" in a client
/// area of 29 x 17; version 6's "6 2 32 18" in a borderless 38 x 20);
/// CDDS_POSTPAINT after
/// it when that answers CDRF_NOTIFYPOSTPAINT and not CDRF_SKIPDEFAULT,
/// its rectangle version 6's a pixel longer ("6 2 33 19"). The text is
/// drawn whatever the answer (CDRF_SKIPDEFAULT too), in the text colour
/// the DC holds after it (red put there shows red without
/// CDRF_NEWFONT), and with CDRF_NEWFONT in the DC's font.
pub(super) fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let tip = with_tip(ctx, hwnd, |t| t.clone());
    let balloon = style_of(ctx, hwnd) & TTS_BALLOON != 0;
    let (lines, _, _) = drawn_lines(ctx, hwnd, &tip.text);
    let (_, bold) = faces();
    let tip_font = tip_font(ctx, hwnd);
    let (plain, _) = plain_margins(ctx);
    let mut on_dc: Vec<(i32, i32, &[u16])> = Vec::new();
    let themed = ctx.shared.borrow().uxtheme.themed;
    let title = (!tip.title.is_empty()).then(|| FaceLine::new(ctx, if balloon && themed { gfx::pick_face(BALLOON_TITLE_FACE_V6, false) } else { bold }, &tip.title));
    let title_row = if balloon { balloon_title_row(ctx, hwnd, themed) } else { bold.height + BALLOON_TITLE_TEXT_SPACING };
    let (width, height, region) = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map_or((0, 0, None), |w| {
            let (cw, ch) = user::client_size(w);
            (cw, ch, w.region.clone())
        })
    };
    let (back, title_fore) = (gfx::colorref_to_rgb(tip.back), gfx::colorref_to_rgb(tip.fore));
    // Where the title and the text go.
    let mut text = Rect::new(0, 0, width, height);
    let mut title_at = None;
    // A balloon's rectangle as NM_CUSTOMDRAW says it (`balloon_text_rect`).
    let mut told = None;
    if balloon {
        let margin = if themed { Rect::default() } else { tip.margin };
        let (_, _, text_height) = layout_text(ctx, hwnd, &tip.text);
        let row = title.is_some().then_some(title_row);
        let (rect, at, inner) = balloon_layout(themed, (width, height), text_height, row, tip.title_icon, tip.below, margin);
        (told, title_at, text) = (Some(rect), at, inner);
    } else if title.is_some() {
        let m = BALLOON_TEXT_MARGIN;
        let margin = tip.margin;
        text = Rect::new(m + margin.left, m + margin.top, width - m - margin.right, height - m - margin.bottom);
        title_at = Some((text.left, text.top));
        text.top += title_row;
    } else {
        text = Rect::new(text.left + plain.0 + tip.margin.left, text.top + plain.1 + tip.margin.top, text.right - plain.2 - tip.margin.right, text.bottom - plain.3 - tip.margin.bottom);
    }
    // NM_CUSTOMDRAW's rectangles: before the text is drawn and after.
    // (Version 6's tip has no border on Windows, OTW's a border of 1: its
    // client area is a pixel further in, and its rectangles are said
    // from the window's corner.)
    let (before, after) = match told {
        // (A balloon's: the rectangle before the text is drawn a pixel
        // shorter both ways than after; version 5's one line without a
        // title the shorter one both times.)
        Some(rect) => {
            let short = Rect::new(rect.left, rect.top, rect.right - 1, rect.bottom - 1);
            let single = draw_flags(ctx, hwnd) & DT_SINGLELINE != 0 && title.is_none();
            (short, if !themed && single { short } else { rect })
        }
        None => {
            let after = if themed && title.is_none() { Rect::new(text.left + 1, text.top + 1, text.right + 3, text.bottom + 3) } else { text };
            let before = if themed { Rect::new(after.left, after.top, after.right - 1, after.bottom - 1) } else { after };
            (before, after)
        }
    };
    let tool = tip.drawn_tool.and_then(|i| tip.tools.get(i).cloned());
    let flags = draw_flags(ctx, hwnd);
    let set = (if tip.font != 0 { tip.font } else { ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.font) }, gfx::colorref_to_rgb(tip.fore));
    crate::win32::header::dc_font_colour(ctx, hdc, Some(set));
    let answer = tool.as_ref().map_or(0, |tool| custom_draw(ctx, memory, hwnd, tool, CDDS_PREPAINT, hdc, before, flags));
    let (dc_font, fore) = crate::win32::header::dc_font_colour(ctx, hdc, None);
    let font = if answer & CDRF_NEWFONT != 0 && dc_font != set.0 {
        let font = LabelFont::of(ctx, dc_font);
        if themed { font.drawn() } else { font }
    } else {
        tip_font
    };
    let laid: Vec<Option<FaceLine>> = lines.iter().map(|l| font.line(ctx, l)).collect();
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        p.fill(Rect::new(0, 0, width, height), back);
        if let (Some(title), Some((x, y))) = (&title, title_at) {
            let title_face = if balloon && themed { gfx::pick_face(BALLOON_TITLE_FACE_V6, false) } else { bold };
            p.line_in(title_face, x, y, title, title_fore);
        }
        for (i, (units, line)) in lines.iter().zip(&laid).enumerate() {
            let y = text.top + i as i32 * font.height();
            match (&font, line) {
                (LabelFont::Face(face), Some(line)) => {
                    p.line_in(face, text.left, y, line, fore);
                }
                _ => on_dc.push((text.left, y, units)),
            }
        }
        // A balloon's frame: its region's edge (the default frame is the
        // window's rectangle).
        if let (true, Some(region)) = (balloon, &region) {
            let frame = sys_color(6);
            for y in 0..height {
                for x in 0..width {
                    if region.contains(x, y) && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|&(a, b)| !region.contains(a, b)) {
                        p.pixel(x, y, frame);
                    }
                }
            }
        }
    });
    drop(shared);
    for (x, y, units) in on_dc {
        font.draw_on_dc(ctx, memory, hdc, x, y, units, fore, Rect::new(0, 0, width, height));
    }
    if let (Some(tool), true) = (&tool, answer & CDRF_NOTIFYPOSTPAINT != 0 && answer & CDRF_SKIPDEFAULT == 0) {
        custom_draw(ctx, memory, hwnd, tool, CDDS_POSTPAINT, hdc, after, flags);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}
