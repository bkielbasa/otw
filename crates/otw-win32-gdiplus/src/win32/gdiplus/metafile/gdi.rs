//! Playing GDI records: the device context's objects and state, shapes, text, regions and bitmaps through raster operations.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── GDI records ──────────────────────────────────────────────────────────

/// A GDI brush as the records make it: some take their colours from the
/// DC when they are drawn with.
#[derive(Clone)]
enum GdiBrush {
    Plain(Brush),
    /// A hatch (HS_*) in a colour, on the background colour when the
    /// background mode is OPAQUE.
    Hatch { style: u32, fore: u32 },
    /// A monochrome pattern (CREATEMONOBRUSH): 0 bits are the text
    /// colour, 1 bits the background colour.
    Mono(Mono),
    /// A colour pattern (CREATEDIBPATTERNBRUSHPT), tiled from the
    /// metafile's device origin.
    Pattern(Bitmap),
}

/// A pen and what it paints with.
#[derive(Clone)]
struct GdiPen {
    pen: Pen,
    brush: GdiBrush,
}

impl GdiPen {
    fn of(pen: Option<Pen>) -> Option<GdiPen> {
        pen.map(|pen| GdiPen { brush: GdiBrush::Plain(pen.brush.clone()), pen })
    }
}

/// A 1-bit-a-pixel bitmap, top row first.
#[derive(Clone)]
struct Mono {
    width: u32,
    height: u32,
    bits: Vec<bool>,
}

impl Mono {
    /// The bit at (x, y); 0 outside.
    fn get(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height && self.bits[(y as u32 * self.width + x as u32) as usize]
    }
}

#[derive(Clone)]
enum GdiObj {
    Pen(Option<GdiPen>),
    Brush(Option<GdiBrush>),
    Font(LogFont),
}

#[derive(Clone)]
struct DcState {
    pen: Option<GdiPen>,
    brush: Option<GdiBrush>,
    font: Option<LogFont>,
    text_color: u32,
    bk_color: u32,
    /// TRANSPARENT (1) or OPAQUE (2).
    bk_mode: u32,
    text_align: u32,
    /// SetStretchBltMode: BLACKONWHITE (1), WHITEONBLACK (2),
    /// COLORONCOLOR (3) pick source pixels; HALFTONE (4) averages them.
    stretch_mode: u32,
    /// SetROP2: how pens and brushes mix with what is there (R2_*).
    rop2: u32,
    /// SetArcDirection: AD_CLOCKWISE rather than AD_COUNTERCLOCKWISE.
    arc_clockwise: bool,
    /// SetMiterLimit.
    miter_limit: f32,
    world: Matrix,
    window: (Pt, Pt),
    viewport: (Pt, Pt),
    map_mode: u32,
    winding: bool,
    position: Pt,
}

pub(super) struct Gdi {
    objects: Vec<Option<GdiObj>>,
    dc: DcState,
    /// SaveDC's states, with the clip.
    saved: Vec<(DcState, Region)>,
    path: Option<Path>,
}

/// A font record's LOGFONTW as a LogFont.
pub(crate) fn logfont_of(lf: &[u8]) -> LogFont {
    let face: Vec<u16> = (0..32).map(|i| u16_at(lf, 28 + 2 * i)).take_while(|&c| c != 0).collect();
    let byte = |i: usize| lf.get(i).copied().unwrap_or(0);
    LogFont {
        height: i32_at(lf, 0),
        width: i32_at(lf, 4),
        escapement: i32_at(lf, 8),
        weight: i32_at(lf, 16),
        italic: byte(20) != 0,
        underline: byte(21) != 0,
        strike: byte(22) != 0,
        charset: byte(23),
        quality: byte(26),
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        pitch: byte(27),
        face: String::from_utf16_lossy(&face).into_bytes(),
    }
}

/// A record's DIB (its BITMAPINFO and bits) as a bitmap, top row first.
fn dib_image(d: &emf::Dib) -> Option<Bitmap> {
    let mut file = b"BM".to_vec();
    file.extend_from_slice(&((14 + d.bmi.len() + d.bits.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&((14 + d.bmi.len()) as u32).to_le_bytes());
    file.extend_from_slice(&d.bmi);
    file.extend_from_slice(&d.bits);
    image::decode(&file)
}

/// A 1-bit-a-pixel DIB's bits, whatever its palette says: masks and
/// monochrome patterns are bits, not colours.
fn mono_of(d: &emf::Dib) -> Option<Mono> {
    if d.bpp() != 1 {
        return None;
    }
    let (w, h) = (d.width(), d.height());
    if w <= 0 || h == 0 || w > 1 << 14 || h.unsigned_abs() > 1 << 14 {
        return None;
    }
    let (width, height) = (w as usize, h.unsigned_abs() as usize);
    let stride = width.div_ceil(32) * 4;
    let bits = d.bits.get(..stride * height)?;
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        // Bottom-up unless the height is negative.
        let line = if h > 0 { height - 1 - row } else { row };
        out.extend((0..width).map(|x| bits[line * stride + x / 8] & (0x80 >> (x % 8)) != 0));
    }
    Some(Mono { width: width as u32, height: height as u32, bits: out })
}

/// A record's RGNDATA as a region.
fn rgn_of(data: &emf::RgnData) -> Region {
    let mut rgn = Region::Empty;
    for r in data.rects.iter().take(1 << 16) {
        let [l, t, rr, b] = r.map(|v| v as f32);
        rgn = rgn.combine(region::UNION, Region::Rect(RectF::new(l, t, rr - l, b - t))).unwrap_or(Region::Empty);
    }
    rgn
}

/// FrameRgn's frame: the part of `rgn` within (`w`, `h`) of its edge,
/// what is left of it taken away from itself moved that far each way
/// (as Windows builds it).
fn frame_of(rgn: &Region, w: f32, h: f32) -> Region {
    let moved = |dx: f32, dy: f32| {
        let mut m = rgn.clone();
        m.transform(&Matrix::translate(dx, dy));
        m
    };
    let inner = [(w, 0.0), (0.0, -h), (0.0, h)].iter().fold(moved(-w, 0.0), |acc, &(dx, dy)| acc.combine(region::INTERSECT, moved(dx, dy)).unwrap_or(Region::Empty));
    rgn.clone().combine(region::EXCLUDE, inner).unwrap_or(Region::Empty)
}

/// RoundRect's outline: `rect` with corners of ellipses `ew` by `eh`.
fn round_rect(rect: RectF, ew: f32, eh: f32) -> Path {
    let (ew, eh) = (ew.abs().min(rect.w.abs()), eh.abs().min(rect.h.abs()));
    let mut p = Path::new(false);
    if ew <= 0.0 || eh <= 0.0 {
        p.add_rectangle(rect);
        return p;
    }
    p.new_figure = true;
    let (r, b) = (rect.right(), rect.bottom());
    p.add_arc(RectF::new(r - ew, rect.y, ew, eh), 270.0, 90.0);
    p.add_arc(RectF::new(r - ew, b - eh, ew, eh), 0.0, 90.0);
    p.add_arc(RectF::new(rect.x, b - eh, ew, eh), 90.0, 90.0);
    p.add_arc(RectF::new(rect.x, rect.y, ew, eh), 180.0, 90.0);
    p.close_figure();
    p
}

/// GDI's region operations as GDI+'s: RGN_AND, RGN_OR, RGN_XOR, RGN_DIFF,
/// RGN_COPY.
fn rgn_mode(mode: u32) -> u32 {
    match mode {
        1 => region::INTERSECT,
        2 => region::UNION,
        3 => region::XOR,
        4 => region::EXCLUDE,
        _ => region::REPLACE,
    }
}

fn gdi_pen(width: f32, color: u32, style: u32) -> Option<Pen> {
    if style & 0xF == 5 {
        return None;
    }
    let geometric = style & 0x0001_0000 != 0 || width > 1.0;
    let mut stroke = Stroke { width: width.max(0.0), miter_limit: 10.0, ..Stroke::default() };
    if geometric {
        // PS_ENDCAP_ROUND and PS_JOIN_ROUND unless the style says else.
        stroke.start_cap = match style & 0xF00 {
            0x100 => geom::CAP_SQUARE,
            0x200 => geom::CAP_FLAT,
            _ => geom::CAP_ROUND,
        };
        stroke.end_cap = stroke.start_cap;
        stroke.join = match style & 0xF000 {
            0x1000 => geom::JOIN_BEVEL,
            0x2000 => geom::JOIN_MITER,
            _ => geom::JOIN_ROUND,
        };
    }
    stroke.dash_style = match style & 0xF {
        1 => geom::DASH_DASH,
        2 => geom::DASH_DOT,
        3 => geom::DASH_DASH_DOT,
        4 => geom::DASH_DASH_DOT_DOT,
        _ => geom::DASH_SOLID,
    };
    Some(Pen { stroke, brush: Brush::Solid(colorref(color)), unit: UNIT_WORLD, transform: IDENTITY })
}

fn stock(index: u32) -> GdiObj {
    let grey = |v: u32| Some(GdiBrush::Plain(Brush::Solid(0xFF00_0000 | v * 0x1_0101)));
    match index {
        0 => GdiObj::Brush(grey(255)),
        1 => GdiObj::Brush(grey(192)),
        2 => GdiObj::Brush(grey(128)),
        3 => GdiObj::Brush(grey(64)),
        4 => GdiObj::Brush(grey(0)),
        5 => GdiObj::Brush(None),
        6 => GdiObj::Pen(GdiPen::of(gdi_pen(0.0, 0xFF_FFFF, 0))),
        7 => GdiObj::Pen(GdiPen::of(gdi_pen(0.0, 0, 0))),
        8 => GdiObj::Pen(None),
        _ => GdiObj::Brush(None),
    }
}

/// A canvas drawn on through a binary raster operation (SetROP2): each
/// pixel painted becomes the operation of its colour (the pen's or the
/// brush's, drawn as a copy) and what was there. Transparent pixels (a
/// hatch's background in TRANSPARENT mode) leave it.
struct Mix<'a> {
    inner: &'a mut dyn Canvas,
    mode: u32,
}

impl Canvas for Mix<'_> {
    fn bounds(&self) -> super::super::Bounds {
        self.inner.bounds()
    }

    fn get(&self, x: i32, y: i32) -> u32 {
        self.inner.get(x, y)
    }

    fn put(&mut self, x: i32, y: i32, argb: u32) {
        if argb >> 24 == 0 {
            return;
        }
        let d = self.inner.get(x, y);
        self.inner.put(x, y, 0xFF00_0000 | gfx::rop2(self.mode, argb & 0xFF_FFFF, d & 0xFF_FFFF));
    }

    fn visible(&self, x: i32, y: i32) -> bool {
        self.inner.visible(x, y)
    }
}

/// A brush's colour at a device pixel, as `paint_mask` samples it.
pub(super) fn sample(brush: &Brush, r: &Render, x: i32, y: i32) -> u32 {
    if matches!(brush, Brush::Hatch { .. }) {
        brush.sample(x - r.origin.0, y - r.origin.1, &r.to_world)
    } else {
        brush.sample(x, y, &r.to_world)
    }
}

impl Gdi {
    pub(super) fn new() -> Gdi {
        Gdi {
            objects: vec![None; 256],
            dc: DcState {
                pen: GdiPen::of(gdi_pen(0.0, 0, 0)),
                brush: Some(GdiBrush::Plain(Brush::Solid(0xFFFF_FFFF))),
                font: None,
                text_color: 0,
                bk_color: 0xFF_FFFF,
                bk_mode: 2,
                text_align: 0,
                stretch_mode: 1,
                rop2: gfx::R2_COPYPEN,
                arc_clockwise: false,
                miter_limit: 10.0,
                world: IDENTITY,
                window: ((0.0, 0.0), (1.0, 1.0)),
                viewport: ((0.0, 0.0), (1.0, 1.0)),
                map_mode: 1,
                winding: false,
                position: (0.0, 0.0),
            },
            saved: Vec::new(),
            path: None,
        }
    }

    /// World (logical) coordinates to the metafile's device pixels.
    fn to_device(&self) -> Matrix {
        let ((wx, wy), (we_x, we_y)) = self.dc.window;
        let ((vx, vy), (ve_x, ve_y)) = self.dc.viewport;
        let mapping = match self.dc.map_mode {
            7 | 8 if we_x != 0.0 && we_y != 0.0 => Matrix::translate(-wx, -wy).then(&Matrix::scale(ve_x / we_x, ve_y / we_y)).then(&Matrix::translate(vx, vy)),
            // LOMETRIC, HIMETRIC, LOENGLISH, HIENGLISH, TWIPS: y up.
            2..=6 => {
                let per_mm = 96.0 / 25.4;
                let f = match self.dc.map_mode {
                    2 => per_mm / 10.0,
                    3 => per_mm / 100.0,
                    4 => 96.0 / 100.0,
                    5 => 96.0 / 1000.0,
                    _ => 96.0 / 1440.0,
                };
                Matrix::translate(-wx, -wy).then(&Matrix::scale(f, -f)).then(&Matrix::translate(vx, vy))
            }
            _ => Matrix::translate(vx - wx, vy - wy),
        };
        self.dc.world.then(&mapping)
    }

    /// A GDI brush as GDI+ paints it now: hatches on the background
    /// colour when the mode is OPAQUE, monochrome patterns in the text and
    /// background colours, patterns tiled from the device origin.
    fn resolve(&self, brush: &GdiBrush) -> Brush {
        let pattern = |image: Bitmap| Brush::Texture { image, wrap: 0, transform: self.to_device().invert().unwrap_or(IDENTITY) };
        match brush {
            GdiBrush::Plain(b) => b.clone(),
            GdiBrush::Hatch { style, fore } => Brush::Hatch { style: *style, fore: *fore, back: if self.dc.bk_mode == 2 { colorref(self.dc.bk_color) } else { 0 } },
            GdiBrush::Mono(m) => {
                let (fore, back) = (colorref(self.dc.text_color), colorref(self.dc.bk_color));
                pattern(Bitmap::new(m.width, m.height, image::FORMAT_32BPP_ARGB, m.bits.iter().map(|&b| if b { back } else { fore }).collect()))
            }
            GdiBrush::Pattern(img) => pattern(img.clone()),
        }
    }

    fn brush(&self) -> Option<Brush> {
        self.dc.brush.as_ref().map(|b| self.resolve(b))
    }

    /// The selected pen, its brush resolved and the miter limit applied.
    fn pen(&self) -> Option<Pen> {
        let p = self.dc.pen.as_ref()?;
        let mut pen = p.pen.clone();
        pen.brush = self.resolve(&p.brush);
        pen.stroke.miter_limit = self.dc.miter_limit;
        Some(pen)
    }

    /// The brush object a record names (a stock one with the high bit).
    fn brush_object(&self, h: u32) -> Option<Brush> {
        let obj = if h & 0x8000_0000 != 0 { Some(stock(h & 0x7FFF_FFFF)) } else { self.objects.get(h as usize).cloned().flatten() };
        match obj {
            Some(GdiObj::Brush(Some(b))) => Some(self.resolve(&b)),
            _ => None,
        }
    }

    /// Draw with the DC's mix mode: R2_COPYPEN as GDI+ draws; R2_NOP not
    /// at all; any other mode aliased, each pixel through the operation.
    fn mixed(&self, player: &Player, canvas: &mut dyn Canvas, draw: impl FnOnce(&Render, &mut dyn Canvas)) {
        let mut r = player.render(&self.to_device());
        match self.dc.rop2 {
            gfx::R2_COPYPEN => draw(&r, canvas),
            11 => {}
            mode => {
                r.smooth = false;
                r.copy = true;
                draw(&r, &mut Mix { inner: canvas, mode });
            }
        }
    }

    /// Fill and outline a closed shape, or add it to the open path.
    fn shape(&mut self, player: &Player, canvas: &mut dyn Canvas, fill: Path, outline: Path) {
        if let Some(path) = &mut self.path {
            path.add_path(&outline, false);
            return;
        }
        let (brush, pen) = (self.brush(), self.pen());
        let winding = self.dc.winding;
        self.mixed(player, canvas, |r, canvas| {
            if let Some(b) = &brush {
                let mut fill = fill;
                fill.winding = winding;
                r.fill_path(canvas, &fill, b, r.smooth, None);
            }
            if let Some(p) = &pen {
                r.draw_path(canvas, &outline, p);
            }
        });
    }

    /// Fill a rectangle (logical units) with a colour, no outline.
    fn fill_rect(&self, player: &Player, canvas: &mut dyn Canvas, rect: RectF, color: u32) {
        let r = player.render(&self.to_device());
        let mut path = Path::new(false);
        path.add_rectangle(rect);
        r.fill_path(canvas, &path, &Brush::Solid(color), false, None);
    }

    /// Paint a region (logical units) with a brush, aliased, as GDI's
    /// region calls do.
    fn paint_region(&self, player: &Player, canvas: &mut dyn Canvas, rgn: &Region, brush: &Brush, mix: Option<u32>) {
        let mut r = player.render(&self.to_device());
        let paint = |r: &Render, canvas: &mut dyn Canvas| {
            let mut mask = rgn.mask(&r.raster, canvas.bounds());
            if mask.is_empty() {
                return;
            }
            if let Some(clip) = r.clip_mask(mask.bounds()) {
                mask = mask.clipped(&clip);
            }
            super::super::paint_mask(canvas, &mask, brush, &r.to_world, r.copy, r.origin);
        };
        match mix {
            None | Some(gfx::R2_COPYPEN) => paint(&r, canvas),
            Some(11) => {}
            Some(mode) => {
                r.copy = true;
                paint(&r, &mut Mix { inner: canvas, mode });
            }
        }
    }

    /// Draw a bitmap's `src` onto `dst` (logical units).
    fn blit(&self, player: &Player, canvas: &mut dyn Canvas, img: &Bitmap, dst: RectF, src: RectF) {
        let r = player.render(&self.to_device());
        let device = [(dst.x, dst.y), (dst.right(), dst.y), (dst.x, dst.bottom())].map(|p| r.device.apply(p));
        // GDI stretches by whole source pixels unless the DC is in
        // HALFTONE mode (then smoothed as GDI+ would).
        let interpolation = if self.dc.stretch_mode == 4 { 6 } else { 5 };
        super::super::draw_image(canvas, img, src, device, interpolation, None, Some(&r.clip), r.offset, false);
    }

    /// A raster operation over the parallelogram `dst` (logical units:
    /// top-left, top-right and bottom-left corners) that a `cols` by
    /// `rows` source area is stretched over, a whole source pixel to
    /// each device pixel: `op(source column, row, pattern, destination)`
    /// (colours 0xRRGGBB, the pattern the selected brush's there) gives
    /// the pixel its new colour, or None to leave it.
    fn raster_op(&self, player: &Player, canvas: &mut dyn Canvas, dst: [Pt; 3], cols: f32, rows: f32, op: impl Fn(i32, i32, u32, u32) -> Option<u32>) {
        let r = player.render(&self.to_device());
        let [p0, p1, p2] = dst.map(|p| r.device.apply(p));
        let to_dst = Matrix([p1.0 - p0.0, p1.1 - p0.1, p2.0 - p0.0, p2.1 - p0.1, p0.0, p0.1]);
        let Some(to_unit) = to_dst.invert() else { return };
        let p3 = (p1.0 + p2.0 - p0.0, p1.1 + p2.1 - p0.1);
        let bounds = super::super::raster::intersect(region::rect_bounds(RectF::bounding([p0, p1, p2, p3])), canvas.bounds());
        if bounds.2 <= bounds.0 || bounds.3 <= bounds.1 {
            return;
        }
        let clip = r.clip_mask(bounds);
        let brush = self.brush();
        for y in bounds.1..bounds.3 {
            for x in bounds.0..bounds.2 {
                let (u, v) = to_unit.apply((x as f32 + 0.5, y as f32 + 0.5));
                if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) || !canvas.visible(x, y) || clip.as_ref().is_some_and(|m| m.get(x, y) < 128) {
                    continue;
                }
                let p = brush.as_ref().map_or(0, |b| sample(b, &r, x, y)) & 0xFF_FFFF;
                let d = canvas.get(x, y);
                if let Some(c) = op((u * cols).floor() as i32, (v * rows).floor() as i32, p, d & 0xFF_FFFF) {
                    canvas.put(x, y, 0xFF00_0000 | c);
                }
            }
        }
    }

    /// The bitmap of a BitBlt-like record, its alpha dropped unless
    /// `alpha` says how to keep it (an AlphaBlend's BLENDFUNCTION).
    fn record_dib(dib: Option<&emf::Dib>, alpha: Option<u32>) -> Option<Bitmap> {
        let mut img = dib_image(dib?)?;
        match alpha {
            // AC_SRC_ALPHA: premultiplied; then the constant alpha.
            Some(blend) => {
                let constant = blend >> 16 & 0xFF;
                for p in &mut img.pixels {
                    let q = if blend >> 24 & 1 != 0 { image::unpremultiply(*p) } else { *p | 0xFF00_0000 };
                    *p = ((q >> 24) * constant / 255) << 24 | (q & 0xFF_FFFF);
                }
                img.format = image::FORMAT_32BPP_ARGB;
            }
            None => img.make_opaque(),
        }
        Some(img)
    }

    /// The mask of a MaskBlt or PlgBlt record, if it has one.
    fn record_mask(b: &emf::Blt) -> Option<Mono> {
        mono_of(&b.mask.as_ref()?.2)
    }

    /// A source pixel (0xRRGGBB) at (x, y), clamped to the bitmap.
    fn source(img: &Bitmap, x: i32, y: i32) -> u32 {
        if img.width == 0 || img.height == 0 {
            return 0;
        }
        let (x, y) = (x.clamp(0, img.width as i32 - 1) as u32, y.clamp(0, img.height as i32 - 1) as u32);
        img.pixels[(y * img.width + x) as usize] & 0xFF_FFFF
    }

    /// ExtTextOutW (or A): glyphs from the selected font along the
    /// baseline, advanced by the record's spacing (or the font's), aligned
    /// as the text alignment says, upright whatever way the mapping
    /// mode's y axis points.
    fn text_out(&mut self, player: &Player, canvas: &mut dyn Canvas, t: &emf::Text) {
        let reference = (t.reference.0 as f32, t.reference.1 as f32);
        let n = t.chars.len().min(8192);
        let options = t.options;
        let [l, tp, rr, b] = t.rect.map(|v| v as f32);
        let rect = RectF::new(l, tp, rr - l, b - tp);
        // ETO_OPAQUE: the rectangle in the background colour.
        if options & 2 != 0 {
            self.fill_rect(player, canvas, rect, colorref(self.dc.bk_color));
        }
        let units: Vec<u32> = t.chars.iter().take(n).map(|&c| c as u32).collect();
        let lf = self.dc.font.clone().unwrap_or(LogFont {
            height: -16,
            width: 0,
            escapement: 0,
            weight: 700,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
            pitch: 0,
            quality: 0,
            orientation: 0,
            out_precision: 0,
            clip_precision: 0,
            face: b"System".to_vec(),
        });
        let Some(base) = ttfont::Font::realize_in(fonts::db(), player.fonts, &lf) else { return };
        let (upem, ascent, descent, _) = text::design_metrics(&base.data);
        // A negative height is the em; a positive one the cell.
        let em = match lf.height {
            0 => 12.0,
            h if h < 0 => -h as f32,
            h => h as f32 * upem / (ascent + descent).max(1.0),
        };
        let scale = em / upem;
        let style = u32::from(lf.weight >= 600) | u32::from(lf.italic) << 1;
        let embolden = lf.weight >= 600 && base.face.weight < 600;
        let font = text::TextFont { base, lf: lf.clone(), em, style, embolden };
        // ETO_PDY: (dx, dy) pairs.
        let step = if options & 0x2000 != 0 { 2 } else { 1 };
        let mut glyphs = Vec::with_capacity(n);
        let mut x = 0.0;
        for (i, &u) in units.iter().enumerate() {
            // ETO_GLYPH_INDEX: glyphs, not characters.
            let glyph = if options & 0x10 != 0 { u as u16 } else { font.base.glyph(u) };
            glyphs.push(text::Placed { font: 0, glyph, x, y: 0.0 });
            x += match t.dx.get(step * i) {
                Some(&d) => d as f32,
                None => font.base.data.horizontal(glyph).0 as f32 * scale,
            };
        }
        let width = x;
        let align = self.dc.text_align;
        let origin = if align & 1 != 0 { self.dc.position } else { reference };
        // TA_CENTER, TA_RIGHT; TA_BASELINE, TA_BOTTOM, else the top.
        let shift_x = match align & 6 {
            6 => -width / 2.0,
            2 => -width,
            _ => 0.0,
        };
        let baseline = match align & 24 {
            24 => 0.0,
            8 => -descent * scale,
            _ => ascent * scale,
        };
        if align & 1 != 0 {
            self.dc.position.0 += if align & 6 == 2 { -width } else { width };
        }
        for g in &mut glyphs {
            g.x += shift_x;
            g.y = baseline;
        }
        let layout = text::Layout { fonts: vec![font.base.clone()], glyphs, ..Default::default() };
        let mut path = text::outline(&font, &layout);
        path.winding = true;
        // Text space: logical units along the x axis, y down at right
        // angles to it (upright), turned by the escapement.
        let m = self.to_device();
        let (ux, uy) = (m.apply_vector((1.0, 0.0)), m.apply_vector((0.0, 1.0)));
        let (lx, ly) = ((ux.0 * ux.0 + ux.1 * ux.1).sqrt().max(1e-6), (uy.0 * uy.0 + uy.1 * uy.1).sqrt());
        let o = m.apply(origin);
        let local = Matrix([ux.0, ux.1, -ux.1 / lx * ly, ux.0 / lx * ly, o.0, o.1]);
        let to_meta = Matrix::rotate(-(lf.escapement as f32) / 10.0).then(&local);
        let render = player.render(&to_meta);
        if self.dc.bk_mode == 2 {
            let mut cell = Path::new(false);
            cell.add_rectangle(RectF::new(shift_x, baseline - ascent * scale, width, (ascent + descent) * scale));
            render.fill_path(canvas, &cell, &Brush::Solid(colorref(self.dc.bk_color)), false, None);
        }
        // ETO_CLIPPED: within the rectangle.
        let clip = (options & 4 != 0).then(|| Region::Rect(rect).mask(&player.render(&m).raster, canvas.bounds()));
        render.fill_path(canvas, &path, &Brush::Solid(colorref(self.dc.text_color)), render.text_smooth, clip.as_ref());
    }

    fn line(&mut self, player: &Player, canvas: &mut dyn Canvas, path: Path) {
        if let Some(open) = &mut self.path {
            open.add_path(&path, true);
            return;
        }
        if let Some(p) = self.pen() {
            self.mixed(player, canvas, |r, canvas| r.draw_path(canvas, &path, &p));
        }
    }

    /// Arc, ArcTo, Chord and Pie's arc: the ellipse in `rect` from where
    /// the line from its centre to `start` meets it to where the line to
    /// `end` does, as (start angle, sweep) in degrees clockwise with y
    /// down. The DC's arc direction is the way round on the device: a
    /// mapping mode with y up turns it the other way in logical units.
    fn arc_angles(&self, rect: RectF, start: Pt, end: Pt) -> (f32, f32) {
        let c = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        let angle = |p: Pt| (p.1 - c.1).atan2(p.0 - c.0).to_degrees();
        let (a0, a1) = (angle(start), angle(end));
        let clockwise = self.dc.arc_clockwise != (self.to_device().determinant() < 0.0);
        let sweep = if clockwise { (a1 - a0).rem_euclid(360.0) } else { -(a0 - a1).rem_euclid(360.0) };
        // The same point both ends: the whole ellipse.
        let sweep = if sweep.abs() < 1e-3 { if clockwise { 360.0 } else { -360.0 } } else { sweep };
        (a0, sweep)
    }

    /// AngleArc's angles (counterclockwise on the device, from the x
    /// axis) as clockwise ones with y down.
    fn device_angles(&self, start: f32, sweep: f32) -> (f32, f32) {
        if self.to_device().determinant() < 0.0 {
            (start, sweep)
        } else {
            (-start, -sweep)
        }
    }

    /// The point a path's last figure ends at.
    fn end_of(path: &Path, or: Pt) -> Pt {
        path.points.last().copied().unwrap_or(or)
    }

    pub(super) fn play(&mut self, player: &mut Player, canvas: &mut dyn Canvas, all: &[(u32, &[u8])]) {
        use emf::emr::*;
        use emf::Record as R;
        let pts = |p: &[emf::Point]| -> Vec<Pt> { p.iter().take(1 << 16).map(|&(x, y)| (x as f32, y as f32)).collect() };
        let pt = |p: emf::Point| -> Pt { (p.0 as f32, p.1 as f32) };
        // A box's fill and outline rectangles.
        let boxes = |r: emf::Rect| {
            let [l, t, rr, b] = r.map(|v| v as f32);
            (RectF::new(l, t, rr - l, b - t), RectF::new(l, t, rr - l - 1.0, b - t - 1.0))
        };
        for &(_, bytes) in all {
            match R::parse(bytes) {
                R::Point { kind: SETWINDOWEXTEX, point } => self.dc.window.1 = pt(point),
                R::Point { kind: SETWINDOWORGEX, point } => self.dc.window.0 = pt(point),
                R::Point { kind: SETVIEWPORTEXTEX, point } => self.dc.viewport.1 = pt(point),
                R::Point { kind: SETVIEWPORTORGEX, point } => self.dc.viewport.0 = pt(point),
                R::Point { kind: MOVETOEX, point } => self.dc.position = pt(point),
                R::Value { kind: SETMAPMODE, value } => self.dc.map_mode = value,
                R::Value { kind: SETPOLYFILLMODE, value } => self.dc.winding = value == 2,
                R::Empty { kind: SAVEDC } => self.saved.push((self.dc.clone(), player.clip.clone())),
                R::Value { kind: RESTOREDC, value } => {
                    let back = value as i32;
                    let keep = if back < 0 { self.saved.len() as i32 + back } else { back - 1 };
                    if keep >= 0 && (keep as usize) < self.saved.len() {
                        (self.dc, player.clip) = self.saved[keep as usize].clone();
                        self.saved.truncate(keep as usize);
                    }
                }
                R::Value { kind: SETBKMODE, value } => self.dc.bk_mode = value,
                R::Value { kind: SETROP2, value } => self.dc.rop2 = value.clamp(1, 16),
                R::Value { kind: SETSTRETCHBLTMODE, value } => self.dc.stretch_mode = value,
                R::Value { kind: SETTEXTALIGN, value } => self.dc.text_align = value,
                R::Value { kind: SETTEXTCOLOR, value } => self.dc.text_color = value,
                R::Value { kind: SETBKCOLOR, value } => self.dc.bk_color = value,
                R::Value { kind: SETARCDIRECTION, value } => self.dc.arc_clockwise = value == 2,
                // SETMITERLIMIT: MS-EMF says an integer; Windows writes a
                // FLOAT.
                R::Value { kind: SETMITERLIMIT, value } => {
                    let f = f32::from_bits(value);
                    self.dc.miter_limit = if f.is_finite() && (1.0..1e6).contains(&f) { f } else { (value as f32).max(1.0) };
                }
                R::CreateFont { handle, logfont } => {
                    if let Some(slot) = self.objects.get_mut(handle as usize) {
                        *slot = Some(GdiObj::Font(logfont_of(&logfont)));
                    }
                }
                R::Text(t) => self.text_out(player, canvas, &t),
                // Clips: INTERSECTCLIPRECT, EXCLUDECLIPRECT (logical
                // units), EXTSELECTCLIPRGN (device units), SELECTCLIPPATH.
                R::Rect { kind: kind @ (EXCLUDECLIPRECT | INTERSECTCLIPRECT), rect } => {
                    let (fill, _) = boxes(rect);
                    player.set_clip(Region::Rect(fill), &self.to_device(), if kind == INTERSECTCLIPRECT { region::INTERSECT } else { region::EXCLUDE });
                }
                R::ClipRgn { mode, rgn } => match rgn {
                    None => {
                        if mode == 5 {
                            player.clip = player.base_clip.clone();
                        }
                    }
                    Some(rgn) => player.set_clip(rgn_of(&rgn), &IDENTITY, rgn_mode(mode)),
                },
                R::Value { kind: SELECTCLIPPATH, value } => {
                    if let Some(mut path) = self.path.take() {
                        path.close_all();
                        path.winding = self.dc.winding;
                        player.set_clip(Region::Path(path), &self.to_device(), rgn_mode(value));
                    }
                }
                // Regions (logical units): FILLRGN, FRAMERGN, INVERTRGN,
                // PAINTRGN.
                R::Region { kind: kind @ (FILLRGN | FRAMERGN), brush, stroke, rgn, .. } => {
                    let Some(brush) = self.brush_object(brush) else { continue };
                    let rgn = if kind == FILLRGN { rgn_of(&rgn) } else { frame_of(&rgn_of(&rgn), stroke.0 as f32, stroke.1 as f32) };
                    self.paint_region(player, canvas, &rgn, &brush, None);
                }
                R::Region { kind: INVERTRGN, rgn, .. } => self.paint_region(player, canvas, &rgn_of(&rgn), &Brush::Solid(0xFF00_0000), Some(6)),
                R::Region { kind: PAINTRGN, rgn, .. } => {
                    if let Some(brush) = self.brush() {
                        self.paint_region(player, canvas, &rgn_of(&rgn), &brush, Some(self.dc.rop2));
                    }
                }
                R::Blt(b) => self.play_blt(player, canvas, &b),
                // STRETCHDIBITS, SETDIBITSTODEVICE: source rows counted
                // from the bottom of a bottom-up DIB.
                R::DiBits(d) => {
                    let Some(img) = Gdi::record_dib(d.dib.as_ref(), None) else { continue };
                    let (sx, sy, sw, sh) = (d.src.0 as f32, d.src.1 as f32, d.src_size.0 as f32, d.src_size.1 as f32);
                    let bottom_up = d.dib.as_ref().is_some_and(|dib| dib.height() > 0);
                    let sy = if bottom_up { img.height as f32 - sy - sh } else { sy };
                    let (dw, dh) = (d.dst_size.0 as f32, d.dst_size.1 as f32);
                    self.blit(player, canvas, &img, RectF::new(d.dst.0 as f32, d.dst.1 as f32, dw, dh), RectF::new(sx, sy, sw, sh));
                }
                R::Transform { kind: SETWORLDTRANSFORM, xform, .. } => self.dc.world = Matrix(xform),
                R::Transform { xform, mode, .. } => {
                    let m = Matrix(xform);
                    self.dc.world = match mode {
                        1 => IDENTITY,
                        2 => m.then(&self.dc.world),
                        3 => self.dc.world.then(&m),
                        _ => m,
                    };
                }
                R::Value { kind: SELECTOBJECT, value: h } => {
                    let obj = if h & emf::STOCK != 0 { Some(stock(h & !emf::STOCK)) } else { self.objects.get(h as usize).cloned().flatten() };
                    match obj {
                        Some(GdiObj::Pen(p)) => self.dc.pen = p,
                        Some(GdiObj::Brush(b)) => self.dc.brush = b,
                        Some(GdiObj::Font(f)) => self.dc.font = Some(f),
                        None => {}
                    }
                }
                R::CreatePen { handle, style, width, color } => {
                    let pen = GdiPen::of(gdi_pen(width.0 as f32, color, style));
                    if let Some(slot) = self.objects.get_mut(handle as usize) {
                        *slot = Some(GdiObj::Pen(pen));
                    }
                }
                R::CreateBrush { handle, style, color, hatch } => {
                    let brush = match style {
                        0 => Some(GdiBrush::Plain(Brush::Solid(colorref(color)))),
                        2 => Some(GdiBrush::Hatch { style: hatch.min(5), fore: colorref(color) }),
                        _ => None,
                    };
                    if let Some(slot) = self.objects.get_mut(handle as usize) {
                        *slot = Some(GdiObj::Brush(brush));
                    }
                }
                R::Value { kind: DELETEOBJECT, value } => {
                    if let Some(slot) = self.objects.get_mut(value as usize) {
                        *slot = None;
                    }
                }
                R::PatternBrush { kind, handle, dib, .. } => {
                    let brush = match (kind, mono_of(&dib)) {
                        (CREATEMONOBRUSH, Some(m)) => Some(GdiBrush::Mono(m)),
                        _ => dib_image(&dib).map(|mut img| {
                            img.make_opaque();
                            GdiBrush::Pattern(img)
                        }),
                    };
                    if let Some(slot) = self.objects.get_mut(handle as usize) {
                        *slot = Some(GdiObj::Brush(brush));
                    }
                }
                R::ExtCreatePen { handle, style, width, brush_style, color, hatch, entries, dib } => {
                    let width = width as f32;
                    let mut pen = if brush_style == 1 { None } else { gdi_pen(width, color, style) };
                    if let Some(p) = &mut pen {
                        // PS_USERSTYLE: dashes and gaps in logical units.
                        if style & 0xF == 7 && !entries.is_empty() {
                            p.stroke.dash_style = geom::DASH_CUSTOM;
                            p.stroke.dashes = entries.iter().take(16).map(|&e| e.max(1) as f32 / width.max(1.0)).collect();
                        }
                    }
                    let brush = match (brush_style, &dib) {
                        (2, _) => GdiBrush::Hatch { style: hatch.min(5), fore: colorref(color) },
                        (3 | 5 | 6, Some(dib)) => match mono_of(dib).filter(|_| brush_style == 3) {
                            Some(m) => GdiBrush::Mono(m),
                            None => match dib_image(dib) {
                                Some(mut img) => {
                                    img.make_opaque();
                                    GdiBrush::Pattern(img)
                                }
                                None => GdiBrush::Plain(Brush::Solid(colorref(color))),
                            },
                        },
                        _ => GdiBrush::Plain(Brush::Solid(colorref(color))),
                    };
                    if let Some(slot) = self.objects.get_mut(handle as usize) {
                        *slot = Some(GdiObj::Pen(pen.map(|pen| GdiPen { pen, brush })));
                    }
                }
                R::Rect { kind: kind @ (ELLIPSE | RECTANGLE), rect } => {
                    let (fill_rect, outline_rect) = boxes(rect);
                    let (mut fill, mut outline) = (Path::new(false), Path::new(false));
                    if kind == RECTANGLE {
                        fill.add_rectangle(fill_rect);
                        outline.add_rectangle(outline_rect);
                    } else {
                        fill.add_ellipse(fill_rect);
                        outline.add_ellipse(outline_rect);
                    }
                    self.shape(player, canvas, fill, outline);
                }
                R::RoundRect { rect, corner } => {
                    let (fill_rect, outline_rect) = boxes(rect);
                    let (ew, eh) = (corner.0 as f32, corner.1 as f32);
                    self.shape(player, canvas, round_rect(fill_rect, ew, eh), round_rect(outline_rect, ew - 1.0, eh - 1.0));
                }
                R::Arc { kind, rect, start, end } => {
                    let (fill_rect, outline_rect) = boxes(rect);
                    let (a, sweep) = self.arc_angles(outline_rect, pt(start), pt(end));
                    let mut outline = Path::new(false);
                    match kind {
                        CHORD | PIE => {
                            let mut fill = Path::new(false);
                            if kind == PIE {
                                fill.add_pie(fill_rect, a, sweep);
                                outline.add_pie(outline_rect, a, sweep);
                            } else {
                                for (p, rc) in [(&mut fill, fill_rect), (&mut outline, outline_rect)] {
                                    p.new_figure = true;
                                    p.add_arc(rc, a, sweep);
                                    p.close_figure();
                                }
                            }
                            self.shape(player, canvas, fill, outline);
                        }
                        ARCTO => {
                            outline.add_lines(&[self.dc.position]);
                            outline.add_arc(outline_rect, a, sweep);
                            self.dc.position = Gdi::end_of(&outline, self.dc.position);
                            self.line(player, canvas, outline);
                        }
                        _ => {
                            outline.add_arc(outline_rect, a, sweep);
                            self.line(player, canvas, outline);
                        }
                    }
                }
                // ANGLEARC: a line from the current position, then the arc.
                R::AngleArc { center, radius, start, sweep } => {
                    let (cx, cy, radius) = (center.0 as f32, center.1 as f32, radius as f32);
                    let (a, sweep) = self.device_angles(start, sweep);
                    let mut path = Path::new(false);
                    path.add_lines(&[self.dc.position]);
                    path.add_arc(RectF::new(cx - radius, cy - radius, 2.0 * radius, 2.0 * radius), a, sweep.clamp(-360.0, 360.0));
                    self.dc.position = Gdi::end_of(&path, self.dc.position);
                    self.line(player, canvas, path);
                }
                // POLYDRAW: moves, lines and Béziers from the current
                // position, figures closed where a type says.
                R::PolyDraw { points, types, .. } => {
                    let pts = pts(&points);
                    let n = pts.len().min(types.len());
                    let mut path = Path::new(false);
                    // A figure starts at the point lines and curves go on
                    // from: a move only moves.
                    let mut at = self.dc.position;
                    let mut i = 0;
                    while i < n {
                        let t = types[i];
                        match t & !1 {
                            6 => {
                                path.new_figure = true;
                                at = pts[i];
                            }
                            4 if i + 2 < n => {
                                path.add_beziers(&[at, pts[i], pts[i + 1], pts[i + 2]]);
                                at = pts[i + 2];
                                i += 2;
                            }
                            _ => {
                                path.add_lines(&[at, pts[i]]);
                                at = pts[i];
                            }
                        }
                        if types[i] & 1 != 0 && t & !1 != 6 {
                            path.close_figure();
                        }
                        i += 1;
                    }
                    self.dc.position = at;
                    self.line(player, canvas, path);
                }
                R::Point { kind: LINETO, point } => {
                    let to = pt(point);
                    let mut path = Path::new(false);
                    path.add_lines(&[self.dc.position, to]);
                    self.dc.position = to;
                    self.line(player, canvas, path);
                }
                R::Poly { kind, points, .. } => {
                    let pts = pts(&points);
                    let Some(&last) = pts.last() else { continue };
                    let mut path = Path::new(false);
                    match emf::wide_kind(kind) {
                        POLYGON => {
                            path.add_polygon(&pts);
                            self.shape(player, canvas, path.clone(), path);
                        }
                        POLYBEZIER => {
                            path.add_beziers(&pts);
                            self.line(player, canvas, path);
                        }
                        POLYLINE => {
                            path.add_lines(&pts);
                            self.line(player, canvas, path);
                        }
                        POLYBEZIERTO => {
                            let mut all = vec![self.dc.position];
                            all.extend(&pts);
                            path.add_beziers(&all);
                            self.dc.position = last;
                            self.line(player, canvas, path);
                        }
                        _ => {
                            let mut all = vec![self.dc.position];
                            all.extend(&pts);
                            path.add_lines(&all);
                            self.dc.position = last;
                            self.line(player, canvas, path);
                        }
                    }
                }
                // PolyPolyline, PolyPolygon.
                R::PolyPoly { kind, counts, points, .. } => {
                    let polygon = emf::wide_kind(kind) == POLYPOLYGON;
                    let all = pts(&points);
                    let mut at = 0;
                    let mut path = Path::new(false);
                    for &n in counts.iter().take(4096) {
                        let Some(poly) = all.get(at..at + n as usize) else { break };
                        at += n as usize;
                        if polygon {
                            path.add_polygon(poly);
                        } else {
                            path.new_figure = true;
                            path.add_lines(poly);
                        }
                    }
                    if polygon {
                        self.shape(player, canvas, path.clone(), path);
                    } else {
                        self.line(player, canvas, path);
                    }
                }
                R::Empty { kind: BEGINPATH } => {
                    let mut p = Path::new(self.dc.winding);
                    p.new_figure = true;
                    self.path = Some(p);
                }
                R::Empty { kind: CLOSEFIGURE } => {
                    if let Some(p) = &mut self.path {
                        p.close_figure();
                    }
                }
                R::Rect { kind: kind @ (FILLPATH | STROKEANDFILLPATH | STROKEPATH), .. } => {
                    let Some(path) = self.path.take() else { continue };
                    let (brush, pen, winding) = (self.brush(), self.pen(), self.dc.winding);
                    self.mixed(player, canvas, |r, canvas| {
                        if kind != STROKEPATH {
                            if let Some(b) = &brush {
                                let mut fill = path.clone();
                                fill.close_all();
                                fill.winding = winding;
                                r.fill_path(canvas, &fill, b, r.smooth, None);
                            }
                        }
                        if kind != FILLPATH {
                            if let Some(p) = &pen {
                                r.draw_path(canvas, &path, p);
                            }
                        }
                    });
                }
                _ => {}
            }
        }
    }

    /// BITBLT, STRETCHBLT, ALPHABLEND, MASKBLT, PLGBLT, TRANSPARENTBLT.
    fn play_blt(&mut self, player: &mut Player, canvas: &mut dyn Canvas, b: &emf::Blt) {
        use emf::emr::*;
        let dst = RectF::new(b.dst[0] as f32, b.dst[1] as f32, b.dst[2] as f32, b.dst[3] as f32);
        let corners = [(dst.x, dst.y), (dst.right(), dst.y), (dst.x, dst.bottom())];
        let (sx, sy) = b.src;
        let (sw, sh) = (b.src_size.0 as f32, b.src_size.1 as f32);
        match b.kind {
            BITBLT | STRETCHBLT | ALPHABLEND => {
                let img = Gdi::record_dib(b.dib.as_ref(), (b.kind == ALPHABLEND).then_some(b.rop));
                let code = (b.rop >> 16) as u8;
                match img {
                    // A copy (or a blend): drawn as an image.
                    Some(img) if b.kind == ALPHABLEND || code == 0xCC => self.blit(player, canvas, &img, dst, RectF::new(sx as f32, sy as f32, sw, sh)),
                    // Anything else, pixel by pixel through the ROP.
                    img => {
                        if code == 0xAA || b.kind == ALPHABLEND {
                            return;
                        }
                        let (cols, rows) = if img.is_some() { (sw, sh) } else { (dst.w, dst.h) };
                        self.raster_op(player, canvas, corners, cols, rows, |c, row, p, d| Some(gfx::rop3(code, p, img.as_ref().map_or(0, |i| Gdi::source(i, sx + c, sy + row)), d)));
                    }
                }
            }
            // MASKBLT: the ROP4's foreground operation where the mask is
            // 1, its background one where it is 0.
            MASKBLT => {
                let (fore, back) = ((b.rop >> 16) as u8, (b.rop >> 24) as u8);
                let img = Gdi::record_dib(b.dib.as_ref(), None);
                let mask = Gdi::record_mask(b);
                let (mx, my) = b.mask.as_ref().map_or((0, 0), |m| m.0);
                self.raster_op(player, canvas, corners, dst.w, dst.h, |c, row, p, d| {
                    let code = if mask.as_ref().is_none_or(|m| m.get(mx + c, my + row)) { fore } else { back };
                    let s = img.as_ref().map_or(0, |i| Gdi::source(i, sx + c, sy + row));
                    (code != 0xAA).then(|| gfx::rop3(code, p, s, d))
                });
            }
            // PLGBLT: the source onto a parallelogram, where the mask (if
            // any) is 1.
            PLGBLT => {
                let Some(img) = Gdi::record_dib(b.dib.as_ref(), None) else { return };
                let corners = b.plg.map(|(x, y)| (x as f32, y as f32));
                let mask = Gdi::record_mask(b);
                let (mx, my) = b.mask.as_ref().map_or((0, 0), |m| m.0);
                self.raster_op(player, canvas, corners, sw, sh, |c, row, _, _| mask.as_ref().is_none_or(|m| m.get(mx + c, my + row)).then(|| Gdi::source(&img, sx + c, sy + row)));
            }
            // TRANSPARENTBLT: as STRETCHBLT, with the colour left out
            // where the ROP is.
            _ => {
                let Some(img) = Gdi::record_dib(b.dib.as_ref(), None) else { return };
                let key = colorref(b.rop) & 0xFF_FFFF;
                self.raster_op(player, canvas, corners, sw, sh, |c, row, _, _| Some(Gdi::source(&img, sx + c, sy + row)).filter(|&s| s != key));
            }
        }
    }
}
