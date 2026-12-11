//! Enhanced metafiles ([MS-EMF]): the header and the GDI records, read
//! from and written to their bytes. One reader for both players (GDI's
//! `PlayEnhMetaFile` in `emfdc` and GDI+'s in `gdiplus::metafile`) and one
//! writer for both recorders (a metafile DC and GDI+'s EMF-only
//! recordings), so a record is laid out in one place.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Record types (EMR_*).
pub mod emr {
    pub const HEADER: u32 = 1;
    pub const POLYBEZIER: u32 = 2;
    pub const POLYGON: u32 = 3;
    pub const POLYLINE: u32 = 4;
    pub const POLYBEZIERTO: u32 = 5;
    pub const POLYLINETO: u32 = 6;
    pub const POLYPOLYLINE: u32 = 7;
    pub const POLYPOLYGON: u32 = 8;
    pub const SETWINDOWEXTEX: u32 = 9;
    pub const SETWINDOWORGEX: u32 = 10;
    pub const SETVIEWPORTEXTEX: u32 = 11;
    pub const SETVIEWPORTORGEX: u32 = 12;
    pub const SETBRUSHORGEX: u32 = 13;
    pub const EOF: u32 = 14;
    pub const SETPIXELV: u32 = 15;
    pub const SETMAPPERFLAGS: u32 = 16;
    pub const SETMAPMODE: u32 = 17;
    pub const SETBKMODE: u32 = 18;
    pub const SETPOLYFILLMODE: u32 = 19;
    pub const SETROP2: u32 = 20;
    pub const SETSTRETCHBLTMODE: u32 = 21;
    pub const SETTEXTALIGN: u32 = 22;
    pub const SETTEXTCOLOR: u32 = 24;
    pub const SETBKCOLOR: u32 = 25;
    pub const OFFSETCLIPRGN: u32 = 26;
    pub const MOVETOEX: u32 = 27;
    pub const SETMETARGN: u32 = 28;
    pub const EXCLUDECLIPRECT: u32 = 29;
    pub const INTERSECTCLIPRECT: u32 = 30;
    pub const SCALEVIEWPORTEXTEX: u32 = 31;
    pub const SCALEWINDOWEXTEX: u32 = 32;
    pub const SAVEDC: u32 = 33;
    pub const RESTOREDC: u32 = 34;
    pub const SETWORLDTRANSFORM: u32 = 35;
    pub const MODIFYWORLDTRANSFORM: u32 = 36;
    pub const SELECTOBJECT: u32 = 37;
    pub const CREATEPEN: u32 = 38;
    pub const CREATEBRUSHINDIRECT: u32 = 39;
    pub const DELETEOBJECT: u32 = 40;
    pub const ANGLEARC: u32 = 41;
    pub const ELLIPSE: u32 = 42;
    pub const RECTANGLE: u32 = 43;
    pub const ROUNDRECT: u32 = 44;
    pub const ARC: u32 = 45;
    pub const CHORD: u32 = 46;
    pub const PIE: u32 = 47;
    pub const SELECTPALETTE: u32 = 48;
    pub const CREATEPALETTE: u32 = 49;
    pub const REALIZEPALETTE: u32 = 52;
    pub const LINETO: u32 = 54;
    pub const ARCTO: u32 = 55;
    pub const POLYDRAW: u32 = 56;
    pub const SETARCDIRECTION: u32 = 57;
    pub const SETMITERLIMIT: u32 = 58;
    pub const BEGINPATH: u32 = 59;
    pub const ENDPATH: u32 = 60;
    pub const CLOSEFIGURE: u32 = 61;
    pub const FILLPATH: u32 = 62;
    pub const STROKEANDFILLPATH: u32 = 63;
    pub const STROKEPATH: u32 = 64;
    pub const FLATTENPATH: u32 = 65;
    pub const WIDENPATH: u32 = 66;
    pub const SELECTCLIPPATH: u32 = 67;
    pub const ABORTPATH: u32 = 68;
    pub const GDICOMMENT: u32 = 70;
    pub const FILLRGN: u32 = 71;
    pub const FRAMERGN: u32 = 72;
    pub const INVERTRGN: u32 = 73;
    pub const PAINTRGN: u32 = 74;
    pub const EXTSELECTCLIPRGN: u32 = 75;
    pub const BITBLT: u32 = 76;
    pub const STRETCHBLT: u32 = 77;
    pub const MASKBLT: u32 = 78;
    pub const PLGBLT: u32 = 79;
    pub const SETDIBITSTODEVICE: u32 = 80;
    pub const STRETCHDIBITS: u32 = 81;
    pub const EXTCREATEFONTINDIRECTW: u32 = 82;
    pub const EXTTEXTOUTA: u32 = 83;
    pub const EXTTEXTOUTW: u32 = 84;
    pub const POLYBEZIER16: u32 = 85;
    pub const POLYGON16: u32 = 86;
    pub const POLYLINE16: u32 = 87;
    pub const POLYBEZIERTO16: u32 = 88;
    pub const POLYLINETO16: u32 = 89;
    pub const POLYPOLYLINE16: u32 = 90;
    pub const POLYPOLYGON16: u32 = 91;
    pub const POLYDRAW16: u32 = 92;
    pub const CREATEMONOBRUSH: u32 = 93;
    pub const CREATEDIBPATTERNBRUSHPT: u32 = 94;
    pub const EXTCREATEPEN: u32 = 95;
    pub const SETICMMODE: u32 = 98;
    pub const ALPHABLEND: u32 = 114;
    pub const SETLAYOUT: u32 = 115;
    pub const TRANSPARENTBLT: u32 = 116;
    pub const GRADIENTFILL: u32 = 118;
}

/// " EMF", the header's signature.
pub const SIGNATURE: u32 = 0x464D_4520;
/// A stock object's index in SELECTOBJECT and the like.
pub const STOCK: u32 = 0x8000_0000;
/// The rectangle of nothing drawn.
pub const EMPTY: Rect = [0, 0, -1, -1];

/// A RECTL: left, top, right, bottom.
pub type Rect = [i32; 4];
pub type Point = (i32, i32);
/// An XFORM: eM11, eM12, eM21, eM22, eDx, eDy.
pub type Xform = [f32; 6];
pub const IDENTITY: Xform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

pub fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub fn i32_at(b: &[u8], at: usize) -> i32 {
    u32_at(b, at) as i32
}

pub fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(b, at))
}

fn rect_at(b: &[u8], at: usize) -> Rect {
    [0, 4, 8, 12].map(|i| i32_at(b, at + i))
}

fn xform_at(b: &[u8], at: usize) -> Xform {
    [0, 1, 2, 3, 4, 5].map(|i| f32_at(b, at + 4 * i))
}

/// Bytes `at..at + len` of a record, or None past its end.
fn slice(b: &[u8], at: u32, len: u32) -> Option<Vec<u8>> {
    let at = at as usize;
    b.get(at..at.checked_add(len as usize)?).map(<[u8]>::to_vec)
}

pub fn is_emf(data: &[u8]) -> bool {
    u32_at(data, 0) == emr::HEADER && u32_at(data, 40) == SIGNATURE
}

/// The records of an EMF file: (type, record bytes), up to EMR_EOF.
pub fn records(file: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= file.len() {
        let (kind, size) = (u32_at(file, at), u32_at(file, at + 4) as usize);
        if size < 8 || at + size > file.len() {
            break;
        }
        out.push((kind, &file[at..at + size]));
        if kind == emr::EOF {
            break;
        }
        at += size;
    }
    out
}

/// Little-endian words into bytes.
struct Out(Vec<u8>);

impl Out {
    fn new(kind: u32) -> Out {
        let mut o = Out(Vec::with_capacity(64));
        o.u32(kind);
        o.u32(0);
        o
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn i32(&mut self, v: i32) -> &mut Self {
        self.u32(v as u32)
    }
    fn f32(&mut self, v: f32) -> &mut Self {
        self.u32(v.to_bits())
    }
    fn rect(&mut self, r: Rect) -> &mut Self {
        for v in r {
            self.i32(v);
        }
        self
    }
    fn point(&mut self, p: Point) -> &mut Self {
        self.i32(p.0).i32(p.1)
    }
    fn xform(&mut self, x: &Xform) -> &mut Self {
        for v in x {
            self.f32(*v);
        }
        self
    }
    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
    fn pad(&mut self) -> &mut Self {
        while self.0.len() % 4 != 0 {
            self.0.push(0);
        }
        self
    }
    /// Points as POINTL or, `small`, POINTS.
    fn points(&mut self, points: &[Point], small: bool) -> &mut Self {
        for &(x, y) in points {
            if small {
                self.0.extend_from_slice(&(x as i16).to_le_bytes());
                self.0.extend_from_slice(&(y as i16).to_le_bytes());
            } else {
                self.point((x, y));
            }
        }
        self
    }
    /// The record, its size filled in and padded to a DWORD.
    fn done(mut self) -> Vec<u8> {
        self.pad();
        let size = self.0.len() as u32;
        self.0[4..8].copy_from_slice(&size.to_le_bytes());
        self.0
    }
}

/// The EMR_HEADER record (ENHMETAHEADER), with its description.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Header {
    /// What was drawn, in the reference device's pixels (inclusive).
    pub bounds: Rect,
    /// The picture's frame in 0.01 mm (inclusive).
    pub frame: Rect,
    pub version: u32,
    /// The whole file's size and record count (the header counts).
    pub bytes: u32,
    pub records: u32,
    /// Handle table entries, index 0 (the metafile) included.
    pub handles: u16,
    /// "Program\0Title\0\0" as UTF-16, its NULs kept.
    pub description: Vec<u16>,
    pub palette_entries: u32,
    /// The reference device, in pixels and millimetres.
    pub device: (i32, i32),
    pub millimeters: (i32, i32),
    pub pixel_format: (u32, u32),
    pub opengl: u32,
    pub micrometers: (u32, u32),
}

impl Header {
    /// The header of a file: None unless it is an EMF.
    pub fn parse(file: &[u8]) -> Option<Header> {
        if !is_emf(file) {
            return None;
        }
        let size = u32_at(file, 4) as usize;
        let (n, off) = (u32_at(file, 60) as usize, u32_at(file, 64) as usize);
        let description = if n > 0 && off >= 88 && off + 2 * n <= file.len() { (0..n).map(|i| u16_at(file, off + 2 * i)).collect() } else { Vec::new() };
        Some(Header {
            bounds: rect_at(file, 8),
            frame: rect_at(file, 24),
            version: u32_at(file, 44),
            bytes: u32_at(file, 48),
            records: u32_at(file, 52),
            handles: u16_at(file, 56),
            description,
            palette_entries: u32_at(file, 68),
            device: (i32_at(file, 72), i32_at(file, 76)),
            millimeters: (i32_at(file, 80), i32_at(file, 84)),
            pixel_format: if size >= 100 { (u32_at(file, 88), u32_at(file, 92)) } else { (0, 0) },
            opengl: if size >= 100 { u32_at(file, 96) } else { 0 },
            micrometers: if size >= 108 { (u32_at(file, 100), u32_at(file, 104)) } else { (0, 0) },
        })
    }

    /// The record as Windows writes it: 108 bytes, then the description.
    pub fn bytes(&self) -> Vec<u8> {
        let mut o = Out::new(emr::HEADER);
        o.rect(self.bounds).rect(self.frame).u32(SIGNATURE).u32(self.version).u32(self.bytes).u32(self.records);
        o.0.extend_from_slice(&self.handles.to_le_bytes());
        o.0.extend_from_slice(&0u16.to_le_bytes());
        let n = self.description.len() as u32;
        o.u32(n).u32(if n > 0 { 108 } else { 0 }).u32(self.palette_entries);
        o.point(self.device).point(self.millimeters).u32(self.pixel_format.0).u32(self.pixel_format.1).u32(self.opengl).u32(self.micrometers.0).u32(self.micrometers.1);
        for c in &self.description {
            o.0.extend_from_slice(&c.to_le_bytes());
        }
        o.done()
    }

    /// The header's size in bytes (its record).
    pub fn size(&self) -> u32 {
        (108 + 2 * self.description.len() as u32 + 3) & !3
    }
}

/// A device-independent bitmap in a record: its BITMAPINFO and bits.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Dib {
    pub bmi: Vec<u8>,
    pub bits: Vec<u8>,
}

impl Dib {
    /// The bitmap at the record's (offBmi, cbBmi, offBits, cbBits).
    fn at(r: &[u8], offsets: usize) -> Option<Dib> {
        let (bmi_at, bmi_size, bits_at, bits_size) = (u32_at(r, offsets), u32_at(r, offsets + 4), u32_at(r, offsets + 8), u32_at(r, offsets + 12));
        if bmi_size == 0 {
            return None;
        }
        Some(Dib { bmi: slice(r, bmi_at, bmi_size)?, bits: slice(r, bits_at, bits_size)? })
    }

    pub fn width(&self) -> i32 {
        if u32_at(&self.bmi, 0) == 12 {
            u16_at(&self.bmi, 4) as i32
        } else {
            i32_at(&self.bmi, 4)
        }
    }

    /// Signed: positive is bottom-up.
    pub fn height(&self) -> i32 {
        if u32_at(&self.bmi, 0) == 12 {
            u16_at(&self.bmi, 6) as i16 as i32
        } else {
            i32_at(&self.bmi, 8)
        }
    }

    pub fn bpp(&self) -> u16 {
        u16_at(&self.bmi, if u32_at(&self.bmi, 0) == 12 { 10 } else { 14 })
    }
}

/// A RGNDATA: its bounds and rectangles.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RgnData {
    pub bounds: Rect,
    pub rects: Vec<Rect>,
}

impl RgnData {
    fn at(r: &[u8], at: usize) -> RgnData {
        let count = (u32_at(r, at + 8) as usize).min((r.len().saturating_sub(at + 32)) / 16);
        RgnData { bounds: rect_at(r, at + 16), rects: (0..count).map(|i| rect_at(r, at + 32 + 16 * i)).collect() }
    }

    pub fn size(&self) -> u32 {
        32 + 16 * self.rects.len() as u32
    }

    fn write(&self, o: &mut Out) {
        let n = self.rects.len() as u32;
        o.u32(32).u32(1).u32(n).u32(16 * n).rect(self.bounds);
        for r in &self.rects {
            o.rect(*r);
        }
    }
}

/// A BitBlt-like record: BITBLT, STRETCHBLT, MASKBLT, PLGBLT, ALPHABLEND,
/// TRANSPARENTBLT.
#[derive(Clone, Debug, PartialEq)]
pub struct Blt {
    pub kind: u32,
    pub bounds: Rect,
    /// x, y, cx, cy (PLGBLT: unused, its corners are `plg`).
    pub dst: [i32; 4],
    /// The raster operation (ALPHABLEND: the BLENDFUNCTION;
    /// TRANSPARENTBLT: the colour left out; MASKBLT: the ROP4).
    pub rop: u32,
    pub src: Point,
    /// cx, cy of the source (STRETCHBLT and after; BITBLT: the dst's).
    pub src_size: (i32, i32),
    pub xform: Xform,
    pub bk_color: u32,
    pub usage: u32,
    pub dib: Option<Dib>,
    /// MASKBLT and PLGBLT: the mask's origin, usage and bitmap.
    pub mask: Option<(Point, u32, Dib)>,
    pub plg: [Point; 3],
}

/// SETDIBITSTODEVICE and STRETCHDIBITS.
#[derive(Clone, Debug, PartialEq)]
pub struct DiBits {
    pub kind: u32,
    pub bounds: Rect,
    pub dst: Point,
    pub src: Point,
    pub src_size: (i32, i32),
    pub usage: u32,
    /// STRETCHDIBITS: the raster operation and destination size.
    pub rop: u32,
    pub dst_size: (i32, i32),
    /// SETDIBITSTODEVICE: the first scan line and the count.
    pub start_scan: u32,
    pub scans: u32,
    pub dib: Option<Dib>,
}

/// EXTTEXTOUTA and EXTTEXTOUTW.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub wide: bool,
    pub bounds: Rect,
    pub graphics_mode: u32,
    pub scale: (f32, f32),
    pub reference: Point,
    pub options: u32,
    pub rect: Rect,
    /// The characters (bytes for A, UTF-16 units for W).
    pub chars: Vec<u16>,
    /// The advances (ETO_PDY: x and y pairs); empty when there are none.
    pub dx: Vec<i32>,
}

/// One EMF record.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Header(Header),
    /// POLYBEZIER, POLYGON, POLYLINE, POLYBEZIERTO, POLYLINETO and their
    /// 16-bit forms (`kind` says which).
    Poly { kind: u32, bounds: Rect, points: Vec<Point> },
    /// POLYPOLYLINE, POLYPOLYGON and their 16-bit forms.
    PolyPoly { kind: u32, bounds: Rect, counts: Vec<u32>, points: Vec<Point> },
    /// POLYDRAW and POLYDRAW16.
    PolyDraw { kind: u32, bounds: Rect, points: Vec<Point>, types: Vec<u8> },
    /// A record of one DWORD: the modes and colours, SELECTOBJECT,
    /// DELETEOBJECT, SELECTPALETTE, RESTOREDC, SELECTCLIPPATH,
    /// SETMITERLIMIT (a FLOAT's bits) and the like.
    Value { kind: u32, value: u32 },
    /// A record of one point or size: the window and viewport, the brush
    /// origin, OFFSETCLIPRGN, MOVETOEX, LINETO.
    Point { kind: u32, point: Point },
    /// A record of nothing: SAVEDC, the path calls, SETMETARGN,
    /// REALIZEPALETTE.
    Empty { kind: u32 },
    /// A record of a rectangle: ELLIPSE, RECTANGLE (inclusive boxes),
    /// the clip rectangles, the path fills (bounds).
    Rect { kind: u32, rect: Rect },
    /// SCALEVIEWPORTEXTEX, SCALEWINDOWEXTEX: x num, denom, y num, denom.
    Scale { kind: u32, values: [i32; 4] },
    RoundRect { rect: Rect, corner: (i32, i32) },
    /// ARC, CHORD, PIE, ARCTO.
    Arc { kind: u32, rect: Rect, start: Point, end: Point },
    AngleArc { center: Point, radius: u32, start: f32, sweep: f32 },
    SetPixel { point: Point, color: u32 },
    /// SETWORLDTRANSFORM (`mode` 0) and MODIFYWORLDTRANSFORM.
    Transform { kind: u32, xform: Xform, mode: u32 },
    CreatePen { handle: u32, style: u32, width: (i32, i32), color: u32 },
    CreateBrush { handle: u32, style: u32, color: u32, hatch: u32 },
    ExtCreatePen { handle: u32, style: u32, width: u32, brush_style: u32, color: u32, hatch: u32, entries: Vec<u32>, dib: Option<Dib> },
    /// CREATEMONOBRUSH, CREATEDIBPATTERNBRUSHPT.
    PatternBrush { kind: u32, handle: u32, usage: u32, dib: Dib },
    /// EXTCREATEFONTINDIRECTW: the LOGFONTW (and what follows it).
    CreateFont { handle: u32, logfont: Vec<u8> },
    CreatePalette { handle: u32, entries: Vec<u32> },
    Text(Box<Text>),
    /// FILLRGN, FRAMERGN, INVERTRGN, PAINTRGN.
    Region { kind: u32, bounds: Rect, brush: u32, stroke: (i32, i32), rgn: RgnData },
    /// EXTSELECTCLIPRGN: none resets the clip.
    ClipRgn { mode: u32, rgn: Option<RgnData> },
    Blt(Box<Blt>),
    DiBits(Box<DiBits>),
    /// GRADIENTFILL: GdiGradientFill's TRIVERTEXes (x, y and red, green,
    /// blue, alpha), its mode and mesh (`shapes` triangles of 3 indices,
    /// or rectangles of 2).
    GradientFill { bounds: Rect, mode: u32, vertices: Vec<(Point, [u16; 4])>, shapes: u32, mesh: Vec<u32> },
    Comment(Vec<u8>),
    Eof { palette: Vec<u32> },
    /// Anything else, as it was.
    Other { kind: u32, data: Vec<u8> },
}

/// Records of one DWORD.
fn is_value(kind: u32) -> bool {
    use emr::*;
    matches!(
        kind,
        SETMAPPERFLAGS | SETMAPMODE | SETBKMODE | SETPOLYFILLMODE | SETROP2 | SETSTRETCHBLTMODE | SETTEXTALIGN | SETTEXTCOLOR | SETBKCOLOR | RESTOREDC | SELECTOBJECT | DELETEOBJECT | SELECTPALETTE | SETARCDIRECTION | SETMITERLIMIT | SELECTCLIPPATH | SETICMMODE | SETLAYOUT
    )
}

fn is_point(kind: u32) -> bool {
    use emr::*;
    matches!(kind, SETWINDOWEXTEX | SETWINDOWORGEX | SETVIEWPORTEXTEX | SETVIEWPORTORGEX | SETBRUSHORGEX | OFFSETCLIPRGN | MOVETOEX | LINETO)
}

fn is_empty(kind: u32) -> bool {
    use emr::*;
    matches!(kind, SETMETARGN | SAVEDC | REALIZEPALETTE | BEGINPATH | ENDPATH | CLOSEFIGURE | FLATTENPATH | WIDENPATH | ABORTPATH)
}

fn is_rect(kind: u32) -> bool {
    use emr::*;
    matches!(kind, EXCLUDECLIPRECT | INTERSECTCLIPRECT | ELLIPSE | RECTANGLE | FILLPATH | STROKEANDFILLPATH | STROKEPATH)
}

/// The 32-bit form of a 16-bit point record.
pub fn wide_kind(kind: u32) -> u32 {
    match kind {
        emr::POLYBEZIER16..=emr::POLYLINETO16 => kind - emr::POLYBEZIER16 + emr::POLYBEZIER,
        emr::POLYPOLYLINE16 | emr::POLYPOLYGON16 => kind - emr::POLYPOLYLINE16 + emr::POLYPOLYLINE,
        emr::POLYDRAW16 => emr::POLYDRAW,
        _ => kind,
    }
}

/// Whether a record of `kind` keeps its points in 16 bits.
pub fn is_small(kind: u32) -> bool {
    (emr::POLYBEZIER16..=emr::POLYDRAW16).contains(&kind)
}

/// Whether points fit in 16 bits (as Windows picks the record).
pub fn fits_small(points: &[Point]) -> bool {
    points.iter().all(|&(x, y)| (-0x8000..0x8000).contains(&x) && (-0x8000..0x8000).contains(&y))
}

fn points_at(r: &[u8], at: usize, n: usize, small: bool) -> Option<Vec<Point>> {
    let step = if small { 4 } else { 8 };
    if at.checked_add(n.checked_mul(step)?)? > r.len() {
        return None;
    }
    Some((0..n).map(|i| if small { (u16_at(r, at + 4 * i) as i16 as i32, u16_at(r, at + 4 * i + 2) as i16 as i32) } else { (i32_at(r, at + 8 * i), i32_at(r, at + 8 * i + 4)) }).collect())
}

impl Record {
    /// A record's type.
    pub fn kind(&self) -> u32 {
        match self {
            Record::Header(_) => emr::HEADER,
            Record::Poly { kind, .. } | Record::PolyPoly { kind, .. } | Record::PolyDraw { kind, .. } | Record::Value { kind, .. } | Record::Point { kind, .. } | Record::Empty { kind } | Record::Rect { kind, .. } | Record::Scale { kind, .. } | Record::Arc { kind, .. } | Record::Transform { kind, .. } | Record::PatternBrush { kind, .. } | Record::Region { kind, .. } | Record::Other { kind, .. } => *kind,
            Record::RoundRect { .. } => emr::ROUNDRECT,
            Record::AngleArc { .. } => emr::ANGLEARC,
            Record::SetPixel { .. } => emr::SETPIXELV,
            Record::CreatePen { .. } => emr::CREATEPEN,
            Record::CreateBrush { .. } => emr::CREATEBRUSHINDIRECT,
            Record::ExtCreatePen { .. } => emr::EXTCREATEPEN,
            Record::CreateFont { .. } => emr::EXTCREATEFONTINDIRECTW,
            Record::CreatePalette { .. } => emr::CREATEPALETTE,
            Record::Text(t) => {
                if t.wide {
                    emr::EXTTEXTOUTW
                } else {
                    emr::EXTTEXTOUTA
                }
            }
            Record::ClipRgn { .. } => emr::EXTSELECTCLIPRGN,
            Record::Blt(b) => b.kind,
            Record::DiBits(d) => d.kind,
            Record::GradientFill { .. } => emr::GRADIENTFILL,
            Record::Comment(_) => emr::GDICOMMENT,
            Record::Eof { .. } => emr::EOF,
        }
    }

    /// Read a record (its bytes, the type and size first). A record too
    /// short for its type comes back as `Other`.
    pub fn parse(r: &[u8]) -> Record {
        let kind = u32_at(r, 0);
        Record::read(kind, r).unwrap_or_else(|| Record::Other { kind, data: r.get(8..).unwrap_or_default().to_vec() })
    }

    fn read(kind: u32, r: &[u8]) -> Option<Record> {
        use emr::*;
        let need = |n: usize| (r.len() >= n).then_some(());
        let rec = match kind {
            HEADER => Record::Header(Header::parse(r)?),
            POLYBEZIER..=POLYLINETO | POLYBEZIER16..=POLYLINETO16 => {
                need(28)?;
                Record::Poly { kind, bounds: rect_at(r, 8), points: points_at(r, 28, u32_at(r, 24) as usize, is_small(kind))? }
            }
            POLYPOLYLINE | POLYPOLYGON | POLYPOLYLINE16 | POLYPOLYGON16 => {
                need(32)?;
                let polys = u32_at(r, 24) as usize;
                if 32 + polys.checked_mul(4)? > r.len() {
                    return None;
                }
                let counts: Vec<u32> = (0..polys).map(|i| u32_at(r, 32 + 4 * i)).collect();
                let points = points_at(r, 32 + 4 * polys, u32_at(r, 28) as usize, is_small(kind))?;
                Record::PolyPoly { kind, bounds: rect_at(r, 8), counts, points }
            }
            POLYDRAW | POLYDRAW16 => {
                need(28)?;
                let n = u32_at(r, 24) as usize;
                let points = points_at(r, 28, n, kind == POLYDRAW16)?;
                let at = 28 + n * if kind == POLYDRAW16 { 4 } else { 8 };
                Record::PolyDraw { kind, bounds: rect_at(r, 8), points, types: r.get(at..at + n)?.to_vec() }
            }
            k if is_value(k) => {
                need(12)?;
                Record::Value { kind, value: u32_at(r, 8) }
            }
            k if is_point(k) => {
                need(16)?;
                Record::Point { kind, point: (i32_at(r, 8), i32_at(r, 12)) }
            }
            k if is_empty(k) => Record::Empty { kind },
            k if is_rect(k) => {
                need(24)?;
                Record::Rect { kind, rect: rect_at(r, 8) }
            }
            SCALEVIEWPORTEXTEX | SCALEWINDOWEXTEX => {
                need(24)?;
                Record::Scale { kind, values: [8, 12, 16, 20].map(|at| i32_at(r, at)) }
            }
            ROUNDRECT => {
                need(32)?;
                Record::RoundRect { rect: rect_at(r, 8), corner: (i32_at(r, 24), i32_at(r, 28)) }
            }
            ARC | CHORD | PIE | ARCTO => {
                need(40)?;
                Record::Arc { kind, rect: rect_at(r, 8), start: (i32_at(r, 24), i32_at(r, 28)), end: (i32_at(r, 32), i32_at(r, 36)) }
            }
            ANGLEARC => {
                need(28)?;
                Record::AngleArc { center: (i32_at(r, 8), i32_at(r, 12)), radius: u32_at(r, 16), start: f32_at(r, 20), sweep: f32_at(r, 24) }
            }
            SETPIXELV => {
                need(20)?;
                Record::SetPixel { point: (i32_at(r, 8), i32_at(r, 12)), color: u32_at(r, 16) }
            }
            SETWORLDTRANSFORM | MODIFYWORLDTRANSFORM => {
                need(if kind == SETWORLDTRANSFORM { 32 } else { 36 })?;
                Record::Transform { kind, xform: xform_at(r, 8), mode: if kind == SETWORLDTRANSFORM { 0 } else { u32_at(r, 32) } }
            }
            CREATEPEN => {
                need(28)?;
                Record::CreatePen { handle: u32_at(r, 8), style: u32_at(r, 12), width: (i32_at(r, 16), i32_at(r, 20)), color: u32_at(r, 24) }
            }
            CREATEBRUSHINDIRECT => {
                need(24)?;
                Record::CreateBrush { handle: u32_at(r, 8), style: u32_at(r, 12), color: u32_at(r, 16), hatch: u32_at(r, 20) }
            }
            EXTCREATEPEN => {
                need(52)?;
                let n = (u32_at(r, 48) as usize).min(r.len().saturating_sub(52) / 4);
                Record::ExtCreatePen {
                    handle: u32_at(r, 8),
                    style: u32_at(r, 28),
                    width: u32_at(r, 32),
                    brush_style: u32_at(r, 36),
                    color: u32_at(r, 40),
                    hatch: u32_at(r, 44),
                    entries: (0..n).map(|i| u32_at(r, 52 + 4 * i)).collect(),
                    dib: Dib::at(r, 12),
                }
            }
            CREATEMONOBRUSH | CREATEDIBPATTERNBRUSHPT => {
                need(32)?;
                Record::PatternBrush { kind, handle: u32_at(r, 8), usage: u32_at(r, 12), dib: Dib::at(r, 16)? }
            }
            EXTCREATEFONTINDIRECTW => {
                need(12 + 92)?;
                Record::CreateFont { handle: u32_at(r, 8), logfont: r[12..].to_vec() }
            }
            CREATEPALETTE => {
                need(16)?;
                let n = (u16_at(r, 14) as usize).min(r.len().saturating_sub(16) / 4);
                Record::CreatePalette { handle: u32_at(r, 8), entries: (0..n).map(|i| u32_at(r, 16 + 4 * i)).collect() }
            }
            EXTTEXTOUTA | EXTTEXTOUTW => {
                need(76)?;
                let wide = kind == EXTTEXTOUTW;
                let n = u32_at(r, 44) as usize;
                let (text_at, options, dx_at) = (u32_at(r, 48) as usize, u32_at(r, 52), u32_at(r, 72) as usize);
                // (The bounds first: nChars is the file's, and 4 Gi of
                // characters were made before it was checked, #350.)
                if text_at.checked_add(n.checked_mul(if wide { 2 } else { 1 })?)? > r.len() {
                    return None;
                }
                let chars: Vec<u16> = if wide { (0..n).map(|i| u16_at(r, text_at + 2 * i)).collect() } else { r.get(text_at..text_at.checked_add(n)?)?.iter().map(|&b| b as u16).collect() };
                let per = if options & 0x2000 != 0 { 2 } else { 1 };
                let dx = if dx_at != 0 && dx_at.saturating_add(4 * per * n) <= r.len() { (0..per * n).map(|i| i32_at(r, dx_at + 4 * i)).collect() } else { Vec::new() };
                Record::Text(Box::new(Text { wide, bounds: rect_at(r, 8), graphics_mode: u32_at(r, 24), scale: (f32_at(r, 28), f32_at(r, 32)), reference: (i32_at(r, 36), i32_at(r, 40)), options, rect: rect_at(r, 56), chars, dx }))
            }
            FILLRGN | FRAMERGN | INVERTRGN | PAINTRGN => {
                let at = match kind {
                    FILLRGN => 32,
                    FRAMERGN => 40,
                    _ => 28,
                };
                need(at + 32)?;
                let brush = if kind == FILLRGN || kind == FRAMERGN { u32_at(r, 28) } else { 0 };
                let stroke = if kind == FRAMERGN { (i32_at(r, 32), i32_at(r, 36)) } else { (0, 0) };
                Record::Region { kind, bounds: rect_at(r, 8), brush, stroke, rgn: RgnData::at(r, at) }
            }
            EXTSELECTCLIPRGN => {
                need(16)?;
                let rgn = (u32_at(r, 8) >= 32 && r.len() >= 48).then(|| RgnData::at(r, 16));
                Record::ClipRgn { mode: u32_at(r, 12), rgn }
            }
            BITBLT | STRETCHBLT | MASKBLT | ALPHABLEND | TRANSPARENTBLT => {
                need(if kind == BITBLT { 100 } else if kind == MASKBLT { 128 } else { 108 })?;
                let dst = [24, 28, 32, 36].map(|at| i32_at(r, at));
                let src_size = if kind == BITBLT || kind == MASKBLT { (dst[2], dst[3]) } else { (i32_at(r, 100), i32_at(r, 104)) };
                let mask = if kind == MASKBLT { Dib::at(r, 112).map(|d| ((i32_at(r, 100), i32_at(r, 104)), u32_at(r, 108), d)) } else { None };
                Record::Blt(Box::new(Blt {
                    kind,
                    bounds: rect_at(r, 8),
                    dst,
                    rop: u32_at(r, 40),
                    src: (i32_at(r, 44), i32_at(r, 48)),
                    src_size,
                    xform: xform_at(r, 52),
                    bk_color: u32_at(r, 76),
                    usage: u32_at(r, 80),
                    dib: Dib::at(r, 84),
                    mask,
                    plg: [(0, 0); 3],
                }))
            }
            PLGBLT => {
                need(140)?;
                let p = |at: usize| (i32_at(r, at), i32_at(r, at + 4));
                let mask = Dib::at(r, 124).map(|d| (p(112), u32_at(r, 120), d));
                Record::Blt(Box::new(Blt {
                    kind,
                    bounds: rect_at(r, 8),
                    dst: [0; 4],
                    rop: 0x00CC_0020,
                    src: p(48),
                    src_size: p(56),
                    xform: xform_at(r, 64),
                    bk_color: u32_at(r, 88),
                    usage: u32_at(r, 92),
                    dib: Dib::at(r, 96),
                    mask,
                    plg: [p(24), p(32), p(40)],
                }))
            }
            SETDIBITSTODEVICE | STRETCHDIBITS => {
                need(if kind == SETDIBITSTODEVICE { 76 } else { 80 })?;
                let stretch = kind == STRETCHDIBITS;
                Record::DiBits(Box::new(DiBits {
                    kind,
                    bounds: rect_at(r, 8),
                    dst: (i32_at(r, 24), i32_at(r, 28)),
                    src: (i32_at(r, 32), i32_at(r, 36)),
                    src_size: (i32_at(r, 40), i32_at(r, 44)),
                    usage: u32_at(r, 64),
                    rop: if stretch { u32_at(r, 68) } else { 0x00CC_0020 },
                    dst_size: if stretch { (i32_at(r, 72), i32_at(r, 76)) } else { (i32_at(r, 40), i32_at(r, 44)) },
                    start_scan: if stretch { 0 } else { u32_at(r, 68) },
                    scans: if stretch { 0 } else { u32_at(r, 72) },
                    dib: Dib::at(r, 48),
                }))
            }
            GRADIENTFILL => {
                need(36)?;
                let (vertices, shapes, mode) = (u32_at(r, 24) as usize, u32_at(r, 28), u32_at(r, 32));
                let indices = (shapes as usize).checked_mul(if mode == 2 { 3 } else { 2 })?;
                need(36usize.checked_add(vertices.checked_mul(16)?)?.checked_add(indices.checked_mul(4)?)?)?;
                let vertex = |at: usize| ((i32_at(r, at), i32_at(r, at + 4)), [0, 2, 4, 6].map(|c| u16_at(r, at + 8 + c)));
                let mesh_at = 36 + 16 * vertices;
                Record::GradientFill {
                    bounds: rect_at(r, 8),
                    mode,
                    vertices: (0..vertices).map(|i| vertex(36 + 16 * i)).collect(),
                    shapes,
                    mesh: (0..indices).map(|i| u32_at(r, mesh_at + 4 * i)).collect(),
                }
            }
            GDICOMMENT => {
                need(12)?;
                Record::Comment(r.get(12..12 + u32_at(r, 8) as usize)?.to_vec())
            }
            EOF => {
                need(20)?;
                let (n, at) = (u32_at(r, 8) as usize, u32_at(r, 12) as usize);
                let n = n.min(r.len().saturating_sub(at) / 4);
                Record::Eof { palette: (0..n).map(|i| u32_at(r, at + 4 * i)).collect() }
            }
            _ => return None,
        };
        Some(rec)
    }

    /// The record's bytes, laid out as Windows writes it.
    pub fn bytes(&self) -> Vec<u8> {
        use emr::*;
        let mut o = Out::new(self.kind());
        match self {
            Record::Header(h) => return h.bytes(),
            Record::Poly { kind, bounds, points } => {
                o.rect(*bounds).u32(points.len() as u32).points(points, is_small(*kind));
            }
            Record::PolyPoly { kind, bounds, counts, points } => {
                o.rect(*bounds).u32(counts.len() as u32).u32(points.len() as u32);
                for c in counts {
                    o.u32(*c);
                }
                o.points(points, is_small(*kind));
            }
            Record::PolyDraw { kind, bounds, points, types } => {
                o.rect(*bounds).u32(points.len() as u32).points(points, *kind == POLYDRAW16).bytes(types);
            }
            Record::Value { value, .. } => {
                o.u32(*value);
            }
            Record::Point { point, .. } => {
                o.point(*point);
            }
            Record::Empty { .. } => {}
            Record::Rect { rect, .. } => {
                o.rect(*rect);
            }
            Record::Scale { values, .. } => {
                for v in values {
                    o.i32(*v);
                }
            }
            Record::RoundRect { rect, corner } => {
                o.rect(*rect).point(*corner);
            }
            Record::Arc { rect, start, end, .. } => {
                o.rect(*rect).point(*start).point(*end);
            }
            Record::AngleArc { center, radius, start, sweep } => {
                o.point(*center).u32(*radius).f32(*start).f32(*sweep);
            }
            Record::SetPixel { point, color } => {
                o.point(*point).u32(*color);
            }
            Record::Transform { kind, xform, mode } => {
                o.xform(xform);
                if *kind == MODIFYWORLDTRANSFORM {
                    o.u32(*mode);
                }
            }
            Record::CreatePen { handle, style, width, color } => {
                o.u32(*handle).u32(*style).point(*width).u32(*color);
            }
            Record::CreateBrush { handle, style, color, hatch } => {
                o.u32(*handle).u32(*style).u32(*color).u32(*hatch);
            }
            Record::ExtCreatePen { handle, style, width, brush_style, color, hatch, entries, dib } => {
                // Windows counts one more style entry than there is (the
                // [1] array at the end of EXTLOGPEN), and its bitmap goes
                // after that.
                let fixed = 52 + 4 * entries.len() as u32 + 4;
                let (bmi, bits) = dib.as_ref().map_or((0, 0), |d| (d.bmi.len() as u32, d.bits.len() as u32));
                let (off_bmi, off_bits) = if bmi == 0 { (fixed, fixed) } else { (fixed, fixed + bmi) };
                o.u32(*handle).u32(off_bmi).u32(bmi).u32(off_bits).u32(bits);
                o.u32(*style).u32(*width).u32(*brush_style).u32(*color).u32(*hatch).u32(entries.len() as u32);
                for e in entries {
                    o.u32(*e);
                }
                o.u32(0);
                if let Some(d) = dib {
                    o.bytes(&d.bmi).bytes(&d.bits);
                }
            }
            Record::PatternBrush { handle, usage, dib, .. } => {
                // An extra DWORD (0x20000000) before the bitmap, as
                // Windows writes it.
                let off_bmi = 36;
                o.u32(*handle).u32(*usage).u32(off_bmi).u32(dib.bmi.len() as u32).u32(off_bmi + dib.bmi.len() as u32).u32(dib.bits.len() as u32);
                o.u32(0x2000_0000).bytes(&dib.bmi).bytes(&dib.bits);
            }
            Record::CreateFont { handle, logfont } => {
                o.u32(*handle).bytes(logfont);
            }
            Record::CreatePalette { handle, entries } => {
                o.u32(*handle);
                o.0.extend_from_slice(&0x300u16.to_le_bytes());
                o.0.extend_from_slice(&(entries.len() as u16).to_le_bytes());
                for e in entries {
                    o.u32(*e);
                }
            }
            Record::Text(t) => {
                let n = t.chars.len() as u32;
                let text_size = if t.wide { 2 * ((n + 1) & !1) } else { (n + 3) & !3 };
                o.rect(t.bounds).u32(t.graphics_mode).f32(t.scale.0).f32(t.scale.1).point(t.reference).u32(n).u32(76).u32(t.options).rect(t.rect);
                o.u32(if t.dx.is_empty() { 0 } else { 76 + text_size });
                let start = o.0.len();
                for &c in &t.chars {
                    if t.wide {
                        o.0.extend_from_slice(&c.to_le_bytes());
                    } else {
                        o.0.push(c as u8);
                    }
                }
                o.0.resize(start + text_size as usize, 0);
                for d in &t.dx {
                    o.i32(*d);
                }
            }
            Record::Region { kind, bounds, brush, stroke, rgn } => {
                o.rect(*bounds).u32(rgn.size());
                if *kind == FILLRGN || *kind == FRAMERGN {
                    o.u32(*brush);
                }
                if *kind == FRAMERGN {
                    o.point(*stroke);
                }
                rgn.write(&mut o);
            }
            Record::ClipRgn { mode, rgn } => {
                o.u32(rgn.as_ref().map_or(0, RgnData::size)).u32(*mode);
                if let Some(rgn) = rgn {
                    rgn.write(&mut o);
                }
            }
            Record::Blt(b) => {
                let fixed: u32 = match b.kind {
                    BITBLT => 100,
                    MASKBLT => 128,
                    PLGBLT => 140,
                    _ => 108,
                };
                let (bmi, bits) = b.dib.as_ref().map_or((0, 0), |d| (d.bmi.len() as u32, d.bits.len() as u32));
                let src_offsets = if b.dib.is_some() { (fixed, bmi, fixed + bmi, bits) } else { (0, 0, 0, 0) };
                let mask_at = fixed + bmi + bits;
                let mask_offsets = match &b.mask {
                    Some((_, _, m)) => (mask_at, m.bmi.len() as u32, mask_at + m.bmi.len() as u32, m.bits.len() as u32),
                    None => (0, 0, 0, 0),
                };
                // (Without a mask Windows still writes DIB_PAL_INDICES.)
                let (mask_origin, mask_usage) = b.mask.as_ref().map_or(((0, 0), 2), |m| (m.0, m.1));
                o.rect(b.bounds);
                if b.kind == PLGBLT {
                    for p in b.plg {
                        o.point(p);
                    }
                    o.point(b.src).point(b.src_size);
                } else {
                    for v in b.dst {
                        o.i32(v);
                    }
                    o.u32(b.rop).point(b.src);
                }
                o.xform(&b.xform).u32(b.bk_color).u32(b.usage);
                o.u32(src_offsets.0).u32(src_offsets.1).u32(src_offsets.2).u32(src_offsets.3);
                if b.kind == MASKBLT || b.kind == PLGBLT {
                    o.point(mask_origin).u32(mask_usage).u32(mask_offsets.0).u32(mask_offsets.1).u32(mask_offsets.2).u32(mask_offsets.3);
                } else if b.kind != BITBLT {
                    o.point(b.src_size);
                }
                if let Some(d) = &b.dib {
                    o.bytes(&d.bmi).bytes(&d.bits);
                }
                if let Some((_, _, m)) = &b.mask {
                    o.bytes(&m.bmi).bytes(&m.bits);
                }
            }
            Record::DiBits(d) => {
                let stretch = d.kind == STRETCHDIBITS;
                let fixed: u32 = if stretch { 80 } else { 76 };
                let (bmi, bits) = d.dib.as_ref().map_or((0, 0), |d| (d.bmi.len() as u32, d.bits.len() as u32));
                // The colour table and the bits each padded to a DWORD.
                let bmi_padded = (bmi + 3) & !3;
                let offsets = if d.dib.is_some() { (fixed, bmi, fixed + bmi_padded, bits) } else { (0, 0, 0, 0) };
                o.rect(d.bounds).point(d.dst).point(d.src).point(d.src_size);
                o.u32(offsets.0).u32(offsets.1).u32(offsets.2).u32(offsets.3).u32(d.usage);
                if stretch {
                    o.u32(d.rop).point(d.dst_size);
                } else {
                    o.u32(d.start_scan).u32(d.scans);
                }
                if let Some(dib) = &d.dib {
                    o.bytes(&dib.bmi).pad().bytes(&dib.bits);
                }
            }
            Record::GradientFill { bounds, mode, vertices, shapes, mesh } => {
                o.rect(*bounds).u32(vertices.len() as u32).u32(*shapes).u32(*mode);
                for (point, colour) in vertices {
                    o.point(*point);
                    for c in colour {
                        o.bytes(&c.to_le_bytes());
                    }
                }
                for index in mesh {
                    o.u32(*index);
                }
            }
            Record::Comment(data) => {
                o.u32(data.len() as u32).bytes(data);
            }
            Record::Eof { palette } => {
                let n = palette.len() as u32;
                o.u32(n).u32(16);
                for p in palette {
                    o.u32(*p);
                }
                o.u32(20 + 4 * n);
            }
            Record::Other { data, .. } => {
                o.bytes(data);
            }
        }
        o.done()
    }
}

/// The records of a file, read.
pub fn parse_all(file: &[u8]) -> Vec<Record> {
    records(file).into_iter().map(|(_, r)| Record::parse(r)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_record_of_more_characters_than_it_holds_is_not_read() {
        // #350: nChars of 4 Gi were collected before the bounds check.
        let mut r = vec![0u8; 80];
        r[0..4].copy_from_slice(&emr::EXTTEXTOUTW.to_le_bytes());
        r[4..8].copy_from_slice(&80u32.to_le_bytes());
        r[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
        r[48..52].copy_from_slice(&76u32.to_le_bytes());
        assert!(!matches!(Record::parse(&r), Record::Text(_)));
        r[44..48].copy_from_slice(&2u32.to_le_bytes());
        assert!(matches!(Record::parse(&r), Record::Text(t) if t.chars.len() == 2));
    }

    #[test]
    fn records_read_and_write_back_byte_for_byte() {
        let dib = Dib { bmi: [40u32, 2, 2, 0x0020_0001, 0, 16, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect(), bits: vec![7; 16] };
        let all = vec![
            Record::Poly { kind: emr::POLYLINE16, bounds: [1, 2, 3, 4], points: vec![(1, 2), (-3, 4)] },
            Record::Poly { kind: emr::POLYGON, bounds: [1, 2, 3, 4], points: vec![(100_000, 2), (-3, 4), (5, 6)] },
            Record::PolyPoly { kind: emr::POLYPOLYGON16, bounds: EMPTY, counts: vec![2, 1], points: vec![(1, 2), (3, 4), (5, 6)] },
            Record::PolyDraw { kind: emr::POLYDRAW, bounds: EMPTY, points: vec![(1, 2), (3, 4), (5, 6)], types: vec![6, 2, 3] },
            Record::Value { kind: emr::SETTEXTCOLOR, value: 0x123456 },
            Record::Point { kind: emr::MOVETOEX, point: (-5, 9) },
            Record::Empty { kind: emr::SAVEDC },
            Record::Rect { kind: emr::RECTANGLE, rect: [10, 10, 19, 19] },
            Record::Scale { kind: emr::SCALEWINDOWEXTEX, values: [1, 2, 3, 4] },
            Record::RoundRect { rect: [0, 0, 9, 9], corner: (3, 4) },
            Record::Arc { kind: emr::PIE, rect: [0, 0, 9, 9], start: (9, 5), end: (5, 0) },
            Record::AngleArc { center: (5, 5), radius: 4, start: 10.0, sweep: 90.0 },
            Record::SetPixel { point: (3, 4), color: 0xFF },
            Record::Transform { kind: emr::MODIFYWORLDTRANSFORM, xform: [2.0, 0.0, 0.0, 2.0, 1.0, 1.0], mode: 2 },
            Record::Transform { kind: emr::SETWORLDTRANSFORM, xform: IDENTITY, mode: 0 },
            Record::CreatePen { handle: 1, style: 2, width: (3, 0), color: 0xFF },
            Record::CreateBrush { handle: 2, style: 2, color: 0xFF00, hatch: 3 },
            Record::ExtCreatePen { handle: 3, style: 0x0001_0007, width: 4, brush_style: 0, color: 9, hatch: 0, entries: vec![3, 1], dib: None },
            Record::PatternBrush { kind: emr::CREATEDIBPATTERNBRUSHPT, handle: 4, usage: 0, dib: dib.clone() },
            Record::CreateFont { handle: 5, logfont: (0..320).map(|i| i as u8).collect() },
            Record::CreatePalette { handle: 6, entries: vec![0x10203, 0x40506] },
            Record::Text(Box::new(Text { wide: true, bounds: [1, 2, 3, 4], graphics_mode: 1, scale: (1.5, 2.5), reference: (5, 6), options: 4, rect: [0, 0, 9, 9], chars: vec![0x41, 0x42, 0x43], dx: vec![7, 8, 9] })),
            Record::Text(Box::new(Text { wide: false, bounds: EMPTY, graphics_mode: 2, scale: (0.0, 0.0), reference: (5, 6), options: 0, rect: EMPTY, chars: vec![0x41], dx: vec![] })),
            Record::Region { kind: emr::FRAMERGN, bounds: [0, 0, 9, 9], brush: 2, stroke: (1, 2), rgn: RgnData { bounds: [0, 0, 10, 10], rects: vec![[0, 0, 10, 10]] } },
            Record::Region { kind: emr::INVERTRGN, bounds: [0, 0, 9, 9], brush: 0, stroke: (0, 0), rgn: RgnData { bounds: [0, 0, 10, 10], rects: vec![[0, 0, 10, 5], [0, 5, 4, 10]] } },
            Record::ClipRgn { mode: 5, rgn: None },
            Record::ClipRgn { mode: 1, rgn: Some(RgnData { bounds: [0, 0, 3, 3], rects: vec![[0, 0, 3, 3]] }) },
            Record::Blt(Box::new(Blt { kind: emr::STRETCHBLT, bounds: [0, 0, 3, 3], dst: [0, 0, 4, 4], rop: 0x00CC_0020, src: (0, 0), src_size: (2, 2), xform: [0.5, 0.0, 0.0, 1.0, 0.0, 0.0], bk_color: 0xFF_FFFF, usage: 0, dib: Some(dib.clone()), mask: None, plg: [(0, 0); 3] })),
            Record::Blt(Box::new(Blt { kind: emr::BITBLT, bounds: [0, 0, 3, 3], dst: [0, 0, 4, 4], rop: 0x00F0_0021, src: (0, 0), src_size: (4, 4), xform: IDENTITY, bk_color: 0, usage: 0, dib: None, mask: None, plg: [(0, 0); 3] })),
            Record::Blt(Box::new(Blt { kind: emr::MASKBLT, bounds: [0, 0, 3, 3], dst: [0, 0, 2, 2], rop: 0xAACC_0020, src: (0, 0), src_size: (2, 2), xform: IDENTITY, bk_color: 0, usage: 0, dib: Some(dib.clone()), mask: Some(((1, 1), 0, dib.clone())), plg: [(0, 0); 3] })),
            Record::Blt(Box::new(Blt { kind: emr::PLGBLT, bounds: [0, 0, 3, 3], dst: [0; 4], rop: 0x00CC_0020, src: (0, 0), src_size: (2, 2), xform: IDENTITY, bk_color: 0, usage: 0, dib: Some(dib.clone()), mask: None, plg: [(0, 0), (2, 0), (0, 2)] })),
            Record::DiBits(Box::new(DiBits { kind: emr::STRETCHDIBITS, bounds: [0, 0, 3, 3], dst: (0, 0), src: (0, 0), src_size: (2, 2), usage: 0, rop: 0x00CC_0020, dst_size: (4, 4), start_scan: 0, scans: 0, dib: Some(dib.clone()) })),
            Record::DiBits(Box::new(DiBits { kind: emr::SETDIBITSTODEVICE, bounds: [0, 0, 1, 1], dst: (0, 0), src: (0, 0), src_size: (2, 2), usage: 0, rop: 0x00CC_0020, dst_size: (2, 2), start_scan: 0, scans: 2, dib: Some(dib.clone()) })),
            Record::Comment(b"GDIC12345".to_vec()),
            Record::Eof { palette: vec![] },
            Record::Eof { palette: vec![0xFF, 0xFF00] },
            Record::GradientFill { bounds: [1, 10, 299, 309], mode: 2, vertices: vec![((1, 10), [0xFF00, 0x8000, 0, 0x8001]), ((200, 210), [0, 0, 0xFF00, 0xFF00])], shapes: 1, mesh: vec![0, 1, 0] },
            Record::GradientFill { bounds: [0, 0, 9, 9], mode: 0, vertices: vec![((0, 0), [0; 4]), ((10, 10), [0xFF00; 4])], shapes: 1, mesh: vec![0, 1] },
            Record::Other { kind: 119, data: vec![1, 2, 3, 4] },
        ];
        for rec in all {
            let bytes = rec.bytes();
            assert_eq!(u32_at(&bytes, 4) as usize, bytes.len(), "{rec:?}");
            assert_eq!(bytes.len() % 4, 0);
            let back = Record::parse(&bytes);
            // A comment is kept to its length, unpadded.
            assert_eq!(back, rec, "{rec:?}");
            assert_eq!(back.bytes(), bytes);
        }
    }

    #[test]
    fn a_header_reads_and_writes_with_its_description() {
        let h = Header { bounds: [0, 0, 55, 15], frame: [0, 0, 1633, 439], version: 0x10000, bytes: 300, records: 11, handles: 1, description: "Prog\0Title\0\0".encode_utf16().collect(), palette_entries: 0, device: (1280, 1024), millimeters: (380, 300), pixel_format: (0, 0), opengl: 0, micrometers: (380_000, 300_000) };
        let bytes = h.bytes();
        assert_eq!(bytes.len(), 108 + 24);
        assert_eq!(h.size() as usize, bytes.len());
        assert_eq!(u32_at(&bytes, 64), 108);
        assert_eq!(Header::parse(&bytes), Some(h));
    }
}
