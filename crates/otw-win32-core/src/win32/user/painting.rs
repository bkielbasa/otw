//! Painting helpers: the painter, the frame and scroll bars drawn, surfaces and grey strings.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Painting helpers ─────────────────────────────────────────────────────

/// Draw directly into the area of a window (bypassing guest DCs). Used for
/// non-client frames, menus and the built-in controls.
///
/// `mirror`: the client width of a mirrored (WS_EX_LAYOUTRTL) window
/// whose client area is painted (#821). The painter then draws as a
/// mirrored DC does: a rectangle at the mirror image of its pixels, and
/// a run of text left to right at the mirror image of where it would be
/// (as DrawText puts it), so a control that lays itself out from x = 0
/// is drawn from its right edge.
pub struct Painter<'a> {
    pub surface: &'a mut Surface,
    pub clip: Region,
    pub ox: i32,
    pub oy: i32,
    pub mirror: Option<i32>,
    /// What is painted is laid out at 100 % and drawn at the screen's
    /// scale (#1802): rectangles' edges mapped, text in the larger face.
    /// [`Zoom::NONE`] for everything else.
    pub zoom: Zoom,
}

impl Painter<'_> {
    /// Paint with the zoom off: what is drawn is already in the screen's
    /// pixels (a run of text in its larger face, an icon at its size).
    pub fn unzoomed<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let zoom = core::mem::take(&mut self.zoom);
        let result = paint(self);
        self.zoom = zoom;
        result
    }

    /// Paint with `zoom` on (#1802).
    pub fn zoomed<R>(&mut self, zoom: Zoom, paint: impl FnOnce(&mut Self) -> R) -> R {
        let saved = core::mem::replace(&mut self.zoom, zoom);
        let result = paint(self);
        self.zoom = saved;
        result
    }

    pub(super) fn target(&mut self) -> Target<'_> {
        Target {
            surface: self.surface,
            clip: &self.clip,
        }
    }

    /// A rectangle of the painted area on the surface: mirrored in a
    /// mirrored window, then moved to the area's place. What to clip to.
    pub fn device(&self, rect: Rect) -> Rect {
        let rect = match self.mirror {
            Some(width) => Rect::new(width - rect.right, rect.top, width - rect.left, rect.bottom),
            None => rect,
        };
        self.zoom.rect(rect).offset(self.ox, self.oy)
    }

    /// Where something `width` wide that is not reflected (a run of text,
    /// an icon) starts when it is at `x`: the left of its mirror image in
    /// a mirrored window.
    pub fn place(&self, x: i32, width: i32) -> i32 {
        match self.mirror {
            Some(total) => total - x - width,
            None => x,
        }
    }

    /// Paint with the mirroring off: the parts of something already
    /// placed ([`place`](Self::place)), in their own left-to-right order.
    pub fn unmirrored<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let mirror = self.mirror.take();
        let result = paint(self);
        self.mirror = mirror;
        result
    }

    pub fn fill(&mut self, rect: Rect, color: Rgb) {
        let rect = self.device(rect);
        let mono = gfx::MonoColors {
            foreground: 0,
            background: 0xFFFFFF,
        };
        self.target().fill_rect(
            rect,
            &gfx::Fill::Solid(color),
            gfx::R2_COPYPEN,
            (0, 0),
            mono,
        );
    }

    pub fn pixel(&mut self, x: i32, y: i32, color: Rgb) {
        if self.zoom.active() {
            return self.fill(Rect::sized(x, y, 1, 1), color);
        }
        let x = self.place(x, 1);
        let (ox, oy) = (self.ox, self.oy);
        self.target().plot(x + ox, y + oy, color, gfx::R2_COPYPEN);
    }

    /// What the surface has where [`pixel`](Self::pixel) would draw (x, y)
    /// (0x00RRGGBB; black off the surface): what an icon's XOR and alpha
    /// pixels draw over (#2111).
    pub fn under(&self, x: i32, y: i32) -> Rgb {
        self.under_whole(x, y) & 0xFF_FFFF
    }

    /// [`under`](Self::under) with the pixel's top byte, its alpha on a
    /// surface that has one.
    pub fn under_whole(&self, x: i32, y: i32) -> Rgb {
        let (x, y) = if self.zoom.active() {
            let rect = self.device(Rect::sized(x, y, 1, 1));
            (rect.left, rect.top)
        } else {
            (self.place(x, 1) + self.ox, y + self.oy)
        };
        self.surface.get(x, y).unwrap_or(0)
    }

    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, color: Rgb) {
        self.fill(Rect::new(x0, y, x1, y + 1), color);
    }

    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, color: Rgb) {
        self.fill(Rect::new(x, y0, x + 1, y1), color);
    }

    /// Two-pixel 3D edge: outer top-left, inner top-left, outer
    /// bottom-right, inner bottom-right colours.
    pub fn edge(&mut self, rect: Rect, tl_outer: Rgb, tl_inner: Rgb, br_outer: Rgb, br_inner: Rgb) {
        let Rect {
            left,
            top,
            right,
            bottom,
        } = rect;
        self.hline(left, right - 1, top, tl_outer);
        self.vline(left, top, bottom - 1, tl_outer);
        self.hline(left, right, bottom - 1, br_outer);
        self.vline(right - 1, top, bottom, br_outer);
        self.hline(left + 1, right - 2, top + 1, tl_inner);
        self.vline(left + 1, top + 1, bottom - 2, tl_inner);
        self.hline(left + 1, right - 1, bottom - 2, br_inner);
        self.vline(right - 2, top + 1, bottom - 1, br_inner);
    }

    /// A flat one-pixel outline in `color` just inside `rect`.
    pub fn outline(&mut self, rect: Rect, color: Rgb) {
        crate::win32::theme::outline(self, rect, color);
    }

    /// The edge of a panel. Flat: a one-pixel outline.
    pub fn raised(&mut self, rect: Rect) {
        self.outline(rect, sys_color(16));
    }

    /// The edge of a button. Flat: a one-pixel outline.
    pub fn raised_button(&mut self, rect: Rect) {
        self.outline(rect, sys_color(16));
    }

    /// The edge of a field. Flat: a one-pixel outline, darker than a
    /// button's.
    pub fn sunken(&mut self, rect: Rect) {
        self.outline(rect, 0x7A7A7A);
    }

    pub fn text(&mut self, x: i32, y: i32, text: &[u8], color: Rgb, bold: bool) -> i32 {
        self.text_in(gfx::pick_face(13, bold), x, y, text, color)
    }

    /// Text in a given bitmap face.
    pub fn text_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, text: &[u8], color: Rgb) -> i32 {
        if self.zoom.active() {
            let (zoom, face) = (self.zoom, self.zoom.face(face).unwrap_or(face));
            let w = self.unzoomed(|p| p.text_in(face, zoom.map_x(x), zoom.map_y(y), text, color));
            return zoom.width_back(w);
        }
        let x = if self.mirror.is_some() { self.place(x, face.text_width(text)) } else { x };
        let (ox, oy) = (self.ox, self.oy);
        let mut target = self.target();
        gfx::draw_text(&mut target, face, x + ox, y + oy, text, color, false)
    }

    /// A line of UTF-16 text laid out in `face` (`ttfont::FaceLine`): the
    /// face's own glyphs, and TrueType's for what it lacks. Returns the
    /// advance.
    pub fn line_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, line: &crate::win32::ttfont::FaceLine, color: Rgb) -> i32 {
        match line {
            crate::win32::ttfont::FaceLine::Bytes(bytes) => self.text_in(face, x, y, bytes, color),
            crate::win32::ttfont::FaceLine::Mixed(mixed) => {
                let x = self.place(x, mixed.width());
                let (ox, oy) = (self.ox, self.oy);
                let mut target = self.target();
                crate::win32::gdi::mixed::draw(&mut target, face, mixed, x + ox, y + oy, &mixed.advances, color, true);
                mixed.width()
            }
        }
    }

    /// Text in the face nearest `height` pixels (a heading, or text at a
    /// larger scale). Returns the advance.
    pub fn text_sized(&mut self, x: i32, y: i32, text: &[u8], color: Rgb, bold: bool, height: i32) -> i32 {
        self.text_in(gfx::pick_face(height, bold), x, y, text, color)
    }

    /// Text with `&` mnemonics underlined.
    pub fn mnemonic_text(&mut self, x: i32, y: i32, text: &[u8], color: Rgb) -> i32 {
        self.mnemonic_text_in(gfx::pick_face(13, false), x, y, text, color)
    }

    /// Text with `&` mnemonics underlined, in a given bitmap face.
    pub fn mnemonic_text_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, text: &[u8], color: Rgb) -> i32 {
        if self.zoom.active() {
            let (zoom, face) = (self.zoom, self.zoom.face(face).unwrap_or(face));
            let w = self.unzoomed(|p| p.mnemonic_text_in(face, zoom.map_x(x), zoom.map_y(y), text, color));
            return zoom.width_back(w);
        }
        if self.mirror.is_some() {
            // The whole label placed once, its characters left to right.
            let x = self.place(x, text_width_in(face, text));
            return self.unmirrored(|p| p.mnemonic_text_in(face, x, y, text, color));
        }
        let mut pen = x;
        let mut index = 0;
        while index < text.len() {
            let byte = text[index];
            if byte == b'&' && index + 1 < text.len() {
                index += 1;
                let ch = text[index];
                let w = face.advance(ch);
                if ch != b'&' {
                    self.hline(pen, pen + w, y + face.ascent + 1, color);
                }
                self.text_in(face, pen, y, &[ch], color);
                pen += w;
            } else {
                pen += self.text_in(face, pen, y, &[byte], color);
            }
            index += 1;
        }
        pen - x
    }

    /// Disabled (greyed) text: flat, in the grey-text colour.
    pub fn disabled_text(&mut self, x: i32, y: i32, text: &[u8]) {
        self.mnemonic_text(x, y, text, sys_color(17));
    }

    /// Disabled text in a given bitmap face.
    pub fn disabled_text_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, text: &[u8]) {
        self.mnemonic_text_in(face, x, y, text, sys_color(17));
    }
}

/// The width of `text` in the face nearest `height` pixels.
pub fn text_width_sized(text: &[u8], bold: bool, height: i32) -> i32 {
    gfx::pick_face(height, bold).text_width(text)
}

/// The height of the face nearest `height` pixels (what `text_sized` draws).
pub fn face_height(height: i32, bold: bool) -> i32 {
    gfx::pick_face(height, bold).height
}

pub fn text_width(text: &[u8]) -> i32 {
    text_width_in(gfx::pick_face(13, false), text)
}

/// The width of a label with `&` mnemonics in a given bitmap face.
pub fn text_width_in(face: &gfx::FontFace, text: &[u8]) -> i32 {
    text.iter()
        .filter(|b| **b != b'&')
        .map(|b| face.advance(*b))
        .sum()
}

/// Run `paint` with a painter on `hwnd` (client or whole window area).
pub fn with_painter<R>(
    shared: &mut SharedState,
    hwnd: u32,
    client: bool,
    paint: impl FnOnce(&mut Painter<'_>) -> R,
) -> Option<R> {
    let (top, ox, oy, clip) = dc_geometry(&shared.gui, hwnd, client)?;
    ensure_surface(shared, top);
    // (A mirrored window's client area is painted mirrored, #821.)
    let mirror = shared.gui.window(hwnd).filter(|window| client && rtl::mirrored(window)).map(|window| client_size(window).0);
    let mut surface = shared.gdi.surfaces.remove(&top)?;
    let result = {
        let mut painter = Painter {
            surface: &mut surface,
            clip,
            ox,
            oy,
            mirror,
            zoom: Default::default(),
        };
        paint(&mut painter)
    };
    shared.gdi.surfaces.insert(top, surface);
    shared.gui.mark_dirty();
    Some(result)
}

/// Make sure a top-level window's backing surface matches its size.
pub fn ensure_surface(shared: &mut SharedState, top: u32) {
    let Some(window) = shared.gui.window(top) else {
        return;
    };
    let (w, h) = (window.width.max(1), window.height.max(1));
    match shared.gdi.surfaces.get_mut(&top) {
        Some(surface) => {
            if surface.width != w || surface.height != h {
                surface.resize(w, h, sys_color(15));
                shared.gui.mark_dirty();
            }
        }
        None => {
            let mut surface = Surface::new(w, h, 24);
            surface.pixels.fill(sys_color(15));
            shared.gdi.surfaces.insert(top, surface);
            shared.gui.mark_dirty();
        }
    }
    sync_surface_alpha(shared, top);
}

/// Make top-level window `top`'s surface keep an alpha byte when the
/// window is composed with it (a sheet of glass, a layered window's
/// picture with an alpha per pixel: `see_through`, #288), and drop it
/// when no longer.
pub fn sync_surface_alpha(shared: &mut SharedState, top: u32) {
    let Some(want) = shared.gui.window(top).map(crate::win32::see_through::wants_alpha) else {
        return;
    };
    if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
        if crate::win32::see_through::set_surface_alpha(surface, want) {
            shared.gui.mark_dirty();
        }
    }
}

/// A control's client edge (WS_EX_CLIENTEDGE): its outer and inner
/// line. In a themed program (comctl32 6) the theme's field border, in
/// the accent while the control has the focus, as a themed Windows draws
/// edit boxes' and lists' borders; else a grey line and the window
/// colour. An up-down beside an edit draws its buddy's (#645).
pub fn client_edge_colours(shared: &SharedState, hwnd: u32) -> (u32, u32) {
    // (High contrast: the line in the scheme's window text colour, #1051.)
    let line = if crate::win32::access::high_contrast() { sys_color(8) } else { 0x7A7A7A };
    let classic = (line, sys_color(5));
    let Some(window) = shared.gui.window(hwnd) else { return classic };
    // (High contrast, or a window themed off: classic, #1051.)
    if !shared.uxtheme.window_themed(hwnd) {
        return classic;
    }
    use crate::win32::theme::{field_colours, Field};
    let state = if window.disabled {
        Field::Disabled
    } else if shared.gui.focus_hwnd == hwnd {
        Field::Focused
    } else {
        Field::Normal
    };
    let (fill, border, _) = field_colours(state);
    (border, fill)
}

/// Draw the non-client area: frame, caption, menu bar, edges and scroll bars.
/// A caption's title past the code page laid out in the caption's face,
/// what the face lacks linked (as TextOutW draws it), cut with "..." to
/// the room before the caption's buttons; `None` for a title the code
/// page holds, drawn as bytes (#727).
pub fn caption_title(shared: &SharedState, window: &GuestWindow) -> Option<crate::win32::ttfont::FaceLine> {
    use crate::win32::ttfont::FaceLine;
    let units: Vec<u16> = window.title.encode_utf16().collect();
    if !crate::win32::ttfont::beyond_bitmap(&units) {
        return None;
    }
    // (In the caption font's face, a tool window's in the small caption
    // font's, #1580.)
    let face = window.metrics.caption_face(window.ex_style);
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let text_x = if window.style & WS_SYSMENU != 0 && !tool { frame + window.metrics.caption_icon_width() + 1 } else { frame + 3 };
    let (close, max, min) = caption_buttons_ltr(window);
    let limit = min.or(max).or(close).map(|r| r.left - 2).unwrap_or(window.width - frame);
    let room = limit - text_x;
    let line = FaceLine::new_in(shared, face, &units);
    let FaceLine::Mixed(mixed) = &line else { return Some(line) };
    if mixed.width() <= room {
        return Some(line);
    }
    // The characters that fit with "..." after them.
    let room = room - face.text_width(b"...");
    // In the characters' order (a shaped line's pieces are in visual
    // order): each code unit's width, a surrogate pair's second none.
    let (mut used, mut keep) = (0, 0);
    for (u, &advance) in mixed.unit_advances().iter().enumerate() {
        if used + advance > room {
            break;
        }
        used += advance;
        keep = u + 1;
    }
    let shown: Vec<u16> = units[..keep].iter().copied().chain("...".encode_utf16()).collect();
    Some(FaceLine::new_in(shared, face, &shown))
}

pub fn paint_nc(shared: &mut SharedState, hwnd: u32) {
    let Some(window) = shared.gui.window(hwnd).cloned() else {
        return;
    };
    // (An MDI child's caption is active while it is the active child of
    // an active frame, #1057.)
    let active = super::mdi::caption_active(shared, &window).unwrap_or_else(|| {
        let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
        // (The active window of a program refused the foreground looks
        // inactive: WM_NCACTIVATE 0, #3081.)
        shared.gui.refused_active != shared.gui.active_hwnd
            && (shared.gui.active_hwnd == top
                || shared
                    .gui
                    .windows
                    .iter()
                    .any(|w| w.hwnd == shared.gui.active_hwnd && w.owner == top))
    });
    let menu_items = if has_menu_bar(&window) {
        shared
            .gui
            .menus
            .get(&window.menu)
            .map(|menu| menu.items.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    // A maximized MDI child's system menu and buttons in the bar.
    let glyphs: Vec<Option<super::mdi::BarGlyph>> = menu_items.iter().map(|item| super::mdi::bar_glyph(shared, hwnd, item)).collect();
    let child_icon = super::mdi::merged_child(shared, hwnd).and_then(|child| shared.gui.window(child).and_then(|w| super::icon_shown::of_window(shared, w)).map(|(small, _)| small));
    // The menu bar's labels, laid out before painting: whole, what the
    // menu's face lacks in linked fonts (#771).
    let menu_lines = crate::win32::dlls::registry::menu().bar_lines(shared, &menu_items);
    let (menu_rects, _) = crate::win32::dlls::registry::menu().bar_item_rects(shared, &window);
    let hot = shared
        .gui
        .menu_bar_hot
        .filter(|(h, _)| *h == hwnd)
        .map(|(_, i)| i);
    // The caption shows the window's own icon (#875): the one WM_SETICON
    // gave it, else its class's, 16 pixels; else the generic one.
    let own_icon = super::icon_shown::of_window(shared, &window);
    let (shows_title, shows_icon) = crate::win32::theme::caption_shows(shared, hwnd);
    if window.nc_override.is_some() {
        // The program draws its own frame.
        return;
    }
    let themed_edge = shared.uxtheme.window_themed(hwnd).then(|| client_edge_colours(shared, hwnd));
    // (A program's bars are light, a window's that asked for dark ones dark: #2252.)
    let bars = bar_colours::of(shared, hwnd);
    let caption_line = (window.style & WS_CAPTION == WS_CAPTION).then(|| caption_title(shared, &window)).flatten();
    // (The menu bar in the menu font's face, as its items were measured,
    // #1580.)
    let bar_face = frame_metrics(&shared.gui).menu_face();
    with_painter(shared, hwnd, false, |p| {
        let (w, h) = (window.width, window.height);
        let frame = window.metrics.frame_width(window.style, window.ex_style);
        // A mirrored window's non-client area is the mirror image of its
        // parts' places (#811): x measured from its right edge.
        let rtl = rtl::mirrored(&window);
        let near = |x: i32, width: i32| if rtl { w - x - width } else { x };
        let mut y = 0;
        if frame >= 3 {
            // Flat and dark: a one-pixel outline (the accent while the
            // window is in use), the rest of the frame the caption's
            // colour. A top-level window's wide frame shows only its top
            // and the pixel next to its client area (#896): the outline
            // goes round what shows (`shown_bounds`), the caption's colour
            // filling the frame's top under it.
            let fill = crate::win32::theme::caption(active);
            for inset in 1..frame {
                p.outline(Rect::new(inset, inset, w - inset, h - inset), fill);
            }
            // (Maximized, no frame shows: no outline.)
            if !window.maximized || !wide_frame(window.style) {
                p.outline(shown_bounds(&window), crate::win32::theme::frame_outline(active));
            }
            y = frame;
        } else if frame == 1 {
            p.hline(0, w, 0, sys_color(6));
            p.hline(0, w, h - 1, sys_color(6));
            p.vline(0, 0, h, sys_color(6));
            p.vline(w - 1, 0, h, sys_color(6));
            y = 1;
        }
        if window.style & WS_CAPTION == WS_CAPTION {
            let caption = window.metrics.caption_for(window.ex_style);
            let bar = Rect::new(frame, y, w - frame, y + caption);
            p.fill(bar, if active { sys_color(2) } else { sys_color(3) });
            let text_color = if active { sys_color(9) } else { sys_color(19) };
            let mut text_x = frame + 3;
            if shows_caption_icon(&window) {
                // (SM_CXSMICON at the window's DPI: its large icon made
                // that size where the small one would be stretched, #1772.)
                let size = window.metrics.caption_icon();
                let icon_x = near(frame + 2, size);
                let icon_y = y + (caption - size) / 2;
                let own_icon = own_icon.as_ref().map(|(small, large)| if size == small.image.width { small.clone() } else { (if size > small.image.width { large } else { small }).scaled(size) });
                match &own_icon {
                    _ if !shows_icon => {}
                    // (By its planes where it has them, #2111.)
                    Some(icon) => super::icon_shown::paint(p, icon, icon_x, icon_y),
                    None => draw_small_icon(p, icon_x, icon_y),
                }
                text_x = frame + window.metrics.caption_icon_width() + 1;
            }
            let (close, max, min) = caption_buttons_ltr(&window);
            let help = help_button(&window).map(|r| rtl::window_rect_flip(&window, r));
            let limit = min
                .or(max)
                .or(help)
                .or(close)
                .map(|r| r.left - 2)
                .unwrap_or(w - frame);
            let face = window.metrics.caption_face(window.ex_style);
            let text_y = y + (caption - face.height) / 2;
            match caption_line {
                _ if !shows_title => {}
                Some(line) => {
                    let width = line.width(face);
                    p.line_in(face, near(text_x, width), text_y, &line, text_color);
                }
                None => {
                    let title = &crate::win32::unicode::string_to_ansi(&window.title)[..];
                    let mut shown = title.to_vec();
                    while !shown.is_empty() && text_x + face.text_width(&shown) > limit {
                        shown.pop();
                    }
                    if shown.len() < title.len() && shown.len() > 3 {
                        shown.truncate(shown.len() - 3);
                        shown.extend_from_slice(b"...");
                    }
                    // (Right-aligned beside a mirrored window's icon.)
                    p.text_in(face, near(text_x, face.text_width(&shown)), text_y, &shown, text_color);
                }
            }
            let (close, max, min) = caption_buttons(&window);
            for (rect, glyph) in [
                (close, 0u8),
                (max, if window.maximized { 3 } else { 1 }),
                (min, 2),
                (help_button(&window), crate::win32::theme::GLYPH_HELP),
            ] {
                if let Some(rect) = rect {
                    crate::win32::theme::caption_button(p, rect, glyph, active, false);
                }
            }
            y += caption;
        }
        if has_menu_bar(&window) {
            // Its rows (#897: a bar too narrow for its items wraps) and
            // the line under them.
            let height = window.metrics.menu() + window.menu_rows * window.metrics.menu_row();
            // (A window too low for them: as far as its bottom frame.)
            let bar = Rect::new(frame, y, w - frame, (y + height).min(h - frame));
            let (ground, menu_text) = crate::win32::theme::own_menu();
            p.fill(bar, ground);
            let face = bar_face;
            for (index, ((item, label), item_rect)) in menu_items.iter().zip(&menu_lines).zip(&menu_rects).enumerate() {
                // (Items changed since the bar was laid out, in a row it
                // does not have yet: at DrawMenuBar.)
                if item_rect.bottom > bar.bottom - 1 {
                    continue;
                }
                match glyphs.get(index).copied().flatten() {
                    Some(super::mdi::BarGlyph::Button(glyph)) => {
                        crate::win32::theme::caption_button(p, *item_rect, glyph, active, hot == Some(index as i32));
                        continue;
                    }
                    Some(super::mdi::BarGlyph::SystemMenu) => {
                        let (ix, iy) = (item_rect.left + (item_rect.width() - 16) / 2, item_rect.top + (item_rect.height() - 16) / 2);
                        match &child_icon {
                            Some(icon) => super::icon_shown::paint(p, icon, ix, iy),
                            None => draw_small_icon(p, ix, iy),
                        }
                        continue;
                    }
                    None => {}
                }
                // (Right to left in a mirrored window, #811.)
                let x = item_rect.left + crate::win32::dlls::registry::BAR_ITEM_PAD / 2;
                let disabled = item.flags & 0x3 != 0;
                let color = if hot == Some(index as i32) {
                    crate::win32::theme::rounded(p, *item_rect, 2, crate::win32::theme::menu_hot());
                    menu_text
                } else if disabled {
                    crate::win32::theme::text_disabled()
                } else {
                    menu_text
                };
                crate::win32::dlls::registry::draw_menu_line(p, face, x, item_rect.top + (item_rect.height() - face.height) / 2, label, color);
            }
            if y + height <= h - frame {
                p.hline(frame, w - frame, y + height - 1, crate::win32::theme::border());
            }
            y = bar.bottom;
        }
        let edge_rect = Rect::new(frame, y, w - frame, h - frame);
        // (Not in a window too small for it, #1018.)
        if window.ex_style & WS_EX_CLIENTEDGE != 0 && window_fit(&window).client_edge {
            // Two pixels: a top-level window's in its frame's colour; a
            // control's a grey line and its own (window) colour inside.
            let (outer, inner) = if window.style & WS_CHILD == 0 {
                let fill = crate::win32::theme::caption(active);
                (fill, fill)
            } else if let Some(edge) = themed_edge {
                edge
            } else {
                (0x7A7A7A, sys_color(5))
            };
            p.outline(edge_rect, outer);
            let inside = edge_rect.inflate(-1, -1);
            p.outline(inside, inner);
            // Scroll bars run up to the grey line.
            let style = fitted_bars(&window, scroll_style(&window));
            if style & WS_VSCROLL != 0 {
                let x = if rtl::scroll_bar_left(window.ex_style) { inside.left } else { inside.right - 1 };
                p.vline(x, inside.top, inside.bottom, bars.scroll_track);
            }
            if style & WS_HSCROLL != 0 {
                p.hline(inside.left, inside.right, inside.bottom - 1, bars.scroll_track);
            }
        } else if window.ex_style & WS_EX_STATICEDGE != 0 {
            p.hline(
                edge_rect.left,
                edge_rect.right,
                edge_rect.top,
                sys_color(16),
            );
            p.vline(
                edge_rect.left,
                edge_rect.top,
                edge_rect.bottom,
                sys_color(16),
            );
            p.hline(
                edge_rect.left,
                edge_rect.right,
                edge_rect.bottom - 1,
                sys_color(20),
            );
            p.vline(
                edge_rect.right - 1,
                edge_rect.top,
                edge_rect.bottom,
                sys_color(20),
            );
        }
        // (The vertical bar at a mirrored window's left, #811, or a
        // WS_EX_LEFTSCROLLBAR one's, #1038.)
        let (vertical, horizontal, corner) = rtl::scroll_bar_rects(&window, scroll_style(&window));
        if let Some(rect) = vertical {
            let (min, max, pos, page) = window.scroll[1];
            bar_colours::draw(p, bars, rect, true, window.metrics.scroll_arrow(), (min, max, pos, page), window.scroll_disabled[1]);
        }
        if let Some(rect) = horizontal {
            let (min, max, pos, page) = window.scroll[0];
            // (A mirrored window's runs from its right, drawn as its
            // mirror image in its own rectangle, #821.)
            let saved = p.mirror;
            p.mirror = rtl::mirrored(&window).then_some(rect.left + rect.right);
            bar_colours::draw(p, bars, rect, false, window.metrics.scroll_arrow(), (min, max, pos, page), window.scroll_disabled[0]);
            p.mirror = saved;
        }
        if let Some(rect) = corner {
            p.fill(rect, bars.scroll_track);
        }
    });
}

fn draw_small_icon(p: &mut Painter<'_>, x: i32, y: i32) {
    // A generic application glyph: a window outline with an accent bar.
    let window = Rect::sized(x + 2, y + 3, 12, 10);
    p.outline(window, crate::win32::theme::text_dim());
    p.fill(
        Rect::sized(window.left, window.top, window.width(), 3),
        crate::win32::theme::accent(),
    );
}

/// Draw a caption button of an active window. Glyphs: 0 close,
/// 1 maximize, 2 minimize, 3 restore.
pub fn caption_button(p: &mut Painter<'_>, rect: Rect, glyph: u8) {
    crate::win32::theme::caption_button(p, rect, glyph, true, false);
}

/// Scroll bar geometry: (thumb start, thumb size) along the axis, as
/// Windows places it (`scrollinfo::thumb`); none with no range or no
/// room for one; `arrow` the arrows' length (SM_CYVSCROLL).
pub fn scroll_thumb(length: i32, arrow: i32, min: i32, max: i32, pos: i32, page: u32) -> Option<(i32, i32)> {
    let track = length - 2 * arrow.min(length / 2);
    if max <= min || track < 8 {
        return None;
    }
    let (top, bottom) = scrollinfo::thumb(length, arrow, min, max, pos, page);
    Some((top, bottom - top))
}

/// A scroll bar whose arrows EnableScrollBar may have disabled
/// (`disabled`: ESB_DISABLE_LTUP 1, ESB_DISABLE_RTDN 2): a disabled arrow
/// is drawn greyed, and a bar with both disabled has no thumb (#859);
/// `arrow` the arrows' length (SM_CYVSCROLL, the window's metrics). In
/// the shell's own colours (the desktop's explorer); a program's window's
/// bars are `bar_colours::draw`'s.
#[allow(clippy::too_many_arguments)]
pub fn draw_scroll_bar_arrows(
    p: &mut Painter<'_>,
    rect: Rect,
    vertical: bool,
    arrow: i32,
    min: i32,
    max: i32,
    pos: i32,
    page: u32,
    disabled: u8,
) {
    bar_colours::draw(p, crate::win32::theme::palette(), rect, vertical, arrow, (min, max, pos, page), disabled);
}

/// EnableScrollBar's wArrows: both arrows disabled.
pub const ESB_DISABLE_BOTH: u8 = 3;

/// Whether `hwnd` (of this process or another) is enabled (`IsWindowEnabled`,
/// #3082).
pub fn is_window_enabled(ctx: &ApiContext, hwnd: u32) -> bool {
    if let Some(geometry) = foreign_geometry(ctx, hwnd) {
        return !geometry.disabled;
    }
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| !w.disabled)
}

/// The top-level window `owner` (of this process or another) is in or is:
/// what a modal dialog given `owner` disables and is owned by (#3080, #3082).
pub fn owner_top(ctx: &ApiContext, owner: u32) -> u32 {
    if owner == 0 {
        return 0;
    }
    ctx.shared
        .borrow()
        .gui
        .top_level_for(owner)
        .unwrap_or_else(|| crate::win32::kobj::with(|k| k.embed.root(owner)))
}

/// EnableWindow: whether the window was disabled before (no window:
/// false).
pub fn enable_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, enable: bool) -> bool {
    let target = crate::win32::xmsg::other_process(ctx, hwnd)
        .or_else(|| crate::win32::xmsg::waited_for_enable(ctx, memory.current_thread(), hwnd, enable));
    if let Some(target) = target {
        return crate::win32::xmsg::enable_in(ctx, memory, target, hwnd, enable, true).unwrap_or(false);
    }
    enable_own_window_remote(ctx, memory, hwnd, enable, 0).unwrap_or(false)
}

/// `EnableWindow` inside a modal dialog's setup or teardown (#3082): never
/// suspends the calling thread (`OffCpu`), returning `Some(was_disabled)`
/// when the window (here or in another process) answered, `None` otherwise.
pub fn enable_window_modal(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, enable: bool) -> Option<bool> {
    if hwnd == 0 {
        return None;
    }
    if let Some(target) = crate::win32::xmsg::other_process(ctx, hwnd) {
        return crate::win32::xmsg::enable_in(ctx, memory, target, hwnd, enable, false);
    }
    enable_own_window_remote(ctx, memory, hwnd, enable, 0)
}

/// A modal dialog's owner window, disabled before the dialog is shown and
/// enabled again while the dialog is still on show (`fgpass3081.md`, #3082).
#[derive(Clone, Copy, Debug, Default)]
pub struct ModalOwner {
    pub hwnd: u32,
    pub was_enabled: bool,
}

impl ModalOwner {
    /// Resolve `owner` to its top-level window and disable it before the
    /// modal dialog is shown.
    pub fn disable(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32) -> Self {
        let hwnd = owner_top(ctx, owner);
        let was_enabled = enable_window_modal(ctx, memory, hwnd, false) == Some(false);
        Self { hwnd, was_enabled }
    }

    /// Enable the owner again (if [`Self::disable`] disabled it and this
    /// process is not ending), while the dialog is still visible, before
    /// `destroy_window`.
    pub fn restore(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        if core::mem::take(&mut self.was_enabled) && !memory.stopping() {
            enable_window_modal(ctx, memory, self.hwnd, true);
        }
    }
}

pub(super) fn enable_own_window_remote(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, enable: bool, remote: u64) -> Option<bool> {
    let previous = {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(hwnd)?;
        let previous = window.disabled;
        window.disabled = !enable;
        if previous != window.disabled {
            window.nc_dirty = true;
        }
        previous
    };
    if remote != 0 {
        crate::win32::xmsg::set_fixed_reply(ctx, remote, u64::from(previous));
    }
    if previous == enable {
        crate::win32::embed::publish(ctx);
        crate::win32::zorder::publish(ctx);
        // A window disabled while it has the mouse is told WM_CANCELMODE
        // first, whose DefWindowProc lets the capture go (#940, run
        // 50496517569).
        if !enable && ctx.shared.borrow().gui.capture == hwnd {
            send(ctx, memory, hwnd, WM_CANCELMODE, 0, 0);
        }
        send(ctx, memory, hwnd, WM_ENABLE, enable as u32, 0);
        invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
        if !enable {
            let focus = ctx.shared.borrow().gui.focus_hwnd;
            if focus == hwnd || is_descendant(&ctx.shared.borrow().gui, focus, hwnd) {
                set_focus(ctx, memory, 0);
            }
        }
        crate::win32::embed::publish(ctx);
        crate::win32::zorder::publish(ctx);
    }
    Some(previous)
}

/// A bar's disabled arrows after EnableScrollBar(`arrows`):
/// ESB_ENABLE_BOTH (0) enables both, anything else disables those it
/// names on top of the ones disabled already. Windows (#859, run
/// 50364178613): after ESB_DISABLE_LTUP GetScrollBarInfo says the first
/// button and the part before the thumb unavailable, after
/// ESB_DISABLE_RTDN on top of it the whole bar.
pub fn enable_scroll_bar_arrows(disabled: u8, arrows: u8) -> u8 {
    if arrows & ESB_DISABLE_BOTH == 0 {
        0
    } else {
        (disabled | arrows) & ESB_DISABLE_BOTH
    }
}

/// A scroll bar's position kept inside its range: from `min` to a page
/// short of `max` (max - (page - 1)), as SetScrollInfo keeps it.
pub fn scroll_position(min: i32, max: i32, page: u32, pos: i32) -> i32 {
    let last = max.saturating_sub((page as i32 - 1).max(0)).max(min);
    pos.clamp(min, last)
}

/// Whether a bar's range gives nothing to scroll: its page holds it all.
/// Such a bar is shown only when asked to stay (SIF_DISABLENOSCROLL, a
/// list box's LBS_DISABLENOSCROLL, a multiline edit's bars), disabled.
pub fn scroll_range_empty(min: i32, max: i32, page: u32) -> bool {
    max <= min || (page > 0 && (max as i64 - min as i64 + 1) <= page as i64)
}

/// DrawState's image types and effects (`uFlags`).
pub const DST_TEXT: u32 = 0x1;
pub const DST_PREFIXTEXT: u32 = 0x2;
pub const DSS_DISABLED: u32 = 0x20;
pub const DSS_HIDEPREFIX: u32 = 0x200;
pub const DSS_PREFIXONLY: u32 = 0x400;

/// The DrawTextW flags DrawState draws a text with (Windows, #2003, probe
/// state2003): DT_NOCLIP from its point, whatever cx and cy, on one
/// line; DST_TEXT shows '&' (DT_NOPREFIX); DSS_HIDEPREFIX and
/// DSS_PREFIXONLY are DT_HIDEPREFIX and DT_PREFIXONLY.
pub fn draw_state_text_flags(flags: u32) -> u32 {
    const DT_SINGLELINE: u32 = 0x20;
    const DT_NOCLIP: u32 = 0x100;
    const DT_NOPREFIX: u32 = 0x800;
    const DT_HIDEPREFIX: u32 = 0x10_0000;
    const DT_PREFIXONLY: u32 = 0x20_0000;
    let mut text_flags = DT_NOCLIP | DT_SINGLELINE;
    if flags & 0xF == DST_TEXT {
        text_flags |= DT_NOPREFIX;
    }
    if flags & DSS_HIDEPREFIX != 0 {
        text_flags |= DT_HIDEPREFIX;
    }
    if flags & DSS_PREFIXONLY != 0 {
        text_flags |= DT_PREFIXONLY;
    }
    text_flags
}

/// DrawState of a text (DST_TEXT, DST_PREFIXTEXT), as Windows draws it
/// (#2003, probe state2003; Lazarus's TBitBtn draws its caption so):
/// DSS_NORMAL is DrawTextW's picture at (x, y) in the DC's colours and
/// background mode; DSS_DISABLED is embossed, the text in
/// COLOR_3DHILIGHT one pixel right and down and in COLOR_3DSHADOW over
/// it at (x, y), no background, whatever the mode. The DC's colours and
/// mode stay. Other effects (DSS_UNION, DSS_MONO) are drawn as
/// DSS_NORMAL. Always TRUE, an empty text too.
#[allow(clippy::too_many_arguments)]
pub fn draw_state_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, text: &[u16], x: i32, y: i32, flags: u32) -> u32 {
    let call = |memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]| -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    if text.is_empty() {
        return 1;
    }
    let text_flags = draw_state_text_flags(flags);
    let units = text.len() as u32;
    let va = scratch(ctx, units * 2 + 2 + 16);
    let rect = va + units * 2 + 2;
    crate::win32::unicode::write_wide(memory, va, text, true);
    let put_rect = |memory: &mut dyn GuestMemory, r: [i32; 4]| {
        let _ = memory.write_bytes(rect, &r.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    };
    if flags & DSS_DISABLED == 0 {
        put_rect(memory, [x, y, x, y]);
        call(memory, "USER32.dll", "DrawTextW", &[hdc, va, units, rect, text_flags]);
        free_scratch(ctx, va);
        return 1;
    }
    // The text's size, then the text white on black in a monochrome
    // bitmap, blitted twice (DSPDxax: its white pixels the brush's
    // colour, the others as they were).
    const DT_CALCRECT: u32 = 0x400;
    put_rect(memory, [0, 0, 0, 0]);
    call(memory, "USER32.dll", "DrawTextW", &[hdc, va, units, rect, text_flags | DT_CALCRECT]);
    let size = memory.read_bytes(rect + 8, 8).unwrap_or_default();
    let (cx, cy) = match size.as_slice() {
        [a, b, c, d, e, f, g, h] => (i32::from_le_bytes([*a, *b, *c, *d]), i32::from_le_bytes([*e, *f, *g, *h])),
        _ => (0, 0),
    };
    if cx > 0 && cy > 0 {
        let memdc = call(memory, "GDI32.dll", "CreateCompatibleDC", &[hdc]);
        let bitmap = call(memory, "GDI32.dll", "CreateBitmap", &[cx as u32, cy as u32, 1, 1, 0]);
        let old_bitmap = call(memory, "GDI32.dll", "SelectObject", &[memdc, bitmap]);
        let black = call(memory, "GDI32.dll", "GetStockObject", &[4]); // BLACK_BRUSH
        let old_brush = call(memory, "GDI32.dll", "SelectObject", &[memdc, black]);
        call(memory, "GDI32.dll", "PatBlt", &[memdc, 0, 0, cx as u32, cy as u32, 0x00F0_0021]); // PATCOPY
        call(memory, "GDI32.dll", "SelectObject", &[memdc, old_brush]);
        call(memory, "GDI32.dll", "SetTextColor", &[memdc, 0xFF_FFFF]);
        call(memory, "GDI32.dll", "SetBkMode", &[memdc, 1]); // TRANSPARENT
        let font = call(memory, "GDI32.dll", "GetCurrentObject", &[hdc, 6]); // OBJ_FONT
        let old_font = if font != 0 { call(memory, "GDI32.dll", "SelectObject", &[memdc, font]) } else { 0 };
        put_rect(memory, [0, 0, 0, 0]);
        call(memory, "USER32.dll", "DrawTextW", &[memdc, va, units, rect, text_flags]);
        if old_font != 0 {
            call(memory, "GDI32.dll", "SelectObject", &[memdc, old_font]);
        }
        let fg = call(memory, "GDI32.dll", "SetTextColor", &[hdc, 0]);
        let bg = call(memory, "GDI32.dll", "SetBkColor", &[hdc, 0xFF_FFFF]);
        let saved_brush = call(memory, "GDI32.dll", "SelectObject", &[hdc, gdi::SYSBRUSH_BASE + 20 * 4]); // COLOR_3DHILIGHT
        call(memory, "GDI32.dll", "BitBlt", &[hdc, (x + 1) as u32, (y + 1) as u32, cx as u32, cy as u32, memdc, 0, 0, 0x00E2_0746]);
        call(memory, "GDI32.dll", "SelectObject", &[hdc, gdi::SYSBRUSH_BASE + 16 * 4]); // COLOR_3DSHADOW
        call(memory, "GDI32.dll", "BitBlt", &[hdc, x as u32, y as u32, cx as u32, cy as u32, memdc, 0, 0, 0x00E2_0746]);
        call(memory, "GDI32.dll", "SelectObject", &[hdc, saved_brush]);
        call(memory, "GDI32.dll", "SetTextColor", &[hdc, fg]);
        call(memory, "GDI32.dll", "SetBkColor", &[hdc, bg]);
        call(memory, "GDI32.dll", "SelectObject", &[memdc, old_bitmap]);
        call(memory, "GDI32.dll", "DeleteObject", &[bitmap]);
        call(memory, "GDI32.dll", "DeleteDC", &[memdc]);
    }
    free_scratch(ctx, va);
    1
}

/// GrayString, drawn as Windows draws it, through GDI calls (so a
/// metafile DC records them, #359): the text (or the output procedure's
/// drawing) white on black in a monochrome bitmap of a memory DC, ANDed
/// with a brush of alternate pixels, then blitted (DSPDxax) so that the
/// pixels left set take the brush's colour and the others stay as they
/// were. `at` is x, y, cx, cy; a size of 0 is the text's. Without a
/// brush, the window text's (COLOR_WINDOWTEXT), as the documentation says.
#[allow(clippy::too_many_arguments)]
pub(super) fn gray_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, brush: u32, output_proc: u32, data: u64, length: i32, at: (i32, i32, i32, i32)) -> u32 {
    let gdi_call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let (x, y, mut cx, mut cy) = at;
    // lpData is the string without an output procedure, and for the size
    // (a 64-bit program's whole, above 4 GiB too, #2180).
    let text = if output_proc != 0 && (length == -1 || (cx != 0 && cy != 0)) {
        Vec::new()
    } else if length <= 0 {
        crate::win32::read_cstr_at(memory, data)
    } else {
        memory.read_bytes_at(data, length as usize).unwrap_or_default()
    };
    if cx == 0 || cy == 0 {
        let (w, h) = gdi::text_extent(ctx, hdc, &text);
        if cx == 0 {
            cx = w;
        }
        if cy == 0 {
            cy = h;
        }
    }
    if cx <= 0 || cy <= 0 {
        return 0;
    }
    let memdc = gdi_call(memory, "CreateCompatibleDC", &[hdc]);
    if memdc == 0 {
        return 0;
    }
    let bitmap = gdi_call(memory, "CreateBitmap", &[cx as u32, cy as u32, 1, 1, 0]);
    let old_bitmap = gdi_call(memory, "SelectObject", &[memdc, bitmap]);
    let black = gdi_call(memory, "GetStockObject", &[4]); // BLACK_BRUSH
    let old_brush = gdi_call(memory, "SelectObject", &[memdc, black]);
    gdi_call(memory, "PatBlt", &[memdc, 0, 0, cx as u32, cy as u32, 0x00F0_0021]); // PATCOPY
    gdi_call(memory, "SetTextColor", &[memdc, 0xFF_FFFF]);
    gdi_call(memory, "SetBkColor", &[memdc, 0]);
    let font = gdi_call(memory, "GetCurrentObject", &[hdc, 6]); // OBJ_FONT
    let old_font = if font != 0 { gdi_call(memory, "SelectObject", &[memdc, font]) } else { 0 };
    let result = if output_proc != 0 {
        memory.call_guest_wide(output_proc, &[u64::from(memdc), data, u64::from(length.max(0) as u32)]).unwrap_or(0) as u32
    } else {
        let va = scratch(ctx, text.len() as u32 + 1);
        let _ = memory.write_bytes(va, &text);
        gdi_call(memory, "TextOutA", &[memdc, 0, 0, va, text.len() as u32]);
        free_scratch(ctx, va);
        1
    };
    if old_font != 0 {
        gdi_call(memory, "SelectObject", &[memdc, old_font]);
    }
    // The 0x55/0xAA brush, ANDed in (DPa).
    let rows = scratch(ctx, 16);
    let _ = memory.write_bytes(rows, &(0..8).flat_map(|y| [if y % 2 == 0 { 0x55 } else { 0xAA }, 0]).collect::<Vec<u8>>());
    let pattern = gdi_call(memory, "CreateBitmap", &[8, 8, 1, 1, rows]);
    free_scratch(ctx, rows);
    let gray = gdi_call(memory, "CreatePatternBrush", &[pattern]);
    gdi_call(memory, "SelectObject", &[memdc, gray]);
    gdi_call(memory, "PatBlt", &[memdc, 0, 0, cx as u32, cy as u32, 0x000A_0329]);
    gdi_call(memory, "SelectObject", &[memdc, old_brush]);
    // Onto the DC: set pixels the brush's colour (DSPDxax), with the
    // monochrome source's 1s white and 0s black.
    let brush = if brush != 0 { brush } else { gdi::SYSBRUSH_BASE + 8 * 4 };
    let saved_brush = gdi_call(memory, "SelectObject", &[hdc, brush]);
    let fg = gdi_call(memory, "SetTextColor", &[hdc, 0]);
    let bg = gdi_call(memory, "SetBkColor", &[hdc, 0xFF_FFFF]);
    gdi_call(memory, "BitBlt", &[hdc, x as u32, y as u32, cx as u32, cy as u32, memdc, 0, 0, 0x00E2_0746]);
    gdi_call(memory, "SetTextColor", &[hdc, fg]);
    gdi_call(memory, "SetBkColor", &[hdc, bg]);
    gdi_call(memory, "SelectObject", &[hdc, saved_brush]);
    gdi_call(memory, "SelectObject", &[memdc, old_bitmap]);
    gdi_call(memory, "DeleteObject", &[bitmap]);
    gdi_call(memory, "DeleteObject", &[gray]);
    gdi_call(memory, "DeleteObject", &[pattern]);
    gdi_call(memory, "DeleteDC", &[memdc]);
    result
}
