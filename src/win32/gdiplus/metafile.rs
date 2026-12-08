//! Metafiles: EMF files, with or without EMF+ records (GDI+'s own,
//! carried in GDI comments), as GDI+ reads, plays and records them.
//!
//! Playing maps the metafile's frame (its bounds in the reference
//! device's pixels) onto the destination's parallelogram and draws each
//! record through the GDI+ renderer: EMF+ records when the file has them
//! (a dual file's GDI records are only its fallback), else the GDI
//! records (pens, brushes, rectangles, ellipses, polygons, polylines,
//! Béziers, paths, the mapping mode and world transform).
//!
//! Recording turns each drawing call on the metafile's graphics into EMF+
//! records: the world transform, the path and the brush or pen as objects,
//! then FillPath or DrawPath (images as DrawImagePoints, clears as Clear),
//! so a program's text and curves come back exactly as they were drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::geom::{self, Matrix, Path, Pt, RectF, Stroke, IDENTITY};
use super::image::{self, Bitmap};
use super::paint::{Brush, Linear, PathGradient};
use super::region::{self, Region};
use super::text::{self, StringFormat};
use super::{Canvas, FontObj, Graphics, Pen, Render, Target, UNIT_WORLD};
use crate::win32::gdi::LogFont;
use crate::win32::{fonts, ttfont};

/// MetafileType.
pub const TYPE_EMF: u32 = 3;
pub const TYPE_EMF_PLUS_ONLY: u32 = 4;
pub const TYPE_EMF_PLUS_DUAL: u32 = 5;

const EMF_SIGNATURE: u32 = 0x464D_4520;
const EMF_PLUS: u32 = 0x2B46_4D45;
const PLUS_VERSION: u32 = 0xDBC0_1002;

/// Where a recording goes when it ends.
#[derive(Clone, Debug, PartialEq)]
pub enum Sink {
    Memory,
    File(std::path::PathBuf),
    Stream(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub kind: u32,
    pub sink: Sink,
    /// The frame in pixels, or None for the bounds of what is drawn.
    pub frame: Option<RectF>,
    pub drawn: RectF,
    pub records: Vec<u8>,
    world: Option<Matrix>,
    clip: Option<Region>,
    smooth: Option<bool>,
    saves: u32,
    /// An EMF-only recording's GDI records, and the clip and fill mode
    /// they leave set.
    gdi: Vec<Vec<u8>>,
    gdi_clip: Option<Region>,
    gdi_winding: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Metafile {
    pub kind: u32,
    /// The whole EMF file (empty while recording).
    pub file: Vec<u8>,
    /// The frame, in the reference device's pixels.
    pub bounds: RectF,
    pub dpi: (f32, f32),
    pub recording: Option<Recording>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn i32_at(b: &[u8], at: usize) -> i32 {
    u32_at(b, at) as i32
}

fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(b, at))
}

fn matrix_at(b: &[u8], at: usize) -> Matrix {
    Matrix([0, 1, 2, 3, 4, 5].map(|i| f32_at(b, at + 4 * i)))
}

fn colorref(c: u32) -> u32 {
    0xFF00_0000 | (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16 & 0xFF)
}

pub fn is_emf(data: &[u8]) -> bool {
    u32_at(data, 0) == 1 && u32_at(data, 40) == EMF_SIGNATURE
}

/// The EMF records: (type, record bytes).
fn records(file: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= file.len() {
        let (kind, size) = (u32_at(file, at), u32_at(file, at + 4) as usize);
        if size < 8 || at + size > file.len() {
            break;
        }
        out.push((kind, &file[at..at + size]));
        if kind == 14 {
            break;
        }
        at += size;
    }
    out
}

/// The EMF+ records in a GDI comment: (type, flags, data).
fn plus_records(comment: &[u8]) -> Vec<(u16, u16, &[u8])> {
    let mut out = Vec::new();
    if comment.len() < 16 || u32_at(comment, 12) != EMF_PLUS {
        return out;
    }
    let end = (12 + u32_at(comment, 8) as usize).min(comment.len());
    let mut at = 16;
    while at + 12 <= end {
        let (kind, flags, size, data) = (u16_at(comment, at), u16_at(comment, at + 2), u32_at(comment, at + 4) as usize, u32_at(comment, at + 8) as usize);
        if size < 12 || at + size > end {
            break;
        }
        out.push((kind, flags, &comment[at + 12..at + 12 + data.min(size - 12)]));
        at += size;
    }
    out
}

/// A metafile's header: its type, frame in pixels and DPI.
pub fn header(file: &[u8]) -> Option<Metafile> {
    if !is_emf(file) {
        return None;
    }
    let size = u32_at(file, 4) as usize;
    let device = (i32_at(file, 72) as f32, i32_at(file, 76) as f32);
    let mut dpi = if size >= 108 && u32_at(file, 100) > 0 {
        (device.0 * 25400.0 / u32_at(file, 100) as f32, device.1 * 25400.0 / u32_at(file, 104).max(1) as f32)
    } else {
        (device.0 * 25.4 / i32_at(file, 80).max(1) as f32, device.1 * 25.4 / i32_at(file, 84).max(1) as f32)
    };
    if !(dpi.0 > 0.0 && dpi.1 > 0.0) {
        dpi = (96.0, 96.0);
    }
    let mut kind = TYPE_EMF;
    if let Some((70, comment)) = records(file).into_iter().nth(1) {
        if let Some(&(0x4001, flags, data)) = plus_records(comment).first() {
            kind = if flags & 1 != 0 { TYPE_EMF_PLUS_DUAL } else { TYPE_EMF_PLUS_ONLY };
            let logical = (u32_at(data, 8), u32_at(data, 12));
            if logical.0 > 0 && logical.1 > 0 {
                dpi = (logical.0 as f32, logical.1 as f32);
            }
        }
    }
    let frame = [24, 28, 32, 36].map(|at| i32_at(file, at) as f32);
    let bounds = RectF::new(frame[0] * dpi.0 / 2540.0, frame[1] * dpi.1 / 2540.0, ((frame[2] - frame[0]) * dpi.0 / 2540.0).round(), ((frame[3] - frame[1]) * dpi.1 / 2540.0).round());
    Some(Metafile { kind, file: file.to_vec(), bounds: RectF::new(bounds.x.round(), bounds.y.round(), bounds.w, bounds.h), dpi, recording: None })
}

/// A metafile as an image: its picture at its own size, and its records.
pub fn decode(file: &[u8]) -> Option<Bitmap> {
    let mf = header(file)?;
    Some(as_image(mf))
}

fn as_image(mf: Metafile) -> Bitmap {
    let (w, h) = (mf.bounds.w.max(1.0) as u32, mf.bounds.h.max(1.0) as u32);
    let mut bitmap = Bitmap::new(w.min(8192), h.min(8192), image::FORMAT_32BPP_ARGB, Vec::new());
    let base = Render::of(&Graphics::new(Target::Image(0)));
    let dst = [(0.0, 0.0), (bitmap.width as f32, 0.0), (0.0, bitmap.height as f32)];
    play(&mut super::BitmapCanvas(&mut bitmap), &base, &mf, dst, mf.bounds);
    bitmap.raw_format = image::RAW_EMF;
    bitmap.dpi = mf.dpi;
    bitmap.metafile = Some(Box::new(mf));
    bitmap
}

/// MetafileHeader (140 bytes, the same on every architecture).
pub fn header_bytes(mf: &Metafile) -> Vec<u8> {
    let mut out = Vec::with_capacity(140);
    let plus = mf.kind != TYPE_EMF;
    let version = if plus { PLUS_VERSION } else { u32_at(&mf.file, 44) };
    for v in [mf.kind, mf.file.len() as u32, version, u32::from(plus)] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&mf.dpi.0.to_le_bytes());
    out.extend_from_slice(&mf.dpi.1.to_le_bytes());
    for v in [mf.bounds.x, mf.bounds.y, mf.bounds.w, mf.bounds.h] {
        out.extend_from_slice(&(v.round() as i32).to_le_bytes());
    }
    let mut emf = mf.file.get(0..88).unwrap_or_default().to_vec();
    emf.resize(88, 0);
    out.extend(emf);
    out.extend_from_slice(&(if plus { 28i32 } else { 0 }).to_le_bytes());
    out.extend_from_slice(&(mf.dpi.0.round() as i32).to_le_bytes());
    out.extend_from_slice(&(mf.dpi.1.round() as i32).to_le_bytes());
    out
}

// ── Playing ──────────────────────────────────────────────────────────────

/// Pixels a page unit is at `dpi`.
fn unit_at(unit: u32, dpi: f32) -> f32 {
    match unit {
        super::UNIT_POINT => dpi / 72.0,
        super::UNIT_INCH => dpi,
        super::UNIT_DOCUMENT => dpi / 300.0,
        super::UNIT_MILLIMETER => dpi / 25.4,
        _ => 1.0,
    }
}

/// Play `mf`'s `src` (its pixels) onto the parallelogram `dst` (top-left,
/// top-right, bottom-left in `base`'s world coordinates).
pub fn play(canvas: &mut dyn Canvas, base: &Render, mf: &Metafile, dst: [Pt; 3], src: RectF) {
    if src.w == 0.0 || src.h == 0.0 {
        return;
    }
    let (p0, p1, p2) = (dst[0], dst[1], dst[2]);
    let unit = Matrix([(p1.0 - p0.0) / src.w, (p1.1 - p0.1) / src.w, (p2.0 - p0.0) / src.h, (p2.1 - p0.1) / src.h, p0.0, p0.1]);
    let map = Matrix::translate(-src.x, -src.y).then(&unit);
    // Nothing drawn leaves the destination.
    let mut frame = Path::new(false);
    frame.add_polygon(&src.corners().map(|p| map.then(&base.device).apply(p)));
    let base_clip = if base.clip.is_infinite() { Region::Path(frame) } else { base.clip.clone().combine(region::INTERSECT, Region::Path(frame)).unwrap_or(Region::Empty) };
    let mut player = Player {
        base: base.clone(),
        base_clip: base_clip.clone(),
        frame: src,
        map,
        smooth: base.smooth,
        clip: base_clip,
        world: IDENTITY,
        page: IDENTITY,
        saved: Vec::new(),
        objects: vec![None; 64],
        pending: None,
        dpi: mf.dpi.0,
    };
    let all = records(&mf.file);
    let plus = all.iter().any(|(kind, r)| *kind == 70 && plus_records(r).first().is_some_and(|p| p.0 == 0x4001));
    if plus {
        for (kind, r) in &all {
            if *kind == 70 {
                for (k, flags, data) in plus_records(r) {
                    player.plus(canvas, k, flags, data);
                }
            }
        }
    } else {
        Gdi::new().play(&mut player, canvas, &all);
    }
}

#[derive(Clone, Debug)]
enum Obj {
    Brush(Brush),
    Pen(Pen),
    Path(Path),
    Region(Region),
    Image(Bitmap),
    Font(FontObj),
    Format(StringFormat),
}

struct Player {
    base: Render,
    /// The base's clip and the destination: what a reset clip is.
    base_clip: Region,
    /// The part of the metafile played, in its pixels.
    frame: RectF,
    /// Metafile device pixels to the base's world coordinates.
    map: Matrix,
    smooth: bool,
    clip: Region,
    world: Matrix,
    page: Matrix,
    saved: Vec<(u32, Matrix, Matrix, Region, bool)>,
    objects: Vec<Option<Obj>>,
    pending: Option<(usize, usize, u32, Vec<u8>)>,
    dpi: f32,
}

impl Player {
    /// The renderer for a record: `to_meta` takes its coordinates to the
    /// metafile's pixels.
    fn render(&self, to_meta: &Matrix) -> Render {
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

    fn set_clip(&mut self, mut region: Region, to_meta: &Matrix, mode: u32) {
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
        text::realize(&ttfont::State::default(), &font.family, font.style, em)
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

    fn plus(&mut self, canvas: &mut dyn Canvas, kind: u16, flags: u16, data: &[u8]) {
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
                    super::paint_mask(canvas, &mask, &b, &r.to_world, r.copy, r.origin);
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
                let layout = text::layout(&ttfont::State::default(), &font, &units, rect, &format);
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
                super::draw_image(canvas, &img, src, device, r.interpolation, None, Some(&clip), r.offset, r.copy);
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

// ── EMF+ objects ─────────────────────────────────────────────────────────

fn parse_path(b: &[u8]) -> Option<Path> {
    let (count, flags) = (u32_at(b, 4) as usize, u32_at(b, 8));
    if count > 1 << 20 || flags & 0x0800 != 0 || flags & 0x1000 != 0 {
        return None;
    }
    let compressed = flags & 0x4000 != 0;
    let size = if compressed { 4 } else { 8 };
    let points: Vec<Pt> = (0..count).map(|i| if compressed { (u16_at(b, 12 + 4 * i) as i16 as f32, u16_at(b, 14 + 4 * i) as i16 as f32) } else { (f32_at(b, 12 + 8 * i), f32_at(b, 16 + 8 * i)) }).collect();
    let types = b.get(12 + size * count..12 + size * count + count)?.to_vec();
    let mut path = Path::new(false);
    path.points = points;
    path.types = types;
    path.new_figure = true;
    Some(path)
}

fn path_bytes(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [PLUS_VERSION, path.points.len() as u32, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for &(x, y) in &path.points {
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
    }
    out.extend_from_slice(&path.types);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// A region object: its tree of nodes.
pub fn parse_region(b: &[u8]) -> Option<Region> {
    fn node(b: &[u8], at: &mut usize, depth: u32) -> Option<Region> {
        if depth > 64 {
            return None;
        }
        let kind = u32_at(b, *at);
        *at += 4;
        Some(match kind {
            1..=5 => {
                let left = node(b, at, depth + 1)?;
                let right = node(b, at, depth + 1)?;
                Region::Op(kind, Box::new(left), Box::new(right))
            }
            0x1000_0000 => {
                let r = RectF::new(f32_at(b, *at), f32_at(b, *at + 4), f32_at(b, *at + 8), f32_at(b, *at + 12));
                *at += 16;
                Region::Rect(r)
            }
            0x1000_0001 => {
                let size = u32_at(b, *at) as usize;
                let path = parse_path(b.get(*at + 4..*at + 4 + size)?)?;
                *at += 4 + size;
                Region::Path(path)
            }
            0x1000_0002 => Region::Empty,
            0x1000_0003 => Region::Infinite,
            _ => return None,
        })
    }
    let mut at = 8;
    node(b, &mut at, 0)
}

pub fn region_bytes(region: &Region) -> Vec<u8> {
    fn node(r: &Region, out: &mut Vec<u8>) -> u32 {
        let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        match r {
            Region::Op(mode, a, b) => {
                put(out, *mode);
                1 + node(a, out) + node(b, out)
            }
            Region::Rect(rect) => {
                put(out, 0x1000_0000);
                for v in [rect.x, rect.y, rect.w, rect.h] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                1
            }
            Region::Path(p) => {
                put(out, 0x1000_0001);
                let bytes = path_bytes(p);
                put(out, bytes.len() as u32);
                out.extend(bytes);
                1
            }
            Region::Empty => {
                put(out, 0x1000_0002);
                1
            }
            Region::Infinite => {
                put(out, 0x1000_0003);
                1
            }
        }
    }
    let mut nodes = Vec::new();
    let count = node(region, &mut nodes);
    let mut out = PLUS_VERSION.to_le_bytes().to_vec();
    out.extend_from_slice(&(count - 1).to_le_bytes());
    out.extend(nodes);
    out
}

/// A font object: (version, em size, unit, style, reserved, length,
/// family name).
fn parse_font(b: &[u8]) -> Option<FontObj> {
    let length = (u32_at(b, 20) as usize).min(32);
    let name: Vec<u16> = (0..length).map(|i| u16_at(b, 24 + 2 * i)).take_while(|&c| c != 0).collect();
    let size = f32_at(b, 4);
    (size > 0.0 && size.is_finite()).then(|| FontObj { family: String::from_utf16_lossy(&name), size, style: u32_at(b, 12) & 0xF, unit: u32_at(b, 8) })
}

/// An EMF+ font object (recordings draw text as glyph outlines; the
/// tests write font records to play).
#[cfg(test)]
fn font_bytes(font: &FontObj) -> Vec<u8> {
    let name: Vec<u16> = font.family.encode_utf16().take(32).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&PLUS_VERSION.to_le_bytes());
    out.extend_from_slice(&font.size.to_le_bytes());
    for v in [font.unit, font.style, 0, name.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(name.iter().flat_map(|c| c.to_le_bytes()));
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// A string format object: flags, language, alignments, digits, tabs,
/// hotkey prefix, margins, trimming and character ranges.
fn parse_format(b: &[u8]) -> StringFormat {
    let (tabs, ranges) = ((u32_at(b, 52) as usize).min(256), (u32_at(b, 56) as usize).min(256));
    let mut at = 60;
    let tab_stops = (0..tabs).map(|i| f32_at(b, at + 4 * i)).collect();
    at += 4 * tabs;
    let ranges = (0..ranges).map(|i| (i32_at(b, at + 8 * i), i32_at(b, at + 8 * i + 4))).collect();
    StringFormat {
        flags: u32_at(b, 4),
        language: u32_at(b, 8),
        align: u32_at(b, 12),
        line_align: u32_at(b, 16),
        digits: u32_at(b, 20),
        tab_first: f32_at(b, 28),
        hotkey: u32_at(b, 32),
        typographic: f32_at(b, 36) == 0.0,
        trimming: u32_at(b, 48),
        tabs: tab_stops,
        ranges,
    }
}

/// The margin GDI+ leaves around text (a sixth of the em; none for
/// typographic formats), as a string format object stores it.
#[cfg(test)]
fn format_bytes(format: &StringFormat) -> Vec<u8> {
    let margin = if format.typographic { 0.0f32 } else { 1.0 / 6.0 };
    let mut out = Vec::new();
    for v in [PLUS_VERSION, format.flags, format.language, format.align, format.line_align, format.digits, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&format.tab_first.to_le_bytes());
    out.extend_from_slice(&format.hotkey.to_le_bytes());
    for v in [margin, margin, 0.0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in [format.trimming, format.tabs.len() as u32, format.ranges.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for t in &format.tabs {
        out.extend_from_slice(&t.to_le_bytes());
    }
    for (first, length) in &format.ranges {
        out.extend_from_slice(&first.to_le_bytes());
        out.extend_from_slice(&length.to_le_bytes());
    }
    out
}

/// A custom line cap object (EmfPlusCustomLineCap): an adjustable arrow
/// by its settings, else its fill or stroke path with its base cap,
/// inset, stroke caps and join, and width scale.
fn parse_cap(b: &[u8]) -> Option<geom::CustomCap> {
    let data = b.get(8..)?;
    if u32_at(b, 4) == geom::CUSTOM_CAP_ARROW {
        let mut cap = geom::CustomCap::arrow(f32_at(data, 4), f32_at(data, 0), u32_at(data, 12) != 0);
        if let Some(a) = cap.arrow.as_mut() {
            a.middle_inset = f32_at(data, 8);
        }
        cap.update_arrow();
        cap.width_scale = f32_at(data, 32);
        return Some(cap);
    }
    let flags = u32_at(data, 0);
    let mut cap = geom::CustomCap::new(None, None, u32_at(data, 4), f32_at(data, 8));
    (cap.stroke_start, cap.stroke_end, cap.stroke_join) = (u32_at(data, 12), u32_at(data, 16), u32_at(data, 20));
    cap.width_scale = f32_at(data, 28);
    let mut at = 48;
    for (flag, fill) in [(1, true), (2, false)] {
        if flags & flag != 0 {
            let size = u32_at(data, at) as usize;
            let path = parse_path(data.get(at + 4..at + 4 + size)?)?;
            at += 4 + size;
            if fill {
                cap.fill = Some(path);
            } else {
                cap.stroke = Some(path);
            }
        }
    }
    Some(cap)
}

fn cap_bytes(cap: &geom::CustomCap) -> Vec<u8> {
    let mut out = Vec::new();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let putf = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    put(&mut out, PLUS_VERSION);
    put(&mut out, cap.kind());
    if let Some(a) = cap.arrow {
        for v in [a.width, a.height, a.middle_inset] {
            putf(&mut out, v);
        }
        for v in [u32::from(a.filled), cap.stroke_start, cap.stroke_end, cap.stroke_join] {
            put(&mut out, v);
        }
        for v in [10.0, cap.width_scale, 0.0, 0.0, 0.0, 0.0] {
            putf(&mut out, v);
        }
        return out;
    }
    let flags = u32::from(cap.fill.is_some()) | u32::from(cap.stroke.is_some()) << 1;
    put(&mut out, flags);
    put(&mut out, cap.base_cap);
    putf(&mut out, cap.base_inset);
    for v in [cap.stroke_start, cap.stroke_end, cap.stroke_join] {
        put(&mut out, v);
    }
    for v in [10.0, cap.width_scale, 0.0, 0.0, 0.0, 0.0] {
        putf(&mut out, v);
    }
    for path in [&cap.fill, &cap.stroke].into_iter().flatten() {
        let bytes = path_bytes(path);
        put(&mut out, bytes.len() as u32);
        out.extend(bytes);
    }
    out
}

/// A brush object; the bytes it took.
fn parse_brush_at(b: &[u8]) -> Option<(Brush, usize)> {
    let kind = u32_at(b, 4);
    Some(match kind {
        0 => (Brush::Solid(u32_at(b, 8)), 12),
        1 => (Brush::Hatch { style: u32_at(b, 8), fore: u32_at(b, 12), back: u32_at(b, 16) }, 20),
        2 => {
            let (flags, wrap) = (u32_at(b, 8), u32_at(b, 12));
            let mut at = 16;
            let mut transform = IDENTITY;
            if flags & 0x02 != 0 {
                transform = matrix_at(b, at);
                at += 24;
            }
            let image = parse_image(b.get(at..)?)?;
            (Brush::Texture { image, wrap, transform }, b.len())
        }
        3 => {
            let (flags, wrap, center_color) = (u32_at(b, 8), u32_at(b, 12), u32_at(b, 16));
            let center = (f32_at(b, 20), f32_at(b, 24));
            let n = u32_at(b, 28).min(1 << 16) as usize;
            let surround = (0..n).map(|i| u32_at(b, 32 + 4 * i)).collect();
            let mut at = 32 + 4 * n;
            let points: Vec<Pt> = if flags & 0x01 != 0 {
                let size = u32_at(b, at) as usize;
                let path = parse_path(b.get(at + 4..at + 4 + size)?)?;
                at += 4 + size;
                path.flatten(&IDENTITY, 0.25).into_iter().flat_map(|(p, _)| p).collect()
            } else {
                let count = u32_at(b, at).min(1 << 16) as usize;
                let pts = (0..count).map(|i| (f32_at(b, at + 4 + 8 * i), f32_at(b, at + 8 + 8 * i))).collect();
                at += 4 + 8 * count;
                pts
            };
            let transform = if flags & 0x02 != 0 { matrix_at(b, at) } else { IDENTITY };
            (Brush::PathGradient(PathGradient { points, boundary: Vec::new(), center, center_color, surround, wrap, transform, blend: vec![], preset: vec![], focus: (0.0, 0.0), gamma: flags & 0x80 != 0 }), b.len())
        }
        4 => {
            let (flags, wrap) = (u32_at(b, 8), u32_at(b, 12));
            let rect = RectF::new(f32_at(b, 16), f32_at(b, 20), f32_at(b, 24), f32_at(b, 28));
            let colors = [u32_at(b, 32), u32_at(b, 36)];
            let mut at = 48;
            let mut transform = IDENTITY;
            if flags & 0x02 != 0 {
                transform = matrix_at(b, at);
                at += 24;
            }
            let mut preset = Vec::new();
            let mut blend = Vec::new();
            if flags & 0x04 != 0 {
                let n = u32_at(b, at).min(1 << 12) as usize;
                preset = (0..n).map(|i| (f32_at(b, at + 4 + 4 * i), u32_at(b, at + 4 + 4 * n + 4 * i))).collect();
                at += 4 + 8 * n;
            }
            if flags & 0x08 != 0 {
                let n = u32_at(b, at).min(1 << 12) as usize;
                blend = (0..n).map(|i| (f32_at(b, at + 4 + 4 * i), f32_at(b, at + 4 + 4 * n + 4 * i))).collect();
                at += 4 + 8 * n;
            }
            let w = if rect.w == 0.0 { 1.0 } else { rect.w };
            let to_t = Matrix([1.0 / w, 0.0, 0.0, 0.0, -rect.x / w, 0.0]);
            (Brush::Linear(Linear { rect, colors, to_t, wrap, transform, blend, preset, gamma: flags & 0x80 != 0 }), at)
        }
        _ => return None,
    })
}

fn parse_brush(b: &[u8]) -> Option<Brush> {
    parse_brush_at(b).map(|(brush, _)| brush)
}

fn brush_bytes(brush: &Brush) -> Vec<u8> {
    let mut out = PLUS_VERSION.to_le_bytes().to_vec();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let put_matrix = |out: &mut Vec<u8>, m: &Matrix| {
        for v in m.0 {
            out.extend_from_slice(&v.to_le_bytes());
        }
    };
    match brush {
        Brush::Solid(c) => {
            put(&mut out, 0);
            put(&mut out, *c);
        }
        Brush::Hatch { style, fore, back } => {
            put(&mut out, 1);
            for v in [*style, *fore, *back] {
                put(&mut out, v);
            }
        }
        Brush::Texture { image, wrap, transform } => {
            put(&mut out, 2);
            let has = !transform.is_identity();
            put(&mut out, if has { 0x02 } else { 0 });
            put(&mut out, *wrap);
            if has {
                put_matrix(&mut out, transform);
            }
            out.extend(image_bytes(image));
        }
        Brush::PathGradient(g) => {
            put(&mut out, 3);
            let has = !g.transform.is_identity();
            put(&mut out, if has { 0x02 } else { 0 } | if g.gamma { 0x80 } else { 0 });
            put(&mut out, g.wrap);
            put(&mut out, g.center_color);
            out.extend_from_slice(&g.center.0.to_le_bytes());
            out.extend_from_slice(&g.center.1.to_le_bytes());
            put(&mut out, g.surround.len() as u32);
            for &c in &g.surround {
                put(&mut out, c);
            }
            put(&mut out, g.points.len() as u32);
            for &(x, y) in &g.points {
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            if has {
                put_matrix(&mut out, &g.transform);
            }
        }
        Brush::Linear(l) => {
            // EMF+ gradients run across their rectangle; the direction
            // goes in the transform: one whose inverse takes a point to
            // x = rect.x + t·rect.w.
            let [a, _, c, _, e, _] = l.to_t.0;
            let w = if l.rect.w == 0.0 { 1.0 } else { l.rect.w };
            let m = Matrix([w * a, -c, w * c, a, l.rect.x + w * e, 0.0]);
            let inverse = l.transform.invert().unwrap_or(IDENTITY).then(&m);
            let transform = inverse.invert().unwrap_or(IDENTITY);
            put(&mut out, 4);
            let mut flags = 0x02 | if l.gamma { 0x80 } else { 0 };
            if l.preset.len() >= 2 {
                flags |= 0x04;
            } else if !l.blend.is_empty() {
                flags |= 0x08;
            }
            put(&mut out, flags);
            put(&mut out, l.wrap);
            for v in [l.rect.x, l.rect.y, w, l.rect.h] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in [l.colors[0], l.colors[1], 0, 0] {
                put(&mut out, v);
            }
            put_matrix(&mut out, &transform);
            if flags & 0x04 != 0 {
                put(&mut out, l.preset.len() as u32);
                for (p, _) in &l.preset {
                    out.extend_from_slice(&p.to_le_bytes());
                }
                for (_, c) in &l.preset {
                    put(&mut out, *c);
                }
            } else if flags & 0x08 != 0 {
                put(&mut out, l.blend.len() as u32);
                for (p, _) in &l.blend {
                    out.extend_from_slice(&p.to_le_bytes());
                }
                for (_, f) in &l.blend {
                    out.extend_from_slice(&f.to_le_bytes());
                }
            }
        }
    }
    out
}

/// A pen object: its data by flags, then its brush.
pub fn parse_pen(b: &[u8]) -> Option<Pen> {
    let (flags, unit, width) = (u32_at(b, 8), u32_at(b, 12), f32_at(b, 16));
    let mut at = 20;
    let mut stroke = Stroke { width, ..Stroke::default() };
    let mut transform = IDENTITY;
    let mut take = |n: usize| {
        let a = at;
        at += n;
        a
    };
    if flags & 0x01 != 0 {
        transform = matrix_at(b, take(24));
    }
    if flags & 0x02 != 0 {
        stroke.start_cap = u32_at(b, take(4));
    }
    if flags & 0x04 != 0 {
        stroke.end_cap = u32_at(b, take(4));
    }
    if flags & 0x08 != 0 {
        stroke.join = u32_at(b, take(4));
    }
    if flags & 0x10 != 0 {
        stroke.miter_limit = f32_at(b, take(4));
    }
    if flags & 0x20 != 0 {
        stroke.dash_style = u32_at(b, take(4));
    }
    if flags & 0x40 != 0 {
        stroke.dash_cap = u32_at(b, take(4));
    }
    if flags & 0x80 != 0 {
        stroke.dash_offset = f32_at(b, take(4));
    }
    if flags & 0x100 != 0 {
        let n = (u32_at(b, take(4)) as usize).min(1024);
        let start = take(4 * n);
        stroke.dashes = (0..n).map(|i| f32_at(b, start + 4 * i)).collect();
        stroke.dash_style = geom::DASH_CUSTOM;
    }
    if flags & 0x200 != 0 {
        stroke.alignment = u32_at(b, take(4));
    }
    if flags & 0x400 != 0 {
        let n = (u32_at(b, take(4)) as usize).min(1024);
        let start = take(4 * n);
        stroke.compound = (0..n).map(|i| f32_at(b, start + 4 * i)).collect();
    }
    for flag in [0x800, 0x1000] {
        if flags & flag != 0 {
            let size = u32_at(b, take(4)) as usize;
            let start = take(size);
            let cap = b.get(start..start + size).and_then(parse_cap);
            if flag == 0x800 {
                stroke.custom_start = cap;
                stroke.start_cap = geom::CAP_CUSTOM;
            } else {
                stroke.custom_end = cap;
                stroke.end_cap = geom::CAP_CUSTOM;
            }
        }
    }
    let (brush, _) = parse_brush_at(b.get(at..)?)?;
    Some(Pen { stroke, brush, unit, transform })
}

pub fn pen_bytes(pen: &Pen) -> Vec<u8> {
    let s = &pen.stroke;
    let mut flags = 0u32;
    let mut data = Vec::new();
    let mut put = |flag: u32, bytes: &[u8], data: &mut Vec<u8>| {
        flags |= flag;
        data.extend_from_slice(bytes);
    };
    if !pen.transform.is_identity() {
        let m: Vec<u8> = pen.transform.0.iter().flat_map(|v| v.to_le_bytes()).collect();
        put(0x01, &m, &mut data);
    }
    // A custom cap is the custom cap data below; the cap says flat.
    let plain = |cap: u32| if cap == geom::CAP_CUSTOM { geom::CAP_FLAT } else { cap };
    if plain(s.start_cap) != 0 {
        put(0x02, &plain(s.start_cap).to_le_bytes(), &mut data);
    }
    if plain(s.end_cap) != 0 {
        put(0x04, &plain(s.end_cap).to_le_bytes(), &mut data);
    }
    if s.join != 0 {
        put(0x08, &s.join.to_le_bytes(), &mut data);
    }
    if s.miter_limit != 10.0 {
        put(0x10, &s.miter_limit.to_le_bytes(), &mut data);
    }
    if s.dash_style != 0 && s.dash_style != geom::DASH_CUSTOM {
        put(0x20, &s.dash_style.to_le_bytes(), &mut data);
    }
    if s.dash_cap != 0 {
        put(0x40, &s.dash_cap.to_le_bytes(), &mut data);
    }
    if s.dash_offset != 0.0 {
        put(0x80, &s.dash_offset.to_le_bytes(), &mut data);
    }
    if s.dash_style == geom::DASH_CUSTOM {
        let mut d = (s.dashes.len() as u32).to_le_bytes().to_vec();
        d.extend(s.dashes.iter().flat_map(|v| v.to_le_bytes()));
        put(0x100, &d, &mut data);
    }
    if s.alignment != 0 {
        put(0x200, &s.alignment.to_le_bytes(), &mut data);
    }
    if !s.compound.is_empty() {
        let mut d = (s.compound.len() as u32).to_le_bytes().to_vec();
        d.extend(s.compound.iter().flat_map(|v| v.to_le_bytes()));
        put(0x400, &d, &mut data);
    }
    for (flag, kind, cap) in [(0x800, s.start_cap, &s.custom_start), (0x1000, s.end_cap, &s.custom_end)] {
        if let (geom::CAP_CUSTOM, Some(cap)) = (kind, cap) {
            let bytes = cap_bytes(cap);
            let mut d = (bytes.len() as u32).to_le_bytes().to_vec();
            d.extend(bytes);
            put(flag, &d, &mut data);
        }
    }
    let mut out = Vec::new();
    for v in [PLUS_VERSION, 0, flags, pen.unit] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&s.width.to_le_bytes());
    out.extend(data);
    out.extend(brush_bytes(&pen.brush));
    out
}

fn parse_image(b: &[u8]) -> Option<Bitmap> {
    match u32_at(b, 4) {
        1 => {
            let (w, h, stride, format, kind) = (u32_at(b, 8), u32_at(b, 12), i32_at(b, 16), u32_at(b, 20), u32_at(b, 24));
            let data = b.get(28..)?;
            if kind == 1 {
                return image::decode(data);
            }
            if w == 0 || h == 0 || w > 16384 || h > 16384 || !image::lockable(format) {
                return None;
            }
            let row = image::stride_of(w, format);
            let mut bitmap = Bitmap::blank(w, h, format);
            let mut rows = Vec::with_capacity(row * h as usize);
            for y in 0..h as usize {
                let start = y * stride.unsigned_abs() as usize;
                let mut r = data.get(start..start + row).unwrap_or_default().to_vec();
                r.resize(row, 0);
                rows.extend(r);
            }
            bitmap.decode_rows((0, 0, w, h), format, row, &rows);
            Some(bitmap)
        }
        2 => {
            let size = u32_at(b, 12) as usize;
            decode(b.get(16..16 + size)?)
        }
        _ => None,
    }
}

/// An image object: a bitmap kept as PNG ("compressed").
fn image_bytes(bitmap: &Bitmap) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [PLUS_VERSION, 1, bitmap.width, bitmap.height, 0, bitmap.format, 1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(image::encode_png(bitmap));
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

// ── GDI records ──────────────────────────────────────────────────────────

#[derive(Clone)]
enum GdiObj {
    Pen(Option<Pen>),
    Brush(Option<Brush>),
    Font(LogFont),
}

#[derive(Clone)]
struct DcState {
    pen: Option<Pen>,
    brush: Option<Brush>,
    font: Option<LogFont>,
    text_color: u32,
    bk_color: u32,
    /// TRANSPARENT (1) or OPAQUE (2).
    bk_mode: u32,
    text_align: u32,
    /// SetStretchBltMode: BLACKONWHITE (1), WHITEONBLACK (2),
    /// COLORONCOLOR (3) pick source pixels; HALFTONE (4) averages them.
    stretch_mode: u32,
    world: Matrix,
    window: (Pt, Pt),
    viewport: (Pt, Pt),
    map_mode: u32,
    winding: bool,
    position: Pt,
}

struct Gdi {
    objects: Vec<Option<GdiObj>>,
    dc: DcState,
    /// SaveDC's states, with the clip.
    saved: Vec<(DcState, Region)>,
    path: Option<Path>,
}

/// A record's LOGFONTW at `at`.
fn logfont_at(r: &[u8], at: usize) -> LogFont {
    let face: Vec<u16> = (0..32).map(|i| u16_at(r, at + 28 + 2 * i)).take_while(|&c| c != 0).collect();
    let byte = |i: usize| r.get(at + i).copied().unwrap_or(0);
    LogFont {
        height: i32_at(r, at),
        width: i32_at(r, at + 4),
        escapement: i32_at(r, at + 8),
        weight: i32_at(r, at + 16),
        italic: byte(20) != 0,
        underline: byte(21) != 0,
        strike: byte(22) != 0,
        charset: byte(23),
        quality: byte(26),
        pitch: byte(27),
        face: String::from_utf16_lossy(&face).into_bytes(),
    }
}

/// A DIB in a record (its BITMAPINFO and bits) as a bitmap, top row
/// first.
fn dib_at(r: &[u8], bmi_at: usize, bmi_size: usize, bits_at: usize, bits_size: usize) -> Option<Bitmap> {
    let bmi = r.get(bmi_at..bmi_at.checked_add(bmi_size)?)?;
    let bits = r.get(bits_at..bits_at.checked_add(bits_size)?)?;
    let mut file = b"BM".to_vec();
    file.extend_from_slice(&((14 + bmi_size + bits_size) as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&((14 + bmi_size) as u32).to_le_bytes());
    file.extend_from_slice(bmi);
    file.extend_from_slice(bits);
    image::decode(&file)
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
    let mut stroke = Stroke { width: width.max(0.0), ..Stroke::default() };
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
    let grey = |v: u32| Some(Brush::Solid(0xFF00_0000 | v * 0x1_0101));
    match index {
        0 => GdiObj::Brush(grey(255)),
        1 => GdiObj::Brush(grey(192)),
        2 => GdiObj::Brush(grey(128)),
        3 => GdiObj::Brush(grey(64)),
        4 => GdiObj::Brush(grey(0)),
        5 => GdiObj::Brush(None),
        6 => GdiObj::Pen(gdi_pen(0.0, 0xFF_FFFF, 0)),
        7 => GdiObj::Pen(gdi_pen(0.0, 0, 0)),
        8 => GdiObj::Pen(None),
        _ => GdiObj::Brush(None),
    }
}

impl Gdi {
    fn new() -> Gdi {
        Gdi {
            objects: vec![None; 256],
            dc: DcState {
                pen: gdi_pen(0.0, 0, 0),
                brush: Some(Brush::Solid(0xFFFF_FFFF)),
                font: None,
                text_color: 0,
                bk_color: 0xFF_FFFF,
                bk_mode: 2,
                text_align: 0,
                stretch_mode: 1,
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

    /// Fill and outline a closed shape, or add it to the open path.
    fn shape(&mut self, player: &Player, canvas: &mut dyn Canvas, fill: Path, outline: Path) {
        if let Some(path) = &mut self.path {
            path.add_path(&outline, false);
            return;
        }
        let r = player.render(&self.to_device());
        if let Some(b) = &self.dc.brush {
            let mut fill = fill;
            fill.winding = self.dc.winding;
            r.fill_path(canvas, &fill, b, r.smooth, None);
        }
        if let Some(p) = &self.dc.pen {
            r.draw_path(canvas, &outline, p);
        }
    }

    /// Fill a rectangle (logical units) with a colour, no outline.
    fn fill_rect(&self, player: &Player, canvas: &mut dyn Canvas, rect: RectF, color: u32) {
        let r = player.render(&self.to_device());
        let mut path = Path::new(false);
        path.add_rectangle(rect);
        r.fill_path(canvas, &path, &Brush::Solid(color), false, None);
    }

    /// Draw a bitmap's `src` onto `dst` (logical units).
    fn blit(&self, player: &Player, canvas: &mut dyn Canvas, img: &Bitmap, dst: RectF, src: RectF) {
        let r = player.render(&self.to_device());
        let device = [(dst.x, dst.y), (dst.right(), dst.y), (dst.x, dst.bottom())].map(|p| r.device.apply(p));
        // GDI stretches by whole source pixels unless the DC is in
        // HALFTONE mode (then smoothed as GDI+ would).
        let interpolation = if self.dc.stretch_mode == 4 { 6 } else { 5 };
        super::draw_image(canvas, img, src, device, interpolation, None, Some(&r.clip), r.offset, false);
    }

    /// The bitmap of a BitBlt-like record (BITMAPINFO and bits at the
    /// offsets at `at`), its alpha dropped unless `alpha` says how to
    /// keep it (an AlphaBlend's BLENDFUNCTION).
    fn record_dib(r: &[u8], at: usize, alpha: Option<u32>) -> Option<Bitmap> {
        let mut img = dib_at(r, u32_at(r, at) as usize, u32_at(r, at + 4) as usize, u32_at(r, at + 8) as usize, u32_at(r, at + 12) as usize)?;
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

    /// ExtTextOutW (or A): glyphs from the selected font along the
    /// baseline, advanced by the record's spacing (or the font's), aligned
    /// as the text alignment says, upright whatever way the mapping
    /// mode's y axis points.
    fn text_out(&mut self, player: &Player, canvas: &mut dyn Canvas, r: &[u8], wide: bool) {
        let reference = (i32_at(r, 36) as f32, i32_at(r, 40) as f32);
        let n = (u32_at(r, 44) as usize).min(8192);
        let (text_at, options, dx_at) = (u32_at(r, 48) as usize, u32_at(r, 52), u32_at(r, 72) as usize);
        let (l, t, rr, b) = (i32_at(r, 56) as f32, i32_at(r, 60) as f32, i32_at(r, 64) as f32, i32_at(r, 68) as f32);
        let rect = RectF::new(l, t, rr - l, b - t);
        // ETO_OPAQUE: the rectangle in the background colour.
        if options & 2 != 0 {
            self.fill_rect(player, canvas, rect, colorref(self.dc.bk_color));
        }
        let units: Vec<u32> = (0..n).map(|i| if wide { u16_at(r, text_at + 2 * i) as u32 } else { r.get(text_at + i).copied().unwrap_or(0) as u32 }).collect();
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
            face: b"System".to_vec(),
        });
        let Some(base) = ttfont::Font::realize_in(fonts::db(), &ttfont::State::default(), &lf) else { return };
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
        let step = if options & 0x2000 != 0 { 8 } else { 4 };
        let mut glyphs = Vec::with_capacity(n);
        let mut x = 0.0;
        for (i, &u) in units.iter().enumerate() {
            // ETO_GLYPH_INDEX: glyphs, not characters.
            let glyph = if options & 0x10 != 0 { u as u16 } else { font.base.glyph(u) };
            glyphs.push(text::Placed { font: 0, glyph, x, y: 0.0 });
            x += if dx_at != 0 { i32_at(r, dx_at + step * i) as f32 } else { font.base.data.horizontal(glyph).0 as f32 * scale };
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
        if let Some(p) = &self.dc.pen {
            let r = player.render(&self.to_device());
            r.draw_path(canvas, &path, p);
        }
    }

    fn play(&mut self, player: &mut Player, canvas: &mut dyn Canvas, all: &[(u32, &[u8])]) {
        for &(kind, r) in all {
            let points16 = |at: usize, n: usize| -> Vec<Pt> { (0..n.min(1 << 16)).map(|i| (u16_at(r, at + 4 * i) as i16 as f32, u16_at(r, at + 4 * i + 2) as i16 as f32)).collect() };
            let points32 = |at: usize, n: usize| -> Vec<Pt> { (0..n.min(1 << 16)).map(|i| (i32_at(r, at + 8 * i) as f32, i32_at(r, at + 8 * i + 4) as f32)).collect() };
            let rect = || {
                let (l, t, rr, b) = (i32_at(r, 8) as f32, i32_at(r, 12) as f32, i32_at(r, 16) as f32, i32_at(r, 20) as f32);
                (RectF::new(l, t, rr - l, b - t), RectF::new(l, t, rr - l - 1.0, b - t - 1.0))
            };
            match kind {
                9 => self.dc.window.1 = (i32_at(r, 8) as f32, i32_at(r, 12) as f32),
                10 => self.dc.window.0 = (i32_at(r, 8) as f32, i32_at(r, 12) as f32),
                11 => self.dc.viewport.1 = (i32_at(r, 8) as f32, i32_at(r, 12) as f32),
                12 => self.dc.viewport.0 = (i32_at(r, 8) as f32, i32_at(r, 12) as f32),
                17 => self.dc.map_mode = u32_at(r, 8),
                19 => self.dc.winding = u32_at(r, 8) == 2,
                27 => self.dc.position = (i32_at(r, 8) as f32, i32_at(r, 12) as f32),
                33 => self.saved.push((self.dc.clone(), player.clip.clone())),
                34 => {
                    let back = i32_at(r, 8);
                    let keep = if back < 0 { self.saved.len() as i32 + back } else { back - 1 };
                    if keep >= 0 && (keep as usize) < self.saved.len() {
                        (self.dc, player.clip) = self.saved[keep as usize].clone();
                        self.saved.truncate(keep as usize);
                    }
                }
                18 => self.dc.bk_mode = u32_at(r, 8),
                21 => self.dc.stretch_mode = u32_at(r, 8),
                22 => self.dc.text_align = u32_at(r, 8),
                24 => self.dc.text_color = u32_at(r, 8),
                25 => self.dc.bk_color = u32_at(r, 8),
                // EXTCREATEFONTINDIRECTW: (handle, LOGFONTW, ...).
                82 => {
                    let h = u32_at(r, 8) as usize;
                    if let Some(slot) = self.objects.get_mut(h) {
                        *slot = Some(GdiObj::Font(logfont_at(r, 12)));
                    }
                }
                83 | 84 => self.text_out(player, canvas, r, kind == 84),
                // Clips: INTERSECTCLIPRECT, EXCLUDECLIPRECT (logical
                // units), EXTSELECTCLIPRGN (device units), SELECTCLIPPATH.
                29 | 30 => {
                    let (fill, _) = rect();
                    player.set_clip(Region::Rect(fill), &self.to_device(), if kind == 30 { region::INTERSECT } else { region::EXCLUDE });
                }
                75 => {
                    let (size, mode) = (u32_at(r, 8) as usize, u32_at(r, 12));
                    if size < 32 {
                        if mode == 5 {
                            player.clip = player.base_clip.clone();
                        }
                        continue;
                    }
                    let count = (u32_at(r, 24) as usize).min(1 << 16);
                    let mut rgn = Region::Empty;
                    for i in 0..count {
                        let at = 48 + 16 * i;
                        let (l, t, rr, b) = (i32_at(r, at) as f32, i32_at(r, at + 4) as f32, i32_at(r, at + 8) as f32, i32_at(r, at + 12) as f32);
                        rgn = rgn.combine(region::UNION, Region::Rect(RectF::new(l, t, rr - l, b - t))).unwrap_or(Region::Empty);
                    }
                    player.set_clip(rgn, &IDENTITY, rgn_mode(mode));
                }
                67 => {
                    if let Some(mut path) = self.path.take() {
                        path.close_all();
                        path.winding = self.dc.winding;
                        player.set_clip(Region::Path(path), &self.to_device(), rgn_mode(u32_at(r, 8)));
                    }
                }
                // BITBLT, STRETCHBLT, ALPHABLEND: (bounds, dst x, y, cx,
                // cy, rop or blend, src x, y, transform, colour, usage,
                // bitmap offsets[, src cx, cy]).
                76 | 77 | 114 => {
                    let dst = RectF::new(i32_at(r, 24) as f32, i32_at(r, 28) as f32, i32_at(r, 32) as f32, i32_at(r, 36) as f32);
                    let rop = u32_at(r, 40);
                    if u32_at(r, 88) == 0 {
                        // No source: the brush, black or white.
                        let color = match rop {
                            0x0000_0042 => Some(0xFF00_0000),
                            0x00FF_0062 => Some(0xFFFF_FFFF),
                            _ => self.dc.brush.as_ref().and_then(|b| b.solid()),
                        };
                        if let Some(c) = color {
                            self.fill_rect(player, canvas, dst, c);
                        }
                        continue;
                    }
                    let Some(img) = Gdi::record_dib(r, 84, (kind == 114).then_some(rop)) else { continue };
                    let (sw, sh) = if kind == 76 { (dst.w, dst.h) } else { (i32_at(r, 100) as f32, i32_at(r, 104) as f32) };
                    self.blit(player, canvas, &img, dst, RectF::new(i32_at(r, 44) as f32, i32_at(r, 48) as f32, sw, sh));
                }
                // STRETCHDIBITS, SETDIBITSTODEVICE: (bounds, dst x, y, src
                // x, y, cx, cy, bitmap offsets, usage, ...): source rows
                // counted from the bottom of a bottom-up DIB.
                80 | 81 => {
                    let Some(img) = Gdi::record_dib(r, 48, None) else { continue };
                    let (sx, sy, sw, sh) = (i32_at(r, 32) as f32, i32_at(r, 36) as f32, i32_at(r, 40) as f32, i32_at(r, 44) as f32);
                    let bottom_up = i32_at(r, u32_at(r, 48) as usize + 8) > 0;
                    let sy = if bottom_up { img.height as f32 - sy - sh } else { sy };
                    let (dw, dh) = if kind == 81 { (i32_at(r, 72) as f32, i32_at(r, 76) as f32) } else { (sw, sh) };
                    self.blit(player, canvas, &img, RectF::new(i32_at(r, 24) as f32, i32_at(r, 28) as f32, dw, dh), RectF::new(sx, sy, sw, sh));
                }
                35 => self.dc.world = matrix_at(r, 8),
                36 => {
                    let m = matrix_at(r, 8);
                    self.dc.world = match u32_at(r, 32) {
                        1 => IDENTITY,
                        2 => m.then(&self.dc.world),
                        3 => self.dc.world.then(&m),
                        _ => m,
                    };
                }
                37 => {
                    let h = u32_at(r, 8);
                    let obj = if h & 0x8000_0000 != 0 { Some(stock(h & 0x7FFF_FFFF)) } else { self.objects.get(h as usize).cloned().flatten() };
                    match obj {
                        Some(GdiObj::Pen(p)) => self.dc.pen = p,
                        Some(GdiObj::Brush(b)) => self.dc.brush = b,
                        Some(GdiObj::Font(f)) => self.dc.font = Some(f),
                        None => {}
                    }
                }
                38 => {
                    let h = u32_at(r, 8) as usize;
                    let pen = gdi_pen(i32_at(r, 16) as f32, u32_at(r, 24), u32_at(r, 12));
                    if let Some(slot) = self.objects.get_mut(h) {
                        *slot = Some(GdiObj::Pen(pen));
                    }
                }
                39 => {
                    let h = u32_at(r, 8) as usize;
                    let (style, color, hatch) = (u32_at(r, 12), u32_at(r, 16), u32_at(r, 20));
                    let brush = match style {
                        0 => Some(Brush::Solid(colorref(color))),
                        2 => Some(Brush::Hatch { style: hatch.min(5), fore: colorref(color), back: 0 }),
                        _ => None,
                    };
                    if let Some(slot) = self.objects.get_mut(h) {
                        *slot = Some(GdiObj::Brush(brush));
                    }
                }
                40 => {
                    if let Some(slot) = self.objects.get_mut(u32_at(r, 8) as usize) {
                        *slot = None;
                    }
                }
                95 => {
                    let h = u32_at(r, 8) as usize;
                    let pen = if u32_at(r, 36) == 1 { None } else { gdi_pen(u32_at(r, 32) as f32, u32_at(r, 40), u32_at(r, 28)) };
                    if let Some(slot) = self.objects.get_mut(h) {
                        *slot = Some(GdiObj::Pen(pen));
                    }
                }
                42 | 43 => {
                    let (fill_rect, outline_rect) = rect();
                    let (mut fill, mut outline) = (Path::new(false), Path::new(false));
                    if kind == 43 {
                        fill.add_rectangle(fill_rect);
                        outline.add_rectangle(outline_rect);
                    } else {
                        fill.add_ellipse(fill_rect);
                        outline.add_ellipse(outline_rect);
                    }
                    self.shape(player, canvas, fill, outline);
                }
                54 => {
                    let to = (i32_at(r, 8) as f32, i32_at(r, 12) as f32);
                    let mut path = Path::new(false);
                    path.add_lines(&[self.dc.position, to]);
                    self.dc.position = to;
                    self.line(player, canvas, path);
                }
                2..=6 | 85..=89 => {
                    let n = u32_at(r, 24) as usize;
                    let pts = if kind <= 6 { points32(28, n) } else { points16(28, n) };
                    if pts.is_empty() {
                        continue;
                    }
                    let mut path = Path::new(false);
                    match kind {
                        3 | 86 => {
                            path.add_polygon(&pts);
                            self.shape(player, canvas, path.clone(), path);
                        }
                        2 | 85 => {
                            path.add_beziers(&pts);
                            self.line(player, canvas, path);
                        }
                        4 | 87 => {
                            path.add_lines(&pts);
                            self.line(player, canvas, path);
                        }
                        5 | 88 => {
                            let mut all = vec![self.dc.position];
                            all.extend(&pts);
                            path.add_beziers(&all);
                            self.dc.position = *pts.last().unwrap();
                            self.line(player, canvas, path);
                        }
                        _ => {
                            let mut all = vec![self.dc.position];
                            all.extend(&pts);
                            path.add_lines(&all);
                            self.dc.position = *pts.last().unwrap();
                            self.line(player, canvas, path);
                        }
                    }
                }
                // PolyPolyline, PolyPolygon (32- and 16-bit points).
                7 | 8 | 90 | 91 => {
                    let polys = u32_at(r, 24) as usize;
                    let counts: Vec<usize> = (0..polys.min(4096)).map(|i| u32_at(r, 32 + 4 * i) as usize).collect();
                    let mut at = 32 + 4 * counts.len();
                    let mut path = Path::new(false);
                    let wide = kind < 90;
                    for n in counts {
                        let pts = if wide { points32(at, n) } else { points16(at, n) };
                        at += if wide { 8 * n } else { 4 * n };
                        if kind == 91 || kind == 8 {
                            path.add_polygon(&pts);
                        } else {
                            path.new_figure = true;
                            path.add_lines(&pts);
                        }
                    }
                    if kind == 91 || kind == 8 {
                        self.shape(player, canvas, path.clone(), path);
                    } else {
                        self.line(player, canvas, path);
                    }
                }
                59 => {
                    let mut p = Path::new(self.dc.winding);
                    p.new_figure = true;
                    self.path = Some(p);
                }
                60 => {}
                61 => {
                    if let Some(p) = &mut self.path {
                        p.close_figure();
                    }
                }
                62..=64 => {
                    let Some(path) = self.path.take() else { continue };
                    let r = player.render(&self.to_device());
                    if kind != 64 {
                        if let Some(b) = &self.dc.brush {
                            let mut fill = path.clone();
                            fill.close_all();
                            fill.winding = self.dc.winding;
                            r.fill_path(canvas, &fill, b, r.smooth, None);
                        }
                    }
                    if kind != 62 {
                        if let Some(p) = &self.dc.pen {
                            r.draw_path(canvas, &path, p);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

// ── Recording ────────────────────────────────────────────────────────────

/// A metafile being recorded: (type, sink, frame in pixels or None).
pub fn recording(kind: u32, sink: Sink, frame: Option<RectF>) -> Bitmap {
    let (w, h) = frame.map_or((1, 1), |f| (f.w.max(1.0) as u32, f.h.max(1.0) as u32));
    let mut b = Bitmap::new(w.min(8192), h.min(8192), image::FORMAT_32BPP_ARGB, Vec::new());
    b.raw_format = image::RAW_EMF;
    let kind = if matches!(kind, TYPE_EMF | TYPE_EMF_PLUS_ONLY | TYPE_EMF_PLUS_DUAL) { kind } else { TYPE_EMF_PLUS_DUAL };
    b.metafile = Some(Box::new(Metafile {
        kind,
        file: Vec::new(),
        bounds: frame.unwrap_or_default(),
        dpi: (super::DPI, super::DPI),
        recording: Some(Recording { kind, sink, frame, drawn: RectF::default(), records: Vec::new(), world: None, clip: None, smooth: None, saves: 0, gdi: Vec::new(), gdi_clip: None, gdi_winding: None }),
    }));
    b
}

/// Object ids a recording uses: 0 the path, 1 the brush or pen, 2 an
/// image, these the clip and a filled region.
const CLIP_ID: u8 = 3;
const REGION_ID: u8 = 4;

/// GDI records' units: sixteenths of a pixel.
const GDI_SCALE: f32 = 16.0;

fn record(out: &mut Vec<u8>, kind: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(12 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

/// An object record, split into continued ones past 32 KB.
fn object(out: &mut Vec<u8>, id: u8, kind: u16, data: &[u8]) {
    let flags = kind << 8 | id as u16;
    const PIECE: usize = 32 * 1024;
    if data.len() <= PIECE {
        record(out, 0x4008, flags, data);
        return;
    }
    let mut chunks = data.chunks(PIECE).peekable();
    while let Some(chunk) = chunks.next() {
        if chunks.peek().is_some() {
            let mut d = (data.len() as u32).to_le_bytes().to_vec();
            d.extend_from_slice(chunk);
            record(out, 0x4008, flags | 0x8000, &d);
        } else {
            record(out, 0x4008, flags, chunk);
        }
    }
}

impl Recording {
    /// The state a drawing call needs recorded first: the transform (world
    /// to the metafile's pixels), the clip when it is a rectangle, and
    /// smoothing.
    fn prepare(&mut self, g: &Graphics) {
        let world = g.device();
        if self.world != Some(world) {
            let data: Vec<u8> = world.0.iter().flat_map(|v| v.to_le_bytes()).collect();
            record(&mut self.records, 0x402A, 0, &data);
            self.world = Some(world);
        }
        let clip = g.clip();
        if self.clip.as_ref() != Some(&clip) {
            record(&mut self.records, 0x4031, 0, &[]);
            if !clip.is_infinite() {
                // In device pixels: under an identity transform. A
                // rectangle as itself, any other shape as a region object.
                record(&mut self.records, 0x402B, 0, &[]);
                match &clip {
                    Region::Rect(r) => {
                        let data: Vec<u8> = [r.x, r.y, r.w, r.h].iter().flat_map(|v| v.to_le_bytes()).collect();
                        record(&mut self.records, 0x4032, 0, &data);
                    }
                    other => {
                        object(&mut self.records, CLIP_ID, 4, &region_bytes(other));
                        record(&mut self.records, 0x4034, CLIP_ID as u16, &[]);
                    }
                }
                let data: Vec<u8> = world.0.iter().flat_map(|v| v.to_le_bytes()).collect();
                record(&mut self.records, 0x402A, 0, &data);
            }
            self.clip = Some(clip);
        }
        let smooth = g.smooth();
        if self.smooth != Some(smooth) {
            record(&mut self.records, 0x401E, if smooth { 1 | 4 << 1 } else { 3 << 1 }, &[]);
            self.smooth = Some(smooth);
        }
    }

    fn grow(&mut self, bounds: RectF) {
        self.drawn = self.drawn.union(&bounds);
    }

    pub fn fill(&mut self, g: &Graphics, path: &Path, brush: &Brush) {
        if self.kind == TYPE_EMF {
            let polys = path.flatten(&g.device(), 0.2).into_iter().map(|(p, _)| p).collect();
            self.gdi_fill(g, polys, path.winding, brush);
            return;
        }
        self.prepare(g);
        self.grow(path.bounds(&g.device()));
        object(&mut self.records, 0, 3, &path_bytes(path));
        match brush {
            Brush::Solid(c) => record(&mut self.records, 0x4014, 0x8000, &c.to_le_bytes()),
            other => {
                object(&mut self.records, 1, 1, &brush_bytes(other));
                record(&mut self.records, 0x4014, 0, &1u32.to_le_bytes());
            }
        }
    }

    pub fn draw(&mut self, g: &Graphics, path: &Path, pen: &Pen) {
        if self.kind == TYPE_EMF {
            let polys = super::stroke_polys(&g.device(), g.page_factor(), path, pen);
            self.gdi_fill(g, polys, true, &pen.brush);
            return;
        }
        self.prepare(g);
        let b = path.bounds(&g.device());
        let half = pen.stroke.width.max(1.0) * g.device().scale_factor() / 2.0 + 1.0;
        self.grow(RectF::new(b.x - half, b.y - half, b.w + 2.0 * half, b.h + 2.0 * half));
        object(&mut self.records, 0, 3, &path_bytes(path));
        object(&mut self.records, 1, 2, &pen_bytes(pen));
        record(&mut self.records, 0x4015, 0, &1u32.to_le_bytes());
    }

    /// Fill a region (world units) through a brush.
    pub fn fill_region(&mut self, g: &Graphics, region: &Region, brush: &Brush) {
        if self.kind == TYPE_EMF {
            let mut device = region.clone();
            device.transform(&g.device());
            if device.is_infinite() {
                device = Region::Rect(self.frame.unwrap_or(self.drawn));
            }
            let polys = device.scans(&IDENTITY).into_iter().map(|(l, t, r, b)| RectF::new(l as f32, t as f32, (r - l) as f32, (b - t) as f32).corners().to_vec()).collect();
            self.gdi_fill(g, polys, false, brush);
            return;
        }
        self.prepare(g);
        if !region.is_infinite() {
            self.grow(region::transformed_bounds(&region.bounds(), &g.device()));
        }
        object(&mut self.records, REGION_ID, 4, &region_bytes(region));
        match brush {
            Brush::Solid(c) => record(&mut self.records, 0x4013, 0x8000 | REGION_ID as u16, &c.to_le_bytes()),
            other => {
                object(&mut self.records, 1, 1, &brush_bytes(other));
                record(&mut self.records, 0x4013, REGION_ID as u16, &1u32.to_le_bytes());
            }
        }
    }

    /// Fill a path within a rectangle (world units) besides the clip, as
    /// DrawString clips to its layout rectangle.
    pub fn fill_within(&mut self, g: &Graphics, path: &Path, brush: &Brush, within: Option<RectF>) {
        let Some(rc) = within else { return self.fill(g, path, brush) };
        if self.kind == TYPE_EMF {
            self.gdi_prepare(g);
            self.gdi_record(33, &[]);
            let mut r = Region::Rect(rc);
            r.transform(&g.device());
            self.gdi_clip_region(&r, 1);
            self.fill(g, path, brush);
            self.gdi_record(34, &(-1i32).to_le_bytes());
            return;
        }
        self.prepare(g);
        self.saves += 1;
        let id = self.saves;
        record(&mut self.records, 0x4025, 0, &id.to_le_bytes());
        let data: Vec<u8> = [rc.x, rc.y, rc.w, rc.h].iter().flat_map(|v| v.to_le_bytes()).collect();
        record(&mut self.records, 0x4032, (region::INTERSECT << 8) as u16, &data);
        self.fill(g, path, brush);
        record(&mut self.records, 0x4026, 0, &id.to_le_bytes());
    }

    pub fn clear(&mut self, color: u32) {
        if self.kind == TYPE_EMF {
            // GDI has no alpha: a clear to transparent leaves nothing.
            if color >> 24 != 0 {
                self.gdi_start();
                let frame = self.frame.unwrap_or(self.drawn);
                self.gdi_solid(vec![frame.corners().to_vec()], false, color);
            }
            return;
        }
        record(&mut self.records, 0x4009, 0, &color.to_le_bytes());
    }

    // ── EMF-only: GDI records ──

    fn gdi_record(&mut self, kind: u32, data: &[u8]) {
        let mut r = kind.to_le_bytes().to_vec();
        r.extend_from_slice(&((8 + data.len()) as u32).to_le_bytes());
        r.extend_from_slice(data);
        while r.len() % 4 != 0 {
            r.push(0);
        }
        let size = r.len() as u32;
        r[4..8].copy_from_slice(&size.to_le_bytes());
        self.gdi.push(r);
    }

    /// The world transform the GDI records are under: a sixteenth of a
    /// pixel a unit, so whole-number coordinates keep fractions of
    /// pixels.
    fn gdi_world(&mut self) {
        let data: Vec<u8> = [1.0 / GDI_SCALE, 0.0, 0.0, 1.0 / GDI_SCALE, 0.0, 0.0].iter().flat_map(|v: &f32| v.to_le_bytes()).collect();
        self.gdi_record(35, &data);
    }

    /// The transform, the null pen and HALFTONE stretching (pictures
    /// smoothed as GDI+ drew them), before the first record.
    fn gdi_start(&mut self) {
        if self.gdi.is_empty() {
            self.gdi_world();
            self.gdi_record(37, &0x8000_0008u32.to_le_bytes());
            self.gdi_record(21, &4u32.to_le_bytes());
        }
    }

    /// The state a drawing call needs: the clip when it changed.
    fn gdi_prepare(&mut self, g: &Graphics) {
        self.gdi_start();
        let clip = g.clip();
        if self.gdi_clip.as_ref() != Some(&clip) {
            self.gdi_clip_region(&clip, 5);
            self.gdi_clip = Some(clip);
        }
    }

    /// EXTSELECTCLIPRGN: a region (device pixels) as its rectangles,
    /// combined by `mode` (RGN_AND 1, RGN_COPY 5); none resets the clip.
    fn gdi_clip_region(&mut self, region: &Region, mode: u32) {
        if region.is_infinite() {
            self.gdi_record(75, &[0, 0, 0, 0, 5, 0, 0, 0]);
            return;
        }
        let rects = region.scans(&IDENTITY);
        let b = rects.iter().fold(None, |acc: Option<(i32, i32, i32, i32)>, r| Some(acc.map_or(*r, |a| (a.0.min(r.0), a.1.min(r.1), a.2.max(r.2), a.3.max(r.3))))).unwrap_or_default();
        let mut data = Vec::new();
        let size = 32 + 16 * rects.len() as u32;
        for v in [size, mode, 32, 1, rects.len() as u32, 16 * rects.len() as u32] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        for (l, t, r, bt) in core::iter::once(b).chain(rects) {
            for v in [l, t, r, bt] {
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
        self.gdi_record(75, &data);
    }

    /// Fill polygons (device pixels) through a brush: an opaque colour as
    /// a GDI brush and PolyPolygon; anything else (gradients, textures,
    /// hatches, translucent colours) as the pixels it paints, alpha
    /// blended.
    fn gdi_fill(&mut self, g: &Graphics, polys: Vec<Vec<Pt>>, winding: bool, brush: &Brush) {
        self.gdi_prepare(g);
        match brush.solid() {
            Some(c) if c >> 24 == 0xFF => return self.gdi_solid(polys, winding, c),
            Some(c) if c >> 24 == 0 => return,
            _ => {}
        }
        let bounds = RectF::bounding(polys.iter().flatten().copied());
        let frame = self.frame.unwrap_or(RectF::new(-4096.0, -4096.0, 8192.0, 8192.0));
        let (x0, y0, x1, y1) = region::rect_bounds(bounds.intersect(&frame));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        self.grow(RectF::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32));
        let mut bitmap = Bitmap::blank((x1 - x0) as u32, (y1 - y0) as u32, image::FORMAT_32BPP_ARGB);
        let mut r = Render::of(g);
        let d = r.offset;
        r.clip = Region::Infinite;
        r.copy = false;
        r.to_world = Matrix::translate(x0 as f32, y0 as f32).then(&g.raster().invert().unwrap_or(IDENTITY));
        let shifted: Vec<Vec<Pt>> = polys.into_iter().map(|p| p.into_iter().map(|(x, y)| (x + d - x0 as f32, y + d - y0 as f32)).collect()).collect();
        r.fill_polys(&mut super::BitmapCanvas(&mut bitmap), &shifted, winding, r.smooth, brush, None);
        let (w, h) = (bitmap.width as f32, bitmap.height as f32);
        self.gdi_dib(&bitmap, (x0, y0, x1 - x0, y1 - y0), RectF::new(0.0, 0.0, w, h));
    }

    /// An opaque colour's fill: brush, PolyPolygon (in sixteenths), and
    /// the brush deleted.
    fn gdi_solid(&mut self, polys: Vec<Vec<Pt>>, winding: bool, color: u32) {
        let polys: Vec<Vec<Pt>> = polys.into_iter().filter(|p| p.len() >= 3).collect();
        if polys.is_empty() {
            return;
        }
        let bounds = RectF::bounding(polys.iter().flatten().copied());
        self.grow(bounds);
        if self.gdi_winding != Some(winding) {
            self.gdi_record(19, &(if winding { 2u32 } else { 1 }).to_le_bytes());
            self.gdi_winding = Some(winding);
        }
        let colorref = (color >> 16 & 0xFF) | (color & 0xFF00) | (color & 0xFF) << 16;
        let words = |v: &[u32]| v.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        self.gdi_record(39, &words(&[1, 0, colorref, 0]));
        self.gdi_record(37, &words(&[1]));
        let mut data = Vec::new();
        let (l, t, r, b) = region::rect_bounds(bounds);
        for v in [l, t, r - 1, b - 1] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let count: usize = polys.iter().map(Vec::len).sum();
        data.extend_from_slice(&(polys.len() as u32).to_le_bytes());
        data.extend_from_slice(&(count as u32).to_le_bytes());
        for p in &polys {
            data.extend_from_slice(&(p.len() as u32).to_le_bytes());
        }
        for &(x, y) in polys.iter().flatten() {
            data.extend_from_slice(&((x * GDI_SCALE).round() as i32).to_le_bytes());
            data.extend_from_slice(&((y * GDI_SCALE).round() as i32).to_le_bytes());
        }
        self.gdi_record(8, &data);
        // The white stock brush back in, then ours deleted.
        self.gdi_record(37, &words(&[0x8000_0000]));
        self.gdi_record(40, &words(&[1]));
    }

    /// A bitmap's `src` onto a rectangle of device pixels (x, y, w, h):
    /// STRETCHDIBITS when it is opaque, else ALPHABLEND (premultiplied,
    /// per-pixel alpha). 32 bits a pixel, top row first.
    fn gdi_dib(&mut self, bitmap: &Bitmap, dst: (i32, i32, i32, i32), src: RectF) {
        let opaque = bitmap.pixels.iter().all(|p| p >> 24 == 0xFF);
        let (w, h) = (bitmap.width, bitmap.height);
        let mut bmi = Vec::with_capacity(40);
        for v in [40u32, w, (h as i32).wrapping_neg() as u32] {
            bmi.extend_from_slice(&v.to_le_bytes());
        }
        bmi.extend_from_slice(&1u16.to_le_bytes());
        bmi.extend_from_slice(&32u16.to_le_bytes());
        for v in [0u32, w * h * 4, 3780, 3780, 0, 0] {
            bmi.extend_from_slice(&v.to_le_bytes());
        }
        let bits: Vec<u8> = bitmap.pixels.iter().flat_map(|&p| (if opaque { p } else { image::premultiply(p) }).to_le_bytes()).collect();
        let s = GDI_SCALE as i32;
        let (dx, dy, dw, dh) = (dst.0 * s, dst.1 * s, dst.2 * s, dst.3 * s);
        let (sx, sy, sw, sh) = (src.x.round() as i32, src.y.round() as i32, src.w.round() as i32, src.h.round() as i32);
        let mut data = Vec::new();
        for v in [dst.0, dst.1, dst.0 + dst.2 - 1, dst.1 + dst.3 - 1] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let put = |data: &mut Vec<u8>, v: i32| data.extend_from_slice(&v.to_le_bytes());
        if opaque {
            // (dst x, y, src x, y, cx, cy, offsets, usage, rop, dst cx, cy)
            for v in [dx, dy, sx, sy, sw, sh, 80, 40, 120, bits.len() as i32, 0, 0x00CC_0020, dw, dh] {
                put(&mut data, v);
            }
        } else {
            // (dst x, y, cx, cy, blend, src x, y, transform, colour,
            // usage, offsets, src cx, cy)
            for v in [dx, dy, dw, dh, 0x01FF_0000, sx, sy] {
                put(&mut data, v);
            }
            for v in [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0] {
                data.extend_from_slice(&v.to_le_bytes());
            }
            for v in [0, 0, 108, 40, 148, bits.len() as i32, sw, sh] {
                put(&mut data, v);
            }
        }
        data.extend(bmi);
        data.extend(bits);
        self.gdi_record(if opaque { 81 } else { 114 }, &data);
    }

    /// An image onto a parallelogram (device pixels): drawn under a world
    /// transform that takes its source rectangle there.
    fn gdi_image(&mut self, g: &Graphics, bitmap: &Bitmap, src: RectF, dst: [Pt; 3]) {
        self.gdi_prepare(g);
        let (sw, sh) = (src.w.round().max(1.0), src.h.round().max(1.0));
        let (p0, p1, p2) = (dst[0], dst[1], dst[2]);
        let m = [(p1.0 - p0.0) / sw, (p1.1 - p0.1) / sw, (p2.0 - p0.0) / sh, (p2.1 - p0.1) / sh, p0.0, p0.1];
        // Its unit a sixteenth of a source pixel, as everywhere else.
        let data: Vec<u8> = m.iter().map(|v| v / GDI_SCALE).enumerate().map(|(i, v)| if i >= 4 { v * GDI_SCALE } else { v }).flat_map(|v| v.to_le_bytes()).collect();
        self.gdi_record(35, &data);
        let mut opaque = bitmap.clone();
        if bitmap.metafile.is_some() {
            opaque.metafile = None;
        }

        self.gdi_dib(&opaque, (0, 0, sw as i32, sh as i32), src);
        self.gdi_world();
    }

    pub fn image(&mut self, g: &Graphics, bitmap: &Bitmap, src: RectF, dst: [Pt; 3]) {
        let device = g.device();
        let p3 = (dst[1].0 + dst[2].0 - dst[0].0, dst[1].1 + dst[2].1 - dst[0].1);
        self.grow(RectF::bounding([dst[0], dst[1], dst[2], p3].map(|p| device.apply(p))));
        if self.kind == TYPE_EMF {
            self.gdi_image(g, bitmap, src, dst.map(|p| device.apply(p)));
            return;
        }
        self.prepare(g);
        object(&mut self.records, 2, 5, &image_bytes(bitmap));
        let mut data = Vec::new();
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&super::UNIT_PIXEL.to_le_bytes());
        for v in [src.x, src.y, src.w, src.h] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend_from_slice(&3u32.to_le_bytes());
        for (x, y) in dst {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
        }
        record(&mut self.records, 0x401B, 2, &data);
    }

    /// The EMF file of what was recorded.
    pub fn finish(&self) -> Metafile {
        let frame = self.frame.unwrap_or(self.drawn);
        let dpi = super::DPI;
        let mut plus = Vec::new();
        let header_data: Vec<u8> = [PLUS_VERSION, 1, dpi as u32, dpi as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        let dual = self.kind == TYPE_EMF_PLUS_DUAL;
        record(&mut plus, 0x4001, u16::from(dual), &header_data);
        let mut page = Vec::new();
        record(&mut page, 0x4030, super::UNIT_PIXEL as u16, &1f32.to_le_bytes());
        let mut body = page;
        body.extend_from_slice(&self.records);
        record(&mut body, 0x4002, 0, &[]);
        let comment = |payload: &[u8]| -> Vec<u8> {
            let mut c = Vec::new();
            let data_size = 4 + payload.len();
            let size = (12 + data_size + 3) & !3;
            c.extend_from_slice(&70u32.to_le_bytes());
            c.extend_from_slice(&(size as u32).to_le_bytes());
            c.extend_from_slice(&(data_size as u32).to_le_bytes());
            c.extend_from_slice(&EMF_PLUS.to_le_bytes());
            c.extend_from_slice(payload);
            c.resize(size, 0);
            c
        };
        let mut records_out = Vec::new();
        if self.kind == TYPE_EMF {
            records_out.extend(self.gdi.iter().cloned());
        } else {
            records_out.push(comment(&plus));
            records_out.push(comment(&body));
        }
        let mut eof = Vec::new();
        for v in [14u32, 20, 0, 16, 20] {
            eof.extend_from_slice(&v.to_le_bytes());
        }
        records_out.push(eof);
        // The header: bounds in pixels, frame in 0.01 mm, a 96-DPI
        // reference device.
        let (device, micrometres) = ((1920i32, 1080i32), (508_000u32, 285_750u32));
        let to_hmm = |v: f32| (v * 2540.0 / dpi).round() as i32;
        let total: usize = 108 + records_out.iter().map(Vec::len).sum::<usize>();
        let mut head = Vec::with_capacity(108);
        for v in [1u32, 108] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        let r = |v: f32| v.round() as i32;
        for v in [r(frame.x), r(frame.y), r(frame.right()) - 1, r(frame.bottom()) - 1, to_hmm(frame.x), to_hmm(frame.y), to_hmm(frame.right()), to_hmm(frame.bottom())] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        for v in [EMF_SIGNATURE, 0x10000, total as u32, records_out.len() as u32 + 1] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        // Handles: the reserved one, and the brush.
        head.extend_from_slice(&2u16.to_le_bytes());
        head.extend_from_slice(&0u16.to_le_bytes());
        for v in [0u32, 0, 0] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        for v in [device.0, device.1, (micrometres.0 / 1000) as i32, (micrometres.1 / 1000) as i32] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0u32, 0, 0, micrometres.0, micrometres.1] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        let mut file = head;
        for rec in records_out {
            file.extend(rec);
        }
        Metafile { kind: self.kind, file, bounds: RectF::new(frame.x.round(), frame.y.round(), frame.w.round(), frame.h.round()), dpi: (dpi, dpi), recording: None }
    }
}

/// End a recording: the metafile as an image, and the file to write where.
pub fn finish(bitmap: &Bitmap) -> Option<(Bitmap, Sink, Vec<u8>)> {
    let rec = bitmap.metafile.as_ref()?.recording.as_ref()?;
    let mf = rec.finish();
    let file = mf.file.clone();
    let sink = rec.sink.clone();
    Some((as_image(mf), sink, file))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn record_scene() -> Bitmap {
        let mut b = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 30.0)));
        let mut g = Graphics::new(Target::Image(0));
        let rec = b.metafile.as_mut().unwrap().recording.as_mut().unwrap();
        rec.clear(0xFFFF_FFFF);
        let mut path = Path::new(false);
        path.add_rectangle(RectF::new(5.0, 5.0, 10.0, 10.0));
        rec.fill(&g, &path, &Brush::Solid(0xFFFF_0000));
        g.state.world = Matrix::translate(20.0, 0.0);
        let mut line = Path::new(false);
        line.add_lines(&[(0.0, 20.0), (15.0, 20.0)]);
        let pen = Pen { stroke: Stroke { width: 4.0, ..Stroke::default() }, brush: Brush::Solid(0xFF00_00FF), unit: super::super::UNIT_PIXEL, transform: IDENTITY };
        rec.draw(&g, &line, &pen);
        finish(&b).unwrap().0
    }

    #[test]
    fn a_recording_plays_back_at_its_size_and_scaled() {
        let image = record_scene();
        assert_eq!((image.width, image.height), (40, 30));
        let mf = image.metafile.as_ref().unwrap();
        assert!(is_emf(&mf.file));
        assert_eq!(mf.kind, TYPE_EMF_PLUS_ONLY);
        let at = |b: &Bitmap, x: i32, y: i32| b.get(x, y).unwrap();
        assert_eq!(at(&image, 10, 10), 0xFFFF_0000);
        assert_eq!(at(&image, 2, 2), 0xFFFF_FFFF);
        assert_eq!(at(&image, 25, 20), 0xFF00_00FF, "the line, moved by the world transform");
        assert_eq!(at(&image, 25, 24), 0xFFFF_FFFF);
        // Read back from its file and drawn twice as big.
        let again = decode(&mf.file).expect("our EMF reads");
        assert_eq!(again.metafile.as_ref().unwrap().bounds, RectF::new(0.0, 0.0, 40.0, 30.0));
        let mut big = Bitmap::blank(80, 60, image::FORMAT_32BPP_ARGB);
        let base = Render::of(&Graphics::new(Target::Image(0)));
        play(&mut super::super::BitmapCanvas(&mut big), &base, again.metafile.as_ref().unwrap(), [(0.0, 0.0), (80.0, 0.0), (0.0, 60.0)], RectF::new(0.0, 0.0, 40.0, 30.0));
        assert_eq!(at(&big, 20, 20), 0xFFFF_0000);
        assert_eq!(at(&big, 9, 9), 0xFFFF_FFFF);
        assert_eq!(at(&big, 11, 11), 0xFFFF_0000);
        assert_eq!(at(&big, 50, 37), 0xFF00_00FF, "4 px wide, scaled to 8");
        assert_eq!(at(&big, 50, 45), 0xFFFF_FFFF);
        let header = header_bytes(again.metafile.as_ref().unwrap());
        assert_eq!(header.len(), 140);
        assert_eq!(u32_at(&header, 0), TYPE_EMF_PLUS_ONLY);
        assert_eq!(f32_at(&header, 16), 96.0);
        assert_eq!(i32_at(&header, 32), 40);
    }

    #[test]
    fn pens_and_brushes_survive_their_records() {
        let pen = Pen {
            stroke: Stroke { width: 3.0, start_cap: geom::CAP_ROUND, join: geom::JOIN_BEVEL, dash_style: geom::DASH_CUSTOM, dashes: vec![2.0, 1.0], alignment: 1, compound: vec![0.0, 0.25, 0.75, 1.0], ..Stroke::default() },
            brush: Brush::Hatch { style: 4, fore: 1, back: 2 },
            unit: 2,
            transform: Matrix::scale(1.0, 2.0),
        };
        let back = parse_pen(&pen_bytes(&pen)).unwrap();
        assert_eq!(back.stroke, pen.stroke);
        assert_eq!((back.unit, back.transform), (2, pen.transform));
        assert!(matches!(back.brush, Brush::Hatch { style: 4, fore: 1, back: 2 }));
        // A diagonal gradient keeps its colour at each point.
        let rect = RectF::new(0.0, 0.0, 100.0, 50.0);
        let l = Linear { rect, colors: [0xFF00_0000, 0xFFFF_FFFF], to_t: super::super::paint::t_at_angle(rect, 30.0, false), wrap: 0, transform: Matrix::translate(5.0, 0.0), blend: vec![], preset: vec![], gamma: false };
        let brush = Brush::Linear(l);
        let again = parse_brush(&brush_bytes(&brush)).unwrap();
        for (x, y) in [(10, 10), (60, 30), (90, 45)] {
            let (a, b) = (brush.sample(x, y, &IDENTITY), again.sample(x, y, &IDENTITY));
            assert!((a as i32 & 0xFF) - (b as i32 & 0xFF) <= 1 && (b as i32 & 0xFF) - (a as i32 & 0xFF) <= 1, "({x}, {y}): {a:08x} {b:08x}");
        }
    }

    #[test]
    fn gdi_records_play_through_the_mapping_mode() {
        // A 20x20-pixel EMF: a red brush, a null pen, Rectangle(2,2,10,10)
        // in a window of 0..10 mapped to a viewport of 0..20.
        let mut recs: Vec<Vec<u8>> = Vec::new();
        let rec = |kind: u32, words: &[u32]| {
            let mut r = kind.to_le_bytes().to_vec();
            r.extend_from_slice(&((8 + 4 * words.len()) as u32).to_le_bytes());
            for w in words {
                r.extend_from_slice(&w.to_le_bytes());
            }
            r
        };
        recs.push(rec(17, &[8]));
        recs.push(rec(9, &[10, 10]));
        recs.push(rec(11, &[20, 20]));
        recs.push(rec(39, &[1, 0, 0x0000_00FF, 0]));
        recs.push(rec(37, &[1]));
        recs.push(rec(37, &[0x8000_0008]));
        recs.push(rec(43, &[2, 2, 10, 10]));
        recs.push(rec(14, &[0, 16, 20]));
        let mut file = Vec::new();
        file.extend_from_slice(&1u32.to_le_bytes());
        file.extend_from_slice(&88u32.to_le_bytes());
        for v in [0i32, 0, 19, 19, 0, 0, 529, 529] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        for v in [EMF_SIGNATURE, 0x10000, 0, 0] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        file.extend_from_slice(&[0; 16]);
        for v in [960i32, 960, 254, 254] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        for r in recs {
            file.extend(r);
        }
        let image = decode(&file).expect("an EMF");
        assert_eq!(image.metafile.as_ref().unwrap().kind, TYPE_EMF);
        assert_eq!((image.width, image.height), (20, 20));
        assert_eq!(image.get(10, 10), Some(0xFFFF_0000));
        assert_eq!(image.get(5, 5), Some(0xFFFF_0000));
        assert_eq!(image.get(3, 3), Some(0), "outside");
        assert_eq!(image.get(19, 19), Some(0xFFFF_0000), "to the frame's edge: (10, 10) is 20 px");
    }

    /// A `w`x`h`-pixel EMF (96-DPI reference device) of GDI records.
    fn emf_of(w: i32, h: i32, records: &[Vec<u8>]) -> Vec<u8> {
        let mut file = Vec::new();
        file.extend_from_slice(&1u32.to_le_bytes());
        file.extend_from_slice(&88u32.to_le_bytes());
        let hmm = |v: i32| (v as f32 * 2540.0 / 96.0).round() as i32;
        for v in [0, 0, w - 1, h - 1, 0, 0, hmm(w), hmm(h)] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        for v in [EMF_SIGNATURE, 0x10000, 0, 0] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        file.extend_from_slice(&[0; 16]);
        for v in [960i32, 960, 254, 254] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        for r in records {
            file.extend_from_slice(r);
        }
        file.extend(gdi(14, &[0, 16, 20]));
        file
    }

    /// A GDI record of 32-bit words, then raw bytes.
    fn gdi(kind: u32, words: &[i32]) -> Vec<u8> {
        gdi_raw(kind, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>())
    }

    fn gdi_raw(kind: u32, data: &[u8]) -> Vec<u8> {
        let mut r = kind.to_le_bytes().to_vec();
        r.extend_from_slice(&((8 + data.len()) as u32).to_le_bytes());
        r.extend_from_slice(data);
        r
    }

    /// Pixels in `area` darker than mid-grey and opaque.
    fn ink(b: &Bitmap, area: (i32, i32, i32, i32)) -> usize {
        (area.1..area.3).flat_map(|y| (area.0..area.2).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y).is_some_and(|p| p >> 24 > 0x80 && (p >> 8 & 0xFF) < 0x80)).count()
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect()
    }

    #[test]
    fn emf_plus_text_plays_from_font_and_string_records() {
        let mut rec = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 120.0, 80.0))).metafile.unwrap().recording.unwrap();
        rec.clear(0xFFFF_FFFF);
        let font = FontObj { family: "Arial".into(), size: 20.0, style: 0, unit: super::super::UNIT_PIXEL };
        object(&mut rec.records, 5, 6, &font_bytes(&font));
        assert_eq!(parse_font(&font_bytes(&font)), Some(font));
        // A centred format.
        let format = StringFormat { align: text::CENTER, ..StringFormat::default() };
        object(&mut rec.records, 6, 7, &format_bytes(&format));
        assert_eq!(parse_format(&format_bytes(&format)).align, text::CENTER);
        // DrawString "IIII" in (0, 0, 120, 30), black, centred.
        let mut data = Vec::new();
        for v in [0xFF00_0000u32, 6, 4] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0.0f32, 0.0, 120.0, 30.0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend(utf16("IIII"));
        record(&mut rec.records, 0x401C, 0x8000 | 5, &data);
        // DrawDriverString "II" from (10, 70): characters, advanced by
        // the font.
        let mut data = Vec::new();
        for v in [0xFF00_0000u32, 1 | 4, 0, 2] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend(utf16("II"));
        for v in [10.0f32, 70.0, 0.0, 0.0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        record(&mut rec.records, 0x4036, 0x8000 | 5, &data);
        let image = as_image(rec.finish());
        assert!(ink(&image, (40, 0, 80, 30)) > 20, "the string, centred");
        assert_eq!(ink(&image, (0, 0, 35, 30)) + ink(&image, (85, 0, 120, 30)), 0, "nothing far from the middle");
        assert!(ink(&image, (10, 50, 30, 72)) > 10, "the glyphs above their baseline");
        assert_eq!(ink(&image, (35, 40, 120, 80)), 0);
    }

    #[test]
    fn regions_clips_and_layout_clips_record_and_play() {
        let mut b = recording(TYPE_EMF_PLUS_DUAL, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 40.0)));
        let mut g = Graphics::new(Target::Image(0));
        let rec = b.metafile.as_mut().unwrap().recording.as_mut().unwrap();
        // A region of two rectangles; a fill clipped to an ellipse; a
        // fill clipped to a layout rectangle.
        let two = Region::Rect(RectF::new(0.0, 0.0, 10.0, 10.0)).combine(region::UNION, Region::Rect(RectF::new(30.0, 0.0, 10.0, 10.0))).unwrap();
        rec.fill_region(&g, &two, &Brush::Solid(0xFFFF_0000));
        let mut ellipse = Path::new(false);
        ellipse.add_ellipse(RectF::new(0.0, 10.0, 20.0, 20.0));
        g.state.clip = Region::Path(ellipse);
        let mut square = Path::new(false);
        square.add_rectangle(RectF::new(0.0, 10.0, 20.0, 20.0));
        rec.fill(&g, &square, &Brush::Solid(0xFF00_00FF));
        g.state.clip = Region::Infinite;
        let mut wide = Path::new(false);
        wide.add_rectangle(RectF::new(20.0, 30.0, 20.0, 10.0));
        rec.fill_within(&g, &wide, &Brush::Solid(0xFF00_FF00), Some(RectF::new(25.0, 30.0, 5.0, 10.0)));
        let image = finish(&b).unwrap().0;
        let at = |x, y| image.get(x, y).unwrap();
        assert_eq!((at(5, 5), at(35, 5), at(20, 5)), (0xFFFF_0000, 0xFFFF_0000, 0), "two rectangles, nothing between");
        assert_eq!(at(10, 20), 0xFF00_00FF, "inside the ellipse");
        assert_eq!(at(1, 11), 0, "the square's corner, outside it");
        assert_eq!((at(27, 35), at(22, 35), at(35, 35)), (0xFF00_FF00, 0, 0), "only within the layout rectangle");
        // As records: FillRegion, a region object and SetClipRegion, a
        // saved state around the layout clip.
        let mf = image.metafile.as_ref().unwrap();
        let kinds: Vec<u16> = records(&mf.file).iter().filter(|r| r.0 == 70).flat_map(|r| plus_records(r.1)).map(|p| p.0).collect();
        for k in [0x4013, 0x4034, 0x4025, 0x4026] {
            assert!(kinds.contains(&k), "{k:x} in {kinds:x?}");
        }
        let back = parse_region(&region_bytes(&two)).unwrap();
        assert_eq!(back, two);
    }

    #[test]
    fn custom_caps_survive_pen_records() {
        let mut fill = Path::new(false);
        fill.add_polygon(&[(-1.0, 0.0), (0.0, 1.0), (1.0, 0.0)]);
        let mut start = geom::CustomCap::new(Some(fill.clone()), None, geom::CAP_ROUND, 0.5);
        start.width_scale = 2.0;
        let mut arrow = geom::CustomCap::arrow(4.0, 3.0, true);
        if let Some(a) = arrow.arrow.as_mut() {
            a.middle_inset = 1.0;
        }
        arrow.update_arrow();
        let pen = Pen {
            stroke: Stroke { width: 2.0, start_cap: geom::CAP_CUSTOM, end_cap: geom::CAP_CUSTOM, custom_start: Some(start.clone()), custom_end: Some(arrow.clone()), ..Stroke::default() },
            brush: Brush::Solid(0xFF00_0000),
            unit: 2,
            transform: IDENTITY,
        };
        let back = parse_pen(&pen_bytes(&pen)).unwrap();
        assert_eq!((back.stroke.start_cap, back.stroke.end_cap), (geom::CAP_CUSTOM, geom::CAP_CUSTOM));
        let s = back.stroke.custom_start.unwrap();
        assert_eq!((s.base_cap, s.base_inset, s.width_scale, s.arrow), (geom::CAP_ROUND, 0.5, 2.0, None));
        assert_eq!(s.fill.as_ref().map(|p| (&p.points, &p.types)), Some((&fill.points, &fill.types)));
        let e = back.stroke.custom_end.unwrap();
        assert_eq!(e.arrow, arrow.arrow);
        assert_eq!(e.base_inset, arrow.base_inset);
        assert_eq!(e.fill.map(|p| p.points), arrow.fill.map(|p| p.points));
        // Played, the arrow is drawn: ink beyond the line's end.
        let mut b = recording(TYPE_EMF_PLUS_ONLY, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 20.0)));
        let g = Graphics::new(Target::Image(0));
        let mut line = Path::new(false);
        line.add_lines(&[(5.0, 10.0), (30.0, 10.0)]);
        b.metafile.as_mut().unwrap().recording.as_mut().unwrap().draw(&g, &line, &pen);
        let image = finish(&b).unwrap().0;
        assert_eq!(image.get(24, 11).map(|p| p >> 24), Some(0xFF), "the arrow, wider than the line");
        assert_eq!(image.get(31, 10), Some(0), "nothing past its tip");
    }

    #[test]
    fn emf_only_recordings_are_gdi_records() {
        let mut b = recording(TYPE_EMF, Sink::Memory, Some(RectF::new(0.0, 0.0, 40.0, 30.0)));
        let mut g = Graphics::new(Target::Image(0));
        let rec = b.metafile.as_mut().unwrap().recording.as_mut().unwrap();
        rec.clear(0xFFFF_FFFF);
        let mut path = Path::new(false);
        path.add_rectangle(RectF::new(2.5, 2.5, 10.0, 10.0));
        rec.fill(&g, &path, &Brush::Solid(0xFFFF_0000));
        // A gradient, and a picture with a transparent pixel, turned.
        let rect = RectF::new(20.0, 0.0, 20.0, 10.0);
        let l = Linear { rect, colors: [0xFF00_0000, 0xFF00_00FF], to_t: super::super::paint::t_at_angle(rect, 0.0, false), wrap: 0, transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
        let mut band = Path::new(false);
        band.add_rectangle(rect);
        rec.fill(&g, &band, &Brush::Linear(l));
        let picture = Bitmap::new(2, 1, image::FORMAT_32BPP_ARGB, vec![0xFF00_FF00, 0]);
        g.state.world = Matrix::translate(30.0, 20.0);
        rec.image(&g, &picture, RectF::new(0.0, 0.0, 2.0, 1.0), [(0.0, 0.0), (0.0, 8.0), (-8.0, 0.0)]);
        // A line through a clip.
        g.state.world = IDENTITY;
        g.state.clip = Region::Rect(RectF::new(0.0, 20.0, 10.0, 10.0));
        let mut line = Path::new(false);
        line.add_lines(&[(0.0, 25.0), (20.0, 25.0)]);
        let pen = Pen { stroke: Stroke { width: 4.0, ..Stroke::default() }, brush: Brush::Solid(0xFF00_0000), unit: 2, transform: IDENTITY };
        rec.draw(&g, &line, &pen);
        let (image, _, file) = finish(&b).unwrap();
        let mf = header(&file).unwrap();
        assert_eq!(mf.kind, TYPE_EMF, "no EMF+ header");
        let kinds: Vec<u32> = records(&file).iter().map(|r| r.0).collect();
        assert!(!kinds.contains(&70), "no GDI comments: {kinds:?}");
        for k in [8, 21, 75, 81, 114] {
            assert!(kinds.contains(&k), "record {k} in {kinds:?}");
        }
        let at = |x, y| image.get(x, y).unwrap();
        assert_eq!((at(3, 3), at(11, 11), at(1, 1), at(13, 13)), (0xFFFF_0000, 0xFFFF_0000, 0xFFFF_FFFF, 0xFFFF_FFFF));
        let (left, right) = (at(21, 5), at(38, 5));
        assert!(left & 0xFF < 0x30 && right & 0xFF > 0xD0, "the gradient: {left:08x} {right:08x}");
        // Turned a quarter: the green pixel above the transparent one
        // (smoothed into each other across the middle, as GDI+ would).
        assert_eq!(at(25, 21), 0xFF00_FF00);
        assert_eq!(at(25, 26), 0xFFFF_FFFF, "transparent: the white below");
        assert_eq!((at(5, 25), at(15, 25)), (0xFF00_0000, 0xFFFF_FFFF), "clipped");
    }

    #[test]
    fn gdi_text_and_bitmaps_play() {
        // A font 20 px high, black, transparent background: "II" at
        // (4, 2), top-aligned.
        // (handle, LOGFONTW: height, width, escapement, orientation,
        // weight, eight bytes, face name).
        let mut lf: Vec<u8> = [1i32, -20, 0, 0, 0, 400].iter().flat_map(|w| w.to_le_bytes()).collect();
        lf.extend_from_slice(&[0; 8]);
        lf.extend(utf16("Arial"));
        lf.resize(4 + 92, 0);
        let mut text = Vec::new();
        for v in [0i32, 0, 30, 30, 1, 0, 0, 4, 2, 2, 76, 0, 0, 0, 30, 30, 0] {
            text.extend_from_slice(&v.to_le_bytes());
        }
        text.extend(utf16("II"));
        // A 2x2 bottom-up 24-bit DIB (bottom row blue, top row red),
        // stretched over (20, 0, 10, 10).
        let mut bmi = Vec::new();
        for v in [40i32, 2, 2] {
            bmi.extend_from_slice(&v.to_le_bytes());
        }
        bmi.extend_from_slice(&1u16.to_le_bytes());
        bmi.extend_from_slice(&24u16.to_le_bytes());
        bmi.extend_from_slice(&[0; 24]);
        let bits = [255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0];
        let mut dib = Vec::new();
        for v in [0i32, 0, 30, 10, 20, 0, 0, 0, 2, 2, 80, 40, 120, 16, 0, 0x00CC_0020, 10, 10] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend(bmi);
        dib.extend(bits);
        let records = [
            gdi(24, &[0]),
            gdi(18, &[1]),
            gdi_raw(82, &lf),
            gdi(37, &[1]),
            gdi_raw(84, &text),
            gdi_raw(81, &dib),
            // A green brush, PATCOPY with no source over (0, 25, 10, 5).
            gdi(39, &[2, 0, 0x00_FF00, 0]),
            gdi(37, &[2]),
            gdi(76, &[0, 0, 0, 0, 0, 25, 10, 5, 0x00F0_0021, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ];
        let image = decode(&emf_of(40, 30, &records)).unwrap();
        assert!(ink(&image, (4, 2, 18, 24)) > 15, "the text, below its top");
        assert_eq!(ink(&image, (0, 0, 4, 30)), 0);
        assert_eq!(image.get(24, 2), Some(0xFFFF_0000), "the top row");
        assert_eq!(image.get(24, 8), Some(0xFF00_00FF), "the bottom row, first in the DIB");
        assert_eq!(image.get(5, 27), Some(0xFF00_FF00), "the brush");
    }

    #[test]
    fn gdi_stretches_by_whole_pixels_unless_halftone() {
        // A 2x1 DIB (red, blue) stretched over (0, 0, 20, 10).
        let mut bmi = Vec::new();
        for v in [40i32, 2, 1] {
            bmi.extend_from_slice(&v.to_le_bytes());
        }
        bmi.extend_from_slice(&1u16.to_le_bytes());
        bmi.extend_from_slice(&24u16.to_le_bytes());
        bmi.extend_from_slice(&[0; 24]);
        let bits = [0, 0, 255, 255, 0, 0, 0, 0];
        let mut dib = Vec::new();
        for v in [0i32, 0, 19, 9, 0, 0, 0, 0, 2, 1, 80, 40, 120, 8, 0, 0x00CC_0020, 20, 10] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend(bmi);
        dib.extend(bits);
        // By default (BLACKONWHITE), and COLORONCOLOR: whole pixels.
        for mode in [None, Some(3)] {
            let mut records: Vec<Vec<u8>> = mode.map(|m| gdi(21, &[m])).into_iter().collect();
            records.push(gdi_raw(81, &dib));
            let image = decode(&emf_of(20, 10, &records)).unwrap();
            assert_eq!((image.get(8, 5), image.get(11, 5)), (Some(0xFFFF_0000), Some(0xFF00_00FF)), "{mode:?}");
        }
        // HALFTONE: smoothed across the middle.
        let image = decode(&emf_of(20, 10, &[gdi(21, &[4]), gdi_raw(81, &dib)])).unwrap();
        let p = image.get(9, 5).unwrap();
        assert!(p >> 16 & 0xFF > 0x20 && p & 0xFF > 0x20, "a mix of both: {p:08x}");
    }
}
