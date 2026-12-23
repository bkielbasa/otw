//! What the GDI tests share: guest memory, the calls' entry, device contexts, sections and colours.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gradient::Vertex;

/// Memory that notes the longest read made of it.
pub(super) struct Reads(pub(super) crate::win32::nt6::testing::Sparse, pub(super) usize);
impl GuestMemory for Reads {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.1 = self.1.max(len);
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
}

pub(super) fn gdi(ctx: &ApiContext, memory: &mut Reads, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

pub(super) const RED: u32 = 0x0000_00FF; // COLORREFs
pub(super) const GREEN: u32 = 0x0000_FF00;
pub(super) const BLUE: u32 = 0x00FF_0000;
pub(super) const WHITE: u32 = 0x00FF_FFFF;
pub(super) const BLACK: u32 = 0;
pub(super) const MAGENTA: u32 = 0x00FF_00FF;

/// A context on the Windows runners' 1024 x 768 screen, where the lines
/// the tests replay were measured (the metric mapping modes' extents are
/// the screen's size, #1454).
pub(super) fn setup() -> (ApiContext, Reads) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    (ctx, Reads(crate::win32::nt6::testing::Sparse::new(4), 0))
}

/// A memory DC with a `w` by `h` colour bitmap filled with `colour`.
pub(super) fn colour_dc(ctx: &ApiContext, memory: &mut Reads, w: u32, h: u32, colour: u32) -> u32 {
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(ctx, memory, "CreateBitmap", &[w, h, 1, 32, 0]);
    gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
    for y in 0..h {
        for x in 0..w {
            gdi(ctx, memory, "SetPixelV", &[dc, x, y, colour]);
        }
    }
    dc
}

/// A monochrome bitmap of `rows` ('1' white, '0' black).
pub(super) fn mono(ctx: &ApiContext, memory: &mut Reads, rows: &[&str]) -> u32 {
    let width = rows[0].len();
    let stride = width.div_ceil(16) * 2;
    let mut bits = vec![0u8; stride * rows.len()];
    for (y, row) in rows.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            if c == '1' {
                bits[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    memory.write_bytes(0x3000, &bits);
    gdi(ctx, memory, "CreateBitmap", &[width as u32, rows.len() as u32, 1, 1, 0x3000])
}

pub(super) fn row(ctx: &ApiContext, memory: &mut Reads, dc: u32, y: u32, width: u32) -> Vec<u32> {
    (0..width).map(|x| gdi(ctx, memory, "GetPixel", &[dc, x, y])).collect()
}

/// BLENDFUNCTION { AC_SRC_OVER, 0, constant, format } as a DWORD.
pub(super) fn blend(constant: u32, format: u32) -> u32 {
    format << 24 | constant << 16
}

/// A memory DC with a top-down 32-bit DIB section of `pixels` (BGRA
/// words, 0xAARRGGBB), `w` wide; its bits' address.
pub(super) fn section_dc(ctx: &ApiContext, memory: &mut Reads, w: u32, pixels: &[u32], at: u32) -> (u32, u32) {
    let h = pixels.len() as u32 / w;
    let header: Vec<u8> = [40u32, w, (-(h as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(at, &header);
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let section = gdi(ctx, memory, "CreateDIBSection", &[dc, at, 0, at + 0x100, 0, 0]);
    let bits = memory.read_bytes(at + 0x100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    memory.write_bytes(bits, &bytes);
    gdi(ctx, memory, "SelectObject", &[dc, section]);
    (dc, bits)
}

pub(super) fn words(memory: &mut Reads, at: u32, n: usize) -> Vec<u32> {
    memory.read_bytes(at, n * 4).unwrap().chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// A 32-bit section filled with 0xCC bytes (alpha 0xCC), as Wine's
/// dib.c tests start each 32-bit drawing whose result they compare
/// with Windows'.
pub(super) fn cc_section(ctx: &ApiContext, memory: &mut Reads, w: u32, h: u32, at: u32) -> (u32, u32) {
    section_dc(ctx, memory, w, &vec![0xCCCC_CCCC; (w * h) as usize], at)
}

pub(super) fn le_words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|p| p.to_le_bytes()).collect()
}

pub(super) fn bitfields_header(size: u32, w: u32, h: u32, bpp: u16, masks: Option<(u32, u32, u32)>) -> Vec<u8> {
    let compression = if masks.is_some() { 3u32 } else { 0 };
    let mut header: Vec<u8> = [size, w, (-(h as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, bpp].iter().flat_map(|v| v.to_le_bytes())).chain(compression.to_le_bytes()).chain([0u8; 20]).collect();
    if let Some((r, g, b)) = masks {
        header.extend(le_words(&[r, g, b]));
    }
    header.resize(header.len().max(size as usize), 0);
    header
}

/// A DIB section made from `header` at `at`, selected into a new DC:
/// (DC, section, bits).
pub(super) fn bitfields_section(ctx: &ApiContext, memory: &mut Reads, header: &[u8], at: u32) -> (u32, u32, u32) {
    memory.write_bytes(at, header);
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let section = gdi(ctx, memory, "CreateDIBSection", &[dc, at, 0, at + 0x100, 0, 0]);
    assert_ne!(section, 0, "CreateDIBSection");
    let bits = words(memory, at + 0x100, 1)[0];
    gdi(ctx, memory, "SelectObject", &[dc, section]);
    (dc, section, bits)
}

pub(super) fn halfwords(memory: &mut Reads, at: u32, n: usize) -> Vec<u16> {
    memory.read_bytes(at, n * 2).unwrap().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
}

pub(super) const RECT_H: u32 = 0;
pub(super) const RECT_V: u32 = 1;
pub(super) const TRIANGLE: u32 = 2;

/// TRIVERTEXes at 0x2000 and a mesh of `indices` at 0x2800.
pub(super) fn gradient_args(memory: &mut Reads, vertices: &[Vertex], indices: &[usize]) -> (u32, u32) {
    let bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|v| {
            let mut b = Vec::new();
            b.extend_from_slice(&v.x.to_le_bytes());
            b.extend_from_slice(&v.y.to_le_bytes());
            for c in [v.red, v.green, v.blue, v.alpha] {
                b.extend_from_slice(&c.to_le_bytes());
            }
            b
        })
        .collect();
    memory.write_bytes(0x2000, &bytes);
    let mesh: Vec<u8> = indices.iter().flat_map(|&i| (i as u32).to_le_bytes()).collect();
    memory.write_bytes(0x2800, &mesh);
    (0x2000, 0x2800)
}

pub(super) fn fill(ctx: &ApiContext, memory: &mut Reads, dc: u32, vertices: &[Vertex], indices: &[usize], mode: u32) -> u32 {
    let (v, mesh) = gradient_args(memory, vertices, indices);
    let shapes = indices.len() as u32 / if mode == TRIANGLE { 3 } else { 2 };
    gdi(ctx, memory, "GdiGradientFill", &[dc, v, vertices.len() as u32, mesh, shapes, mode])
}

pub(super) fn vertex(x: i32, y: i32, red: u16, green: u16, blue: u16, alpha: u16) -> Vertex {
    Vertex { x, y, red, green, blue, alpha }
}

/// How a run is drawn: by the A call (ExtTextOutA, TextOutA), the W call,
/// or the way the W call draws text past a raster font's face
/// (`mixed::gdi_text_out`), all of which draw a raster font's run alike
/// (#1503).
#[derive(Clone, Copy, Debug)]
pub(super) enum Call {
    A,
    W,
    Wide,
}

pub(super) const CALLS: [Call; 3] = [Call::A, Call::W, Call::Wide];
