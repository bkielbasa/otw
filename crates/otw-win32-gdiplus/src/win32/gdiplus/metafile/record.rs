//! Recording: drawing calls on a metafile's graphics as EMF+ records, or GDI records for an EMF-only file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
        dpi: (super::super::DPI, super::super::DPI),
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

pub(super) fn record(out: &mut Vec<u8>, kind: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(12 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

/// An object record, split into continued ones past 32 KB.
pub(super) fn object(out: &mut Vec<u8>, id: u8, kind: u16, data: &[u8]) {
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
            let polys = super::super::stroke_polys(&g.device(), g.page_factor(), path, pen);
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
            self.gdi_put(emf::Record::Empty { kind: emf::emr::SAVEDC });
            let mut r = Region::Rect(rc);
            r.transform(&g.device());
            self.gdi_clip_region(&r, 1);
            self.fill(g, path, brush);
            self.gdi_value(emf::emr::RESTOREDC, -1i32 as u32);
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

    fn gdi_put(&mut self, rec: emf::Record) {
        self.gdi.push(rec.bytes());
    }

    fn gdi_value(&mut self, kind: u32, value: u32) {
        self.gdi_put(emf::Record::Value { kind, value });
    }

    /// The world transform the GDI records are under: a sixteenth of a
    /// pixel a unit, so whole-number coordinates keep fractions of
    /// pixels.
    fn gdi_world(&mut self) {
        self.gdi_put(emf::Record::Transform { kind: emf::emr::SETWORLDTRANSFORM, xform: [1.0 / GDI_SCALE, 0.0, 0.0, 1.0 / GDI_SCALE, 0.0, 0.0], mode: 0 });
    }

    /// The transform, the null pen and HALFTONE stretching (pictures
    /// smoothed as GDI+ drew them), before the first record.
    fn gdi_start(&mut self) {
        if self.gdi.is_empty() {
            self.gdi_world();
            self.gdi_value(emf::emr::SELECTOBJECT, emf::STOCK | 8);
            self.gdi_value(emf::emr::SETSTRETCHBLTMODE, 4);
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
            return self.gdi_put(emf::Record::ClipRgn { mode: 5, rgn: None });
        }
        let rects = region.scans(&IDENTITY);
        let b = rects.iter().fold(None, |acc: Option<(i32, i32, i32, i32)>, r| Some(acc.map_or(*r, |a| (a.0.min(r.0), a.1.min(r.1), a.2.max(r.2), a.3.max(r.3))))).unwrap_or_default();
        let rgn = emf::RgnData { bounds: [b.0, b.1, b.2, b.3], rects: rects.iter().map(|r| [r.0, r.1, r.2, r.3]).collect() };
        self.gdi_put(emf::Record::ClipRgn { mode, rgn: Some(rgn) });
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
        // (A recorded frame may be millions of pixels a side: a fill
        // larger than a bitmap may be is not recorded, #352.)
        let Some(mut bitmap) = Bitmap::try_blank((x1 - x0) as u32, (y1 - y0) as u32, image::FORMAT_32BPP_ARGB) else { return };
        let mut r = Render::of(g);
        let d = r.offset;
        r.clip = Region::Infinite;
        r.copy = false;
        r.to_world = Matrix::translate(x0 as f32, y0 as f32).then(&g.raster().invert().unwrap_or(IDENTITY));
        let shifted: Vec<Vec<Pt>> = polys.into_iter().map(|p| p.into_iter().map(|(x, y)| (x + d - x0 as f32, y + d - y0 as f32)).collect()).collect();
        r.fill_polys(&mut super::super::BitmapCanvas(&mut bitmap), &shifted, winding, r.smooth, brush, None);
        let (w, h) = (bitmap.width as f32, bitmap.height as f32);
        self.gdi_dib(&bitmap, (x0, y0, x1 - x0, y1 - y0), RectF::new(0.0, 0.0, w, h));
    }

    /// An opaque colour's fill: brush, PolyPolygon (in sixteenths), and
    /// the brush deleted.
    fn gdi_solid(&mut self, polys: Vec<Vec<Pt>>, winding: bool, color: u32) {
        use emf::emr::*;
        let polys: Vec<Vec<Pt>> = polys.into_iter().filter(|p| p.len() >= 3).collect();
        if polys.is_empty() {
            return;
        }
        let bounds = RectF::bounding(polys.iter().flatten().copied());
        self.grow(bounds);
        if self.gdi_winding != Some(winding) {
            self.gdi_value(SETPOLYFILLMODE, if winding { 2 } else { 1 });
            self.gdi_winding = Some(winding);
        }
        let colorref = (color >> 16 & 0xFF) | (color & 0xFF00) | (color & 0xFF) << 16;
        self.gdi_put(emf::Record::CreateBrush { handle: 1, style: 0, color: colorref, hatch: 0 });
        self.gdi_value(SELECTOBJECT, 1);
        let (l, t, r, b) = region::rect_bounds(bounds);
        let counts = polys.iter().map(|p| p.len() as u32).collect();
        let points = polys.iter().flatten().map(|&(x, y)| ((x * GDI_SCALE).round() as i32, (y * GDI_SCALE).round() as i32)).collect();
        self.gdi_put(emf::Record::PolyPoly { kind: POLYPOLYGON, bounds: [l, t, r - 1, b - 1], counts, points });
        // The white stock brush back in, then ours deleted.
        self.gdi_value(SELECTOBJECT, emf::STOCK);
        self.gdi_value(DELETEOBJECT, 1);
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
        let bounds = [dst.0, dst.1, dst.0 + dst.2 - 1, dst.1 + dst.3 - 1];
        let dib = Some(emf::Dib { bmi, bits });
        if opaque {
            self.gdi_put(emf::Record::DiBits(Box::new(emf::DiBits { kind: emf::emr::STRETCHDIBITS, bounds, dst: (dx, dy), src: (sx, sy), src_size: (sw, sh), usage: 0, rop: 0x00CC_0020, dst_size: (dw, dh), start_scan: 0, scans: 0, dib })));
        } else {
            self.gdi_put(emf::Record::Blt(Box::new(emf::Blt { kind: emf::emr::ALPHABLEND, bounds, dst: [dx, dy, dw, dh], rop: 0x01FF_0000, src: (sx, sy), src_size: (sw, sh), xform: emf::IDENTITY, bk_color: 0, usage: 0, dib, mask: None, plg: [(0, 0); 3] })));
        }
    }

    /// An image onto a parallelogram (device pixels): drawn under a world
    /// transform that takes its source rectangle there.
    fn gdi_image(&mut self, g: &Graphics, bitmap: &Bitmap, src: RectF, dst: [Pt; 3]) {
        self.gdi_prepare(g);
        let (sw, sh) = (src.w.round().max(1.0), src.h.round().max(1.0));
        let (p0, p1, p2) = (dst[0], dst[1], dst[2]);
        let m = [(p1.0 - p0.0) / sw, (p1.1 - p0.1) / sw, (p2.0 - p0.0) / sh, (p2.1 - p0.1) / sh, p0.0, p0.1];
        // Its unit a sixteenth of a source pixel, as everywhere else.
        let xform: emf::Xform = core::array::from_fn(|i| if i >= 4 { m[i] } else { m[i] / GDI_SCALE });
        self.gdi_put(emf::Record::Transform { kind: emf::emr::SETWORLDTRANSFORM, xform, mode: 0 });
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
        data.extend_from_slice(&super::super::UNIT_PIXEL.to_le_bytes());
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
        let dpi = super::super::DPI;
        let mut plus = Vec::new();
        let header_data: Vec<u8> = [PLUS_VERSION, 1, dpi as u32, dpi as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        let dual = self.kind == TYPE_EMF_PLUS_DUAL;
        record(&mut plus, 0x4001, u16::from(dual), &header_data);
        let mut page = Vec::new();
        record(&mut page, 0x4030, super::super::UNIT_PIXEL as u16, &1f32.to_le_bytes());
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
        let r = |v: f32| v.round() as i32;
        let header = emf::Header {
            bounds: [r(frame.x), r(frame.y), r(frame.right()) - 1, r(frame.bottom()) - 1],
            frame: [to_hmm(frame.x), to_hmm(frame.y), to_hmm(frame.right()), to_hmm(frame.bottom())],
            version: 0x10000,
            bytes: total as u32,
            records: records_out.len() as u32 + 1,
            // Handles: the reserved one, and the brush.
            handles: 2,
            description: Vec::new(),
            palette_entries: 0,
            device,
            millimeters: ((micrometres.0 / 1000) as i32, (micrometres.1 / 1000) as i32),
            pixel_format: (0, 0),
            opengl: 0,
            micrometers: micrometres,
        };
        let head = header.bytes();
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
