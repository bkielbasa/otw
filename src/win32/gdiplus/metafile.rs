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
use super::{Canvas, Graphics, Pen, Render, Target, UNIT_WORLD};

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
    clip: Option<Option<RectF>>,
    smooth: Option<bool>,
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
    Image(Bitmap),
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
                    5 => parse_image(&bytes).map(Obj::Image),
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
            0x4014 => {
                if let (Some(path), Some(b)) = (self.path(low), self.brush(flags, u32_at(data, 0))) {
                    self.fill(canvas, &path, &b);
                }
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
            (Brush::PathGradient(PathGradient { points, center, center_color, surround, wrap, transform, blend: vec![], preset: vec![], focus: (0.0, 0.0), gamma: flags & 0x80 != 0 }), b.len())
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
    let mut alignment = 0;
    let mut compound = Vec::new();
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
        alignment = u32_at(b, take(4));
    }
    if flags & 0x400 != 0 {
        let n = (u32_at(b, take(4)) as usize).min(1024);
        let start = take(4 * n);
        compound = (0..n).map(|i| f32_at(b, start + 4 * i)).collect();
    }
    for flag in [0x800, 0x1000] {
        if flags & flag != 0 {
            let size = u32_at(b, take(4)) as usize;
            take(size);
        }
    }
    let (brush, _) = parse_brush_at(b.get(at..)?)?;
    Some(Pen { stroke, brush, unit, alignment, transform, compound })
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
    if s.start_cap != 0 {
        put(0x02, &s.start_cap.to_le_bytes(), &mut data);
    }
    if s.end_cap != 0 {
        put(0x04, &s.end_cap.to_le_bytes(), &mut data);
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
    if pen.alignment != 0 {
        put(0x200, &pen.alignment.to_le_bytes(), &mut data);
    }
    if !pen.compound.is_empty() {
        let mut d = (pen.compound.len() as u32).to_le_bytes().to_vec();
        d.extend(pen.compound.iter().flat_map(|v| v.to_le_bytes()));
        put(0x400, &d, &mut data);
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
}

#[derive(Clone)]
struct DcState {
    pen: Option<Pen>,
    brush: Option<Brush>,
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
    saved: Vec<DcState>,
    path: Option<Path>,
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
    Some(Pen { stroke, brush: Brush::Solid(colorref(color)), unit: UNIT_WORLD, alignment: 0, transform: IDENTITY, compound: Vec::new() })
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
            dc: DcState { pen: gdi_pen(0.0, 0, 0), brush: Some(Brush::Solid(0xFFFF_FFFF)), world: IDENTITY, window: ((0.0, 0.0), (1.0, 1.0)), viewport: ((0.0, 0.0), (1.0, 1.0)), map_mode: 1, winding: false, position: (0.0, 0.0) },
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
                33 => self.saved.push(self.dc.clone()),
                34 => {
                    let back = i32_at(r, 8);
                    let keep = if back < 0 { self.saved.len() as i32 + back } else { back - 1 };
                    if keep >= 0 && (keep as usize) < self.saved.len() {
                        self.dc = self.saved[keep as usize].clone();
                        self.saved.truncate(keep as usize);
                    }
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
                // PolyPolygon16 / PolyPolyline16.
                90 | 91 => {
                    let polys = u32_at(r, 24) as usize;
                    let counts: Vec<usize> = (0..polys.min(4096)).map(|i| u32_at(r, 32 + 4 * i) as usize).collect();
                    let mut at = 32 + 4 * counts.len();
                    let mut path = Path::new(false);
                    for n in counts {
                        let pts = points16(at, n);
                        at += 4 * n;
                        if kind == 91 {
                            path.add_polygon(&pts);
                        } else {
                            path.new_figure = true;
                            path.add_lines(&pts);
                        }
                    }
                    if kind == 91 {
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
        recording: Some(Recording { kind, sink, frame, drawn: RectF::default(), records: Vec::new(), world: None, clip: None, smooth: None }),
    }));
    b
}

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
        let clip = match g.clip() {
            Region::Infinite => Some(None),
            Region::Rect(r) => Some(Some(r)),
            _ => None,
        };
        if let Some(c) = clip {
            if self.clip != Some(c) {
                record(&mut self.records, 0x4031, 0, &[]);
                if let Some(r) = c {
                    // In device pixels: under an identity transform.
                    record(&mut self.records, 0x402B, 0, &[]);
                    let data: Vec<u8> = [r.x, r.y, r.w, r.h].iter().flat_map(|v| v.to_le_bytes()).collect();
                    record(&mut self.records, 0x4032, 0, &data);
                    let data: Vec<u8> = world.0.iter().flat_map(|v| v.to_le_bytes()).collect();
                    record(&mut self.records, 0x402A, 0, &data);
                }
                self.clip = Some(c);
            }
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
        self.prepare(g);
        let b = path.bounds(&g.device());
        let half = pen.stroke.width.max(1.0) * g.device().scale_factor() / 2.0 + 1.0;
        self.grow(RectF::new(b.x - half, b.y - half, b.w + 2.0 * half, b.h + 2.0 * half));
        object(&mut self.records, 0, 3, &path_bytes(path));
        object(&mut self.records, 1, 2, &pen_bytes(pen));
        record(&mut self.records, 0x4015, 0, &1u32.to_le_bytes());
    }

    pub fn clear(&mut self, color: u32) {
        record(&mut self.records, 0x4009, 0, &color.to_le_bytes());
    }

    pub fn image(&mut self, g: &Graphics, bitmap: &Bitmap, src: RectF, dst: [Pt; 3]) {
        self.prepare(g);
        let device = g.device();
        let p3 = (dst[1].0 + dst[2].0 - dst[0].0, dst[1].1 + dst[2].1 - dst[0].1);
        self.grow(RectF::bounding([dst[0], dst[1], dst[2], p3].map(|p| device.apply(p))));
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
        records_out.push(comment(&plus));
        records_out.push(comment(&body));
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
        head.extend_from_slice(&1u16.to_le_bytes());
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
        let pen = Pen { stroke: Stroke { width: 4.0, ..Stroke::default() }, brush: Brush::Solid(0xFF00_00FF), unit: super::super::UNIT_PIXEL, alignment: 0, transform: IDENTITY, compound: Vec::new() };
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
            stroke: Stroke { width: 3.0, start_cap: geom::CAP_ROUND, join: geom::JOIN_BEVEL, dash_style: geom::DASH_CUSTOM, dashes: vec![2.0, 1.0], ..Stroke::default() },
            brush: Brush::Hatch { style: 4, fore: 1, back: 2 },
            unit: 2,
            alignment: 1,
            transform: Matrix::scale(1.0, 2.0),
            compound: vec![0.0, 0.25, 0.75, 1.0],
        };
        let back = parse_pen(&pen_bytes(&pen)).unwrap();
        assert_eq!(back.stroke, pen.stroke);
        assert_eq!((back.unit, back.alignment, back.transform, back.compound.clone()), (2, 1, pen.transform, pen.compound.clone()));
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
}
