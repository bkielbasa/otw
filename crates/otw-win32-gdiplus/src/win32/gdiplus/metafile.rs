//! Metafiles: EMF files, with or without EMF+ records (GDI+'s own,
//! carried in GDI comments), as GDI+ reads, plays and records them.
//!
//! Playing maps the metafile's frame (its bounds in the reference
//! device's pixels) onto the destination's parallelogram and draws each
//! record through the GDI+ renderer: EMF+ records when the file has them
//! (a dual file's GDI records are only its fallback), else the GDI
//! records (pens, brushes and pattern brushes, rectangles, round
//! rectangles, ellipses, arcs, chords, pies, polygons, polylines, Béziers,
//! PolyDraw, paths, regions, text, bitmaps through raster operations and
//! masks, the mix mode, the mapping mode and world transform). Text finds
//! the fonts the process added before the system's.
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
use crate::win32::emf::{self, f32_at, i32_at, u16_at, u32_at};
use crate::win32::gdi::LogFont;
use crate::win32::{fonts, gfx, ttfont};

mod gdi;
mod objects;
mod player;
mod record;
pub use self::{objects::*, record::*};
use self::{gdi::*, player::*};

/// MetafileType.
pub const TYPE_EMF: u32 = 3;
pub const TYPE_EMF_PLUS_ONLY: u32 = 4;
pub const TYPE_EMF_PLUS_DUAL: u32 = 5;

const EMF_PLUS: u32 = 0x2B46_4D45;
const PLUS_VERSION: u32 = 0xDBC0_1002;

/// Where a recording goes when it ends.
#[derive(Clone, Debug, PartialEq)]
pub enum Sink {
    Memory,
    File(std::path::PathBuf),
    /// The program's IStream, whole (#1666).
    Stream(u64),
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

fn matrix_at(b: &[u8], at: usize) -> Matrix {
    Matrix([0, 1, 2, 3, 4, 5].map(|i| f32_at(b, at + 4 * i)))
}

fn colorref(c: u32) -> u32 {
    0xFF00_0000 | (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16 & 0xFF)
}

pub fn is_emf(data: &[u8]) -> bool {
    emf::is_emf(data)
}

use emf::records;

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
    play(&mut super::BitmapCanvas(&mut bitmap), &base, &mf, dst, mf.bounds, &ttfont::State::default());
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
/// top-right, bottom-left in `base`'s world coordinates). Fonts are looked
/// up by name in `fonts` (the ones the process added: private font
/// collections, AddFontResourceEx) before the system's, as Windows does.
pub fn play(canvas: &mut dyn Canvas, base: &Render, mf: &Metafile, dst: [Pt; 3], src: RectF, fonts: &ttfont::State) {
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
        fonts,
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

#[cfg(test)]
mod tests;
