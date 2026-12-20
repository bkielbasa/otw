//! Playing EMF+ records: the objects a file defines and each drawing record through the GDI+ renderer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[derive(Clone, Debug)]
pub(super) enum Obj {
    Brush(Brush),
    Pen(Pen),
    Path(Path),
    Region(Region),
    Image(Bitmap),
    Font(FontObj),
    Format(StringFormat),
}

pub(super) struct Player<'a> {
    pub(super) base: Render,
    /// The base's clip and the destination: what a reset clip is.
    pub(super) base_clip: Region,
    /// The part of the metafile played, in its pixels.
    pub(super) frame: RectF,
    /// Metafile device pixels to the base's world coordinates.
    pub(super) map: Matrix,
    pub(super) smooth: bool,
    pub(super) clip: Region,
    pub(super) world: Matrix,
    pub(super) page: Matrix,
    pub(super) saved: Vec<(u32, Matrix, Matrix, Region, bool)>,
    pub(super) objects: Vec<Option<Obj>>,
    pub(super) pending: Option<(usize, usize, u32, Vec<u8>)>,
    pub(super) dpi: f32,
    /// The fonts the process added.
    pub(super) fonts: &'a ttfont::State,
}

impl Player<'_> {
    /// The renderer for a record: `to_meta` takes its coordinates to the
    /// metafile's pixels.
    pub(super) fn render(&self, to_meta: &Matrix) -> Render {
        let device = to_meta.then(&self.map).then(&self.base.device);
        let d = self.base.offset;
        let raster = device.then(&Matrix::translate(d, d));
        let mut r = self.base.clone();
        r.raster = raster;
        r.to_world = raster.invert().unwrap_or(IDENTITY);
        r.device = device;
        r.smooth = self.smooth;
        r.clip = self.clip.clone();
        r.page_factor = to_meta.scale_factor().max(1e-6);
        r
    }

    fn plus_render(&self) -> Render {
        self.render(&self.world.then(&self.page))
    }

    pub(super) fn set_clip(&mut self, mut region: Region, to_meta: &Matrix, mode: u32) {
        region.transform(&to_meta.then(&self.map).then(&self.base.device));
        let combined = if mode == region::REPLACE { Some(region) } else { self.clip.clone().combine(mode, region) };
        if let Some(c) = combined {
            self.clip = self.base_clip.clone().combine(region::INTERSECT, c).unwrap_or(Region::Empty);
        }
    }

    fn brush(&self, flags: u16, id: u32) -> Option<Brush> {
        if flags & 0x8000 != 0 {
            return Some(Brush::Solid(id));
        }
        match self.objects.get(id as usize)? {
            Some(Obj::Brush(b)) => Some(b.clone()),
            _ => None,
        }
    }

    fn pen(&self, id: u32) -> Option<Pen> {
        match self.objects.get(id as usize)? {
            Some(Obj::Pen(p)) => Some(p.clone()),
            _ => None,
        }
    }

    fn path(&self, id: u32) -> Option<Path> {
        match self.objects.get(id as usize)? {
            Some(Obj::Path(p)) => Some(p.clone()),
            _ => None,
        }
    }

    fn region(&self, id: u32) -> Option<Region> {
        match self.objects.get(id as usize)? {
            Some(Obj::Region(r)) => Some(r.clone()),
            _ => None,
        }
    }

    /// A font object at the em it has in world units under the page
    /// transform.
    fn text_font(&self, id: u32) -> Option<text::TextFont> {
        let Some(Some(Obj::Font(font))) = self.objects.get(id as usize) else { return None };
        let page = self.page.scale_factor().max(1e-6);
        let em = if font.unit == UNIT_WORLD { font.size } else { font.size * unit_at(font.unit, self.dpi) / page };
        text::realize(self.fonts, &font.family, font.style, em)
    }

    /// Fill glyph outlines (world units), within `clip` (world units) when
    /// there is one.
    fn fill_text(&self, canvas: &mut dyn Canvas, path: &Path, brush: &Brush, clip: Option<RectF>) {
        let r = self.plus_render();
        let extra = clip.map(|rc| Region::Rect(rc).mask(&r.raster, canvas.bounds()));
        r.fill_path(canvas, path, brush, r.text_smooth, extra.as_ref());
    }

    fn fill(&self, canvas: &mut dyn Canvas, path: &Path, brush: &Brush) {
        let r = self.plus_render();
        r.fill_path(canvas, path, brush, r.smooth, None);
    }

    fn draw(&self, canvas: &mut dyn Canvas, path: &Path, pen: &Pen) {
        let r = self.plus_render();
        r.draw_path(canvas, path, pen);
    }

    pub(super) fn plus(&mut self, canvas: &mut dyn Canvas, kind: u16, flags: u16, data: &[u8]) {
        let low = (flags & 0xFF) as u32;
        let compressed = flags & 0x4000 != 0;
        let rects = |data: &[u8], at: usize, count: usize| -> Vec<RectF> {
            (0..count.min(1 << 16))
                .map(|i| {
                    if compressed {
                        let a = at + 8 * i;
                        RectF::new(u16_at(data, a) as i16 as f32, u16_at(data, a + 2) as i16 as f32, u16_at(data, a + 4) as i16 as f32, u16_at(data, a + 6) as i16 as f32)
                    } else {
                        let a = at + 16 * i;
                        RectF::new(f32_at(data, a), f32_at(data, a + 4), f32_at(data, a + 8), f32_at(data, a + 12))
                    }
                })
                .collect()
        };
        let points = |data: &[u8], at: usize, count: usize| -> Vec<Pt> {
            (0..count.min(1 << 16))
                .map(|i| if compressed { (u16_at(data, at + 4 * i) as i16 as f32, u16_at(data, at + 4 * i + 2) as i16 as f32) } else { (f32_at(data, at + 8 * i), f32_at(data, at + 8 * i + 4)) })
                .collect()
        };
        match kind {
            // Object: an id in the low byte, a type above it; the
            // continuation flag splits big ones over records.
            0x4008 => {
                let (id, object) = ((flags & 0xFF) as usize, (flags >> 8 & 0x7F) as u32);
                if flags & 0x8000 != 0 {
                    let total = u32_at(data, 0) as usize;
                    let piece = data.get(4..).unwrap_or_default();
                    match &mut self.pending {
                        Some((pid, ptotal, _, bytes)) if *pid == id && *ptotal == total => bytes.extend_from_slice(piece),
                        _ => self.pending = Some((id, total, object, piece.to_vec())),
                    }
                    return;
                }
                let bytes = match self.pending.take() {
                    Some((pid, _, pobject, mut bytes)) if pid == id && pobject == object => {
                        bytes.extend_from_slice(data);
                        bytes
                    }
                    _ => data.to_vec(),
                };
                let parsed = match object {
                    1 => parse_brush(&bytes).map(Obj::Brush),
                    2 => parse_pen(&bytes).map(Obj::Pen),
                    3 => parse_path(&bytes).map(Obj::Path),
                    4 => parse_region(&bytes).map(Obj::Region),
                    5 => parse_image(&bytes).map(Obj::Image),
                    6 => parse_font(&bytes).map(Obj::Font),
                    7 => Some(Obj::Format(parse_format(&bytes))),
                    _ => None,
                };
                if let Some(slot) = self.objects.get_mut(id) {
                    *slot = parsed;
                }
            }
            0x4009 => {
                // Clear: the whole frame, alpha too.
                let mut r = self.render(&IDENTITY);
                r.copy = true;
                let mut path = Path::new(false);
                path.add_rectangle(self.frame);
                r.fill_path(canvas, &path, &Brush::Solid(u32_at(data, 0)), false, None);
            }
            0x400A | 0x400B => {
                let (id, count) = (u32_at(data, 0), u32_at(data, 4) as usize);
                let (start, count) = if kind == 0x400A { (8, count) } else { (4, u32_at(data, 0) as usize) };
                let mut path = Path::new(false);
                for r in rects(data, start, count) {
                    path.add_rectangle(r);
                }
                if kind == 0x400A {
                    if let Some(b) = self.brush(flags, id) {
                        self.fill(canvas, &path, &b);
                    }
                } else if let Some(p) = self.pen(low) {
                    self.draw(canvas, &path, &p);
                }
            }
            0x400C => {
                let count = u32_at(data, 4) as usize;
                let mut path = Path::new(false);
                path.add_polygon(&points(data, 8, count));
                if let Some(b) = self.brush(flags, u32_at(data, 0)) {
                    self.fill(canvas, &path, &b);
                }
            }
            0x400D | 0x4019 => {
                let count = u32_at(data, 0) as usize;
                let pts = points(data, 4, count);
                let mut path = Path::new(false);
                if kind == 0x4019 {
                    path.add_beziers(&pts);
                } else {
                    path.add_lines(&pts);
                    if flags & 0x2000 != 0 {
                        path.close_figure();
                    }
                }
                if let Some(p) = self.pen(low) {
                    self.draw(canvas, &path, &p);
                }
            }
            0x400E | 0x400F => {
                let (fill, at) = (kind == 0x400E, if kind == 0x400E { 4 } else { 0 });
                let mut path = Path::new(false);
                if let Some(&r) = rects(data, at, 1).first() {
                    path.add_ellipse(r);
                }
                if fill {
                    if let Some(b) = self.brush(flags, u32_at(data, 0)) {
                        self.fill(canvas, &path, &b);
                    }
                } else if let Some(p) = self.pen(low) {
                    self.draw(canvas, &path, &p);
                }
            }
            0x4010..=0x4012 => {
                let at = if kind == 0x4010 { 4 } else { 0 };
                let (start, sweep) = (f32_at(data, at), f32_at(data, at + 4));
                let Some(&r) = rects(data, at + 8, 1).first() else { return };
                let mut path = Path::new(false);
                if kind == 0x4012 {
                    path.add_arc(r, start, sweep);
                } else {
                    path.add_pie(r, start, sweep);
                }
                if kind == 0x4010 {
                    if let Some(b) = self.brush(flags, u32_at(data, 0)) {
                        self.fill(canvas, &path, &b);
                    }
                } else if let Some(p) = self.pen(low) {
                    self.draw(canvas, &path, &p);
                }
            }
            0x4013 => {
                if let (Some(region), Some(b)) = (self.region(low), self.brush(flags, u32_at(data, 0))) {
                    let r = self.plus_render();
                    let mut mask = region.mask(&r.raster, canvas.bounds());
                    if let Some(clip) = r.clip_mask(mask.bounds()) {
                        mask = mask.clipped(&clip);
                    }
                    super::super::paint_mask(canvas, &mask, &b, &r.to_world, r.copy, r.origin);
                }
            }
            0x4014 => {
                if let (Some(path), Some(b)) = (self.path(low), self.brush(flags, u32_at(data, 0))) {
                    self.fill(canvas, &path, &b);
                }
            }
            // DrawString: (brush, format, length, layout rect, text).
            0x401C => {
                let (Some(b), Some(font)) = (self.brush(flags, u32_at(data, 0)), self.text_font(low)) else { return };
                let format = match self.objects.get(u32_at(data, 4) as usize) {
                    Some(Some(Obj::Format(f))) => f.clone(),
                    _ => StringFormat::default(),
                };
                let length = (u32_at(data, 8) as usize).min(1 << 16);
                let rect = RectF::new(f32_at(data, 12), f32_at(data, 16), f32_at(data, 20), f32_at(data, 24));
                let units: Vec<u16> = (0..length).map(|i| u16_at(data, 28 + 2 * i)).collect();
                let layout = text::layout(self.fonts, &font, &units, rect, &format);
                self.fill_text(canvas, &text::outline(&font, &layout), &b, layout.clip);
            }
            // DrawDriverString: (brush, options, matrix present, count,
            // glyphs, positions, matrix).
            0x4036 => {
                let (Some(b), Some(font)) = (self.brush(flags, u32_at(data, 0)), self.text_font(low)) else { return };
                let (options, has_matrix, count) = (u32_at(data, 4), u32_at(data, 8) != 0, (u32_at(data, 12) as usize).min(1 << 16));
                let at = 16 + 2 * count;
                let positions = points(data, at, count);
                let units_per_em = font.base.data.units_per_em.max(1) as f32;
                let mut glyphs = Vec::with_capacity(count);
                let mut pen = positions.first().copied().unwrap_or_default();
                for i in 0..count.min(positions.len()) {
                    let code = u16_at(data, 16 + 2 * i);
                    // CmapLookup: characters, not glyph indices.
                    let glyph = if options & 1 != 0 { font.base.glyph(code as u32) } else { code };
                    // RealizedAdvance: the first position, then advances.
                    let at = if options & 4 != 0 { pen } else { positions[i] };
                    glyphs.push(text::Placed { font: 0, glyph, x: at.0, y: at.1 });
                    pen.0 = at.0 + font.base.data.horizontal(glyph).0 as f32 * font.em / units_per_em;
                }
                let layout = text::Layout { fonts: vec![font.base.clone()], glyphs, ..Default::default() };
                let mut path = text::outline(&font, &layout);
                if has_matrix {
                    path.transform(&matrix_at(data, at + 8 * count));
                }
                self.fill_text(canvas, &path, &b, None);
            }
            0x4015 => {
                if let (Some(path), Some(p)) = (self.path(low), self.pen(u32_at(data, 0))) {
                    self.draw(canvas, &path, &p);
                }
            }
            0x4016..=0x4018 => {
                // Fill/DrawClosedCurve, DrawCurve: (brush,) tension, (offset,
                // segments,) count, points.
                let (tension, count, at, brush) = match kind {
                    0x4016 => (f32_at(data, 4), u32_at(data, 8) as usize, 12, Some(u32_at(data, 0))),
                    0x4017 => (f32_at(data, 0), u32_at(data, 4) as usize, 8, None),
                    _ => (f32_at(data, 0), u32_at(data, 12) as usize, 16, None),
                };
                let pts = points(data, at, count);
                let mut path = Path::new(flags & 0x2000 != 0);
                if kind == 0x4018 {
                    path.add_curve(&pts, tension);
                } else {
                    path.add_closed_curve(&pts, tension);
                }
                match brush {
                    Some(id) => {
                        if let Some(b) = self.brush(flags, id) {
                            self.fill(canvas, &path, &b);
                        }
                    }
                    None => {
                        if let Some(p) = self.pen(low) {
                            self.draw(canvas, &path, &p);
                        }
                    }
                }
            }
            // DrawImage (a rectangle) and DrawImagePoints (three points).
            0x401A | 0x401B => {
                let Some(Some(Obj::Image(img))) = self.objects.get(low as usize).cloned() else { return };
                let src = RectF::new(f32_at(data, 8), f32_at(data, 12), f32_at(data, 16), f32_at(data, 20));
                let dst = if kind == 0x401A {
                    let Some(&d) = rects(data, 24, 1).first() else { return };
                    [(d.x, d.y), (d.right(), d.y), (d.x, d.bottom())]
                } else {
                    let p = points(data, 28, 3);
                    if p.len() < 3 {
                        return;
                    }
                    [p[0], p[1], p[2]]
                };
                let r = self.plus_render();
                let device = dst.map(|p| r.device.apply(p));
                let clip = r.clip.clone();
                super::super::draw_image(canvas, &img, src, device, r.interpolation, None, Some(&clip), r.offset, r.copy);
            }
            0x401E => self.smooth = flags & 1 != 0,
            0x4025 | 0x4027 | 0x4028 => {
                let id = if kind == 0x4027 { u32_at(data, 32) } else { u32_at(data, 0) };
                self.saved.push((id, self.world, self.page, self.clip.clone(), self.smooth));
                if kind == 0x4027 {
                    // BeginContainer: (dst rect, src rect) as a transform.
                    let (d, s) = (RectF::new(f32_at(data, 0), f32_at(data, 4), f32_at(data, 8), f32_at(data, 12)), RectF::new(f32_at(data, 16), f32_at(data, 20), f32_at(data, 24), f32_at(data, 28)));
                    if s.w != 0.0 && s.h != 0.0 {
                        let m = Matrix::translate(-s.x, -s.y).then(&Matrix::scale(d.w / s.w, d.h / s.h)).then(&Matrix::translate(d.x, d.y));
                        self.world = m.then(&self.world);
                    }
                }
            }
            0x4026 | 0x4029 => {
                let id = u32_at(data, 0);
                if let Some(pos) = self.saved.iter().rposition(|s| s.0 == id) {
                    let (_, world, page, clip, smooth) = self.saved[pos].clone();
                    self.saved.truncate(pos);
                    (self.world, self.page, self.clip, self.smooth) = (world, page, clip, smooth);
                }
            }
            0x402A => self.world = matrix_at(data, 0),
            0x402B => self.world = IDENTITY,
            0x402C..=0x402F => {
                let op = match kind {
                    0x402C => matrix_at(data, 0),
                    0x402D => Matrix::translate(f32_at(data, 0), f32_at(data, 4)),
                    0x402E => Matrix::scale(f32_at(data, 0), f32_at(data, 4)),
                    _ => Matrix::rotate(f32_at(data, 0)),
                };
                self.world = self.world.combine(&op, flags & 0x2000 != 0);
            }
            0x4030 => {
                let f = unit_at(low, self.dpi) * f32_at(data, 0);
                self.page = Matrix::scale(f, f);
            }
            0x4031 => self.clip = self.base_clip.clone(),
            0x4032 => {
                let to_meta = self.world.then(&self.page);
                if let Some(&r) = rects(data, 0, 1).first() {
                    self.set_clip(Region::Rect(r), &to_meta, (flags >> 8 & 0xF) as u32);
                }
            }
            0x4033 => {
                let to_meta = self.world.then(&self.page);
                if let Some(p) = self.path(low) {
                    self.set_clip(Region::Path(p), &to_meta, (flags >> 8 & 0xF) as u32);
                }
            }
            0x4034 => {
                let to_meta = self.world.then(&self.page);
                if let Some(r) = self.region(low) {
                    self.set_clip(r, &to_meta, (flags >> 8 & 0xF) as u32);
                }
            }
            0x4035 => {
                let (dx, dy) = (f32_at(data, 0), f32_at(data, 4));
                let v = self.world.then(&self.page).then(&self.map).then(&self.base.device).apply_vector((dx, dy));
                self.clip.translate(v.0, v.1);
            }
            _ => {}
        }
    }
}
