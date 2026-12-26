//! Drawing a toolbar: its labels, custom draw, button faces and background.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A line of a label laid out to draw: its text, its bitmap-face layout
/// (None in a TrueType font) and its origin.
pub(super) struct LabelLine {
    pub(super) units: Vec<u16>,
    pub(super) line: Option<crate::win32::ttfont::FaceLine>,
    pub(super) at: (i32, i32),
}

/// A button's label laid out to draw: its lines, clip and state.
pub(super) struct Label {
    pub(super) lines: Vec<LabelLine>,
    pub(super) clip: Rect,
    /// TBSTATE_ENABLED off: embossed, white under grey.
    pub(super) disabled: bool,
    /// TBSTATE_INDETERMINATE: grey.
    pub(super) indeterminate: bool,
    /// Its colour when enabled (button text, or the parent's clrText,
    /// clrTextHighlight for a hot button with TBCDRF_HILITEHOTTRACK).
    pub(super) colour: Rgb,
    /// The white of a disabled one's embossing (clrBtnHighlight), and
    /// whether it is embossed at all (not with TBCDRF_NOETCHEDEFFECT).
    pub(super) highlight: Rgb,
    pub(super) etched: bool,
}

/// A label cut to `room` pixels with "..." after what fits
/// (DT_END_ELLIPSIS); whole when it fits.
pub(super) fn fit_label(ctx: &ApiContext, font: &LabelFont, text: &[u16], room: i32) -> Vec<u16> {
    let width = |units: &[u16]| font.width(ctx, units);
    if width(text) <= room {
        return text.to_vec();
    }
    // (Whole characters only, measured with the dots: `gdi::ellipsis`.)
    use crate::win32::gdi::ellipsis::{kept_before_dots, DOTS};
    let kept = kept_before_dots(text, 0, |n| width(&[&text[..n], &DOTS[..]].concat()) <= room);
    [&text[..kept], &DOTS[..]].concat()
}

/// A label on up to `rows` lines of `room` pixels (DrawText's
/// DT_WORDBREAK | DT_END_ELLIPSIS, #750): words go onto a line while they
/// fit, a word wider than the line has one of its own (cut where the
/// button ends), and what is left past the last line is cut with "...".
/// One row: the label on one line, cut with "...".
pub(super) fn wrap_label(ctx: &ApiContext, font: &LabelFont, text: &[u16], room: i32, rows: i32) -> Vec<Vec<u16>> {
    if rows <= 1 {
        return vec![fit_label(ctx, font, text, room)];
    }
    let space = u16::from(b' ');
    let words: Vec<&[u16]> = text.split(|&u| u == space).filter(|w| !w.is_empty()).collect();
    let mut lines: Vec<Vec<u16>> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    let mut taken = 0;
    for word in &words {
        let candidate: Vec<u16> = if current.is_empty() { word.to_vec() } else { current.iter().copied().chain([space]).chain(word.iter().copied()).collect() };
        if current.is_empty() || font.width(ctx, &candidate) <= room {
            current = candidate;
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_vec();
        }
        taken += 1;
        if lines.len() as i32 == rows - 1 {
            // The last line: the rest, cut with "..." when too long.
            let rest: Vec<&[u16]> = core::iter::once(current.as_slice()).chain(words[taken..].iter().copied()).collect();
            let rest: Vec<u16> = rest.join(&space);
            lines.push(fit_label(ctx, font, &rest, room));
            return lines;
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// A button's label laid out in its rectangle (None: it shows none): on
/// up to TB_SETMAXTEXTROWS lines under the image (one beside it), in the
/// toolbar's font.
fn label_for(ctx: &ApiContext, toolbar: &Toolbar, m: &Metrics, button: &Button, rect: Rect) -> Option<Label> {
    if rect.is_empty() || button.style & BTNS_SEP != 0 || !shows_label(toolbar, m, button) {
        return None;
    }
    let rows = if m.list { 1 } else { toolbar.max_text_rows };
    let r = text_rect(toolbar, m, button, rect);
    let shown = shown_label(&button.text, button.style & BTNS_NOPREFIX != 0);
    let lines = wrap_label(ctx, &m.font, &shown, r.width(), rows)
        .into_iter()
        .enumerate()
        .map(|(n, units)| {
            let (x, y) = text_origin(m, r, m.font.width(ctx, &units));
            LabelLine { line: m.font.line(ctx, &units), units, at: (x, y + n as i32 * m.text_height) }
        })
        .collect();
    Some(Label {
        lines,
        clip: r,
        disabled: button.state & TBSTATE_ENABLED == 0,
        indeterminate: button.state & TBSTATE_INDETERMINATE != 0,
        colour: sys_color(18),
        highlight: sys_color(20),
        etched: true,
    })
}

/// The labels the toolbar's buttons show, laid out.
#[cfg(test)]
pub(super) fn labels(ctx: &ApiContext, toolbar: &Toolbar, m: &Metrics, rects: &[Rect]) -> Vec<Option<Label>> {
    toolbar.buttons.iter().zip(rects).map(|(button, rect)| label_for(ctx, toolbar, m, button, *rect)).collect()
}

/// The colour of a label's text (grey when disabled or indeterminate,
/// else its own: button text or the parent's from NM_CUSTOMDRAW) and,
/// when disabled and etched, of its embossed copy one pixel down and
/// right (clrBtnHighlight).
pub(super) fn label_colours(label: &Label) -> (Rgb, Option<Rgb>) {
    let colour = if label.disabled || label.indeterminate { sys_color(16) } else { label.colour };
    (colour, (label.disabled && label.etched).then_some(label.highlight))
}

/// Draw the labels (Wine's TOOLBAR_DrawString) in a bitmap face: button
/// text, a disabled one embossed (white one pixel down and right, grey
/// over it), an indeterminate one grey; each cut at its text rectangle.
pub(super) fn draw_labels(p: &mut user::Painter<'_>, labels: &[Option<Label>], font: &LabelFont) {
    let LabelFont::Face(face) = font else { return };
    for label in labels.iter().flatten() {
        let saved = p.clip.clone();
        let (colour, emboss) = label_colours(label);
        for text in &label.lines {
            let Some(line) = &text.line else { continue };
            let (x, y) = text.at;
            if let Some(white) = emboss {
                // The white copy cut at the rectangle moved with it.
                p.clip = saved.intersect_rect(&p.device(label.clip.offset(1, 1)));
                p.line_in(face, x + 1, y + 1, line, white);
            }
            p.clip = saved.intersect_rect(&p.device(label.clip));
            p.line_in(face, x, y, line, colour);
            p.clip = saved.clone();
        }
    }
}

/// Draw the labels in a TrueType font on the paint DC, as
/// `draw_labels` draws them in a bitmap face.
fn draw_labels_on_dc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, labels: &[Option<Label>], font: &LabelFont) {
    if !matches!(font, LabelFont::TrueType { .. }) {
        return;
    }
    for label in labels.iter().flatten() {
        let (colour, emboss) = label_colours(label);
        for text in &label.lines {
            let (x, y) = text.at;
            if let Some(white) = emboss {
                font.draw_on_dc(ctx, memory, hdc, x + 1, y + 1, &text.units, white, label.clip.offset(1, 1));
            }
            font.draw_on_dc(ctx, memory, hdc, x, y, &text.units, colour, label.clip);
        }
    }
}

/// What a toolbar draws a button with: the colours the parent may change
/// at CDDS_ITEMPREPAINT (as COLORREFs) and the text rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ItemColours {
    pub(super) text: u32,
    pub(super) mark: u32,
    pub(super) text_highlight: u32,
    pub(super) face: u32,
    pub(super) highlight: u32,
    pub(super) hot_track: u32,
}

impl Default for ItemColours {
    /// Wine's TOOLBAR_DrawButton: button text, highlight, highlight text,
    /// face and highlight; no hot-track colour.
    fn default() -> Self {
        let colorref = |index| crate::win32::gfx::rgb_to_colorref(sys_color(index));
        Self { text: colorref(18), mark: colorref(13), text_highlight: colorref(14), face: colorref(15), highlight: colorref(20), hot_track: 0 }
    }
}

/// A toolbar's NM_CUSTOMDRAW (#751): one NMTBCUSTOMDRAW in the process's
/// layout, sent to the toolbar's notify window.
struct CustomDraw {
    block: u32,
    hwnd: u32,
    parent: u32,
    id: u32,
    hdc: u32,
}

impl CustomDraw {
    pub(super) fn new(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) -> Option<Self> {
        let (parent, id) = notify_parent(ctx, hwnd);
        if parent == 0 {
            return None;
        }
        let block = user::scratch(ctx, NMTBCUSTOMDRAW.size(memory.ptr_size() == 8));
        (block != 0).then_some(Self { block, hwnd, parent, id, hdc })
    }

    /// Ask the parent at `stage` of `rect`: the whole toolbar's (all else
    /// zero, as Wine sends it), or a button's (`item`: its command, CDIS_*
    /// state, dwData, text rectangle and colours). Its answer, and the
    /// colours and text rectangle as it left them.
    /// (dwData, the lItemlParam, whole: #2082.)
    fn ask(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: Option<(u32, u32, u64, Rect, ItemColours)>) -> (u32, ItemColours, Rect) {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NM_CUSTOMDRAW};
        let size = NMTBCUSTOMDRAW.size(memory.ptr_size() == 8);
        let _ = memory.write_bytes(self.block, &vec![0u8; size as usize]);
        let view = crate::win32::x64::View::new(memory, &NMTBCUSTOMDRAW, self.block);
        for (field, value) in [(0, self.hwnd), (1, self.id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, self.hdc)] {
            view.set(memory, field, value);
        }
        let _ = gdi::write_rect(memory, view.at(NMCD_RECT), rect);
        let (text_rect, colours) = match item {
            Some((command, state, data, text_rect, c)) => {
                for (field, value) in [
                    (NMCD_ITEM, command),
                    (NMCD_STATE, state),
                    (TBCD_TEXT, c.text),
                    (TBCD_MARK, c.mark),
                    (TBCD_TEXT_HIGHLIGHT, c.text_highlight),
                    (TBCD_BTNFACE, c.face),
                    (TBCD_BTNHIGHLIGHT, c.highlight),
                    (TBCD_HOTTRACK, c.hot_track),
                    // TRANSPARENT, OPAQUE.
                    (TBCD_STRINGBKMODE, 1),
                    (TBCD_HLSTRINGBKMODE, 2),
                ] {
                    view.set(memory, field, value);
                }
                // (lItemlParam at 72 on x64.)
                view.set_wide(memory, NMCD_LPARAM, data);
                let _ = gdi::write_rect(memory, view.at(TBCD_RCTEXT), text_rect);
                (text_rect, c)
            }
            None => (Rect::new(0, 0, 0, 0), ItemColours::default()),
        };
        let answer = user::send(ctx, memory, self.parent, WM_NOTIFY, self.id, self.block);
        if item.is_none() {
            return (answer, colours, text_rect);
        }
        let colours = ItemColours {
            text: view.get32(memory, TBCD_TEXT),
            mark: view.get32(memory, TBCD_MARK),
            text_highlight: view.get32(memory, TBCD_TEXT_HIGHLIGHT),
            face: view.get32(memory, TBCD_BTNFACE),
            highlight: view.get32(memory, TBCD_BTNHIGHLIGHT),
            hot_track: view.get32(memory, TBCD_HOTTRACK),
        };
        let text_rect = gdi::read_rect(memory, view.at(TBCD_RCTEXT)).unwrap_or(text_rect);
        (answer, colours, text_rect)
    }

    pub(super) fn end(self, ctx: &ApiContext) {
        user::free_scratch(ctx, self.block);
    }
}

/// A button's NMCUSTOMDRAW uItemState (Wine's TOOLBAR_TranslateState).
fn item_state(button: &Button, hot: bool) -> u32 {
    let mut state = 0;
    if button.state & TBSTATE_CHECKED != 0 {
        state |= CDIS_CHECKED;
    }
    if button.state & TBSTATE_PRESSED != 0 {
        state |= CDIS_SELECTED;
    }
    if button.state & TBSTATE_ENABLED == 0 {
        state |= CDIS_DISABLED;
    }
    if button.state & TBSTATE_INDETERMINATE != 0 {
        state |= CDIS_INDETERMINATE;
    }
    if button.state & TBSTATE_MARKED != 0 {
        state |= CDIS_MARKED;
    }
    if hot {
        state |= CDIS_HOT;
    }
    state
}

/// The theme's TP_BUTTON state for a button's CDIS_* state (Wine's
/// TOOLBAR_DrawButton): disabled, pressed, checked (hot or not), hot,
/// normal.
fn theme_state(state: u32) -> i32 {
    if state & CDIS_DISABLED != 0 {
        4
    } else if state & CDIS_SELECTED != 0 {
        3
    } else if state & CDIS_CHECKED != 0 {
        if state & CDIS_HOT != 0 { 6 } else { 5 }
    } else if state & CDIS_HOT != 0 {
        2
    } else {
        1
    }
}

/// Whether the toolbar tracks a hot button: a flat one (TBSTYLE_FLAT) or
/// any in a themed program (Wine: `GetWindowTheme`).
pub(super) fn tracks_hot(ctx: &ApiContext, hwnd: u32) -> bool {
    style_of(ctx, hwnd) & TBSTYLE_FLAT != 0 || ctx.shared.borrow().uxtheme.themed
}

/// The pattern of a checked button without a theme: every other pixel
/// the highlight colour on the face. Windows Server 2022 and 2025,
/// comctl32 version 5 (#2236; tb2222.c, run 51854970594, "frames" and
/// "frames flat"): in a checked button at 46 2 69 24 the pixel at 51 6 is
/// white and the one at 50 6 the face, at 66 21 white, at 48 4 the face;
/// a flat one's at 46 0: 51 4 and 66 19 white, 50 4 and 47 1 the face.
fn checked_pattern(p: &mut user::Painter<'_>, rect: Rect) {
    for y in rect.top..rect.bottom {
        for x in (rect.left..rect.right).filter(|x| (x + y) % 2 != 0) {
            p.hline(x, x + 1, y, sys_color(20));
        }
    }
}

/// Draw a button's face and frame: the checked pattern when not hot;
/// TBCDRF_HILITEHOTTRACK's hot colour; then, themed, the theme's button
/// in its state; else, in a toolbar that is not flat, an edge two pixels
/// wide, raised (the highlight and the light colour above and left, the
/// dark shadow and the shadow below and right) or, pressed or checked,
/// sunken (the dark shadow and the shadow, then the highlight and the
/// light); in a flat one a line of the shadow above and left and of the
/// highlight below and right when pressed or checked, and a raised one
/// when hot; the drop-down arrow. Windows Server 2022 and 2025, comctl32
/// version 5 (#2236; tb2222.c, run 51854970594, "frames" and "frames
/// flat": the three pixels in from each corner of a button as it is,
/// pressed and checked, `testdata/tb2236-windows.txt`).
#[allow(clippy::too_many_arguments)]
fn draw_face(p: &mut user::Painter<'_>, toolbar: &Toolbar, button: &Button, rect: Rect, state: u32, flags: u32, colours: &ItemColours, look: (bool, bool)) {
    let (flat, themed) = look;
    let hot = state & CDIS_HOT != 0;
    if state & (CDIS_CHECKED | CDIS_INDETERMINATE) != 0 && !hot && !themed {
        // The face colour the parent gave, else the light pattern.
        if colours.face == ItemColours::default().face {
            checked_pattern(p, rect.inflate(-2, -2));
        } else {
            p.fill(rect.inflate(-1, -1), crate::win32::gfx::colorref_to_rgb(colours.face));
        }
    }
    if hot && flags & TBCDRF_HILITEHOTTRACK != 0 {
        p.fill(rect, crate::win32::gfx::colorref_to_rgb(colours.hot_track));
    }
    if themed {
        if flags & TBCDRF_NOBACKGROUND == 0 {
            use crate::win32::uxtheme::look;
            let part = if has_arrow(toolbar, button) { 3 } else { 1 };
            if let Some(found) = look::look(look::Class::Toolbar, part, theme_state(state)) {
                crate::win32::uxtheme::draw::draw(p, &found, rect);
            }
        }
    } else if flags & TBCDRF_NOEDGES == 0 {
        let down = state & (CDIS_SELECTED | CDIS_CHECKED) != 0;
        if down && flat {
            p.hline(rect.left, rect.right - 1, rect.top, sys_color(16));
            p.vline(rect.left, rect.top, rect.bottom - 1, sys_color(16));
            p.hline(rect.left, rect.right, rect.bottom - 1, sys_color(20));
            p.vline(rect.right - 1, rect.top, rect.bottom, sys_color(20));
        } else if down {
            p.edge(rect, sys_color(21), sys_color(16), sys_color(20), sys_color(22));
        } else if !flat {
            p.edge(rect, sys_color(20), sys_color(22), sys_color(21), sys_color(16));
        } else if hot {
            let (white, shadow) = (crate::win32::gfx::colorref_to_rgb(colours.highlight), sys_color(16));
            p.hline(rect.left, rect.right - 1, rect.top, white);
            p.vline(rect.left, rect.top, rect.bottom - 1, white);
            p.hline(rect.left, rect.right, rect.bottom - 1, shadow);
            p.vline(rect.right - 1, rect.top, rect.bottom, shadow);
        }
    }
    if has_arrow(toolbar, button) {
        let ax = rect.right - DROPDOWN_ARROW + 3;
        let ay = rect.top + rect.height() / 2 - 1;
        for i in 0..3 {
            p.hline(ax + i, ax + 5 - i, ay + i, if button.state & TBSTATE_ENABLED != 0 { 0 } else { sys_color(16) });
        }
    }
}

/// Paint the toolbar (Wine's TOOLBAR_Refresh): the background and
/// divider, then the parent custom-draws (NM_CUSTOMDRAW, #751): the
/// whole first (CDDS_PREPAINT; CDRF_SKIPDEFAULT draws no buttons); with
/// CDRF_NOTIFYITEMDRAW each button but separators (CDDS_ITEMPREPAINT,
/// NMTBCUSTOMDRAW: its command, state, dwData, colours and text
/// rectangle), drawn in the colours it leaves and as its TBCDRF_* answer
/// says, or not at all (CDRF_SKIPDEFAULT); CDDS_ITEMPOSTPAINT and
/// CDDS_POSTPAINT when asked for. The hot button (#751) is raised in a
/// flat toolbar, in the theme's hot state when themed, and shows its
/// image from the hot list.
pub(super) fn paint_toolbar(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let toolbar = with_toolbar(ctx, hwnd, |t| t.clone());
    let rects = rects(ctx, hwnd);
    let m = metrics(ctx, hwnd);
    let (width, height) = client(ctx, hwnd);
    let divider = style_of(ctx, hwnd) & CCS_NODIVIDER == 0;
    let flat = style_of(ctx, hwnd) & TBSTYLE_FLAT != 0;
    let themed = ctx.shared.borrow().uxtheme.themed;
    let draw = CustomDraw::new(ctx, memory, hwnd, hdc);
    let client = Rect::new(0, 0, width, height);
    erase_background(ctx, memory, hwnd, hdc, draw.as_ref());
    if divider {
        // Above the client area (#1027).
        let mut shared = ctx.shared.borrow_mut();
        let frame = shared.gui.window(hwnd).map(|w| (w.width, user::nc_insets(w))).filter(|(_, insets)| insets.1 >= 2);
        if let Some((window_width, (l, t, r, _))) = frame {
            user::with_painter(&mut shared, hwnd, false, |p| {
                p.hline(l, window_width - r, t - 2, sys_color(16));
                p.hline(l, window_width - r, t - 1, sys_color(20));
            });
        }
    }
    let base = draw.as_ref().map_or(0, |d| d.ask(ctx, memory, CDDS_PREPAINT, client, None).0);
    if base & CDRF_SKIPDEFAULT == 0 {
        for (index, (button, rect)) in toolbar.buttons.iter().zip(&rects).enumerate() {
            let rect = *rect;
            if rect.is_empty() {
                continue;
            }
            if button.style & BTNS_SEP != 0 {
                // Separators are not custom-drawn, and only a flat
                // toolbar draws them: Windows Server 2022 and 2025, both
                // versions (#2236; tb2222.c, run 51851142525: a
                // separator's area is the face alone in "plain", and has
                // the line in "flat").
                if !flat {
                    continue;
                }
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    let x = rect.left + rect.width() / 2 - 1;
                    p.vline(x, rect.top + 1, rect.bottom - 1, sys_color(16));
                    p.vline(x + 1, rect.top + 1, rect.bottom - 1, sys_color(20));
                });
                continue;
            }
            let hot = toolbar.hot == Some(index) && (flat || themed);
            let state = item_state(button, hot);
            let mut colours = ItemColours::default();
            let mut flags = 0;
            let mut item_answer = 0;
            let mut text_rect = text_rect(&toolbar, &m, button, rect);
            if let Some(draw) = draw.as_ref().filter(|_| base & CDRF_NOTIFYITEMDRAW != 0) {
                let (answer, given, given_rect) = draw.ask(ctx, memory, CDDS_ITEMPREPAINT, rect, Some((button.command, state, button.data, text_rect, colours)));
                item_answer = answer & 0xFFFF;
                flags = answer & 0xFFFF_0000;
                colours = given;
                // Only its right and bottom may change (Wine).
                text_rect = Rect::new(text_rect.left, text_rect.top, given_rect.right, given_rect.bottom);
            }
            if item_answer & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            // TBCDRF_NOOFFSET: a pressed or checked button's label and
            // image stay where they are.
            let placed = if flags & TBCDRF_NOOFFSET != 0 { Button { state: button.state & !(TBSTATE_PRESSED | TBSTATE_CHECKED), ..button.clone() } } else { button.clone() };
            // Themed, the label keeps the theme's colours unless the
            // parent says TBCDRF_USECDCOLORS (#769).
            let text_colours = if themed && flags & TBCDRF_USECDCOLORS == 0 {
                let default = ItemColours::default();
                ItemColours { text: default.text, text_highlight: default.text_highlight, ..colours }
            } else {
                colours
            };
            // A marked button (TB_MARKBUTTON, #769) but with
            // TBCDRF_NOMARK: its label in clrTextHighlight on clrMark,
            // its image blended with the highlight.
            let marked = state & CDIS_MARKED != 0 && flags & TBCDRF_NOMARK == 0;
            let mut backs = Vec::new();
            let label = label_for(ctx, &toolbar, &m, &placed, rect).map(|mut label| {
                label.clip = Rect::new(label.clip.left, label.clip.top, label.clip.right.min(text_rect.right), label.clip.bottom.min(text_rect.bottom));
                let (colour, back) = label_look(state, flags, &text_colours, &colours);
                label.colour = crate::win32::gfx::colorref_to_rgb(colour);
                if let Some(back) = back {
                    // nHLStringBkMode OPAQUE: each line's cell filled.
                    for line in &label.lines {
                        let cell = Rect::new(line.at.0, line.at.1, line.at.0 + m.font.width(ctx, &line.units), line.at.1 + m.text_height);
                        backs.push((cell.intersect(&label.clip), crate::win32::gfx::colorref_to_rgb(back)));
                    }
                }
                label.highlight = crate::win32::gfx::colorref_to_rgb(colours.highlight);
                label.etched = flags & TBCDRF_NOETCHEDEFFECT == 0;
                label
            });
            let label = [label];
            {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    draw_face(p, &toolbar, button, rect, state, flags, &colours, (flat, themed));
                    for (cell, colour) in &backs {
                        p.fill(*cell, *colour);
                    }
                    draw_labels(p, &label, &m.font);
                });
            }
            // A TrueType font's label on the DC (#750), in the same colours.
            draw_labels_on_dc(ctx, memory, hdc, &label, &m.font);
            // The image through the DC: the disabled list's for a
            // disabled button, the hot list's for the hot one.
            if button.image >= 0 {
                let enabled = button.state & TBSTATE_ENABLED != 0;
                let list = if !enabled && toolbar.disabled_list != 0 {
                    toolbar.disabled_list
                } else if hot && toolbar.hot_list != 0 {
                    toolbar.hot_list
                } else if toolbar.image_list != 0 {
                    toolbar.image_list
                } else {
                    toolbar.own_list
                };
                let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).and_then(|l| l.images.get(button.image as usize).cloned());
                if let Some(image) = image {
                    let (x, y) = image_origin(&toolbar, &m, &placed, rect, (image.width, image.height));
                    let greyed = !enabled && list != toolbar.disabled_list;
                    let mark = crate::win32::gfx::colorref_to_rgb(ItemColours::default().mark);
                    if image.alpha.is_some() && !greyed && (marked || flags & TBCDRF_BLENDICON != 0) && crate::win32::uxtheme::themed(ctx) {
                        // An image kept by its alpha: ILD_BLEND50 as
                        // ImageList_Draw blends it (#2105).
                        let foreground = if marked { Some(mark) } else { None };
                        let look = super::list_image::Look { style: super::list_image::ILD_BLEND50, foreground, default_foreground: marked, ..super::list_image::Look::normal(true) };
                        super::imagelist_draw::draw_with(ctx, memory, hdc, x, y, &image, None, &look);
                    } else if marked && !greyed {
                        // ILD_BLEND50: half the highlight colour.
                        draw_blended(ctx, memory, hdc, x, y, &image, Some(mark));
                    } else if flags & TBCDRF_BLENDICON != 0 && !greyed {
                        draw_blended(ctx, memory, hdc, x, y, &image, None);
                    } else {
                        draw_list_image(ctx, memory, hdc, x, y, &image, greyed);
                    }
                }
            }
            if let Some(draw) = draw.as_ref().filter(|_| item_answer & CDRF_NOTIFYPOSTPAINT != 0) {
                draw.ask(ctx, memory, CDDS_ITEMPOSTPAINT, rect, Some((button.command, state, button.data, text_rect, colours)));
            }
        }
        if let Some(draw) = draw.as_ref().filter(|_| base & CDRF_NOTIFYPOSTPAINT != 0) {
            draw.ask(ctx, memory, CDDS_POSTPAINT, client, None);
        }
    }
    if let Some(draw) = draw {
        draw.end(ctx);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// A label's text colour and the colour behind it (None: none), as
/// Wine's TOOLBAR_DrawString: the hot one's clrTextHighlight with
/// TBCDRF_HILITEHOTTRACK; a disabled or indeterminate one's grey (see
/// `label_colours`); a marked one's clrTextHighlight on clrMark (but
/// with TBCDRF_NOMARK); else clrText. COLORREFs; `text` are the text
/// colours to use (the theme's unless TBCDRF_USECDCOLORS), `given` the
/// parent's.
fn label_look(state: u32, flags: u32, text: &ItemColours, given: &ItemColours) -> (u32, Option<u32>) {
    if state & CDIS_HOT != 0 && flags & TBCDRF_HILITEHOTTRACK != 0 {
        (text.text_highlight, None)
    } else if state & (CDIS_DISABLED | CDIS_INDETERMINATE) != 0 {
        (text.text, None)
    } else if state & CDIS_MARKED != 0 && flags & TBCDRF_NOMARK == 0 {
        (text.text_highlight, Some(given.mark))
    } else {
        (text.text, None)
    }
}

/// Draw `image` half blended (#769): with `colour` (ImageList_Draw's
/// ILD_BLEND50, a marked button's image) or, None, with what is under it
/// (TBCDRF_BLENDICON); its see-through pixels left alone.
fn draw_blended(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, image: &IconImage, colour: Option<Rgb>) {
    let half = |a: Rgb, b: Rgb| (((a >> 16 & 0xFF) + (b >> 16 & 0xFF)) / 2) << 16 | (((a >> 8 & 0xFF) + (b >> 8 & 0xFF)) / 2) << 8 | ((a & 0xFF) + (b & 0xFF)) / 2;
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        for dy in 0..image.height {
            for dx in 0..image.width {
                let Some(Some(pixel)) = image.pixels.get((dy * image.width + dx) as usize) else { continue };
                let (px, py) = dctx.pt(x + dx, y + dy);
                let Some(under) = colour.or_else(|| target.surface.get(px, py)) else { continue };
                target.plot(px, py, half(*pixel & 0xFF_FFFF, under & 0xFF_FFFF), crate::win32::gfx::R2_COPYPEN);
            }
        }
    });
}

/// The styles a toolbar is created with (#780, #2342: Windows Server 2025
/// and 2022, comctl32 versions 5 and 6 alike, tb2342.c `create`, run
/// 51916797299). The one it goes by itself, TB_GETSTYLE's
/// (`Toolbar::style`), is the one given (`given`: the CREATESTRUCT's, at
/// WM_NCCREATE) and TBSTYLE_TRANSPARENT whenever it is TBSTYLE_FLAT, so a
/// flat toolbar shows its parent's background round its buttons. One with
/// neither CCS_TOP nor CCS_NOMOVEY gets CCS_TOP, and only then is the
/// window's own style changed too, to the same (WM_STYLECHANGING and
/// WM_STYLECHANGED): 40000800 becomes 40008801, 40000801 stays while
/// TB_GETSTYLE says 40008801. Only at creation: a style set later is kept
/// as given.
pub(super) fn created_style(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, given: Option<u32>) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).map(user::full_style) else { return };
    let given = given.unwrap_or(window);
    let top = if given & (CCS_TOP | CCS_NOMOVEY) == 0 { CCS_TOP } else { 0 };
    let style = given | top | if given & TBSTYLE_FLAT != 0 { TBSTYLE_TRANSPARENT } else { 0 };
    if top != 0 {
        // (The CREATESTRUCT's WS_VISIBLE with it: a window made with it
        // has it from here on, 40000800 becoming 50008801.)
        const GWL_STYLE: i32 = -16;
        user::set_style(ctx, memory, hwnd, GWL_STYLE, style);
    }
    with_toolbar(ctx, hwnd, |t| t.style = Some(style));
}

/// Whether the toolbar draws its parent's background under its buttons:
/// a TBSTYLE_TRANSPARENT one, or any themed one (Wine:
/// TOOLBAR_IsThemed in TOOLBAR_DoEraseBackground, #780).
fn shows_parent(ctx: &ApiContext, hwnd: u32) -> bool {
    style_of(ctx, hwnd) & TBSTYLE_TRANSPARENT != 0 || ctx.shared.borrow().uxtheme.window_themed(hwnd)
}

/// The toolbar's background (Wine's TOOLBAR_DoEraseBackground, done in
/// WM_PAINT as comctl32 v6 does, #769): with TBSTYLE_CUSTOMERASE the
/// parent is asked first (CDDS_PREERASE; CDRF_SKIPDEFAULT: it erased);
/// the face colour; then a TBSTYLE_TRANSPARENT toolbar's parent draws
/// its own background under it (`parent_background`); CDDS_POSTERASE
/// when the parent asked for it (CDRF_NOTIFYPOSTERASE).
fn erase_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, draw: Option<&CustomDraw>) {
    use crate::win32::header::CDRF_SKIPDEFAULT;
    let style = style_of(ctx, hwnd);
    let zero = Rect::new(0, 0, 0, 0);
    let answer = match draw {
        Some(draw) if style & TBSTYLE_CUSTOMERASE != 0 => draw.ask(ctx, memory, CDDS_PREERASE, zero, None).0 & 0xFFFF,
        _ => 0,
    };
    if answer & CDRF_SKIPDEFAULT != 0 {
        return;
    }
    let (width, height) = client(ctx, hwnd);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| p.fill(Rect::new(0, 0, width, height), sys_color(15)));
    }
    if shows_parent(ctx, hwnd) {
        parent_background(ctx, memory, hwnd, hdc);
    }
    if let (Some(draw), true) = (draw, answer & CDRF_NOTIFYPOSTERASE != 0) {
        draw.ask(ctx, memory, CDDS_POSTERASE, zero, None);
    }
}

/// A transparent toolbar's parent draws its background on the toolbar's
/// DC, its origin moved so the parent's client coordinates land under
/// the toolbar (Wine: OffsetWindowOrgEx, then WM_ERASEBKGND). In a
/// themed program as DrawThemeParentBackground does: WM_PRINTCLIENT
/// after it (a WinForms panel paints its colour only then; a built-in
/// parent, a rebar, paints itself without its children, #780).
fn parent_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    const WM_PRINTCLIENT: u32 = 0x0318;
    const PRF_CLIENT: u32 = 0x4;
    let (parent, offset) = {
        let shared = ctx.shared.borrow();
        let Some(parent) = shared.gui.window(hwnd).map(|w| w.parent).filter(|&p| p != 0) else { return };
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        let (px, py) = user::client_screen_origin(&shared.gui, parent);
        (parent, (cx - px, cy - py))
    };
    let saved = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.window_org);
    let Some(saved) = saved else { return };
    let set = |org: (i32, i32)| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.window_org = org;
        }
    };
    set((saved.0 + offset.0, saved.1 + offset.1));
    user::send(ctx, memory, parent, user::WM_ERASEBKGND, hdc, 0);
    if ctx.shared.borrow().uxtheme.themed {
        user::send(ctx, memory, parent, WM_PRINTCLIENT, hdc, PRF_CLIENT);
    }
    set(saved);
}
