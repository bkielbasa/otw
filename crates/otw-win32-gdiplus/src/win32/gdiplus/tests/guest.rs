//! GDIP.EXE's checks (gdip.c until #1048), made here of the flat API
//! itself: what the program checked on OTW when tests/gdiplus_vm.rs ran it
//! (#56, #169, #170, #178, #179, #187, #188; #893), one test for each of
//! its functions and one for the scene it painted in its window. The
//! values are the program's, which Windows passes (scripts/windows-oracle
//! runs it there). Its pictures (the output of gdip_images.py, deleted
//! with it in #1048, and the two JPEGs ImageMagick made of quad.ppm, as
//! GDIP.EXE held them) are in testdata/gdip.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use super::{f, one_param, BLUE, GREEN, RED, SAVE_FLAG, WHITE};
use crate::win32::nt6::testing::{read_wide, wide, x86, Sparse};

const PNG: &[u8] = include_bytes!("../testdata/gdip/quad.png");
const BMP: &[u8] = include_bytes!("../testdata/gdip/quad.bmp");
const JPEG: &[u8] = include_bytes!("../testdata/gdip/quad.jpg");
const EXIF: &[u8] = include_bytes!("../testdata/gdip/exif.jpg");
const GIF: &[u8] = include_bytes!("../testdata/gdip/quad.gif");
const TIF: &[u8] = include_bytes!("../testdata/gdip/quad.tif");
const EMF: &[u8] = include_bytes!("../testdata/gdip/quad.emf");
const EMFPLUS: &[u8] = include_bytes!("../testdata/gdip/quadplus.emf");
const TEXTPLUS: &[u8] = include_bytes!("../testdata/gdip/textplus.emf");
const GDITEXT: &[u8] = include_bytes!("../testdata/gdip/gditext.emf");
const GDIMORE: &[u8] = include_bytes!("../testdata/gdip/gdimore.emf");
const TEXTBOX: &[u8] = include_bytes!("../testdata/gdip/textbox.emf");
const GDIBOX: &[u8] = include_bytes!("../testdata/gdip/gdibox.emf");
const BOXFONT: &[u8] = include_bytes!("../testdata/gdip/boxfont.ttf");

const BLACK: u32 = 0xFF00_0000;
const CYAN: u32 = 0xFF00_FFFF;

const FRAME_TIME: [u8; 16] = image::guid(0x6aed_bd6d, 0x3fb5, 0x418a, [0x83, 0xa6, 0x7f, 0x45, 0x22, 0x9d, 0xc8, 0x72]);
const FRAME_PAGE: [u8; 16] = image::guid(0x7462_dc86, 0x6180, 0x4c7e, [0x8e, 0x3f, 0xee, 0x73, 0x33, 0xa7, 0xa4, 0x83]);
const ENCODER_QUALITY: [u8; 16] = image::guid(0x1d5b_e4b5, 0xfa4a, 0x452d, [0x9c, 0xdd, 0x5d, 0xb3, 0x51, 0x05, 0xe7, 0xeb]);
const ENCODER_TRANSFORMATION: [u8; 16] = image::guid(0x8d0e_b2d1, 0xa58e, 0x4ea8, [0xaa, 0x14, 0x10, 0x80, 0x74, 0xb7, 0xb6, 0xf9]);
const ENCODER_RENDER_METHOD: [u8; 16] = image::guid(0x6d42_c53a, 0x229a, 0x4825, [0x8b, 0xb7, 0x5c, 0x99, 0xe2, 0xb9, 0xa8, 0xb8]);

/// A 32-bit program's memory with the IStreams GDIP.EXE implements in it
/// (Read, Write and Seek; the rest E_NOTIMPL): stream `i` is at
/// `STREAMS + 16 * i`.
struct Mem {
    inner: Sparse,
    streams: Vec<(Vec<u8>, usize)>,
}

const STREAMS: u32 = 0x8000;
const VTABLE: u32 = 0x7000;
const METHODS: u32 = 0xF000;

impl GuestMemory for Mem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let index = ((args[0] - STREAMS) / 16) as usize;
        let (data, position) = self.streams.get_mut(index)?;
        match func - METHODS {
            // Read(this, buffer, count, &done): S_FALSE at the end.
            3 => {
                let count = (args[2] as usize).min(data.len() - *position);
                self.inner.write_bytes(args[1], &data[*position..*position + count]);
                *position += count;
                if args[3] != 0 {
                    self.inner.write_u32(args[3], count as u32);
                }
                Some(u32::from(count == 0))
            }
            // Write(this, buffer, count, &done)
            4 => {
                let bytes = self.inner.read_bytes(args[1], args[2] as usize)?;
                if data.len() < *position + bytes.len() {
                    data.resize(*position + bytes.len(), 0);
                }
                data[*position..*position + bytes.len()].copy_from_slice(&bytes);
                *position += bytes.len();
                if args[3] != 0 {
                    self.inner.write_u32(args[3], bytes.len() as u32);
                }
                Some(0)
            }
            // Seek(this, move low, move high, origin, &position)
            5 => {
                let offset = (args[1] as u64 | (args[2] as u64) << 32) as i64;
                let base = match args[3] {
                    0 => 0,
                    1 => *position as i64,
                    _ => data.len() as i64,
                };
                *position = (base + offset) as usize;
                if args[4] != 0 {
                    self.inner.write_bytes(args[4], &(*position as u64).to_le_bytes());
                }
                Some(0)
            }
            _ => Some(0x8000_4001),
        }
    }
}

/// GDIP.EXE: a 32-bit program calling GDI+, with a drive C: of its own
/// for the files it writes in C:\TEMP.
struct G {
    ctx: ApiContext,
    m: Mem,
    scratch: u32,
    drive: crate::win32::crt::TestDir,
}

impl G {
    fn new(name: &str) -> G {
        let drive = crate::win32::crt::TestDir::drive(&format!("gdip-{name}"));
        std::fs::create_dir_all(drive.join("TEMP")).unwrap();
        let (ctx, mut inner) = x86();
        for i in 0..14 {
            inner.write_u32(VTABLE + 4 * i, METHODS + i);
        }
        G { ctx, m: Mem { inner, streams: Vec::new() }, scratch: 0x10_0000, drive }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        dispatch(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} is not offered")).value
    }

    fn ok(&mut self, name: &str, args: &[u32]) {
        assert_eq!(self.call(name, args), OK, "{name}{args:x?}");
    }

    /// Room for a result.
    fn out(&mut self) -> u32 {
        self.scratch += 0x100;
        self.scratch
    }

    fn u32_at(&mut self, va: u32) -> u32 {
        self.m.read_u32(va).unwrap()
    }

    fn f32_at(&mut self, va: u32) -> f32 {
        f32::from_bits(self.u32_at(va))
    }

    fn rect_at(&mut self, va: u32, int: bool) -> RectF {
        read_rect(&mut self.m, u64::from(va), int)
    }

    /// Make an object through a call whose last argument is its out
    /// pointer.
    fn make(&mut self, name: &str, args: &[u32]) -> u32 {
        let out = self.out();
        let mut all = args.to_vec();
        all.push(out);
        self.ok(name, &all);
        self.u32_at(out)
    }

    /// A `w`×`h` ARGB bitmap and a graphics on it.
    fn canvas(&mut self, w: u32, h: u32) -> (u32, u32) {
        let bitmap = self.make("GdipCreateBitmapFromScan0", &[w, h, 0, image::FORMAT_32BPP_ARGB, 0]);
        let g = self.make("GdipGetImageGraphicsContext", &[bitmap]);
        (bitmap, g)
    }

    fn pixel(&mut self, bitmap: u32, x: u32, y: u32) -> u32 {
        let out = self.out();
        let _ = self.m.write_u32(out, 0xDEAD_BEEF);
        self.ok("GdipBitmapGetPixel", &[bitmap, x, y, out]);
        self.u32_at(out)
    }

    /// The pixels at these places.
    fn pixels<const N: usize>(&mut self, bitmap: u32, at: [(u32, u32); N]) -> [u32; N] {
        at.map(|(x, y)| self.pixel(bitmap, x, y))
    }

    /// The image as it is now, to look at many of its pixels.
    fn picture(&mut self, bitmap: u32) -> Bitmap {
        let Some(Object::Image(b)) = get(&self.ctx, bitmap) else { panic!("an image") };
        b
    }

    fn solid(&mut self, argb: u32) -> u32 {
        self.make("GdipCreateSolidFill", &[argb])
    }

    fn pen(&mut self, argb: u32, width: f32) -> u32 {
        self.make("GdipCreatePen1", &[argb, f(width), UNIT_PIXEL])
    }

    fn ints(&mut self, values: &[i32]) -> u32 {
        let va = self.out();
        let _ = self.m.write_bytes(va, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        va
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) -> u32 {
        let va = self.out();
        write_rect(&mut self.m, u64::from(va), RectF::new(x, y, w, h), false);
        va
    }

    fn text(&mut self, s: &str) -> u32 {
        let va = self.out();
        self.scratch += 0x400;
        let _ = self.m.write_bytes(va, &wide(s));
        va
    }

    fn bytes(&mut self, bytes: &[u8]) -> u32 {
        let va = self.out();
        let _ = self.m.write_bytes(va, bytes);
        va
    }

    /// An IStream over `data`, at its start.
    fn stream(&mut self, data: &[u8]) -> u32 {
        let va = STREAMS + 16 * self.m.streams.len() as u32;
        self.m.streams.push((data.to_vec(), 0));
        self.m.inner.write_u32(va, VTABLE);
        va
    }

    fn stream_data(&mut self, stream: u32) -> Vec<u8> {
        self.m.streams[((stream - STREAMS) / 16) as usize].0.clone()
    }

    fn rewind(&mut self, stream: u32) {
        self.m.streams[((stream - STREAMS) / 16) as usize].1 = 0;
    }

    /// An image loaded from a stream over `data`.
    fn load(&mut self, name: &str, data: &[u8]) -> u32 {
        let stream = self.stream(data);
        self.make(name, &[stream])
    }

    /// C:\TEMP\`name` with `data` in it: its name in the program's memory.
    fn file(&mut self, name: &str, data: Option<&[u8]>) -> u32 {
        if let Some(data) = data {
            std::fs::write(self.drive.join("TEMP").join(name), data).unwrap();
        }
        self.text(&format!("C:\\TEMP\\{name}"))
    }

    fn file_data(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.drive.join("TEMP").join(name)).unwrap_or_default()
    }

    /// The encoder of this MIME type: its CLSID in the program's memory.
    fn encoder(&mut self, mime: &str) -> u32 {
        let (count, size) = (self.out(), self.out());
        self.ok("GdipGetImageEncodersSize", &[count, size]);
        let (n, bytes) = (self.u32_at(count), self.u32_at(size));
        let codecs = 0x20_0000;
        self.ok("GdipGetImageEncoders", &[n, bytes, codecs]);
        for i in 0..n {
            let codec = codecs + 76 * i;
            let name = self.u32_at(codec + 48);
            if read_wide(&mut self.m.inner, name) == mime {
                let clsid = self.m.read_bytes(codec, 16).unwrap();
                return self.bytes(&clsid);
            }
        }
        panic!("no encoder of {mime}");
    }

    /// EncoderParameters of one LONG.
    fn param(&mut self, guid: [u8; 16], value: u32) -> u32 {
        let va = self.out();
        one_param(&mut self.m, va, guid, value)
    }

    fn frame_count(&mut self, image: u32, dimension: [u8; 16]) -> u32 {
        let (dim, count) = (self.bytes(&dimension), self.out());
        self.ok("GdipImageGetFrameCount", &[image, dim, count]);
        self.u32_at(count)
    }

    fn select_frame(&mut self, image: u32, dimension: [u8; 16], frame: u32) -> u32 {
        let dim = self.bytes(&dimension);
        self.call("GdipImageSelectActiveFrame", &[image, dim, frame])
    }

    /// A property: (type, length, the address of its value).
    fn property(&mut self, image: u32, id: u32) -> (u32, u32, u32) {
        let size = self.out();
        self.ok("GdipGetPropertyItemSize", &[image, id, size]);
        let size = self.u32_at(size);
        assert!(size <= 512, "{size}");
        let item = 0x30_0000;
        self.ok("GdipGetPropertyItem", &[image, id, size, item]);
        (self.u32_at(item + 8) & 0xFFFF, self.u32_at(item + 4), self.u32_at(item + 12))
    }

    /// A property's first SHORT.
    fn short_property(&mut self, image: u32, id: u32) -> u32 {
        let (kind, _, value) = self.property(image, id);
        assert_eq!(kind, 3);
        self.u32_at(value) & 0xFFFF
    }

    /// A metafile's header: its type, width and height.
    fn metafile_header(&mut self, metafile: u32) -> (u32, u32, u32) {
        let header = 0x38_0000;
        self.ok("GdipGetMetafileHeaderFromMetafile", &[metafile, header]);
        (self.u32_at(header), self.u32_at(header + 32), self.u32_at(header + 36))
    }

    fn gdi(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        gdi(&self.ctx, &mut self.m, dll, name, args)
    }
}

fn near(a: u32, b: u32, tolerance: i32) -> bool {
    (0..4).all(|i| ((a >> (8 * i) & 0xFF) as i32 - (b >> (8 * i) & 0xFF) as i32).abs() <= tolerance)
}

/// A picture of the four quadrants: red, green / blue, white.
fn check_quadrants(g: &mut G, image: u32, tolerance: i32, alpha_corner: bool) {
    let (w, h) = (g.out(), g.out());
    g.ok("GdipGetImageWidth", &[image, w]);
    g.ok("GdipGetImageHeight", &[image, h]);
    assert_eq!((g.u32_at(w), g.u32_at(h)), (16, 16));
    for (x, y, want) in [(4, 4, RED), (12, 4, GREEN), (4, 12, BLUE), (12, 12, WHITE)] {
        let got = g.pixel(image, x, y);
        assert!(near(got, want, tolerance), "({x}, {y}) is {got:08x}, not {want:08x}");
    }
    if alpha_corner {
        assert_eq!(g.pixel(image, 0, 0), 0x80FF_0000);
    }
}

/// The picture turned half round: white, blue / green, red.
fn check_turned(g: &mut G, image: u32, tolerance: i32) {
    for (x, y, want) in [(4, 4, WHITE), (12, 4, BLUE), (4, 12, GREEN), (12, 12, RED)] {
        let got = g.pixel(image, x, y);
        assert!(near(got, want, tolerance), "({x}, {y}) is {got:08x}, not {want:08x}");
    }
}

fn check_big_quadrants(g: &mut G, c: u32, bottom_right: u32) {
    assert_eq!(g.pixels(c, [(8, 8), (24, 8), (8, 24), (24, 24)]), [RED, GREEN, BLUE, bottom_right]);
}

/// Opaque dark pixels in a box.
fn dark(b: &Bitmap, x0: i32, y0: i32, x1: i32, y1: i32) -> usize {
    let is_dark = |p: u32| p >> 24 > 0x80 && (p >> 16 & 0xFF) < 0x60 && (p >> 8 & 0xFF) < 0x60 && (p & 0xFF) < 0x60;
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| is_dark(b.get(x, y).unwrap())).count()
}

/// A JPEG's frame marker (0xC0 baseline, 0xC2 progressive) and its
/// luminance sampling factors.
fn jpeg_frame(data: &[u8]) -> (u8, u8) {
    let mut at = 2;
    while at + 12 < data.len() && data[at] == 0xFF {
        let marker = data[at + 1];
        if marker == 0xC0 || marker == 0xC2 {
            return (marker, data[at + 11]);
        }
        at += 2 + ((data[at + 2] as usize) << 8 | data[at + 3] as usize);
    }
    (0, 0)
}

#[test]
fn images() {
    let mut g = G::new("images");
    let (token, input) = (g.out(), g.out());
    let _ = g.m.write_u32(input, 1);
    g.ok("GdiplusStartup", &[token, input, 0]);
    // From a file.
    let path = g.file("gdip-test.png", Some(PNG));
    let png = g.make("GdipCreateBitmapFromFile", &[path]);
    check_quadrants(&mut g, png, 0, true);
    let format = g.out();
    g.ok("GdipGetImagePixelFormat", &[png, format]);
    assert_eq!(g.u32_at(format), image::FORMAT_32BPP_ARGB);
    let raw = g.out();
    g.ok("GdipGetImageRawFormat", &[png, raw]);
    assert_eq!(g.u32_at(raw), 0xb96b_3caf, "ImageFormatPNG");
    let (missing, out) = (g.text("Z:\\no\\such\\file.png"), g.out());
    assert_ne!(g.call("GdipLoadImageFromFile", &[missing, out]), OK);
    // From a stream.
    let bmp = g.load("GdipCreateBitmapFromStream", BMP);
    check_quadrants(&mut g, bmp, 0, false);
    g.ok("GdipGetImagePixelFormat", &[bmp, format]);
    assert_eq!(g.u32_at(format), image::FORMAT_24BPP_RGB);
    let jpeg = g.load("GdipLoadImageFromStream", JPEG);
    check_quadrants(&mut g, jpeg, 24, false);

    // Drawn scaled: nearest neighbour gives blocks; bilinear blends.
    let (c, gr) = g.canvas(64, 64);
    g.ok("GdipSetInterpolationMode", &[gr, 5]);
    g.ok("GdipSetPixelOffsetMode", &[gr, 4]);
    g.ok("GdipDrawImageRectI", &[gr, bmp, 0, 0, 64, 64]);
    assert_eq!(g.pixels(c, [(1, 1), (31, 31), (32, 31), (31, 32), (63, 63)]), [RED, RED, GREEN, BLUE, WHITE]);
    g.ok("GdipSetInterpolationMode", &[gr, 3]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawImageRectI", &[gr, bmp, 0, 0, 64, 64]);
    let mid = g.pixel(c, 32, 10);
    assert!(g.pixel(c, 10, 10) == RED && (mid >> 16 & 0xFF) > 0x40 && (mid >> 8 & 0xFF) > 0x40, "{mid:08x}");
    // At its own size, and a part of it.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawImageI", &[gr, png, 40, 40]);
    assert_eq!(g.pixels(c, [(44, 44), (52, 52), (56, 56)]), [RED, WHITE, 0]);
    g.ok("GdipDrawImageRectRectI", &[gr, bmp, 0, 0, 4, 4, 8, 8, 8, 8, UNIT_PIXEL, 0, 0, 0]);
    assert_eq!(g.pixel(c, 2, 2), WHITE);
    // A colour key makes white transparent.
    let attributes = g.make("GdipCreateImageAttributes", &[]);
    g.ok("GdipSetImageAttributesColorKeys", &[attributes, 0, 1, WHITE, WHITE]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawImageRectRectI", &[gr, bmp, 0, 0, 16, 16, 0, 0, 16, 16, UNIT_PIXEL, attributes, 0, 0]);
    assert_eq!(g.pixels(c, [(12, 12), (4, 4)]), [0, RED]);
    g.ok("GdipDisposeImageAttributes", &[attributes]);
    g.ok("GdipDeleteGraphics", &[gr]);
    g.ok("GdipDisposeImage", &[c]);

    // LockBits: read 24-bit rows, write 32-bit ones.
    let (data, r) = (g.out(), g.ints(&[8, 0, 8, 8]));
    g.ok("GdipBitmapLockBits", &[bmp, r, 1, image::FORMAT_24BPP_RGB, data]);
    assert_eq!((g.u32_at(data), g.u32_at(data + 4)), (8, 8));
    assert!(g.u32_at(data + 8) >= 24, "the stride");
    let row = g.u32_at(data + 16);
    assert_eq!(g.m.read_bytes(row, 3).unwrap(), [0, 0xFF, 0], "green, as BGR");
    assert_ne!(g.call("GdipBitmapLockBits", &[bmp, r, 1, image::FORMAT_24BPP_RGB, data]), OK, "already locked");
    g.ok("GdipBitmapUnlockBits", &[bmp, data]);
    g.ok("GdipBitmapLockBits", &[bmp, 0, 3, image::FORMAT_32BPP_ARGB, data]);
    let (pixels, stride) = (g.u32_at(data + 16), g.u32_at(data + 8));
    assert_eq!((g.u32_at(pixels), g.u32_at(pixels + 15 * stride + 15 * 4)), (RED, WHITE));
    let _ = g.m.write_u32(pixels + 4, 0xFF12_3456);
    g.ok("GdipBitmapUnlockBits", &[bmp, data]);
    assert_eq!(g.pixel(bmp, 1, 0), 0xFF12_3456);
    // A bitmap over this program's memory.
    let mine = g.bytes(&[0; 64]);
    let over = g.make("GdipCreateBitmapFromScan0", &[4, 4, 16, image::FORMAT_32BPP_ARGB, mine]);
    let gr = g.make("GdipGetImageGraphicsContext", &[over]);
    let blue = g.solid(BLUE);
    g.ok("GdipFillRectangleI", &[gr, blue, 1, 1, 2, 2]);
    assert_eq!((g.u32_at(mine + 5 * 4), g.u32_at(mine)), (BLUE, 0));
    g.ok("GdipDeleteGraphics", &[gr]);
    g.ok("GdipDisposeImage", &[over]);

    // Saved as PNG to a file and to a stream, and read back.
    let png_encoder = g.encoder("image/png");
    let saved = g.file("gdip-saved.png", None);
    g.ok("GdipSaveImageToFile", &[png, saved, png_encoder, 0]);
    let again = g.make("GdipLoadImageFromFile", &[saved]);
    check_quadrants(&mut g, again, 0, true);
    g.ok("GdipDisposeImage", &[again]);
    let file = g.file_data("gdip-saved.png");
    assert!(file.len() > 8 && &file[1..4] == b"PNG");
    let out = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[bmp, out, png_encoder, 0]);
    let written = g.stream_data(out);
    assert!(written.len() > 8 && written[1] == b'P');
    g.rewind(out);
    let again = g.make("GdipLoadImageFromStream", &[out]);
    assert_eq!(g.pixels(again, [(1, 0), (12, 12)]), [0xFF12_3456, WHITE]);
    for image in [again, png, bmp, jpeg] {
        g.ok("GdipDisposeImage", &[image]);
    }
    g.ok("GdipDeleteBrush", &[blue]);
}

#[test]
fn formats() {
    let mut g = G::new("formats");
    // A GIF of two frames, on FrameDimensionTime.
    let gif = g.load("GdipLoadImageFromStream", GIF);
    let dim = g.out();
    g.ok("GdipImageGetFrameDimensionsList", &[gif, dim, 1]);
    assert_eq!(g.m.read_bytes(dim, 16).unwrap(), FRAME_TIME);
    assert_eq!(g.frame_count(gif, FRAME_TIME), 2);
    check_quadrants(&mut g, gif, 0, false);
    // PropertyTagFrameDelay.
    let (_, length, value) = g.property(gif, 0x5100);
    assert_eq!((length, g.u32_at(value), g.u32_at(value + 4)), (8, 10, 20));
    assert_eq!(g.select_frame(gif, FRAME_TIME, 1), OK);
    check_turned(&mut g, gif, 0);
    assert_ne!(g.select_frame(gif, FRAME_TIME, 2), OK);
    // Saved as GIF and read back: the frame shown.
    let gif_encoder = g.encoder("image/gif");
    let gout = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[gif, gout, gif_encoder, 0]);
    let written = g.stream_data(gout);
    assert!(written.len() > 6 && written[0] == b'G' && written[3] == b'8');
    g.rewind(gout);
    let again = g.make("GdipLoadImageFromStream", &[gout]);
    check_turned(&mut g, again, 0);
    g.ok("GdipDisposeImage", &[again]);
    g.ok("GdipDisposeImage", &[gif]);

    // A TIFF of two pages: RGB, then PackBits RGBA.
    let tpath = g.file("gdip-pages.tif", Some(TIF));
    let tif = g.make("GdipLoadImageFromFile", &[tpath]);
    g.ok("GdipImageGetFrameDimensionsList", &[tif, dim, 1]);
    assert_eq!(g.m.read_bytes(dim, 16).unwrap(), FRAME_PAGE);
    assert_eq!(g.frame_count(tif, FRAME_PAGE), 2);
    check_quadrants(&mut g, tif, 0, false);
    let second = g.load("GdipCreateBitmapFromStream", TIF);
    assert_eq!(g.select_frame(second, FRAME_PAGE, 1), OK);
    check_turned(&mut g, second, 0);
    assert_eq!(g.pixel(second, 0, 0), 0x80FF_FFFF);
    // Saved as a two-page TIFF: MultiFrame, the next page, Flush.
    let tif_encoder = g.encoder("image/tiff");
    let tsaved = g.file("gdip-saved.tif", None);
    let multi = g.param(SAVE_FLAG, 18);
    g.ok("GdipSaveImageToFile", &[tif, tsaved, tif_encoder, multi]);
    let next = g.param(SAVE_FLAG, 23);
    g.ok("GdipSaveAddImage", &[tif, second, next]);
    let end = g.param(SAVE_FLAG, 20);
    g.ok("GdipSaveAdd", &[tif, end]);
    let again = g.make("GdipLoadImageFromFile", &[tsaved]);
    assert_eq!(g.frame_count(again, FRAME_PAGE), 2);
    check_quadrants(&mut g, again, 0, false);
    assert_eq!(g.select_frame(again, FRAME_PAGE, 1), OK);
    check_turned(&mut g, again, 0);
    assert_eq!(g.pixel(again, 0, 0), 0x80FF_FFFF);
    for image in [again, second, tif] {
        g.ok("GdipDisposeImage", &[image]);
    }

    // JPEG: its encoder takes a quality; lower makes a smaller file.
    let jpeg_encoder = g.encoder("image/jpeg");
    let list_size = g.out();
    g.ok("GdipGetEncoderParameterListSize", &[0, jpeg_encoder, list_size]);
    let list_size = g.u32_at(list_size);
    assert!(list_size > 4 + 2 * 28, "{list_size}");
    let list = 0x28_0000;
    g.ok("GdipGetEncoderParameterList", &[0, jpeg_encoder, list_size, list]);
    let count = g.u32_at(list);
    let quality = (0..count.min(8)).map(|i| list + 4 + 28 * i).find(|&p| g.m.read_bytes(p, 16).unwrap() == ENCODER_QUALITY).expect("a quality");
    assert_eq!(g.u32_at(quality + 20), 6, "EncoderParameterValueTypeLongRange");
    let bmp = g.load("GdipCreateBitmapFromStream", BMP);
    let mut sizes = [0; 2];
    for (i, quality) in [95, 5].into_iter().enumerate() {
        let q = g.param(ENCODER_QUALITY, quality);
        let jout = g.stream(&[]);
        g.ok("GdipSaveImageToStream", &[bmp, jout, jpeg_encoder, q]);
        sizes[i] = g.stream_data(jout).len();
        g.rewind(jout);
        let again = g.make("GdipLoadImageFromStream", &[jout]);
        if i == 0 {
            check_quadrants(&mut g, again, 24, false);
        }
        g.ok("GdipDisposeImage", &[again]);
    }
    assert!(sizes[1] < sizes[0], "{sizes:?}");

    // EXIF: a JPEG's Orientation and Make; changed and saved, kept.
    let exif = g.load("GdipLoadImageFromStream", EXIF);
    let count = g.out();
    g.ok("GdipGetPropertyCount", &[exif, count]);
    assert!(g.u32_at(count) >= 2);
    assert_eq!(g.short_property(exif, 0x0112), 6);
    let (kind, length, value) = g.property(exif, 0x010F);
    assert_eq!((kind, length, g.m.read_bytes(value, 3).unwrap().as_slice()), (2, 4, &b"OTW"[..]));
    let size = g.out();
    assert_eq!(g.call("GdipGetPropertyItemSize", &[exif, 0x9003, size]), PROPERTY_NOT_FOUND);
    let turned = g.bytes(&[3, 0]);
    let orientation = g.out();
    for (i, v) in [0x0112, 2, 3, turned].into_iter().enumerate() {
        let _ = g.m.write_u32(orientation + 4 * i as u32, v);
    }
    g.ok("GdipSetPropertyItem", &[exif, orientation]);
    let eout = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[exif, eout, jpeg_encoder, 0]);
    g.rewind(eout);
    let again = g.make("GdipLoadImageFromStream", &[eout]);
    assert_eq!(g.short_property(again, 0x0112), 3);
    check_quadrants(&mut g, again, 24, false);
    for image in [again, exif, bmp] {
        g.ok("GdipDisposeImage", &[image]);
    }
}

#[test]
fn multi_frames() {
    let mut g = G::new("multi-frames");
    let (multi, next_time, next_page, flush) = (g.param(SAVE_FLAG, 18), g.param(SAVE_FLAG, 21), g.param(SAVE_FLAG, 23), g.param(SAVE_FLAG, 20));
    // A GIF of the two frames, written to a stream as each comes: a whole
    // file after the first.
    let gif = g.load("GdipLoadImageFromStream", GIF);
    let turned = g.load("GdipLoadImageFromStream", GIF);
    assert_eq!(g.select_frame(turned, FRAME_TIME, 1), OK);
    let gif_encoder = g.encoder("image/gif");
    let gout = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[gif, gout, gif_encoder, multi]);
    let first = g.stream_data(gout);
    assert!(first.len() > 6 && first.last() == Some(&0x3B), "the trailer");
    g.ok("GdipSaveAddImage", &[gif, turned, next_time]);
    let both = g.stream_data(gout);
    assert!(both.len() > first.len() && both.last() == Some(&0x3B));
    g.ok("GdipSaveAdd", &[gif, flush]);
    g.rewind(gout);
    let again = g.make("GdipLoadImageFromStream", &[gout]);
    assert_eq!(g.frame_count(again, FRAME_TIME), 2);
    check_quadrants(&mut g, again, 0, false);
    assert_eq!(g.select_frame(again, FRAME_TIME, 1), OK);
    check_turned(&mut g, again, 0);
    let (_, length, value) = g.property(again, 0x5100);
    assert_eq!((length, g.u32_at(value), g.u32_at(value + 4)), (8, 10, 20));
    for image in [again, turned, gif] {
        g.ok("GdipDisposeImage", &[image]);
    }

    // A TIFF to a stream: the page shown added with SaveAdd; two pages
    // there before the Flush.
    let tif = g.load("GdipLoadImageFromStream", TIF);
    let tif_encoder = g.encoder("image/tiff");
    let tout = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[tif, tout, tif_encoder, multi]);
    assert_eq!(g.select_frame(tif, FRAME_PAGE, 1), OK);
    g.ok("GdipSaveAdd", &[tif, next_page]);
    let so_far = g.stream_data(tout);
    let again = g.load("GdipLoadImageFromStream", &so_far);
    assert_eq!(g.frame_count(again, FRAME_PAGE), 2);
    check_quadrants(&mut g, again, 0, false);
    assert_eq!(g.select_frame(again, FRAME_PAGE, 1), OK);
    check_turned(&mut g, again, 0);
    g.ok("GdipDisposeImage", &[again]);
    g.ok("GdipSaveAdd", &[tif, flush]);
    assert_ne!(g.call("GdipSaveAdd", &[tif, flush]), OK, "over");
    g.ok("GdipDisposeImage", &[tif]);

    // JPEG: progressive when the render method asks.
    let jpeg_encoder = g.encoder("image/jpeg");
    let bmp = g.load("GdipCreateBitmapFromStream", BMP);
    let render = g.param(ENCODER_RENDER_METHOD, 11);
    let pout = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[bmp, pout, jpeg_encoder, render]);
    assert_eq!(jpeg_frame(&g.stream_data(pout)), (0xC2, 0x22));
    g.rewind(pout);
    let again = g.make("GdipLoadImageFromStream", &[pout]);
    check_quadrants(&mut g, again, 24, false);
    g.ok("GdipDisposeImage", &[again]);
    // Turned half round: the file keeps its own sampling (quad.jpg's is
    // 4:4:4).
    let (marker, source_sampling) = jpeg_frame(JPEG);
    assert_eq!(marker, 0xC0);
    let jpeg = g.load("GdipLoadImageFromStream", JPEG);
    let turn = g.param(ENCODER_TRANSFORMATION, 14);
    let jout = g.stream(&[]);
    g.ok("GdipSaveImageToStream", &[jpeg, jout, jpeg_encoder, turn]);
    assert_eq!(jpeg_frame(&g.stream_data(jout)), (0xC0, source_sampling));
    g.rewind(jout);
    let again = g.make("GdipLoadImageFromStream", &[jout]);
    check_turned(&mut g, again, 24);
    for image in [again, jpeg, bmp] {
        g.ok("GdipDisposeImage", &[image]);
    }
}

#[test]
fn metafiles() {
    let mut g = G::new("metafiles");
    let (c, gr) = g.canvas(32, 32);
    // GDI records, through a mapping mode; drawn twice as big.
    let path = g.file("gdip-quad.emf", Some(EMF));
    let emf = g.make("GdipCreateMetafileFromFile", &[path]);
    let kind = g.out();
    g.ok("GdipGetImageType", &[emf, kind]);
    assert_eq!(g.u32_at(kind), 2, "ImageTypeMetafile");
    assert_eq!(g.metafile_header(emf), (3, 16, 16), "MetafileTypeEmf");
    let w = g.out();
    g.ok("GdipGetImageWidth", &[emf, w]);
    assert_eq!(g.u32_at(w), 16);
    g.ok("GdipDrawImageRectI", &[gr, emf, 0, 0, 32, 32]);
    check_big_quadrants(&mut g, c, WHITE);
    g.ok("GdipDisposeImage", &[emf]);

    // EMF+ records: a clear, rectangles, a transform, a brush object.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let plus = g.load("GdipLoadImageFromStream", EMFPLUS);
    assert_eq!(g.metafile_header(plus).0, 4, "EmfPlusOnly");
    g.ok("GdipDrawImageRectI", &[gr, plus, 0, 0, 32, 32]);
    check_big_quadrants(&mut g, c, WHITE);
    g.ok("GdipDisposeImage", &[plus]);

    // Recorded to a file through a Graphics, then played.
    let recorded = g.file("gdip-recorded.emf", None);
    let screen = g.gdi("USER32.dll", "GetDC", &[0]);
    let frame = g.rect(0.0, 0.0, 16.0, 16.0);
    let mf = g.make("GdipRecordMetafileFileName", &[recorded, screen, 5, frame, UNIT_PIXEL, 0]);
    g.gdi("USER32.dll", "ReleaseDC", &[0, screen]);
    let rg = g.make("GdipGetImageGraphicsContext", &[mf]);
    let (red, green, blue) = (g.solid(RED), g.solid(GREEN), g.solid(BLUE));
    g.ok("GdipFillRectangleI", &[rg, red, 0, 0, 8, 8]);
    g.ok("GdipTranslateWorldTransform", &[rg, f(8.0), f(0.0), 0]);
    g.ok("GdipFillRectangleI", &[rg, green, 0, 0, 8, 8]);
    g.ok("GdipResetWorldTransform", &[rg]);
    g.ok("GdipFillRectangleI", &[rg, blue, 0, 8, 8, 8]);
    let thick = g.pen(BLACK, 4.0);
    g.ok("GdipDrawLineI", &[rg, thick, 8, 12, 16, 12]);
    g.ok("GdipDeleteGraphics", &[rg]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawImageRectI", &[gr, mf, 0, 0, 32, 32]);
    check_big_quadrants(&mut g, c, BLACK);
    assert_eq!(g.pixel(c, 24, 30), 0);
    g.ok("GdipDisposeImage", &[mf]);
    // The file holds it.
    let mf = g.make("GdipCreateMetafileFromFile", &[recorded]);
    assert_eq!(g.metafile_header(mf).0, 5, "EmfPlusDual");
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawImageRectI", &[gr, mf, 0, 0, 32, 32]);
    check_big_quadrants(&mut g, c, BLACK);
    g.ok("GdipDisposeImage", &[mf]);
}

#[test]
fn metafile_text() {
    let mut g = G::new("metafile-text");
    let (c, gr) = g.canvas(32, 32);
    // EMF+: a font object and DrawString, on white.
    let mf = g.load("GdipLoadImageFromStream", TEXTPLUS);
    g.ok("GdipDrawImageRectI", &[gr, mf, 0, 0, 32, 32]);
    assert!(dark(&g.picture(c), 0, 0, 32, 32) > 10);
    assert_eq!(g.pixel(c, 30, 30), WHITE);
    g.ok("GdipDisposeImage", &[mf]);
    // GDI: ExtTextOutW on the left, StretchDIBits on the right.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let mf = g.load("GdipLoadImageFromStream", GDITEXT);
    g.ok("GdipDrawImageRectI", &[gr, mf, 0, 0, 32, 32]);
    assert!(dark(&g.picture(c), 0, 0, 16, 32) > 10);
    assert_eq!(g.pixels(c, [(24, 8), (24, 24)]), [RED, BLUE]);
    g.ok("GdipDisposeImage", &[mf]);

    // Recorded: a region of two rectangles, a fill through a round clip,
    // a string clipped to its layout rectangle; as EMF+ and as EMF only.
    let (red, blue, black) = (g.solid(RED), g.solid(BLUE), g.solid(BLACK));
    let arial = g.text("Arial");
    let family = g.make("GdipCreateFontFamilyFromName", &[arial, 0]);
    let font = g.make("GdipCreateFont", &[family, f(16.0), 0, UNIT_PIXEL]);
    // EmfTypeEmfPlusDual, EmfTypeEmfOnly.
    for kind in [5, 3] {
        let path = g.file("gdip-shapes.emf", None);
        let screen = g.gdi("USER32.dll", "GetDC", &[0]);
        let frame = g.rect(0.0, 0.0, 32.0, 32.0);
        let rec = g.make("GdipRecordMetafileFileName", &[path, screen, kind, frame, UNIT_PIXEL, 0]);
        g.gdi("USER32.dll", "ReleaseDC", &[0, screen]);
        let rg = g.make("GdipGetImageGraphicsContext", &[rec]);
        g.ok("GdipGraphicsClear", &[rg, WHITE]);
        let (left, right) = (g.ints(&[0, 0, 8, 8]), g.ints(&[24, 0, 8, 8]));
        let two = g.make("GdipCreateRegionRectI", &[left]);
        g.ok("GdipCombineRegionRectI", &[two, right, 2]);
        g.ok("GdipFillRegion", &[rg, red, two]);
        let circle = g.make("GdipCreatePath", &[0]);
        g.ok("GdipAddPathEllipseI", &[circle, 0, 8, 16, 16]);
        g.ok("GdipSetClipPath", &[rg, circle, 0]);
        g.ok("GdipFillRectangleI", &[rg, blue, 0, 8, 16, 16]);
        g.ok("GdipResetClip", &[rg]);
        let (www, layout) = (g.text("WWW"), g.rect(16.0, 16.0, 8.0, 16.0));
        g.ok("GdipDrawString", &[rg, www, 3, font, layout, 0, black]);
        g.ok("GdipDeleteGraphics", &[rg]);
        g.ok("GdipDisposeImage", &[rec]);
        let rec = g.make("GdipCreateMetafileFromFile", &[path]);
        assert_eq!(g.metafile_header(rec).0, kind);
        g.ok("GdipGraphicsClear", &[gr, 0]);
        g.ok("GdipDrawImageRectI", &[gr, rec, 0, 0, 32, 32]);
        assert_eq!(g.pixels(c, [(4, 4), (28, 4), (16, 4)]), [RED, RED, WHITE], "type {kind}");
        assert_eq!(g.pixels(c, [(8, 16), (1, 9)]), [BLUE, WHITE], "type {kind}");
        let shown = g.picture(c);
        assert!(dark(&shown, 16, 16, 24, 32) > 5 && dark(&shown, 24, 16, 32, 32) == 0, "type {kind}");
        g.ok("GdipDisposeImage", &[rec]);
        g.ok("GdipDeletePath", &[circle]);
        g.ok("GdipDeleteRegion", &[two]);
    }
}

/// gdimore.emf, 64x64 in cells of 16: round rectangle, pie, chord,
/// clockwise arc; regions filled, inverted and framed, MaskBlt, PlgBlt,
/// TransparentBlt; monochrome and colour pattern brushes, XOR, DSTINVERT;
/// a hatched pen, PolyDraw, AngleArc, ArcTo (gdip_images.py).
#[test]
fn metafile_records() {
    let mut g = G::new("metafile-records");
    let (c, gr) = g.canvas(64, 64);
    let mf = g.load("GdipLoadImageFromStream", GDIMORE);
    g.ok("GdipDrawImageRectI", &[gr, mf, 0, 0, 64, 64]);
    let b = g.picture(c);
    let at = |x: i32, y: i32| b.get(x, y).unwrap();
    // Row 1.
    assert_eq!([at(0, 0), at(8, 8), at(8, 1)], [0, RED, RED]);
    assert_eq!([at(27, 4), at(20, 12)], [RED, 0]);
    assert_eq!([at(44, 3), at(41, 6)], [RED, 0]);
    assert!(dark(&b, 59, 11, 62, 14) > 0 && dark(&b, 59, 1, 62, 4) == 0);
    // Row 2.
    assert_eq!([at(4, 20), at(12, 20)], [CYAN, RED]);
    assert_eq!([at(1, 28), at(8, 24), at(8, 28)], [BLUE, BLUE, 0]);
    assert_eq!([at(18, 20), at(22, 20), at(28, 28)], [GREEN, RED, RED]);
    assert_eq!([at(40, 20), at(44, 24), at(36, 24), at(33, 17)], [RED, GREEN, BLUE, 0]);
    assert_eq!([at(52, 24), at(60, 24)], [RED, 0]);
    // Row 3.
    assert_eq!([at(0, 32), at(1, 32), at(0, 33)], [BLUE, RED, RED]);
    assert_eq!([at(16, 32), at(17, 32), at(16, 33), at(17, 33)], [RED, GREEN, BLUE, WHITE]);
    assert_eq!([at(36, 40), at(44, 40)], [CYAN, RED]);
    assert_eq!([at(52, 40), at(60, 40)], [CYAN, RED]);
    // Row 4.
    let band: Vec<u32> = (54..58).flat_map(|y| (1..15).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect();
    let (black, clear) = (band.iter().filter(|&&p| p == BLACK).count(), band.iter().filter(|&&p| p == 0).count());
    assert!(black > 4 && clear > 4, "{black} black, {clear} clear");
    assert!(dark(&b, 22, 49, 26, 52) > 0 && dark(&b, 22, 54, 26, 57) == 0 && dark(&b, 22, 59, 26, 62) > 0);
    assert!(dark(&b, 38, 48, 42, 52) > 0 && dark(&b, 38, 59, 42, 63) == 0);
    assert!(dark(&b, 50, 47, 53, 50) > 0);
}

/// Dark pixels when the metafile plays onto white.
fn box_ink(g: &mut G, gr: u32, c: u32, data: &[u8]) -> usize {
    let mf = g.load("GdipLoadImageFromStream", data);
    g.ok("GdipGraphicsClear", &[gr, WHITE]);
    g.ok("GdipDrawImageRectI", &[gr, mf, 0, 0, 32, 32]);
    g.ok("GdipDisposeImage", &[mf]);
    dark(&g.picture(c), 0, 0, 32, 32)
}

/// boxfont.ttf's "OTW Box" has one glyph, "I", a box 20 by 16 pixels at
/// 20 pixels to the em. textbox.emf draws it with EMF+ DrawString,
/// gdibox.emf with GDI ExtTextOutW: a fallback font's thin "I" until the
/// program adds the font, then the box.
#[test]
fn private_fonts() {
    let mut g = G::new("private-fonts");
    let (c, gr) = g.canvas(32, 32);
    assert!(box_ink(&mut g, gr, c, TEXTBOX) < 150);
    assert!(box_ink(&mut g, gr, c, GDIBOX) < 150);
    // (Its `head`, at 0x14C, was made without the table's magic number,
    // which a font needs to be read: #2475.)
    let mut font = BOXFONT.to_vec();
    font[0x158..0x15C].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    let path = g.file("gdip-box.ttf", Some(&font));
    // GDI's records see AddFontResourceEx's private fonts.
    assert_eq!(g.gdi("GDI32.dll", "AddFontResourceExW", &[path, 0x10, 0]), 1);
    assert!(box_ink(&mut g, gr, c, GDIBOX) > 250);
    g.gdi("GDI32.dll", "RemoveFontResourceExW", &[path, 0x10, 0]);
    // EMF+ records see a private font collection's.
    let fonts = g.out();
    g.ok("GdipNewPrivateFontCollection", &[fonts]);
    let collection = g.u32_at(fonts);
    g.ok("GdipPrivateAddFontFile", &[collection, path]);
    assert!(box_ink(&mut g, gr, c, TEXTBOX) > 250);
    g.ok("GdipDeletePrivateFontCollection", &[fonts]);
}

#[test]
fn shapes() {
    let mut g = G::new("shapes");
    let (c, gr) = g.canvas(120, 120);
    let (red, blue) = (g.solid(RED), g.solid(BLUE));
    // A rectangle covers its pixels and no more.
    g.ok("GdipFillRectangleI", &[gr, red, 10, 10, 20, 20]);
    assert_eq!(g.pixels(c, [(10, 10), (29, 29), (30, 29), (9, 10)]), [RED, RED, 0, 0]);
    // Antialiased: an ellipse's edge is partly covered.
    g.ok("GdipSetSmoothingMode", &[gr, 4]);
    g.ok("GdipFillEllipseI", &[gr, blue, 40, 0, 60, 60]);
    let edge = g.pixel(c, 70, 0) >> 24;
    assert_eq!(g.pixels(c, [(70, 30), (41, 1)]), [BLUE, 0]);
    assert!(edge > 0x10 && edge < 0xF0, "{edge:02x}");
    // Aliased: only whole pixels.
    g.ok("GdipSetSmoothingMode", &[gr, 3]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipFillEllipseI", &[gr, blue, 40, 0, 60, 60]);
    let b = g.picture(c);
    assert!((40..100).all(|x| matches!(b.get(x, 5).unwrap() >> 24, 0 | 0xFF)));
    assert_eq!(g.pixel(c, 70, 30), BLUE);
    // A pie: the quarter from 0 to 90 degrees, clockwise (down).
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipFillPieI", &[gr, red, 0, 0, 100, 100, f(0.0), f(90.0)]);
    assert_eq!(g.pixels(c, [(70, 70), (30, 70), (70, 30)]), [RED, 0, 0]);
    // A polygon by its fill mode: a pentagram's middle is empty when
    // alternate, filled when winding.
    let star = g.ints(&[50, 0, 79, 90, 2, 34, 98, 34, 21, 90]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipFillPolygonI", &[gr, red, star, 5, 0]);
    assert_eq!(g.pixels(c, [(50, 50), (50, 10)]), [0, RED]);
    g.ok("GdipFillPolygonI", &[gr, red, star, 5, 1]);
    assert_eq!(g.pixel(c, 50, 50), RED);
}

#[test]
fn pens() {
    let mut g = G::new("pens");
    let (c, gr) = g.canvas(120, 120);
    // Widths: 1 pixel, then 5 about the line.
    let (thin, thick) = (g.pen(BLUE, 1.0), g.pen(RED, 5.0));
    g.ok("GdipDrawLineI", &[gr, thin, 10, 5, 100, 5]);
    assert_eq!(g.pixels(c, [(50, 5), (50, 4), (50, 6), (11, 5), (99, 5)]), [BLUE, 0, 0, BLUE, BLUE]);
    g.ok("GdipDrawLineI", &[gr, thick, 10, 20, 100, 20]);
    assert_eq!(g.pixels(c, [(50, 18), (50, 22), (50, 24), (50, 16)]), [RED, RED, 0, 0]);
    // An outline includes both edges.
    g.ok("GdipDrawRectangleI", &[gr, thin, 10, 30, 20, 20]);
    assert_eq!(g.pixels(c, [(10, 40), (30, 40), (20, 50), (20, 40)]), [BLUE, BLUE, BLUE, 0]);
    // Dashes: 3 widths on, 1 off.
    let dash = g.pen(BLUE, 2.0);
    g.ok("GdipSetPenDashStyle", &[dash, 1]);
    g.ok("GdipDrawLineI", &[gr, dash, 40, 60, 110, 60]);
    assert_eq!(g.pixels(c, [(42, 60), (47, 60), (49, 60)]), [BLUE, 0, BLUE]);
    // Caps: square ones reach half the width past the ends; round too.
    let capped = g.pen(RED, 8.0);
    g.ok("GdipSetPenLineCap197819", &[capped, 1, 2, 0]);
    g.ok("GdipDrawLineI", &[gr, capped, 50, 80, 80, 80]);
    assert_eq!(g.pixels(c, [(47, 80), (44, 80), (83, 80), (83, 77)]), [RED, 0, RED, 0]);
    // Joins: a miter fills the corner, a bevel cuts it.
    let corner = g.ints(&[10, 70, 30, 70, 30, 90]);
    let join = g.pen(BLUE, 8.0);
    g.ok("GdipSetPenLineJoin", &[join, 0]);
    g.ok("GdipDrawLinesI", &[gr, join, corner, 3]);
    assert_eq!(g.pixel(c, 33, 67), BLUE);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipSetPenLineJoin", &[join, 1]);
    g.ok("GdipDrawLinesI", &[gr, join, corner, 3]);
    assert_eq!(g.pixels(c, [(33, 67), (30, 70)]), [0, BLUE]);
    // Arcs and Béziers.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawArcI", &[gr, thin, 0, 0, 100, 100, f(180.0), f(90.0)]);
    assert_eq!(g.pixels(c, [(0, 45), (45, 0), (99, 50)]), [BLUE, BLUE, 0]);
    g.ok("GdipDrawBezierI", &[gr, thin, 10, 110, 40, 80, 70, 80, 100, 110]);
    assert!(g.pixels(c, [(11, 109), (11, 110)]).contains(&BLUE));
}

/// What GDI+ draws with a pen besides its width (#170), at the sizes
/// Windows gives them (GdipWidenPath's shapes as Wine's tests recorded
/// them): compound bands, an inset pen, a pen scaled one way, anchor caps,
/// an adjustable arrow and a custom cap; a path gradient from a path.
#[test]
fn pen_shapes() {
    let mut g = G::new("pen-shapes");
    let (c, gr) = g.canvas(120, 120);
    // Compound: 10 wide, bands at 0-30% and 70-100% across: y 15-18 and
    // 22-25 about y = 20, nothing between.
    let bands = g.ints(&[0.0f32, 0.3, 0.7, 1.0].map(|v| v.to_bits() as i32));
    let compound = g.pen(BLUE, 10.0);
    assert_ne!(g.call("GdipSetPenCompoundArray", &[compound, bands, 3]), OK, "an odd count");
    g.ok("GdipSetPenCompoundArray", &[compound, bands, 4]);
    g.ok("GdipDrawLineI", &[gr, compound, 5, 20, 35, 20]);
    assert_eq!(g.pixels(c, [(20, 16), (20, 24), (20, 20), (20, 13), (20, 27)]), [BLUE, BLUE, 0, 0, 0]);
    // Inset: a 6-wide outline of a square, all inside it.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let inset = g.pen(RED, 6.0);
    g.ok("GdipSetPenMode", &[inset, 1]);
    g.ok("GdipDrawRectangleI", &[gr, inset, 5, 5, 30, 30]);
    assert_eq!(g.pixels(c, [(20, 6), (20, 10), (30, 20), (20, 4), (20, 12), (36, 20)]), [RED, RED, RED, 0, 0, 0]);
    // A pen scaled (1, 4): 8 across a horizontal line, 2 across a
    // vertical one.
    let scaled = g.pen(BLUE, 2.0);
    g.ok("GdipScalePenTransform", &[scaled, f(1.0), f(4.0), 0]);
    g.ok("GdipDrawLineI", &[gr, scaled, 5, 50, 40, 50]);
    assert_eq!(g.pixels(c, [(20, 47), (20, 53), (20, 56)]), [BLUE, BLUE, 0]);
    g.ok("GdipDrawLineI", &[gr, scaled, 60, 5, 60, 55]);
    assert_eq!(g.pixels(c, [(60, 30), (62, 30), (57, 30)]), [BLUE, 0, 0]);
    // A square anchor √2 widths across: 30 wide, x and y 38.8-81.2 about
    // (60, 60).
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let square = g.pen(RED, 30.0);
    g.ok("GdipSetPenEndCap", &[square, 0x11]);
    g.ok("GdipDrawLineI", &[gr, square, 10, 60, 60, 60]);
    assert_eq!(g.pixels(c, [(81, 60), (82, 60), (70, 39), (70, 38)]), [RED, 0, RED, 0]);
    // An arrow anchor: tip on the end, 10√3 long, 20 across.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let arrow = g.pen(RED, 10.0);
    g.ok("GdipSetPenEndCap", &[arrow, 0x14]);
    g.ok("GdipDrawLineI", &[gr, arrow, 10, 100, 100, 100]);
    assert_eq!(g.pixels(c, [(99, 100), (101, 100), (84, 91), (84, 89)]), [RED, 0, RED, 0]);
    // An adjustable arrow (4, 4, filled, middle inset 1) at both ends of
    // a 1-wide line: two units a width; the line a width short.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let adjustable = g.make("GdipCreateAdjustableArrowCap", &[f(4.0), f(4.0), 1]);
    let base_inset = g.out();
    g.ok("GdipGetCustomLineCapBaseInset", &[adjustable, base_inset]);
    assert_eq!(g.f32_at(base_inset), 1.0);
    g.ok("GdipSetAdjustableArrowCapMiddleInset", &[adjustable, f(1.0)]);
    let capped = g.pen(RED, 1.0);
    g.ok("GdipSetPenCustomStartCap", &[capped, adjustable]);
    g.ok("GdipSetPenCustomEndCap", &[capped, adjustable]);
    g.ok("GdipDrawLineI", &[gr, capped, 5, 10, 25, 10]);
    assert_eq!(g.pixels(c, [(6, 10), (12, 7), (12, 13)]), [RED, RED, RED]);
    assert_eq!(g.pixels(c, [(14, 7), (4, 10), (15, 10), (18, 7)]), [0, 0, RED, RED]);
    // A custom cap from a fill path: a box two across, one out, at width
    // scale 2 on a 2-wide line: x 60-64, y 26-34 past (60, 30).
    let cap_box = g.make("GdipCreatePath", &[0]);
    g.ok("GdipAddPathRectangleI", &[cap_box, (-1i32) as u32, 0, 2, 1]);
    let custom = g.make("GdipCreateCustomLineCap", &[cap_box, 0, 0, f(0.0)]);
    g.ok("GdipSetCustomLineCapWidthScale", &[custom, f(2.0)]);
    let boxed = g.pen(BLUE, 2.0);
    g.ok("GdipSetPenCustomEndCap", &[boxed, custom]);
    g.ok("GdipDrawLineI", &[gr, boxed, 40, 30, 60, 30]);
    assert_eq!(g.pixels(c, [(63, 27), (63, 33), (65, 30), (59, 27)]), [BLUE, BLUE, 0, 0]);
    // A path gradient from an ellipse's path: centred on the mean of its
    // 13 points (700/13, 25), white there, to black at the curve.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    let ellipse = g.make("GdipCreatePath", &[0]);
    g.ok("GdipAddPathEllipseI", &[ellipse, 0, 0, 100, 50]);
    let gradient = g.make("GdipCreatePathGradientFromPath", &[ellipse]);
    let center = g.out();
    g.ok("GdipGetPathGradientCenterPoint", &[gradient, center]);
    let (x, y) = (g.f32_at(center), g.f32_at(center + 4));
    assert!(x > 53.84 && x < 53.85 && y > 24.99 && y < 25.01, "({x}, {y})");
    let (black, one) = (g.ints(&[BLACK as i32]), g.ints(&[1]));
    g.ok("GdipSetPathGradientSurroundColorsWithCount", &[gradient, black, one]);
    g.ok("GdipFillPath", &[gr, gradient, ellipse]);
    let [middle, rim, mid, outside] = g.pixels(c, [(54, 25), (97, 25), (76, 25), (2, 2)]);
    assert!(middle & 0xFF > 240 && rim & 0xFF < 40, "{middle:08x} {rim:08x}");
    assert!(mid & 0xFF > 80 && mid & 0xFF < 180 && outside == 0, "{mid:08x} {outside:08x}");
}

#[test]
fn brushes() {
    let mut g = G::new("brushes");
    let (c, gr) = g.canvas(100, 60);
    // Red to blue, left to right.
    let across = g.ints(&[0, 0, 100, 10]);
    let gradient = g.make("GdipCreateLineBrushFromRectI", &[across, RED, BLUE, 0, 0]);
    g.ok("GdipFillRectangleI", &[gr, gradient, 0, 0, 100, 10]);
    let [left, right, middle] = g.pixels(c, [(0, 5), (99, 5), (50, 5)]);
    assert!(near(left, RED, 6) && near(right, BLUE, 6) && near(middle, 0xFF7F_007F, 8), "{left:08x} {right:08x} {middle:08x}");
    // Between two points, vertical, tiled past them.
    let (a, b) = (g.ints(&[0, 10]), g.ints(&[0, 20]));
    let stripes = g.make("GdipCreateLineBrushI", &[a, b, BLACK, WHITE, 0]);
    g.ok("GdipFillRectangleI", &[gr, stripes, 0, 10, 10, 20]);
    let [p11, p18, p21] = g.pixels(c, [(5, 11), (5, 18), (5, 21)]);
    assert!(p11 & 0xFF < 64 && p18 & 0xFF > 190 && p21 & 0xFF < 64 && p11 >> 24 == 0xFF, "{p11:08x} {p18:08x} {p21:08x}");
    // A cross hatch: in each 8x8 cell, a row and a column.
    let hatch = g.make("GdipCreateHatchBrush", &[4, BLACK, WHITE]);
    g.ok("GdipFillRectangleI", &[gr, hatch, 16, 16, 16, 16]);
    let shown = g.picture(c);
    let cell: Vec<u32> = (16..24).flat_map(|y| (16..24).map(move |x| (x, y))).map(|(x, y)| shown.get(x, y).unwrap()).collect();
    assert_eq!(cell.iter().filter(|&&p| p == BLACK).count(), 15);
    assert!(cell.iter().all(|&p| p == BLACK || p == WHITE));
    // A texture: a 2x1 red and blue picture, tiled.
    let tile = g.make("GdipCreateBitmapFromScan0", &[2, 1, 0, image::FORMAT_32BPP_ARGB, 0]);
    g.ok("GdipBitmapSetPixel", &[tile, 0, 0, RED]);
    g.ok("GdipBitmapSetPixel", &[tile, 1, 0, BLUE]);
    let texture = g.make("GdipCreateTexture", &[tile, 0]);
    g.ok("GdipFillRectangleI", &[gr, texture, 40, 40, 10, 10]);
    assert_eq!(g.pixels(c, [(40, 45), (41, 45), (42, 45)]), [RED, BLUE, RED]);
    // Half transparent over opaque: blended.
    let (white, pink) = (g.solid(WHITE), g.solid(0x80FF_0000));
    g.ok("GdipFillRectangleI", &[gr, white, 60, 40, 10, 10]);
    g.ok("GdipFillRectangleI", &[gr, pink, 60, 40, 10, 10]);
    let blended = g.pixel(c, 65, 45);
    assert!(near(blended, 0xFFFF_7F7F, 2), "{blended:08x}");
}

#[test]
fn paths_and_regions() {
    let mut g = G::new("paths");
    let (c, gr) = g.canvas(120, 120);
    let red = g.solid(RED);
    // A line, a Bézier, an arc, closed.
    let path = g.make("GdipCreatePath", &[0]);
    g.ok("GdipAddPathLineI", &[path, 10, 10, 60, 10]);
    g.ok("GdipAddPathBezierI", &[path, 60, 10, 90, 10, 90, 60, 60, 60]);
    g.ok("GdipAddPathArcI", &[path, 10, 40, 40, 40, f(90.0), f(90.0)]);
    g.ok("GdipClosePathFigure", &[path]);
    let count = g.out();
    g.ok("GdipGetPointCount", &[path, count]);
    assert_eq!(g.u32_at(count), 2 + 3 + 4);
    g.ok("GdipFillPath", &[gr, red, path]);
    assert_eq!(g.pixels(c, [(40, 30), (75, 35), (95, 35)]), [RED, RED, 0]);
    let bounds = g.out();
    g.ok("GdipGetPathWorldBoundsI", &[path, bounds, 0, 0]);
    assert_eq!(g.rect_at(bounds, true), RectF::new(10.0, 10.0, 80.0, 70.0), "control points too");
    // Drawn: an outline only.
    let blue = g.pen(BLUE, 3.0);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipDrawPath", &[gr, blue, path]);
    assert_eq!(g.pixels(c, [(30, 10), (40, 30)]), [BLUE, 0]);
    // Widened: the outline's area.
    let line = g.make("GdipCreatePath", &[0]);
    g.ok("GdipAddPathLineI", &[line, 0, 50, 100, 50]);
    let wide_pen = g.pen(BLACK, 10.0);
    g.ok("GdipWidenPath", &[line, wide_pen, 0, f(0.25)]);
    let visible = |g: &mut G, name: &str, object: u32, x: u32, y: u32| {
        let out = g.out();
        g.ok(name, &[object, x, y, 0, out]);
        g.u32_at(out)
    };
    assert_eq!([visible(&mut g, "GdipIsVisiblePathPointI", line, 50, 54), visible(&mut g, "GdipIsVisiblePathPointI", line, 50, 56)], [1, 0]);

    // Regions: two rectangles, a hole, an ellipse.
    let (left, right, hole) = (g.ints(&[0, 0, 40, 40]), g.ints(&[60, 0, 40, 40]), g.ints(&[10, 10, 10, 10]));
    let region = g.make("GdipCreateRegionRectI", &[left]);
    g.ok("GdipCombineRegionRectI", &[region, right, 2]);
    g.ok("GdipCombineRegionRectI", &[region, hole, 4]);
    let inside = [(70, 20), (50, 20), (15, 15)].map(|(x, y)| visible(&mut g, "GdipIsVisibleRegionPointI", region, x, y));
    assert_eq!(inside, [1, 0, 0]);
    let rb = g.out();
    g.ok("GdipGetRegionBoundsI", &[region, gr, rb]);
    assert_eq!(g.rect_at(rb, true), RectF::new(0.0, 0.0, 100.0, 40.0));
    // As the clip.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipSetClipRegion", &[gr, region, 0]);
    g.ok("GdipFillRectangleI", &[gr, red, 0, 0, 120, 120]);
    assert_eq!(g.pixels(c, [(5, 5), (15, 15), (50, 5), (70, 5), (5, 50)]), [RED, 0, 0, RED, 0]);
    let clip = g.out();
    g.ok("GdipGetClipBoundsI", &[gr, clip]);
    let clip = g.rect_at(clip, true);
    assert_eq!((clip.x, clip.w, clip.h), (0.0, 100.0, 40.0));
    // A path region: a circle, intersected with the clip.
    let circle = g.make("GdipCreatePath", &[0]);
    g.ok("GdipAddPathEllipseI", &[circle, 0, 0, 120, 120]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipSetClipPath", &[gr, circle, 0]);
    g.ok("GdipSetClipRectI", &[gr, 0, 60, 120, 60, 1]);
    g.ok("GdipFillRectangleI", &[gr, red, 0, 0, 120, 120]);
    assert_eq!(g.pixels(c, [(60, 100), (60, 30), (3, 117)]), [RED, 0, 0]);
    g.ok("GdipResetClip", &[gr]);
    // Filling a region.
    let disc = g.make("GdipCreateRegionPath", &[circle]);
    g.ok("GdipCombineRegionRectI", &[disc, left, 3]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipFillRegion", &[gr, red, disc]);
    assert_eq!(g.pixels(c, [(60, 60), (30, 30), (2, 2)]), [RED, 0, RED]);
}

#[test]
fn transforms() {
    let mut g = G::new("transforms");
    let (c, gr) = g.canvas(120, 120);
    let (red, blue) = (g.solid(RED), g.solid(BLUE));
    // Scaled, then moved: (0,0,10,10) lands on (50,10)-(70,30).
    g.ok("GdipTranslateWorldTransform", &[gr, f(50.0), f(10.0), 0]);
    g.ok("GdipScaleWorldTransform", &[gr, f(2.0), f(2.0), 0]);
    g.ok("GdipFillRectangleI", &[gr, red, 0, 0, 10, 10]);
    assert_eq!(g.pixels(c, [(50, 10), (69, 29), (70, 30)]), [RED, RED, 0]);
    let p = g.ints(&[0.0f32, 0.0, 10.0, 0.0].map(|v| v.to_bits() as i32));
    // To device from world.
    g.ok("GdipTransformPoints", &[gr, 2, 0, p, 2]);
    assert_eq!((g.f32_at(p + 8), g.f32_at(p + 12)), (70.0, 10.0));
    // Turned a quarter, clockwise, about (20, 60).
    g.ok("GdipResetWorldTransform", &[gr]);
    g.ok("GdipTranslateWorldTransform", &[gr, f(20.0), f(60.0), 0]);
    g.ok("GdipRotateWorldTransform", &[gr, f(90.0), 0]);
    g.ok("GdipFillRectangleI", &[gr, blue, 0, 0, 30, 4]);
    assert_eq!(g.pixels(c, [(18, 80), (40, 61)]), [BLUE, 0]);
    // Saved and restored.
    let state = g.out();
    g.ok("GdipSaveGraphics", &[gr, state]);
    let state = g.u32_at(state);
    g.ok("GdipResetWorldTransform", &[gr]);
    g.ok("GdipRestoreGraphics", &[gr, state]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipFillRectangleI", &[gr, blue, 0, 0, 30, 4]);
    assert_eq!(g.pixel(c, 18, 80), BLUE);
    // Page units: 72 points are an inch, 96 pixels; a millimetre at
    // scale 10 is 37.8 pixels.
    g.ok("GdipResetWorldTransform", &[gr]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipSetPageUnit", &[gr, UNIT_POINT]);
    g.ok("GdipFillRectangle", &[gr, red, f(0.0), f(0.0), f(72.0), f(36.0)]);
    assert_eq!(g.pixels(c, [(95, 47), (96, 47), (95, 48)]), [RED, 0, 0]);
    g.ok("GdipSetPageUnit", &[gr, UNIT_INCH]);
    g.ok("GdipSetPageScale", &[gr, f(0.5)]);
    g.ok("GdipFillRectangle", &[gr, blue, f(0.0), f(2.0), f(1.0), f(0.25)]);
    assert_eq!(g.pixels(c, [(47, 100), (48, 100)]), [BLUE, 0]);
    g.ok("GdipSetPageUnit", &[gr, UNIT_MILLIMETER]);
    g.ok("GdipSetPageScale", &[gr, f(10.0)]);
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipFillRectangle", &[gr, red, f(0.0), f(0.0), f(1.0), f(1.0)]);
    assert_eq!(g.pixels(c, [(37, 37), (38, 10)]), [RED, 0]);
}

/// (pixels of ink outside the box, pixels of ink, partly covered pixels).
fn ink_outside(b: &Bitmap, layout: RectF) -> (usize, usize, usize) {
    let (mut outside, mut ink, mut partial) = (0, 0, 0);
    for y in 0..b.height as i32 {
        for x in 0..b.width as i32 {
            let a = b.get(x, y).unwrap() >> 24;
            partial += usize::from(a != 0 && a != 0xFF);
            if a > 0x80 {
                ink += 1;
                let (x, y) = (x as f32, y as f32);
                outside += usize::from(x < layout.x - 1.0 || x > layout.x + layout.w + 1.0 || y < layout.y - 1.0 || y > layout.y + layout.h + 1.0);
            }
        }
    }
    (outside, ink, partial)
}

#[test]
fn text() {
    let mut g = G::new("text");
    let (c, gr) = g.canvas(200, 80);
    let arial = g.text("Arial");
    let family = g.make("GdipCreateFontFamilyFromName", &[arial, 0]);
    let font = g.make("GdipCreateFont", &[family, f(20.0), 0, UNIT_PIXEL]);
    let height = g.out();
    g.ok("GdipGetFontHeight", &[font, gr, height]);
    let height = g.f32_at(height);
    assert!(height > 21.0 && height < 25.0, "Arial: 20 * 2355 / 2048 = 23, not {height}");
    let (hello, at) = (g.text("Hello"), g.rect(10.0, 10.0, 0.0, 0.0));
    // (the string's box, characters fitted, lines)
    let measure = |g: &mut G, string: u32, length: i32, font: u32, layout: u32, format: u32| {
        let (bounds, fitted, lines) = (g.out(), g.out(), g.out());
        g.ok("GdipMeasureString", &[gr, string, length as u32, font, layout, format, bounds, fitted, lines]);
        (g.rect_at(bounds, false), g.u32_at(fitted), g.u32_at(lines))
    };
    let (bounds, fitted, lines) = measure(&mut g, hello, -1, font, at, 0);
    assert_eq!((fitted, lines), (5, 1));
    assert!(bounds.x == 10.0 && bounds.w > 45.0 && bounds.w < 70.0 && bounds.h > 21.0 && bounds.h < 25.0, "{bounds:?}");
    // Drawn antialiased: inside the box, with soft edges.
    let black = g.solid(BLACK);
    g.ok("GdipSetTextRenderingHint", &[gr, 4]);
    g.ok("GdipDrawString", &[gr, hello, u32::MAX, font, at, 0, black]);
    let (outside, ink, partial) = ink_outside(&g.picture(c), bounds);
    assert!(outside == 0 && ink > 80 && partial > 20, "{outside} outside, {ink} ink, {partial} partial");
    // One bit per pixel: no soft edges.
    g.ok("GdipGraphicsClear", &[gr, 0]);
    g.ok("GdipSetTextRenderingHint", &[gr, 1]);
    g.ok("GdipDrawString", &[gr, hello, u32::MAX, font, at, 0, black]);
    let (outside, ink, partial) = ink_outside(&g.picture(c), bounds);
    assert!(outside == 0 && ink > 80 && partial == 0, "{outside} outside, {ink} ink, {partial} partial");
    // Centred in a rectangle, both ways.
    let format = g.make("GdipCreateStringFormat", &[0, 0]);
    g.ok("GdipSetStringFormatAlign", &[format, 1]);
    g.ok("GdipSetStringFormatLineAlign", &[format, 1]);
    let area = g.rect(0.0, 0.0, 200.0, 80.0);
    let (centred, _, _) = measure(&mut g, hello, 5, font, area, format);
    let (cx, cy) = (centred.x + centred.w / 2.0, centred.y + centred.h / 2.0);
    assert!(cx > 99.5 && cx < 100.5 && cy > 39.5 && cy < 40.5, "({cx}, {cy})");
    // Right aligned: ends at the right.
    g.ok("GdipSetStringFormatAlign", &[format, 2]);
    let (right, _, _) = measure(&mut g, hello, 5, font, area, format);
    assert!(right.x + right.w > 199.0 && right.x + right.w < 201.0, "{right:?}");
    // Wrapped in a narrow rectangle: lines.
    let (words, narrow) = (g.text("Hello there world"), g.rect(0.0, 0.0, 60.0, 200.0));
    let (wrapped, fitted, lines) = measure(&mut g, words, -1, font, narrow, 0);
    assert!(lines == 3 && fitted == 17 && wrapped.w <= 60.0, "{lines} lines, {fitted} fitted, {wrapped:?}");
    // The typographic format has no margins: narrower.
    let typographic = g.make("GdipStringFormatGetGenericTypographic", &[]);
    let (tight, _, _) = measure(&mut g, hello, 5, font, at, typographic);
    assert!(tight.w < bounds.w - 4.0 && tight.w > bounds.w - 10.0, "{} of {}", tight.w, bounds.w);
    // A character's range: 'e' lies between 'H' and the end.
    let range = g.ints(&[1, 1]);
    g.ok("GdipSetStringFormatAlign", &[format, 0]);
    g.ok("GdipSetStringFormatLineAlign", &[format, 0]);
    g.ok("GdipSetStringFormatMeasurableCharacterRanges", &[format, 1, range]);
    let regions = g.out();
    g.ok("GdipCreateRegion", &[regions]);
    g.ok("GdipMeasureCharacterRanges", &[gr, hello, 5, font, area, format, 1, regions]);
    let (region, e) = (g.u32_at(regions), g.out());
    g.ok("GdipGetRegionBounds", &[region, gr, e]);
    let e = g.rect_at(e, false);
    assert!(e.x > 10.0 && e.x < 20.0 && e.w > 8.0 && e.w < 14.0, "{e:?}");
    // Bold is wider.
    let bold = g.make("GdipCreateFont", &[family, f(20.0), 1, UNIT_PIXEL]);
    let (wider, _, _) = measure(&mut g, hello, 5, bold, at, 0);
    assert!(wider.w > bounds.w);
    // Points: 15 points are 20 pixels.
    let points = g.make("GdipCreateFont", &[family, f(15.0), 0, UNIT_POINT]);
    let (same, _, _) = measure(&mut g, hello, 5, points, at, 0);
    assert!((same.w - bounds.w).abs() < 0.5, "{} and {}", same.w, bounds.w);
}

/// The scene GDIP.EXE paints in its window through a Graphics made from
/// the window's DC, and the pixels tests/gdiplus_vm.rs compared. Client
/// coordinates:
///   (10,10)-(90,70)     red rectangle
///   (110,10)-(190,70)   blue ellipse, antialiased
///   (10,90)-(190,110)   red to blue gradient, left to right
///   (10,130)-(74,194)   the picture, 4x, nearest neighbour
///   (100,130)-(180,170) "OTW" in black, 28 px Arial, antialiased
///   (220,10)-(300,90)   a green square turned 45 degrees about (260,50)
///   (220,110)-(300,190) a hatch clipped to a circle
#[test]
fn the_scene_in_a_window() {
    const WINDOW: u32 = 0x1_0040;
    let mut g = G::new("scene");
    let picture = g.load("GdipCreateBitmapFromStream", BMP);
    {
        // WS_OVERLAPPEDWINDOW | WS_VISIBLE at (20, 4), 340 by 260.
        let mut shared = g.ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: WINDOW, x: 20, y: 4, width: 340, height: 260, style: 0x10CF_0000, visible: true, ..Default::default() });
        crate::win32::user::ensure_surface(&mut shared, WINDOW);
    }
    let dc = g.gdi("USER32.dll", "GetDC", &[WINDOW]);
    let gr = g.make("GdipCreateFromHDC", &[dc]);
    g.ok("GdipGraphicsClear", &[gr, WHITE]);
    let (red, blue, green, black) = (g.solid(RED), g.solid(BLUE), g.solid(GREEN), g.solid(BLACK));
    g.ok("GdipFillRectangleI", &[gr, red, 10, 10, 80, 60]);
    g.ok("GdipSetSmoothingMode", &[gr, 4]);
    g.ok("GdipFillEllipseI", &[gr, blue, 110, 10, 80, 60]);
    g.ok("GdipSetSmoothingMode", &[gr, 3]);
    let across = g.ints(&[10, 90, 180, 20]);
    let gradient = g.make("GdipCreateLineBrushFromRectI", &[across, RED, BLUE, 0, 0]);
    g.ok("GdipFillRectangleI", &[gr, gradient, 10, 90, 180, 20]);
    g.ok("GdipSetInterpolationMode", &[gr, 5]);
    g.ok("GdipSetPixelOffsetMode", &[gr, 4]);
    g.ok("GdipDrawImageRectI", &[gr, picture, 10, 130, 64, 64]);
    g.ok("GdipSetPixelOffsetMode", &[gr, 0]);
    let arial = g.text("Arial");
    let family = g.make("GdipCreateFontFamilyFromName", &[arial, 0]);
    let font = g.make("GdipCreateFont", &[family, f(28.0), 0, UNIT_PIXEL]);
    let (otw, at) = (g.text("OTW"), g.rect(100.0, 130.0, 80.0, 40.0));
    g.ok("GdipSetTextRenderingHint", &[gr, 4]);
    g.ok("GdipDrawString", &[gr, otw, u32::MAX, font, at, 0, black]);
    let state = g.out();
    g.ok("GdipSaveGraphics", &[gr, state]);
    let state = g.u32_at(state);
    g.ok("GdipTranslateWorldTransform", &[gr, f(260.0), f(50.0), 0]);
    g.ok("GdipRotateWorldTransform", &[gr, f(45.0), 0]);
    g.ok("GdipFillRectangleI", &[gr, green, (-28i32) as u32, (-28i32) as u32, 56, 56]);
    g.ok("GdipRestoreGraphics", &[gr, state]);
    let circle = g.make("GdipCreatePath", &[0]);
    g.ok("GdipAddPathEllipseI", &[circle, 220, 110, 80, 80]);
    g.ok("GdipSetClipPath", &[gr, circle, 0]);
    let hatch = g.make("GdipCreateHatchBrush", &[4, BLACK, 0xFFFF_FF00]);
    g.ok("GdipFillRectangleI", &[gr, hatch, 200, 100, 120, 120]);
    g.ok("GdipResetClip", &[gr]);
    g.ok("GdipDeleteGraphics", &[gr]);
    g.gdi("USER32.dll", "ReleaseDC", &[WINDOW, dc]);

    let shared = g.ctx.shared.borrow();
    let surface = shared.gdi.surfaces.get(&WINDOW).expect("the window's surface");
    // The client area's origin in the window's surface.
    let (_, ox, oy, _) = crate::win32::user::dc_geometry(&shared.gui, WINDOW, true).expect("its client area");
    assert!(ox > 0 && oy > ox, "a frame and a caption round the client area: ({ox}, {oy})");
    let width = surface.width as usize;
    let at = |x: i32, y: i32| surface.pixels[(oy + y) as usize * width + (ox + x) as usize] & 0xFF_FFFF;
    let near = |x: i32, y: i32, want: u32, tolerance: i32| {
        let got = at(x, y);
        let ok = (0..3).all(|i| ((got >> (8 * i) & 0xFF) as i32 - (want >> (8 * i) & 0xFF) as i32).abs() <= tolerance);
        assert!(ok, "({x}, {y}) is {got:06x}, not {want:06x}");
    };
    // The red rectangle, crisp.
    near(10, 10, 0xFF0000, 0);
    near(89, 69, 0xFF0000, 0);
    near(90, 40, 0xFFFFFF, 0);
    // The ellipse: filled inside, the bounding box's corner white, a
    // blended pixel on its edge.
    near(150, 40, 0x0000FF, 0);
    near(112, 12, 0xFFFFFF, 0);
    let edge = at(150, 10);
    assert!(edge != 0xFFFFFF && edge != 0x0000FF, "the ellipse's top edge is blended ({edge:06x})");
    // The gradient, left to right.
    near(10, 100, 0xFF0000, 6);
    near(189, 100, 0x0000FF, 6);
    near(100, 100, 0x7F007F, 8);
    // The picture, four times: 32-pixel quadrants.
    near(12, 132, 0xFF0000, 0);
    near(41, 132, 0xFF0000, 0);
    near(42, 132, 0x00FF00, 0);
    near(60, 140, 0x00FF00, 0);
    near(20, 180, 0x0000FF, 0);
    near(60, 180, 0xFFFFFF, 0);
    // The text: dark pixels in its box.
    let dark = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x60);
    let ink = (130..170).flat_map(|y| (100..180).map(move |x| (x, y))).filter(|&(x, y)| dark(x, y)).count();
    assert!(ink > 100, "{ink} dark pixels of \"OTW\"");
    // The turned square: a diamond about (260, 50).
    near(260, 50, 0x00FF00, 0);
    near(260, 14, 0x00FF00, 0);
    near(224, 50, 0x00FF00, 0);
    near(226, 16, 0xFFFFFF, 0);
    near(294, 84, 0xFFFFFF, 0);
    // The hatch in the circle: black lines on yellow, white outside.
    let (mut black, mut yellow) = (0, 0);
    for y in 130..170 {
        for x in 240..280 {
            match at(x, y) {
                0x000000 => black += 1,
                0xFFFF00 => yellow += 1,
                other => panic!("({x}, {y}) in the hatch is {other:06x}"),
            }
        }
    }
    assert!(black > 300 && yellow > 1000, "hatch {black} black, {yellow} yellow");
    near(224, 114, 0xFFFFFF, 0);
    near(296, 186, 0xFFFFFF, 0);
}
