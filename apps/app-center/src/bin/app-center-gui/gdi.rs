//! Small wrappers over classic GDI: solid fills, rounded rectangles,
//! ellipses and TextOutW in a handful of fonts. Text is measured with
//! GetTextExtentPoint32W; wrapping and ellipsis are done by
//! `app_center::ui::format`, so DrawText's fancier flags are not needed.
//!
//! The painter takes everything in pixels at 96 DPI and draws it at the
//! screen's scale (#23, `app_center::ui::scale`): coordinates and sizes
//! multiplied, the fonts made at the scaled height, widths measured given
//! back at 96 DPI.

use app_center::ui::geom::Rect;
use app_center::ui::scale::Scale;
use app_center::ui::kept::Kept;
use app_center::ui::shape;
use app_center::ui::theme::{self, Font};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows_sys::Win32::Foundation::{RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AlphaBlend, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, Ellipse, FillRect, GetStockObject, GetTextExtentPoint32W,
    GetTextMetricsW, RoundRect, SelectObject, SetBkMode, SetTextColor, TextOutW, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLEARTYPE_QUALITY, DEFAULT_CHARSET,
    DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, NULL_BRUSH, NULL_PEN, PS_SOLID,
    TEXTMETRICW, TRANSPARENT,
};

/// The fonts of [`Font`], created once; and the brushes and smoothed discs
/// paints use, each made the first time (#1780: a GDI call costs tens of
/// microseconds in OTW, and a paint made and deleted a brush for each of
/// its fifty fills and a bitmap and a DC for each rounded corner).
pub struct Fonts {
    handles: HashMap<Font, HFONT>,
    /// The scale they are made for.
    pub scale: Scale,
    brushes: RefCell<Kept<u32, Brush>>,
    discs: RefCell<Kept<(i32, u32), Disc>>,
}

/// The most brushes and discs kept (the window uses a handful of each).
const KEPT: usize = 64;

/// A solid brush, deleted with it.
struct Brush(HBRUSH);

impl Drop for Brush {
    fn drop(&mut self) {
        // SAFETY: our brush, not selected into any DC (FillRect takes it).
        unsafe {
            DeleteObject(self.0);
        }
    }
}

impl Fonts {
    pub fn new(scale: Scale) -> Fonts {
        let face: Vec<u16> = theme::FONT_FACE
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let handles = Font::ALL
            .iter()
            .map(|&f| {
                let (height, weight) = f.spec();
                let height = scale.px(height);
                // SAFETY: plain GDI object creation; `face` is NUL-terminated.
                let h = unsafe {
                    CreateFontW(
                        -height,
                        0,
                        0,
                        0,
                        weight,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET as u32,
                        0,
                        0,
                        CLEARTYPE_QUALITY as u32,
                        0x20, // DEFAULT_PITCH | FF_SWISS
                        face.as_ptr(),
                    )
                };
                (f, h)
            })
            .collect();
        Fonts {
            handles,
            scale,
            brushes: RefCell::new(Kept::new(KEPT)),
            discs: RefCell::new(Kept::new(KEPT)),
        }
    }

    pub fn get(&self, f: Font) -> HFONT {
        self.handles.get(&f).copied().unwrap_or(0)
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for h in self.handles.values() {
            // SAFETY: the fonts were created by us and are not selected
            // into any DC any more.
            unsafe {
                DeleteObject(*h);
            }
        }
    }
}

/// A smoothed disc in one colour (`shape::disc_coverage`), a premultiplied
/// 32-bit DIB selected into a memory DC, for AlphaBlend.
struct Disc {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}

impl Disc {
    fn new(target: HDC, diameter: i32, color: u32) -> Option<Disc> {
        if diameter <= 0 {
            return None;
        }
        // SAFETY: a memory DC and a DIB section of diameter x diameter
        // 32-bit pixels, written within its size, kept and freed by Disc.
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc == 0 {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = diameter;
            info.bmiHeader.biHeight = -diameter;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
            if bitmap == 0 || bits.is_null() {
                if bitmap != 0 {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let count = (diameter * diameter) as usize;
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, count);
            for (p, a) in pixels.iter_mut().zip(shape::disc_coverage(diameter)) {
                *p = shape::premultiplied(color, a);
            }
            let old = SelectObject(dc, bitmap);
            Some(Disc { dc, bitmap, old })
        }
    }

    /// The `size` x `size` part of the disc from (`sx`, `sy`) blended
    /// onto `target` at (`x`, `y`).
    fn blend(&self, target: HDC, x: i32, y: i32, sx: i32, sy: i32, size: i32) {
        let how = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: both DCs are valid; the source part lies in the disc.
        unsafe {
            AlphaBlend(target, x, y, size, size, self.dc, sx, sy, size, size, how);
        }
    }
}

impl Drop for Disc {
    fn drop(&mut self) {
        // SAFETY: undoes what Disc::new did.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn rect(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Draws on one DC. Fonts are selected as needed and the DC's original
/// font is put back when the painter is dropped.
pub struct Painter<'a> {
    pub dc: HDC,
    fonts: &'a Fonts,
    original_font: HGDIOBJ,
    heights: RefCell<HashMap<Font, i32>>,
    scale: Scale,
    /// The font selected into the DC and its text colour now: not set
    /// again for each piece of text.
    selected: Cell<Option<Font>>,
    text_color: Cell<Option<u32>>,
}

impl<'a> Painter<'a> {
    pub fn new(dc: HDC, fonts: &'a Fonts) -> Painter<'a> {
        // SAFETY: dc is a valid DC for the painter's lifetime.
        let original_font = unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, fonts.get(Font::Body))
        };
        Painter {
            dc,
            fonts,
            original_font,
            heights: RefCell::new(HashMap::new()),
            scale: fonts.scale,
            selected: Cell::new(Some(Font::Body)),
            text_color: Cell::new(None),
        }
    }

    fn select(&self, f: Font) {
        if self.selected.get() == Some(f) {
            return;
        }
        // SAFETY: selecting our own font into our DC.
        unsafe {
            SelectObject(self.dc, self.fonts.get(f));
        }
        self.selected.set(Some(f));
    }

    pub fn fill(&self, r: Rect, color: u32) {
        self.fill_px(self.scale.rect(r), color);
    }

    /// `r` (screen pixels) filled.
    fn fill_px(&self, r: Rect, color: u32) {
        if r.is_empty() {
            return;
        }
        let mut brushes = self.fonts.brushes.borrow_mut();
        // SAFETY: a solid brush, kept (`Fonts::brushes`) and deleted with it.
        let made = || {
            Some(unsafe { CreateSolidBrush(color) })
                .filter(|&b| b != 0)
                .map(Brush)
        };
        if let Some(brush) = brushes.get_or_make(color, made) {
            // SAFETY: our DC and brush.
            unsafe {
                FillRect(self.dc, &rect(r), brush.0);
            }
        }
    }

    /// The smoothed disc of `diameter` in `color`, made the first time.
    fn with_disc(&self, diameter: i32, color: u32, draw: impl FnOnce(&Disc)) -> bool {
        let mut discs = self.fonts.discs.borrow_mut();
        match discs.get_or_make((diameter, color), || Disc::new(self.dc, diameter, color)) {
            Some(disc) => {
                draw(disc);
                true
            }
            None => false,
        }
    }

    /// A filled rounded rectangle, optionally with a 1-pixel border, its
    /// corners smoothed (#1756): the border's shape, then the fill's a
    /// pixel inside it.
    pub fn round_rect(&self, r: Rect, radius: i32, fill: u32, border: Option<u32>) {
        if r.is_empty() {
            return;
        }
        let (r, radius, b) = (self.scale.rect(r), self.scale.px(radius), self.scale.line(1));
        let drawn = match border {
            Some(c) => {
                self.smooth_round_rect(r, radius, c)
                    && self.smooth_round_rect(
                        Rect::new(r.left + b, r.top + b, r.right - b, r.bottom - b),
                        radius - b,
                        fill,
                    )
            }
            None => self.smooth_round_rect(r, radius, fill),
        };
        if !drawn {
            self.hard_round_rect(r, radius, fill, border.map(|c| (c, b)));
        }
    }

    /// `r` filled in `color` with corners of `radius`: the straight parts
    /// by FillRect, the corners the quarters of a smoothed disc. False:
    /// the disc could not be made.
    fn smooth_round_rect(&self, r: Rect, radius: i32, color: u32) -> bool {
        if r.is_empty() {
            return true;
        }
        let rad = radius.min(r.width() / 2).min(r.height() / 2);
        if rad <= 0 {
            self.fill_px(r, color);
            return true;
        }
        self.with_disc(rad * 2, color, |disc| {
            let middle = Rect::new(r.left, r.top + rad, r.right, r.bottom - rad);
            let top = Rect::new(r.left + rad, r.top, r.right - rad, r.top + rad);
            let bottom = Rect::new(r.left + rad, r.bottom - rad, r.right - rad, r.bottom);
            self.fill_px(middle, color);
            self.fill_px(top, color);
            self.fill_px(bottom, color);
            disc.blend(self.dc, r.left, r.top, 0, 0, rad);
            disc.blend(self.dc, r.right - rad, r.top, rad, 0, rad);
            disc.blend(self.dc, r.left, r.bottom - rad, 0, rad, rad);
            disc.blend(self.dc, r.right - rad, r.bottom - rad, rad, rad, rad);
        })
    }

    /// GDI's own RoundRect, stair-stepped corners and all (screen pixels;
    /// the border's colour and width).
    fn hard_round_rect(&self, r: Rect, radius: i32, fill: u32, border: Option<(u32, i32)>) {
        // SAFETY: pen and brush are created, selected, restored and deleted
        // here.
        unsafe {
            let brush = CreateSolidBrush(fill);
            let pen = match border {
                Some((c, width)) => CreatePen(PS_SOLID, width, c),
                None => 0,
            };
            let old_brush = SelectObject(self.dc, brush);
            let old_pen = SelectObject(
                self.dc,
                if pen != 0 {
                    pen
                } else {
                    GetStockObject(NULL_PEN)
                },
            );
            // With NULL_PEN, GDI leaves the right/bottom edge unpainted.
            let extra = if pen == 0 { 1 } else { 0 };
            RoundRect(
                self.dc,
                r.left,
                r.top,
                r.right + extra,
                r.bottom + extra,
                radius * 2,
                radius * 2,
            );
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            DeleteObject(brush);
            if pen != 0 {
                DeleteObject(pen);
            }
        }
    }

    pub fn ellipse(&self, r: Rect, fill: u32) {
        let r = self.scale.rect(r);
        // A round dot: the smoothed disc (#1756).
        if r.width() == r.height()
            && r.width() > 0
            && self.with_disc(r.width(), fill, |disc| {
                disc.blend(self.dc, r.left, r.top, 0, 0, r.width())
            })
        {
            return;
        }
        // SAFETY: as in round_rect.
        unsafe {
            let brush = CreateSolidBrush(fill);
            let old_brush = SelectObject(self.dc, brush);
            let old_pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            Ellipse(self.dc, r.left, r.top, r.right + 1, r.bottom + 1);
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            DeleteObject(brush);
        }
    }

    /// A rectangle's outline, `width` pixels thick, drawn inside `r`: the
    /// keyboard focus ring.
    pub fn outline(&self, r: Rect, width: i32, color: u32) {
        let (r, width) = (self.scale.rect(r), self.scale.line(width));
        self.fill_px(Rect::new(r.left, r.top, r.right, r.top + width), color);
        self.fill_px(
            Rect::new(r.left, r.bottom - width, r.right, r.bottom),
            color,
        );
        self.fill_px(Rect::new(r.left, r.top, r.left + width, r.bottom), color);
        self.fill_px(Rect::new(r.right - width, r.top, r.right, r.bottom), color);
    }

    /// Draws an icon `size` pixels square at (`x`, `y`).
    pub fn icon(&self, x: i32, y: i32, size: i32, icon: isize) {
        let (x, y, size) = (self.scale.px(x), self.scale.px(y), self.scale.px(size));
        // SAFETY: a valid icon handle drawn into our DC.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::DrawIconEx(
                self.dc,
                x,
                y,
                icon,
                size,
                size,
                0,
                0,
                windows_sys::Win32::UI::WindowsAndMessaging::DI_NORMAL,
            );
        }
    }

    /// An unfilled ellipse outline `width` pixels thick.
    pub fn ring(&self, r: Rect, width: i32, color: u32) {
        let (r, width) = (self.scale.rect(r), self.scale.line(width));
        // SAFETY: as in round_rect.
        unsafe {
            let pen = CreatePen(PS_SOLID, width, color);
            let old_pen = SelectObject(self.dc, pen);
            let old_brush = SelectObject(self.dc, GetStockObject(NULL_BRUSH));
            Ellipse(self.dc, r.left, r.top, r.right, r.bottom);
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            DeleteObject(pen);
        }
    }

    pub fn text_width(&self, text: &str, f: Font) -> i32 {
        if text.is_empty() {
            return 0;
        }
        self.select(f);
        let w = utf16(text);
        let mut size = SIZE { cx: 0, cy: 0 };
        // SAFETY: `w` and `size` are valid for the call.
        unsafe {
            GetTextExtentPoint32W(self.dc, w.as_ptr(), w.len() as i32, &mut size);
        }
        self.scale.logical(size.cx)
    }

    /// The height of a line of text in `f`.
    pub fn line_height(&self, f: Font) -> i32 {
        if let Some(h) = self.heights.borrow().get(&f) {
            return *h;
        }
        self.select(f);
        // SAFETY: TEXTMETRICW is plain data, filled in by GDI.
        let h = unsafe {
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            if GetTextMetricsW(self.dc, &mut tm) != 0 && tm.tmHeight > 0 {
                self.scale.logical(tm.tmHeight)
            } else {
                f.spec().0 + f.spec().0 / 3
            }
        };
        self.heights.borrow_mut().insert(f, h);
        h
    }

    pub fn text(&self, x: i32, y: i32, text: &str, f: Font, color: u32) {
        if text.is_empty() {
            return;
        }
        self.select(f);
        let w = utf16(text);
        // SAFETY: `w` is valid for the call.
        unsafe {
            if self.text_color.get() != Some(color) {
                SetTextColor(self.dc, color);
                self.text_color.set(Some(color));
            }
            TextOutW(self.dc, self.scale.px(x), self.scale.px(y), w.as_ptr(), w.len() as i32);
        }
    }

    /// One line in `r`, vertically centred, cut with "..." if too wide.
    pub fn text_in(&self, r: Rect, text: &str, f: Font, color: u32, align: Align) {
        let fitted = app_center::ui::format::ellipsize(text, r.width(), |s| self.text_width(s, f));
        let w = self.text_width(&fitted, f);
        let x = match align {
            Align::Left => r.left,
            Align::Center => r.left + (r.width() - w) / 2,
            Align::Right => r.right - w,
        };
        let y = r.top + (r.height() - self.line_height(f)) / 2;
        self.text(x, y, &fitted, f, color);
    }

    pub fn lines(&self, x: i32, y: i32, lines: &[String], f: Font, color: u32) -> i32 {
        let lh = self.line_height(f);
        for (i, line) in lines.iter().enumerate() {
            self.text(x, y + i as i32 * lh, line, f, color);
        }
        lh * lines.len() as i32
    }
}

impl Drop for Painter<'_> {
    fn drop(&mut self) {
        // SAFETY: restores the DC's original font.
        unsafe {
            SelectObject(self.dc, self.original_font);
        }
    }
}
