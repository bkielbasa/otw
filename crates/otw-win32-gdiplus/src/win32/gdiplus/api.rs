//! The flat API's functions, group by group.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{fonts, gdi, unicode};
use geom::{RectF, CLOSE};
use image::{Bitmap, Lock};
use paint::{Linear, PathGradient};

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> u32 {
    let int = name.ends_with('I');
    startup(ctx, memory, name, a)
        .or_else(|| images(ctx, memory, name, a, int))
        .or_else(|| draw_images(ctx, memory, name, a, int))
        .or_else(|| graphics(ctx, memory, name, a, int))
        .or_else(|| drawing(ctx, memory, name, a, int))
        .or_else(|| strings(ctx, memory, name, a))
        .or_else(|| brushes(ctx, memory, name, a, int))
        .or_else(|| pens(ctx, memory, name, a))
        .or_else(|| line_caps(ctx, memory, name, a))
        .or_else(|| paths(ctx, memory, name, a, int))
        .or_else(|| regions(ctx, memory, name, a, int))
        .or_else(|| matrices(ctx, memory, name, a, int))
        .or_else(|| fonts_api(ctx, memory, name, a))
        .or_else(|| formats(ctx, memory, name, a))
        .unwrap_or(NOT_IMPLEMENTED)
}

fn status(ok: bool) -> u32 {
    if ok {
        OK
    } else {
        INVALID_PARAMETER
    }
}

fn graphics_of(ctx: &ApiContext, handle: u32) -> Option<Graphics> {
    match get(ctx, handle)? {
        Object::Graphics(g) => Some(g),
        _ => None,
    }
}

fn brush_of(ctx: &ApiContext, handle: u32) -> Option<Brush> {
    match get(ctx, handle)? {
        Object::Brush(b) => Some(b),
        _ => None,
    }
}

fn pen_of(ctx: &ApiContext, handle: u32) -> Option<Pen> {
    match get(ctx, handle)? {
        Object::Pen(p) => Some(p),
        _ => None,
    }
}

fn path_of(ctx: &ApiContext, handle: u32) -> Option<Path> {
    match get(ctx, handle)? {
        Object::Path(p) => Some(p),
        _ => None,
    }
}

fn region_of(ctx: &ApiContext, handle: u32) -> Option<Region> {
    match get(ctx, handle)? {
        Object::Region(r) => Some(r),
        _ => None,
    }
}

fn matrix_of(ctx: &ApiContext, handle: u32) -> Option<Matrix> {
    match get(ctx, handle)? {
        Object::Matrix(m) => Some(m),
        _ => None,
    }
}

fn format_of(ctx: &ApiContext, handle: u32) -> StringFormat {
    match get(ctx, handle) {
        Some(Object::Format(f)) => f,
        _ => StringFormat::default(),
    }
}

fn edit_graphics(ctx: &ApiContext, handle: u32, change: impl FnOnce(&mut Graphics)) -> u32 {
    edit(ctx, handle, |o| match o {
        Object::Graphics(g) => {
            change(g);
            Some(OK)
        }
        _ => None,
    })
}

fn put_bool(memory: &mut dyn GuestMemory, va: u32, value: bool) -> u32 {
    if va == 0 {
        return INVALID_PARAMETER;
    }
    let _ = memory.write_u32(va, u32::from(value));
    OK
}

// ── Start-up ─────────────────────────────────────────────────────────────

fn startup(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    Some(match name {
        // (&token, input, &output): nothing runs in the background. A
        // program that asks for no background thread gets the hooks it is
        // to call instead.
        "GdiplusStartup" => {
            if a.u(0) == 0 || a.u(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let _ = memory.write_ptr(a.u(0), 1);
            let size = memory.ptr_size();
            let suppress = memory.read_u32(a.u(1) + 2 * size).unwrap_or(0) != 0;
            if a.u(2) != 0 {
                let thunk = |name: &str| if suppress && size == 4 { crate::win32::kernel32::import_thunk(ctx, "gdiplus.dll", name).unwrap_or(0) } else { 0 };
                let (hook, unhook) = (thunk("GdiplusNotificationHook"), thunk("GdiplusNotificationUnhook"));
                let _ = memory.write_ptr(a.u(2), u64::from(hook));
                let _ = memory.write_ptr(a.u(2) + size, u64::from(unhook));
            }
            OK
        }
        "GdiplusNotificationHook" => {
            let _ = memory.write_ptr(a.u(0), 1);
            OK
        }
        "GdiplusNotificationUnhook" | "GdiplusShutdown" => OK,
        // GDI's halftone palette; Windows Forms asks for it when it paints
        // (Graphics.GetHalftonePalette).
        "GdipCreateHalftonePalette" => {
            gdi::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName("CreateHalftonePalette".into()), &[0])
                .map_or(0, |outcome| outcome.value)
        }
        "GdipAlloc" => ctx.shared.borrow_mut().heap.alloc(a.u(0).max(1)).unwrap_or(0),
        "GdipFree" => {
            if a.u(0) != 0 {
                ctx.shared.borrow_mut().heap.free(a.u(0));
            }
            OK
        }
        _ => return None,
    })
}

// ── Images ───────────────────────────────────────────────────────────────

/// A PropertyItem's fixed part: id, length, type, value pointer.
fn property_header(ptr: u32) -> usize {
    if ptr == 8 {
        24
    } else {
        16
    }
}

/// A PropertyItem at `va` whose value goes at `value_at`.
fn write_property(memory: &mut dyn GuestMemory, va: u32, p: &image::Property, value_at: u32) {
    let mut head = Vec::with_capacity(24);
    head.extend_from_slice(&p.id.to_le_bytes());
    head.extend_from_slice(&(p.value.len() as u32).to_le_bytes());
    head.extend_from_slice(&p.kind.to_le_bytes());
    head.extend_from_slice(&[0, 0]);
    let _ = memory.write_bytes(va, &head);
    let _ = memory.write_ptr(va + if memory.ptr_size() == 8 { 16 } else { 12 }, value_at as u64);
    let _ = memory.write_bytes(value_at, &p.value);
}

/// Encoder parameter GUIDs.
/// The most pixels GdipIsEqualRegion compares regions in.
const EQUAL_REGION_AREA: f32 = 4_000_000.0;

const ENCODER_QUALITY: [u8; 16] = image::guid(0x1D5B_E4B5, 0xFA4A, 0x452D, [0x9C, 0xDD, 0x5D, 0xB3, 0x51, 0x05, 0xE7, 0xEB]);
const ENCODER_COMPRESSION: [u8; 16] = image::guid(0xE09D_739D, 0xCCD4, 0x44EE, [0x8E, 0xBA, 0x3F, 0xBF, 0x8B, 0xE4, 0xFC, 0x58]);
const ENCODER_SAVE_FLAG: [u8; 16] = image::guid(0x2922_66FC, 0xAC40, 0x47BF, [0x8C, 0xFC, 0xA8, 0x5B, 0x89, 0xA6, 0x55, 0xDE]);
const ENCODER_COLOR_DEPTH: [u8; 16] = image::guid(0x6608_7055, 0xAD66, 0x4C7C, [0x9A, 0x18, 0x38, 0xA2, 0x31, 0x0B, 0x83, 0x37]);
const ENCODER_TRANSFORMATION: [u8; 16] = image::guid(0x8D0E_B2D1, 0xA58E, 0x4EA8, [0xAA, 0x14, 0x10, 0x80, 0x74, 0xB7, 0xB6, 0xF9]);
const ENCODER_SCAN_METHOD: [u8; 16] = image::guid(0x3A4E_2661, 0x3109, 0x4E56, [0x85, 0x36, 0x42, 0xC1, 0x56, 0xE7, 0xDC, 0xFA]);
const ENCODER_RENDER_METHOD: [u8; 16] = image::guid(0x6D42_C53A, 0x229A, 0x4825, [0x8B, 0xB7, 0x5C, 0x99, 0xE2, 0xB9, 0xA8, 0xB8]);
const ENCODER_LUMINANCE_TABLE: [u8; 16] = image::guid(0xEDB3_3BCE, 0x0266, 0x4A77, [0xB9, 0x04, 0x27, 0x21, 0x60, 0x99, 0xE7, 0x17]);
const ENCODER_CHROMINANCE_TABLE: [u8; 16] = image::guid(0xF2E4_55DC, 0x09B3, 0x4316, [0x82, 0x60, 0x67, 0x6A, 0xDA, 0x32, 0x48, 0x1C]);

/// EncoderParameters: Count, then {GUID, NumberOfValues, Type, Value*}.
fn read_params(memory: &mut dyn GuestMemory, va: u32) -> image::Params {
    let mut params = image::Params::default();
    if va == 0 {
        return params;
    }
    let ptr = memory.ptr_size();
    let count = memory.read_u32(va).unwrap_or(0).min(64);
    let (start, size) = if ptr == 8 { (8, 32) } else { (4, 28) };
    for i in 0..count {
        let p = va + start + i * size;
        let guid = memory.read_bytes(p, 16).unwrap_or_default();
        let (n, kind) = (memory.read_u32(p + 16).unwrap_or(0), memory.read_u32(p + 20).unwrap_or(0));
        let value = memory.read_ptr(p + 24).unwrap_or(0) as u32;
        if n == 0 || value == 0 {
            continue;
        }
        // Quantization tables: 64 SHORTs.
        if kind == 3 && n == 64 && (guid == ENCODER_LUMINANCE_TABLE || guid == ENCODER_CHROMINANCE_TABLE) {
            let bytes = memory.read_bytes(value, 128).unwrap_or_default();
            if bytes.len() == 128 {
                let table: [u16; 64] = core::array::from_fn(|i| u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
                params.tables[usize::from(guid == ENCODER_CHROMINANCE_TABLE)] = Some(table);
            }
            continue;
        }
        if kind != 4 {
            continue;
        }
        let v = memory.read_u32(value).unwrap_or(0);
        if guid == ENCODER_QUALITY {
            params.quality = Some(v.min(100));
        } else if guid == ENCODER_COMPRESSION {
            params.compression = Some(v);
        } else if guid == ENCODER_SAVE_FLAG {
            params.save_flag = Some(v);
        } else if guid == ENCODER_TRANSFORMATION {
            params.transform = Some(v);
        } else if (guid == ENCODER_RENDER_METHOD && v == 11) || (guid == ENCODER_SCAN_METHOD && v == 7) {
            // RenderProgressive, ScanMethodInterlaced.
            params.progressive = true;
        }
    }
    params
}

/// The parameters an encoder takes, as GDI+ lists them: (GUID, type,
/// values as bytes, number of values).
fn encoder_params(clsid: &[u8]) -> Option<Vec<([u8; 16], u32, Vec<u8>, u32)>> {
    let longs = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let shorts = |v: &[u16; 64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    if clsid == image::CLSID_JPEG {
        Some(vec![
            (ENCODER_TRANSFORMATION, 4, longs(&[13, 14, 15, 16, 17]), 5),
            (ENCODER_QUALITY, 6, longs(&[0, 100]), 1),
            (ENCODER_LUMINANCE_TABLE, 3, shorts(&super::jpegenc::LUMINANCE), 64),
            (ENCODER_CHROMINANCE_TABLE, 3, shorts(&super::jpegenc::CHROMINANCE), 64),
        ])
    } else if clsid == image::CLSID_TIFF {
        Some(vec![
            (ENCODER_COMPRESSION, 4, longs(&[2, 3, 4, 5, 6]), 5),
            (ENCODER_COLOR_DEPTH, 4, longs(&[1, 4, 8, 24, 32]), 5),
            (ENCODER_SAVE_FLAG, 4, longs(&[image::SAVE_MULTI_FRAME]), 1),
        ])
    } else {
        None
    }
}

/// An EncoderParameters list for a buffer at `base`.
fn encoder_param_bytes(list: &[([u8; 16], u32, Vec<u8>, u32)], base: u32, ptr: u32) -> Vec<u8> {
    let (start, size) = if ptr == 8 { (8usize, 32usize) } else { (4, 28) };
    let mut out = vec![0u8; start + size * list.len()];
    out[0..4].copy_from_slice(&(list.len() as u32).to_le_bytes());
    for (i, (guid, kind, values, n)) in list.iter().enumerate() {
        let at = start + size * i;
        let value_at = base + out.len() as u32;
        out[at..at + 16].copy_from_slice(guid);
        out[at + 16..at + 20].copy_from_slice(&n.to_le_bytes());
        out[at + 20..at + 24].copy_from_slice(&kind.to_le_bytes());
        out[at + 24..at + 28].copy_from_slice(&value_at.to_le_bytes());
        out.extend_from_slice(values);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

/// Write a file where a save goes.
fn save_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, sink: &metafile::Sink, bytes: &[u8]) -> u32 {
    let ok = match sink {
        metafile::Sink::Stream(stream) => write_stream(ctx, memory, *stream, bytes),
        metafile::Sink::File(host) => std::fs::write(host, bytes).is_ok(),
        metafile::Sink::Memory => true,
    };
    if ok {
        OK
    } else {
        GENERIC_ERROR
    }
}

/// A multi-page file's bytes so far: TIFF pages, or GIF frames.
fn encode_pages(saving: &super::Saving) -> Option<Vec<u8>> {
    let pages: Vec<&Bitmap> = saving.pages.iter().collect();
    if saving.clsid == image::CLSID_TIFF {
        Some(super::tiff::encode(&pages, saving.params.compression != Some(6)))
    } else if saving.clsid == image::CLSID_GIF {
        Some(super::gif::encode_frames(&pages))
    } else {
        image::encode(saving.pages.first()?, &saving.clsid, &saving.params)
    }
}

/// Write a multi-page save as far as it has come, to a file or a stream
/// alike, each time a page is added: a file anew; a stream from the first
/// byte that differs from what it was given before (an earlier page's
/// link to the next, or a GIF's trailer), so what a program reads from it
/// between pages is a whole file.
fn save_pages(ctx: &ApiContext, memory: &mut dyn GuestMemory, saving: &mut super::Saving) -> u32 {
    let Some(bytes) = encode_pages(saving) else { return UNKNOWN_IMAGE_FORMAT };
    let ok = match saving.sink {
        metafile::Sink::Stream(stream) => {
            let same = saving.written.iter().zip(&bytes).take_while(|(a, b)| a == b).count();
            if saving.written.is_empty() {
                saving.start = super::seek_stream(ctx, memory, stream, 0, 1).unwrap_or(0);
            } else if super::seek_stream(ctx, memory, stream, (saving.start + same as u64) as i64, 0).is_none() {
                return GENERIC_ERROR;
            }
            write_stream(ctx, memory, stream, &bytes[same..])
        }
        _ => save_to(ctx, memory, &saving.sink, &bytes) == OK,
    };
    saving.written = bytes;
    if ok {
        OK
    } else {
        GENERIC_ERROR
    }
}

/// Add a page to the multi-page save of `image`, and write it; the last
/// ends the save.
fn add_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, image: u32, page: Bitmap, last: bool) -> u32 {
    let Some(mut saving) = ctx.shared.borrow().ext.get::<super::State>().saves.get(&image).cloned() else { return WRONG_STATE };
    saving.pages.push(page);
    let s = save_pages(ctx, memory, &mut saving);
    let mut shared = ctx.shared.borrow_mut();
    if last {
        shared.ext.get_mut::<super::State>().saves.remove(&image);
    } else {
        shared.ext.get_mut::<super::State>().saves.insert(image, saving);
    }
    s
}

/// The host path a file name argument writes to.
fn write_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> Option<std::path::PathBuf> {
    let path = crate::win32::crt::wide_path(&unicode::read_wstr(memory, va));
    crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write).ok()
}

fn read_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> Option<Vec<u8>> {
    let path = crate::win32::crt::wide_path(&unicode::read_wstr(memory, va));
    crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::read(host).ok())
}

/// A file as an image: a metafile stays one when loaded as an Image; a
/// Bitmap made from it is its picture.
fn decode_as(bytes: &[u8], name: &str) -> Option<Bitmap> {
    let mut b = image::decode(bytes)?;
    if name.starts_with("GdipCreateBitmap") && b.metafile.take().is_some() {
        b.raw_format = image::RAW_MEMORY_BMP;
    }
    Some(b)
}

fn new_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, bitmap: Option<Bitmap>, missing: u32) -> u32 {
    match bitmap {
        Some(b) => {
            let h = add(ctx, Object::Image(b));
            write_handle(memory, out, h)
        }
        None => missing,
    }
}

/// Rotate (clockwise quarter turns) and flip a bitmap: RotateFlipType.
pub fn rotate_flip(b: &Bitmap, kind: u32) -> Bitmap {
    let turns = kind % 4;
    let flip = kind >= 4;
    let (w, h) = (b.width as i32, b.height as i32);
    let (nw, nh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = b.clone();
    out.width = nw as u32;
    out.height = nh as u32;
    for y in 0..nh {
        for dx in 0..nw {
            let x = if flip { nw - 1 - dx } else { dx };
            let (sx, sy) = match turns {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (w - 1 - y, x),
                _ => (x, y),
            };
            out.pixels[(y * nw + dx) as usize] = b.pixels[(sy * w + sx) as usize];
        }
    }
    out
}

/// A part of a bitmap.
pub fn crop(b: &Bitmap, r: RectF, format: u32) -> Option<Bitmap> {
    let (x, y, w, h) = (r.x.round() as i32, r.y.round() as i32, r.w.round() as i32, r.h.round() as i32);
    if w <= 0 || h <= 0 || x < 0 || y < 0 || x + w > b.width as i32 || y + h > b.height as i32 {
        return None;
    }
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for yy in y..y + h {
        for xx in x..x + w {
            pixels.push(b.pixels[(yy as u32 * b.width + xx as u32) as usize]);
        }
    }
    let mut out = Bitmap::new(w as u32, h as u32, if format == 0 { b.format } else { format }, pixels);
    out.dpi = b.dpi;
    out.palette = b.palette.clone();
    Some(out)
}

fn default_palette(format: u32) -> Vec<u32> {
    match format {
        image::FORMAT_1BPP_INDEXED => vec![0xFF00_0000, 0xFFFF_FFFF],
        image::FORMAT_4BPP_INDEXED => crate::win32::gdi::default_palette().into_iter().take(16).map(|c| 0xFF00_0000 | c).collect(),
        image::FORMAT_8BPP_INDEXED => {
            // The web-safe cube, then greys.
            let mut p: Vec<u32> = Vec::with_capacity(256);
            for r in 0..6 {
                for g in 0..6 {
                    for b in 0..6 {
                        p.push(0xFF00_0000 | (r * 51) << 16 | (g * 51) << 8 | b * 51);
                    }
                }
            }
            while p.len() < 256 {
                let v = ((p.len() - 216) * 255 / 39) as u32;
                p.push(0xFF00_0000 | v << 16 | v << 8 | v);
            }
            p
        }
        _ => Vec::new(),
    }
}

fn images(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    Some(match name {
        "GdipLoadImageFromFile" | "GdipLoadImageFromFileICM" | "GdipCreateBitmapFromFile" | "GdipCreateBitmapFromFileICM" => {
            if a.u(0) == 0 || a.u(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            match read_file(ctx, memory, a.u(0)) {
                None => FILE_NOT_FOUND,
                Some(bytes) => new_image(ctx, memory, a.u(1), decode_as(&bytes, name), UNKNOWN_IMAGE_FORMAT),
            }
        }
        "GdipLoadImageFromStream" | "GdipLoadImageFromStreamICM" | "GdipCreateBitmapFromStream" | "GdipCreateBitmapFromStreamICM" => {
            if a.u(0) == 0 || a.u(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            match read_stream(ctx, memory, a.u(0)) {
                None => INVALID_PARAMETER,
                Some(bytes) => new_image(ctx, memory, a.u(1), decode_as(&bytes, name), UNKNOWN_IMAGE_FORMAT),
            }
        }
        // (width, height, stride, format, scan0, &bitmap)
        "GdipCreateBitmapFromScan0" => {
            let (w, h, stride, format, scan0) = (a.i(0), a.i(1), a.i(2), a.u(3), a.u(4));
            if w <= 0 || h <= 0 || w > 32768 || h > 32768 || image::bits_per_pixel(format) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let Some(mut b) = Bitmap::try_blank(w as u32, h as u32, format) else {
                return Some(OUT_OF_MEMORY);
            };
            b.palette = default_palette(format);
            if scan0 != 0 {
                if stride == 0 {
                    return Some(INVALID_PARAMETER);
                }
                b.external = Some((scan0, stride));
                sync_in(memory, &mut b);
            }
            new_image(ctx, memory, a.u(5), Some(b), OUT_OF_MEMORY)
        }
        // (width, height, graphics, &bitmap)
        "GdipCreateBitmapFromGraphics" => {
            let (w, h) = (a.i(0), a.i(1));
            if w <= 0 || h <= 0 || graphics_of(ctx, a.u(2)).is_none() {
                return Some(INVALID_PARAMETER);
            }
            new_image(ctx, memory, a.u(3), Bitmap::try_blank(w as u32, h as u32, image::FORMAT_32BPP_PARGB), OUT_OF_MEMORY)
        }
        // (HBITMAP, HPALETTE, &bitmap)
        "GdipCreateBitmapFromHBITMAP" => match gdi::bitmap_pixels(ctx, memory, a.u(0)) {
            Some(surface) => {
                let format = if surface.bits_per_pixel == 32 { image::FORMAT_32BPP_RGB } else { image::FORMAT_24BPP_RGB };
                let b = Bitmap::new(surface.width as u32, surface.height as u32, format, surface.pixels.iter().map(|&p| p | 0xFF00_0000).collect());
                new_image(ctx, memory, a.u(2), Some(b), OUT_OF_MEMORY)
            }
            None => INVALID_PARAMETER,
        },
        "GdipCreateBitmapFromHICON" => {
            let icon = ctx.shared.borrow().gui.icons.get(&a.u(0)).map(|i| i.large.clone());
            match icon {
                Some(img) => {
                    let pixels = img.pixels.iter().map(|p| p.map_or(0, |c| 0xFF00_0000 | c)).collect();
                    new_image(ctx, memory, a.u(1), Some(Bitmap::new(img.width as u32, img.height as u32, image::FORMAT_32BPP_ARGB, pixels)), OUT_OF_MEMORY)
                }
                None => INVALID_PARAMETER,
            }
        }
        "GdipCreateBitmapFromResource" => NOT_IMPLEMENTED,
        // (bitmap, &HBITMAP, background ARGB)
        "GdipCreateHBITMAPFromBitmap" => match image(ctx, memory, a.u(0)) {
            Some(b) => {
                let handle = gdi::insert_bitmap(ctx, to_surface(&b, a.u(2)));
                let _ = memory.write_ptr(a.u(1), u64::from(handle));
                if handle == 0 {
                    OUT_OF_MEMORY
                } else {
                    OK
                }
            }
            None => INVALID_PARAMETER,
        },
        "GdipCreateHICONFromBitmap" => match image(ctx, memory, a.u(0)) {
            Some(b) => {
                let pixels = b.pixels.iter().map(|&p| (p >> 24 >= 128).then_some(p & 0xFF_FFFF)).collect();
                let img = crate::win32::icon::IconImage { width: b.width as i32, height: b.height as i32, pixels };
                let mut shared = ctx.shared.borrow_mut();
                let handle = shared.alloc_handle() | 0x0060_0000;
                shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: img.clone(), small: img });
                drop(shared);
                write_handle(memory, a.u(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipCloneImage" => match image(ctx, memory, a.u(0)) {
            Some(mut b) => {
                b.external = None;
                b.lock = None;
                new_image(ctx, memory, a.u(1), Some(b), OUT_OF_MEMORY)
            }
            None => INVALID_PARAMETER,
        },
        // (x, y, w, h, format, source, &bitmap)
        "GdipCloneBitmapArea" | "GdipCloneBitmapAreaI" => {
            let r = if int { RectF::new(a.i(0) as f32, a.i(1) as f32, a.i(2) as f32, a.i(3) as f32) } else { RectF::new(a.f(0), a.f(1), a.f(2), a.f(3)) };
            match image(ctx, memory, a.u(5)).and_then(|b| crop(&b, r, a.u(4))) {
                Some(b) => new_image(ctx, memory, a.u(6), Some(b), OUT_OF_MEMORY),
                None => INVALID_PARAMETER,
            }
        }
        "GdipDisposeImage" => match remove(ctx, a.u(0)) {
            Some(Object::Image(b)) => {
                if let Some(lock) = b.lock.filter(|l| l.owned) {
                    ctx.shared.borrow_mut().heap.free(lock.buffer);
                }
                OK
            }
            Some(other) => {
                ctx.shared.borrow_mut().ext.get_mut::<super::State>().objects.insert(a.u(0), other);
                INVALID_PARAMETER
            }
            None => INVALID_PARAMETER,
        },
        "GdipImageForceValidation" => status(image(ctx, memory, a.u(0)).is_some()),
        "GdipGetImageWidth" | "GdipGetImageHeight" | "GdipGetImagePixelFormat" | "GdipGetImageType" | "GdipGetImageFlags"
        | "GdipGetImageHorizontalResolution" | "GdipGetImageVerticalResolution" | "GdipGetImagePaletteSize"
        | "GdipGetPropertyCount" | "GdipImageGetFrameDimensionsCount" | "GdipGetImageRawFormat" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let out = a.u(1);
            if out == 0 {
                return Some(INVALID_PARAMETER);
            }
            match name {
                "GdipGetImageWidth" => write_u32(memory, out, b.width),
                "GdipGetImageHeight" => write_u32(memory, out, b.height),
                "GdipGetImagePixelFormat" => write_u32(memory, out, b.format),
                "GdipGetImageType" => write_u32(memory, out, if b.metafile.is_some() { 2 } else { 1 }),
                "GdipGetImageFlags" => {
                    // Scalable (metafiles), has alpha, colour space RGB,
                    // read only and from a file.
                    let scalable = if b.metafile.is_some() { 0x1 } else { 0 };
                    let alpha = if image::has_alpha(b.format) && b.metafile.is_none() { 0x2 } else { 0 };
                    let read = if b.raw_format != image::RAW_MEMORY_BMP { 0x1000 | 0x2000 } else { 0 };
                    let properties = if b.properties.is_empty() { 0 } else { 0x4_0000 };
                    write_u32(memory, out, scalable | alpha | 0x10 | read | properties)
                }
                "GdipGetImageHorizontalResolution" => write_f32(memory, out, b.dpi.0),
                "GdipGetImageVerticalResolution" => write_f32(memory, out, b.dpi.1),
                "GdipGetImagePaletteSize" => write_u32(memory, out, 8 + 4 * b.palette.len().max(1) as u32),
                "GdipGetPropertyCount" => write_u32(memory, out, b.properties.len() as u32),
                "GdipImageGetFrameDimensionsCount" => write_u32(memory, out, 1),
                _ => {
                    let _ = memory.write_bytes(out, &b.raw_format);
                }
            }
            OK
        }
        // (image, &width, &height) as REALs
        "GdipGetImageDimension" => match get(ctx, a.u(0)) {
            Some(Object::Image(b)) => {
                write_f32(memory, a.u(1), b.width as f32);
                write_f32(memory, a.u(2), b.height as f32);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (image, &rect, &unit)
        "GdipGetImageBounds" => match get(ctx, a.u(0)) {
            Some(Object::Image(b)) => {
                write_rect(memory, a.u(1), RectF::new(0.0, 0.0, b.width as f32, b.height as f32), false);
                write_u32(memory, a.u(2), UNIT_PIXEL);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipBitmapSetResolution" => {
            let (x, y) = (a.f(1), a.f(2));
            if !(x > 0.0 && y > 0.0) {
                return Some(INVALID_PARAMETER);
            }
            edit(ctx, a.u(0), |o| match o {
                Object::Image(b) => {
                    b.dpi = (x, y);
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, ColorPalette*, size)
        "GdipGetImagePalette" => match get(ctx, a.u(0)) {
            Some(Object::Image(b)) => {
                let mut bytes = vec![0u8; 8];
                let flags: u32 = if b.format == image::FORMAT_8BPP_INDEXED { 0x4 } else { 0 };
                bytes[0..4].copy_from_slice(&flags.to_le_bytes());
                bytes[4..8].copy_from_slice(&(b.palette.len() as u32).to_le_bytes());
                for c in &b.palette {
                    bytes.extend_from_slice(&c.to_le_bytes());
                }
                if (a.u(2) as usize) < bytes.len().max(12) {
                    return Some(INVALID_PARAMETER);
                }
                bytes.resize(bytes.len().max(12), 0);
                let _ = memory.write_bytes(a.u(1), &bytes);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetImagePalette" => {
            let count = memory.read_u32(a.u(1) + 4).unwrap_or(0).min(256);
            let colors = read_u32s(memory, a.u(1) + 8, count);
            edit(ctx, a.u(0), |o| match o {
                Object::Image(b) => {
                    b.palette = colors;
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, count, PROPID*)
        "GdipGetPropertyIdList" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            if a.u(1) as usize != b.properties.len() || a.u(2) == 0 {
                return Some(if b.properties.is_empty() { OK } else { INVALID_PARAMETER });
            }
            for (i, p) in b.properties.iter().enumerate() {
                write_u32(memory, a.u(2) + 4 * i as u32, p.id);
            }
            OK
        }
        // (image, &total size, &count)
        "GdipGetPropertySize" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let item = property_header(memory.ptr_size());
            let total: usize = b.properties.iter().map(|p| item + p.value.len()).sum();
            write_u32(memory, a.u(1), total as u32);
            write_u32(memory, a.u(2), b.properties.len() as u32);
            OK
        }
        // (image, id, &size)
        "GdipGetPropertyItemSize" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            match b.properties.iter().find(|p| p.id == a.u(1)) {
                Some(p) => {
                    let size = (property_header(memory.ptr_size()) + p.value.len()) as u32;
                    write_u32(memory, a.u(2), size);
                    OK
                }
                None => PROPERTY_NOT_FOUND,
            }
        }
        // (image, id, size, PropertyItem*)
        "GdipGetPropertyItem" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let Some(p) = b.properties.iter().find(|p| p.id == a.u(1)) else { return Some(PROPERTY_NOT_FOUND) };
            let ptr = memory.ptr_size();
            if (a.u(2) as usize) != property_header(ptr) + p.value.len() || a.u(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let head = property_header(ptr) as u32;
            write_property(memory, a.u(3), p, a.u(3) + head);
            OK
        }
        // (image, total size, count, PropertyItem*): the items, then
        // their values.
        "GdipGetAllPropertyItems" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let ptr = memory.ptr_size();
            let head = property_header(ptr);
            let total: usize = b.properties.iter().map(|p| head + p.value.len()).sum();
            if a.u(1) as usize != total || a.u(2) as usize != b.properties.len() || a.u(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let mut value_at = a.u(3) + (head * b.properties.len()) as u32;
            for (i, p) in b.properties.iter().enumerate() {
                write_property(memory, a.u(3) + (head * i) as u32, p, value_at);
                value_at += p.value.len() as u32;
            }
            OK
        }
        "GdipRemovePropertyItem" => {
            let id = a.u(1);
            let mut found = false;
            let s = edit(ctx, a.u(0), |o| match o {
                Object::Image(b) => {
                    let before = b.properties.len();
                    b.properties.retain(|p| p.id != id);
                    found = b.properties.len() != before;
                    Some(OK)
                }
                _ => None,
            });
            if s == OK && !found {
                PROPERTY_NOT_FOUND
            } else {
                s
            }
        }
        // (image, PropertyItem*)
        "GdipSetPropertyItem" => {
            let va = a.u(1);
            if va == 0 {
                return Some(INVALID_PARAMETER);
            }
            let ptr = memory.ptr_size();
            let (id, length, kind) = (memory.read_u32(va).unwrap_or(0), memory.read_u32(va + 4).unwrap_or(0), memory.read_u32(va + 8).unwrap_or(0) as u16);
            let value_ptr = memory.read_ptr(va + if ptr == 8 { 16 } else { 12 }).unwrap_or(0) as u32;
            if !matches!(kind, 1..=5 | 7 | 9 | 10) || length > 1 << 20 {
                return Some(INVALID_PARAMETER);
            }
            let value = if length == 0 { Vec::new() } else { memory.read_bytes(value_ptr, length as usize).unwrap_or_default() };
            let property = image::Property { id, kind, value };
            edit(ctx, a.u(0), |o| match o {
                Object::Image(b) => {
                    match b.properties.iter_mut().find(|p| p.id == id) {
                        Some(p) => *p = property,
                        None => b.properties.push(property),
                    }
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, GUID*, count)
        "GdipImageGetFrameDimensionsList" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            if a.u(2) < 1 {
                return Some(INVALID_PARAMETER);
            }
            let _ = memory.write_bytes(a.u(1), &b.frame_dim);
            OK
        }
        // (image, GUID*, &count)
        "GdipImageGetFrameCount" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let dim = memory.read_bytes(a.u(1), 16).unwrap_or_default();
            if a.u(1) != 0 && dim != b.frame_dim && !b.frames.is_empty() {
                return Some(INVALID_PARAMETER);
            }
            write_u32(memory, a.u(2), image::frame_count(&b) as u32);
            OK
        }
        // (image, GUID*, index)
        "GdipImageSelectActiveFrame" => {
            let index = a.u(2) as usize;
            edit(ctx, a.u(0), |o| match o {
                Object::Image(b) if b.lock.is_none() => image::select_frame(b, index).then_some(OK),
                _ => None,
            })
        }
        "GdipImageRotateFlip" => {
            let kind = a.u(1);
            edit(ctx, a.u(0), |o| match o {
                Object::Image(b) if b.lock.is_none() && b.external.is_none() => {
                    *b = rotate_flip(b, kind);
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, width, height, &thumbnail, callback, data)
        "GdipGetImageThumbnail" => match image(ctx, memory, a.u(0)) {
            Some(b) => {
                let (w, h) = (if a.u(1) == 0 { 120 } else { a.u(1) }, if a.u(2) == 0 { 120 } else { a.u(2) });
                let Some(mut thumb) = Bitmap::try_blank(w, h, image::FORMAT_32BPP_PARGB) else {
                    return Some(OUT_OF_MEMORY);
                };
                draw_image(&mut BitmapCanvas(&mut thumb), &b, RectF::new(0.0, 0.0, b.width as f32, b.height as f32), [(0.0, 0.0), (w as f32, 0.0), (0.0, h as f32)], 3, None, None, 0.0, true);
                new_image(ctx, memory, a.u(3), Some(thumb), OUT_OF_MEMORY)
            }
            None => INVALID_PARAMETER,
        },
        // (bitmap, x, y, &argb)
        "GdipBitmapGetPixel" => match image(ctx, memory, a.u(0)) {
            Some(b) => match b.get(a.i(1), a.i(2)) {
                Some(p) => {
                    write_u32(memory, a.u(3), p);
                    OK
                }
                None => INVALID_PARAMETER,
            },
            None => INVALID_PARAMETER,
        },
        "GdipBitmapSetPixel" => {
            let (x, y, color) = (a.i(1), a.i(2), a.u(3));
            let Some(mut b) = image(ctx, memory, a.u(0)) else { return Some(INVALID_PARAMETER) };
            if b.get(x, y).is_none() {
                return Some(INVALID_PARAMETER);
            }
            b.set(x, y, color);
            sync_out(memory, &b);
            edit(ctx, a.u(0), |o| match o {
                Object::Image(old) => {
                    *old = b;
                    Some(OK)
                }
                _ => None,
            })
        }
        // (bitmap, rect or NULL, flags, format, BitmapData*)
        "GdipBitmapLockBits" => {
            let Some(b) = image(ctx, memory, a.u(0)) else { return Some(INVALID_PARAMETER) };
            if b.lock.is_some() {
                return Some(WRONG_STATE);
            }
            let (flags, format, data) = (a.u(2), a.u(3), a.u(4));
            if data == 0 || !image::lockable(format) {
                return Some(if data == 0 { INVALID_PARAMETER } else { NOT_IMPLEMENTED });
            }
            let rect = if a.u(1) == 0 {
                (0, 0, b.width as i32, b.height as i32)
            } else {
                let r = read_rect(memory, a.u(1), true);
                (r.x as i32, r.y as i32, r.w as i32, r.h as i32)
            }
            .into_rect(b.width, b.height);
            let Some(rect) = rect else { return Some(INVALID_PARAMETER) };
            let ptr = memory.ptr_size();
            let (buffer, stride, owned) = if flags & 4 != 0 {
                (memory.read_ptr(data + 16).unwrap_or(0) as u32, memory.read_u32(data + 8).unwrap_or(0) as i32, false)
            } else {
                let stride = image::stride_of(rect.2, format);
                let Some(buffer) = ctx.shared.borrow_mut().heap.alloc((stride * rect.3 as usize).max(4) as u32) else { return Some(OUT_OF_MEMORY) };
                (buffer, stride as i32, true)
            };
            if buffer == 0 {
                return Some(INVALID_PARAMETER);
            }
            if flags & 1 != 0 || owned {
                let row = image::stride_of(rect.2, format);
                let mut bitmap = b.clone();
                bitmap.palette = if bitmap.palette.is_empty() { default_palette(format) } else { bitmap.palette };
                let bytes = bitmap.encode_rows(rect, format, row);
                for y in 0..rect.3 as usize {
                    let va = (buffer as i64 + y as i64 * stride as i64) as u32;
                    let _ = memory.write_bytes(va, &bytes[y * row..(y + 1) * row]);
                }
            }
            let mut out = Vec::with_capacity(32);
            for v in [rect.2, rect.3, stride as u32, format] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            let _ = memory.write_bytes(data, &out);
            let _ = memory.write_ptr(data + 16, buffer as u64);
            let _ = memory.write_ptr(data + 16 + ptr, 0);
            let lock = Lock { rect, mode: flags, format, buffer, stride, owned };
            edit(ctx, a.u(0), |o| match o {
                Object::Image(b) => {
                    b.lock = Some(lock);
                    Some(OK)
                }
                _ => None,
            })
        }
        "GdipBitmapUnlockBits" => {
            let Some(mut b) = image(ctx, memory, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let Some(lock) = b.lock.take() else { return Some(WRONG_STATE) };
            if lock.mode & 2 != 0 {
                let row = image::stride_of(lock.rect.2, lock.format);
                let mut bytes = Vec::with_capacity(row * lock.rect.3 as usize);
                for y in 0..lock.rect.3 as usize {
                    let va = (lock.buffer as i64 + y as i64 * lock.stride as i64) as u32;
                    let mut r = memory.read_bytes(va, row).unwrap_or_default();
                    r.resize(row, 0);
                    bytes.extend(r);
                }
                if b.palette.is_empty() {
                    b.palette = default_palette(lock.format);
                }
                b.decode_rows(lock.rect, lock.format, row, &bytes);
                sync_out(memory, &b);
            }
            if lock.owned {
                ctx.shared.borrow_mut().heap.free(lock.buffer);
            }
            edit(ctx, a.u(0), |o| match o {
                Object::Image(old) => {
                    *old = b;
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, file name, encoder CLSID, parameters)
        "GdipSaveImageToFile" | "GdipSaveImageToStream" => {
            let Some(b) = image(ctx, memory, a.u(0)) else { return Some(INVALID_PARAMETER) };
            if b.metafile.as_ref().is_some_and(|m| m.recording.is_some()) {
                return Some(WRONG_STATE);
            }
            let clsid = memory.read_bytes(a.u(2), 16).unwrap_or_default();
            let params = read_params(memory, a.u(3));
            let sink = if name == "GdipSaveImageToStream" {
                metafile::Sink::Stream(a.u(1))
            } else {
                match write_path(ctx, memory, a.u(1)) {
                    Some(host) => metafile::Sink::File(host),
                    None => return Some(GENERIC_ERROR),
                }
            };
            if params.save_flag == Some(image::SAVE_MULTI_FRAME) && (clsid == image::CLSID_TIFF || clsid == image::CLSID_GIF) {
                let mut saving = super::Saving { clsid, sink, pages: vec![b], params, start: 0, written: Vec::new() };
                let s = save_pages(ctx, memory, &mut saving);
                if s == OK {
                    ctx.shared.borrow_mut().ext.get_mut::<super::State>().saves.insert(a.u(0), saving);
                }
                return Some(s);
            }
            let Some(bytes) = image::encode(&b, &clsid, &params) else { return Some(UNKNOWN_IMAGE_FORMAT) };
            save_to(ctx, memory, &sink, &bytes)
        }
        // (image, parameters): the image's frame shown as the next page
        // (FrameDimensionTime or FrameDimensionPage); Flush or LastFrame
        // ends a multi-page save.
        "GdipSaveAdd" => {
            let params = read_params(memory, a.u(1));
            if !ctx.shared.borrow().ext.get::<super::State>().saves.contains_key(&a.u(0)) {
                return Some(WRONG_STATE);
            }
            match params.save_flag {
                Some(image::SAVE_FRAME_TIME | image::SAVE_FRAME_PAGE) => {
                    let Some(page) = image(ctx, memory, a.u(0)) else { return Some(INVALID_PARAMETER) };
                    add_page(ctx, memory, a.u(0), page, false)
                }
                Some(image::SAVE_FLUSH | image::SAVE_LAST_FRAME) => {
                    // Every page is written already.
                    ctx.shared.borrow_mut().ext.get_mut::<super::State>().saves.remove(&a.u(0));
                    OK
                }
                _ => OK,
            }
        }
        // (image, new page, parameters)
        "GdipSaveAddImage" => {
            let Some(page) = image(ctx, memory, a.u(1)) else { return Some(INVALID_PARAMETER) };
            let params = read_params(memory, a.u(2));
            add_page(ctx, memory, a.u(0), page, params.save_flag == Some(image::SAVE_LAST_FRAME))
        }
        // (image, encoder CLSID, &size)
        "GdipGetEncoderParameterListSize" => {
            let clsid = memory.read_bytes(a.u(1), 16).unwrap_or_default();
            let Some(list) = encoder_params(&clsid) else { return Some(NOT_IMPLEMENTED) };
            let size = encoder_param_bytes(&list, 0, memory.ptr_size()).len() as u32;
            write_u32(memory, a.u(2), size);
            OK
        }
        // (image, encoder CLSID, size, EncoderParameters*)
        "GdipGetEncoderParameterList" => {
            let clsid = memory.read_bytes(a.u(1), 16).unwrap_or_default();
            let Some(list) = encoder_params(&clsid) else { return Some(NOT_IMPLEMENTED) };
            let bytes = encoder_param_bytes(&list, a.u(3), memory.ptr_size());
            if (a.u(2) as usize) < bytes.len() || a.u(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let _ = memory.write_bytes(a.u(3), &bytes);
            OK
        }
        // (&count, &size)
        "GdipGetImageEncodersSize" | "GdipGetImageDecodersSize" => {
            let codecs = if name.contains("Encoders") { image::ENCODERS } else { image::DECODERS };
            let size = image::codec_info(codecs, 0, memory.ptr_size() as usize).len();
            write_u32(memory, a.u(0), codecs.len() as u32);
            write_u32(memory, a.u(1), size as u32);
            OK
        }
        // (count, size, ImageCodecInfo*)
        "GdipGetImageEncoders" | "GdipGetImageDecoders" => {
            let codecs = if name.contains("Encoders") { image::ENCODERS } else { image::DECODERS };
            let bytes = image::codec_info(codecs, a.u(2) as u64, memory.ptr_size() as usize);
            if a.u(0) != codecs.len() as u32 || (a.u(1) as usize) < bytes.len() || a.u(2) == 0 {
                return Some(GENERIC_ERROR);
            }
            let _ = memory.write_bytes(a.u(2), &bytes);
            OK
        }
        // Metafiles. (file name or stream, &metafile)
        "GdipCreateMetafileFromFile" | "GdipCreateMetafileFromStream" => {
            let bytes = if name.ends_with("File") { read_file(ctx, memory, a.u(0)) } else { read_stream(ctx, memory, a.u(0)) };
            let Some(bytes) = bytes else { return Some(if name.ends_with("File") { FILE_NOT_FOUND } else { INVALID_PARAMETER }) };
            match metafile::decode(&bytes) {
                Some(b) => {
                    let h = add(ctx, Object::Image(b));
                    write_handle(memory, a.u(1), h)
                }
                None => GENERIC_ERROR,
            }
        }
        // ([file name or stream,] reference hdc, type, frame, frame unit,
        // description, &metafile)
        "GdipRecordMetafile" | "GdipRecordMetafileI" | "GdipRecordMetafileFileName" | "GdipRecordMetafileFileNameI" | "GdipRecordMetafileStream" | "GdipRecordMetafileStreamI" => {
            let shift = usize::from(!name.starts_with("GdipRecordMetafileI") && name != "GdipRecordMetafile");
            let sink = if name.contains("FileName") {
                match write_path(ctx, memory, a.u(0)) {
                    Some(host) => metafile::Sink::File(host),
                    None => return Some(GENERIC_ERROR),
                }
            } else if name.contains("Stream") {
                if a.u(0) == 0 {
                    return Some(INVALID_PARAMETER);
                }
                metafile::Sink::Stream(a.u(0))
            } else {
                metafile::Sink::Memory
            };
            let (kind, frame_va, unit, out) = (a.u(1 + shift), a.u(2 + shift), a.u(3 + shift), a.u(5 + shift));
            if out == 0 || !(3..=5).contains(&kind) || !(2..=7).contains(&unit) {
                return Some(INVALID_PARAMETER);
            }
            let frame = (frame_va != 0).then(|| {
                let r = read_rect(memory, frame_va, name.ends_with('I'));
                let f = match unit {
                    UNIT_POINT => DPI / 72.0,
                    UNIT_INCH => DPI,
                    UNIT_DOCUMENT => DPI / 300.0,
                    UNIT_MILLIMETER => DPI / 25.4,
                    7 => DPI / 2540.0,
                    _ => 1.0,
                };
                RectF::new(r.x * f, r.y * f, r.w * f, r.h * f)
            });
            if frame.is_some_and(|f| f.w <= 0.0 || f.h <= 0.0) {
                return Some(INVALID_PARAMETER);
            }
            let h = add(ctx, Object::Image(metafile::recording(kind, sink, frame)));
            write_handle(memory, out, h)
        }
        // (metafile, MetafileHeader*)
        "GdipGetMetafileHeaderFromMetafile" => {
            let Some(Object::Image(b)) = get(ctx, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let Some(mf) = b.metafile.as_ref() else { return Some(INVALID_PARAMETER) };
            let _ = memory.write_bytes(a.u(1), &metafile::header_bytes(mf));
            OK
        }
        "GdipGetMetafileHeaderFromFile" | "GdipGetMetafileHeaderFromStream" => {
            let bytes = if name.ends_with("File") { read_file(ctx, memory, a.u(0)) } else { read_stream(ctx, memory, a.u(0)) };
            let Some(mf) = bytes.as_deref().and_then(metafile::header) else { return Some(GENERIC_ERROR) };
            let _ = memory.write_bytes(a.u(1), &metafile::header_bytes(&mf));
            OK
        }
        "GdipSetMetafileDownLevelRasterizationLimit" | "GdipGetMetafileDownLevelRasterizationLimit" => match get(ctx, a.u(0)) {
            Some(Object::Image(b)) if b.metafile.is_some() => {
                if name.starts_with("GdipGet") {
                    write_u32(memory, a.u(1), 96);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetImageGraphicsContext" => match get(ctx, a.u(0)) {
            Some(Object::Image(b)) => {
                if image::bits_per_pixel(b.format) < 16 && b.format & 0x10000 != 0 {
                    return Some(OUT_OF_MEMORY);
                }
                let g = add(ctx, Object::Graphics(Graphics::new(Target::Image(a.u(0)))));
                write_handle(memory, a.u(1), g)
            }
            _ => INVALID_PARAMETER,
        },
        // Image attributes.
        "GdipCreateImageAttributes" => {
            let h = add(ctx, Object::Attributes(Attributes::default()));
            write_handle(memory, a.u(0), h)
        }
        "GdipCloneImageAttributes" => match get(ctx, a.u(0)) {
            Some(o @ Object::Attributes(_)) => {
                let h = add(ctx, o);
                write_handle(memory, a.u(1), h)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipDisposeImageAttributes" => status(matches!(remove(ctx, a.u(0)), Some(Object::Attributes(_)))),
        "GdipResetImageAttributes" | "GdipSetImageAttributesColorMatrix" | "GdipSetImageAttributesColorKeys"
        | "GdipSetImageAttributesWrapMode" | "GdipSetImageAttributesRemapTable" | "GdipSetImageAttributesNoOp"
        | "GdipSetImageAttributesGamma" | "GdipSetImageAttributesThreshold" | "GdipSetImageAttributesOutputChannel" => {
            // (attributes, type, enable, ...)
            let enable = a.u(2) != 0;
            let matrix = if name == "GdipSetImageAttributesColorMatrix" && enable && a.u(3) != 0 {
                let v = read_floats(memory, a.u(3), 25);
                let mut m = [[0f32; 5]; 5];
                for (i, row) in m.iter_mut().enumerate() {
                    row.copy_from_slice(&v[i * 5..i * 5 + 5]);
                }
                Some(m)
            } else {
                None
            };
            let remap = if name == "GdipSetImageAttributesRemapTable" && enable {
                read_u32s(memory, a.u(4), a.u(3).min(256) * 2).chunks_exact(2).map(|c| (c[0], c[1])).collect()
            } else {
                Vec::new()
            };
            edit(ctx, a.u(0), |o| match o {
                Object::Attributes(at) => {
                    match name {
                        "GdipResetImageAttributes" => *at = Attributes::default(),
                        "GdipSetImageAttributesColorMatrix" => at.matrix = matrix,
                        "GdipSetImageAttributesColorKeys" => at.key = enable.then_some((a.u(3), a.u(4))),
                        "GdipSetImageAttributesWrapMode" => at.wrap = a.u(1),
                        "GdipSetImageAttributesRemapTable" => at.remap = remap,
                        "GdipSetImageAttributesNoOp" => at.no_op = enable,
                        _ => {}
                    }
                    Some(OK)
                }
                _ => None,
            })
        }
        _ => return None,
    })
}

trait IntoRect {
    fn into_rect(self, w: u32, h: u32) -> Option<(u32, u32, u32, u32)>;
}

impl IntoRect for (i32, i32, i32, i32) {
    fn into_rect(self, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        let (x, y, rw, rh) = self;
        (x >= 0 && y >= 0 && rw > 0 && rh > 0 && x + rw <= w as i32 && y + rh <= h as i32).then_some((x as u32, y as u32, rw as u32, rh as u32))
    }
}

/// A GDI bitmap of the image over `background` (ARGB): alpha blended.
pub fn to_surface(image: &Bitmap, background: u32) -> gfx::Surface {
    let mut surface = gfx::Surface::new(image.width as i32, image.height as i32, 32);
    for (out, &p) in surface.pixels.iter_mut().zip(&image.pixels) {
        *out = paint::blend(background | 0xFF00_0000, p, 255, false) & 0xFF_FFFF;
    }
    surface
}

// ── Drawing images ───────────────────────────────────────────────────────

/// An image's natural size in world units on a graphics.
fn natural_size(b: &Bitmap, page_factor: f32) -> (f32, f32) {
    (b.width as f32 * DPI / b.dpi.0 / page_factor, b.height as f32 * DPI / b.dpi.1 / page_factor)
}

#[allow(clippy::too_many_arguments)]
fn draw_image_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, g: u32, img: u32, dst: Option<[Pt; 3]>, src: Option<RectF>, attrs: u32) -> u32 {
    let (Some(g), Some(b)) = (graphics_of(ctx, g), image(ctx, memory, img)) else { return INVALID_PARAMETER };
    let attrs = match get(ctx, attrs) {
        Some(Object::Attributes(at)) => Some(at),
        _ => None,
    };
    let r = Render::of(&g);
    let src = src.unwrap_or(RectF::new(0.0, 0.0, b.width as f32, b.height as f32));
    let dst = dst.unwrap_or_else(|| {
        let (w, h) = natural_size(&b, r.page_factor);
        [(0.0, 0.0), (w, 0.0), (0.0, h)]
    });
    if let Some(s) = record_on(ctx, &g, |rec| rec.image(&g, &b, src, dst)) {
        return s;
    }
    let device = dst.map(|p| r.device.apply(p));
    if let Some(mf) = b.metafile.as_ref().filter(|m| m.recording.is_none()) {
        // A metafile plays its records: sharp at any size.
        let scale = (mf.bounds.w / b.width.max(1) as f32, mf.bounds.h / b.height.max(1) as f32);
        let src_px = RectF::new(mf.bounds.x + src.x * scale.0, mf.bounds.y + src.y * scale.1, src.w * scale.0, src.h * scale.1);
        // Text finds the fonts the program added, as on Windows (#188).
        let fonts = ctx.shared.borrow().ttfont.clone();
        return on_canvas(ctx, memory, r.target, |canvas| metafile::play(canvas, &r, mf, dst, src_px, &fonts));
    }
    on_canvas(ctx, memory, r.target, |canvas| {
        draw_image(canvas, &b, src, device, r.interpolation, attrs.as_ref(), Some(&r.clip), r.offset, r.copy);
    })
}

fn rect_points(x: f32, y: f32, w: f32, h: f32) -> [Pt; 3] {
    [(x, y), (x + w, y), (x, y + h)]
}

fn draw_images(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
    let (g, img) = (a.u(0), a.u(1));
    let page_factor = graphics_of(ctx, g).map_or(1.0, |g| g.page_factor());
    let natural = |memory: &mut dyn GuestMemory| image(ctx, memory, img).map(|b| natural_size(&b, page_factor));
    Some(match name {
        "GdipDrawImage" | "GdipDrawImageI" => {
            let Some((w, h)) = natural(memory) else { return Some(INVALID_PARAMETER) };
            draw_image_call(ctx, memory, g, img, Some(rect_points(n(2), n(3), w, h)), None, 0)
        }
        "GdipDrawImageRect" | "GdipDrawImageRectI" => draw_image_call(ctx, memory, g, img, Some(rect_points(n(2), n(3), n(4), n(5))), None, 0),
        "GdipDrawImagePoints" | "GdipDrawImagePointsI" => {
            if a.u(3) != 3 {
                return Some(if a.u(3) == 4 { NOT_IMPLEMENTED } else { INVALID_PARAMETER });
            }
            let p = read_points(memory, a.u(2), 3, int);
            draw_image_call(ctx, memory, g, img, Some([p[0], p[1], p[2]]), None, 0)
        }
        // (g, image, x, y, srcx, srcy, srcw, srch, unit)
        "GdipDrawImagePointRect" | "GdipDrawImagePointRectI" => {
            let (w, h) = (n(6) / page_factor, n(7) / page_factor);
            draw_image_call(ctx, memory, g, img, Some(rect_points(n(2), n(3), w, h)), Some(RectF::new(n(4), n(5), n(6), n(7))), 0)
        }
        // (g, image, dst x, y, w, h, src x, y, w, h, unit, attributes, callback, data)
        "GdipDrawImageRectRect" | "GdipDrawImageRectRectI" => {
            let src = RectF::new(n(6), n(7), n(8), n(9));
            let src = to_pixels(src, a.u(10));
            draw_image_call(ctx, memory, g, img, Some(rect_points(n(2), n(3), n(4), n(5))), Some(src), a.u(11))
        }
        // (g, image, points, count, src x, y, w, h, unit, attributes, callback, data)
        "GdipDrawImagePointsRect" | "GdipDrawImagePointsRectI" => {
            if a.u(3) != 3 {
                return Some(INVALID_PARAMETER);
            }
            let p = read_points(memory, a.u(2), 3, int);
            let src = to_pixels(RectF::new(n(4), n(5), n(6), n(7)), a.u(8));
            draw_image_call(ctx, memory, g, img, Some([p[0], p[1], p[2]]), Some(src), a.u(9))
        }
        _ => return None,
    })
}

/// A source rectangle in a unit, in pixels.
fn to_pixels(r: RectF, unit: u32) -> RectF {
    let f = if unit == UNIT_WORLD { 1.0 } else { unit_pixels(unit) };
    RectF::new(r.x * f, r.y * f, r.w * f, r.h * f)
}

// ── Graphics ─────────────────────────────────────────────────────────────

/// CoordinateSpace (world 0, page 1, device 2) to device.
fn space_to_device(g: &Graphics, space: u32) -> Matrix {
    let pf = g.page_factor();
    match space {
        0 => g.device(),
        1 => Matrix::scale(pf, pf),
        _ => IDENTITY,
    }
}

fn graphics(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    Some(match name {
        "GdipCreateFromHDC" | "GdipCreateFromHDC2" => {
            if a.u(0) == 0 {
                return Some(OUT_OF_MEMORY);
            }
            let g = add(ctx, Object::Graphics(Graphics::new(Target::Dc { hdc: a.u(0), hwnd: 0 })));
            write_handle(memory, if name == "GdipCreateFromHDC2" { a.u(2) } else { a.u(1) }, g)
        }
        "GdipCreateFromHWND" | "GdipCreateFromHWNDICM" => {
            let hdc = gdi(ctx, memory, "USER32.dll", "GetDC", &[a.u(0)]);
            if hdc == 0 {
                return Some(OUT_OF_MEMORY);
            }
            let g = add(ctx, Object::Graphics(Graphics::new(Target::Dc { hdc, hwnd: a.u(0) })));
            write_handle(memory, a.u(1), g)
        }
        "GdipDeleteGraphics" => match remove(ctx, h) {
            Some(Object::Graphics(g)) => {
                if let Target::Image(img) = g.target {
                    // The end of a recording: the metafile is made.
                    if let Some((done, sink, file)) = image(ctx, memory, img).as_ref().and_then(metafile::finish) {
                        edit(ctx, img, |o| {
                            *o = Object::Image(done);
                            Some(OK)
                        });
                        return Some(save_to(ctx, memory, &sink, &file));
                    }
                }
                if let Target::Dc { hdc, hwnd } = g.target {
                    if hwnd != 0 {
                        gdi(ctx, memory, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
                    }
                }
                if let Some((dc, bitmap, old)) = g.dc_out {
                    gdi(ctx, memory, "GDI32.dll", "SelectObject", &[dc, old]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteDC", &[dc]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteObject", &[bitmap]);
                }
                OK
            }
            Some(other) => {
                ctx.shared.borrow_mut().ext.get_mut::<super::State>().objects.insert(h, other);
                INVALID_PARAMETER
            }
            None => INVALID_PARAMETER,
        },
        "GdipGetDC" => match graphics_of(ctx, h) {
            Some(g) => match g.target {
                Target::Dc { hdc, .. } => {
                    let _ = memory.write_ptr(a.u(1), hdc as u64);
                    OK
                }
                Target::Image(img) => {
                    if g.dc_out.is_some() {
                        return Some(OBJECT_BUSY);
                    }
                    let Some(b) = image(ctx, memory, img) else { return Some(INVALID_PARAMETER) };
                    let dc = gdi(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
                    let bitmap = gdi::insert_bitmap(ctx, to_surface(&b, 0xFF00_0000));
                    let old = gdi(ctx, memory, "GDI32.dll", "SelectObject", &[dc, bitmap]);
                    edit_graphics(ctx, h, |g| g.dc_out = Some((dc, bitmap, old)));
                    let _ = memory.write_ptr(a.u(1), dc as u64);
                    OK
                }
            },
            None => INVALID_PARAMETER,
        },
        "GdipReleaseDC" => match graphics_of(ctx, h) {
            Some(g) => {
                if let (Target::Image(img), Some((dc, bitmap, old))) = (g.target, g.dc_out) {
                    if let (Some(surface), Some(mut b)) = (gdi::bitmap_pixels(ctx, memory, bitmap), image(ctx, memory, img)) {
                        // What GDI drew: the pixels that changed, opaque.
                        let before = to_surface(&b, 0xFF00_0000);
                        for (i, (&now, &was)) in surface.pixels.iter().zip(&before.pixels).enumerate() {
                            if now != was {
                                b.pixels[i] = 0xFF00_0000 | now;
                            }
                        }
                        sync_out(memory, &b);
                        edit(ctx, img, |o| match o {
                            Object::Image(old) => {
                                *old = b;
                                Some(OK)
                            }
                            _ => None,
                        });
                    }
                    gdi(ctx, memory, "GDI32.dll", "SelectObject", &[dc, old]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteDC", &[dc]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteObject", &[bitmap]);
                    edit_graphics(ctx, h, |g| g.dc_out = None);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipFlush" => OK,
        "GdipGetDpiX" | "GdipGetDpiY" => {
            write_f32(memory, a.u(1), DPI);
            OK
        }
        "GdipGetPageUnit" | "GdipGetPageScale" | "GdipGetSmoothingMode" | "GdipGetTextRenderingHint" | "GdipGetPixelOffsetMode"
        | "GdipGetCompositingMode" | "GdipGetCompositingQuality" | "GdipGetInterpolationMode" | "GdipGetTextContrast" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let s = &g.state;
            match name {
                "GdipGetPageScale" => write_f32(memory, a.u(1), s.page_scale),
                _ => write_u32(
                    memory,
                    a.u(1),
                    match name {
                        "GdipGetPageUnit" => s.page_unit,
                        "GdipGetSmoothingMode" => s.smoothing,
                        "GdipGetTextRenderingHint" => s.text_hint,
                        "GdipGetPixelOffsetMode" => s.pixel_offset,
                        "GdipGetCompositingMode" => s.compositing_mode,
                        "GdipGetCompositingQuality" => s.compositing_quality,
                        "GdipGetTextContrast" => s.text_contrast,
                        _ => s.interpolation,
                    },
                ),
            }
            OK
        }
        "GdipSetPageUnit" => {
            if a.u(1) == UNIT_WORLD || a.u(1) > UNIT_MILLIMETER {
                return Some(INVALID_PARAMETER);
            }
            edit_graphics(ctx, h, |g| g.state.page_unit = a.u(1))
        }
        "GdipSetPageScale" => {
            if !(a.f(1) > 0.0) {
                return Some(INVALID_PARAMETER);
            }
            edit_graphics(ctx, h, |g| g.state.page_scale = a.f(1))
        }
        "GdipSetSmoothingMode" | "GdipSetTextRenderingHint" | "GdipSetPixelOffsetMode" | "GdipSetCompositingMode"
        | "GdipSetCompositingQuality" | "GdipSetInterpolationMode" | "GdipSetTextContrast" => {
            let v = a.u(1);
            edit_graphics(ctx, h, |g| {
                let s = &mut g.state;
                match name {
                    "GdipSetSmoothingMode" => s.smoothing = v,
                    "GdipSetTextRenderingHint" => s.text_hint = v,
                    "GdipSetPixelOffsetMode" => s.pixel_offset = v,
                    "GdipSetCompositingMode" => s.compositing_mode = v,
                    "GdipSetCompositingQuality" => s.compositing_quality = v,
                    "GdipSetTextContrast" => s.text_contrast = v,
                    // Default and LowQuality are bilinear; HighQuality is
                    // HighQualityBicubic.
                    _ => {
                        s.interpolation = match v {
                            0 | 1 => 3,
                            2 => 7,
                            v => v,
                        }
                    }
                }
            })
        }
        "GdipSetRenderingOrigin" => edit_graphics(ctx, h, |g| g.state.origin = (a.i(1), a.i(2))),
        "GdipGetRenderingOrigin" => match graphics_of(ctx, h) {
            Some(g) => {
                write_u32(memory, a.u(1), g.state.origin.0 as u32);
                write_u32(memory, a.u(2), g.state.origin.1 as u32);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // ── World transform ──
        "GdipSetWorldTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_graphics(ctx, h, |g| g.state.world = m),
            None => INVALID_PARAMETER,
        },
        "GdipGetWorldTransform" => match graphics_of(ctx, h) {
            Some(g) => edit(ctx, a.u(1), |o| match o {
                Object::Matrix(m) => {
                    *m = g.state.world;
                    Some(OK)
                }
                _ => None,
            }),
            None => INVALID_PARAMETER,
        },
        "GdipResetWorldTransform" => edit_graphics(ctx, h, |g| g.state.world = IDENTITY),
        "GdipMultiplyWorldTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_graphics(ctx, h, |g| g.state.world = g.state.world.combine(&m, a.u(2) == 1)),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateWorldTransform" | "GdipScaleWorldTransform" => {
            let op = if name.contains("Translate") { Matrix::translate(a.f(1), a.f(2)) } else { Matrix::scale(a.f(1), a.f(2)) };
            edit_graphics(ctx, h, |g| g.state.world = g.state.world.combine(&op, a.u(3) == 1))
        }
        "GdipRotateWorldTransform" => edit_graphics(ctx, h, |g| g.state.world = g.state.world.combine(&Matrix::rotate(a.f(1)), a.u(2) == 1)),
        // (g, dest space, source space, points, count)
        "GdipTransformPoints" | "GdipTransformPointsI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let Some(back) = space_to_device(&g, a.u(1)).invert() else { return Some(INVALID_PARAMETER) };
            let m = space_to_device(&g, a.u(2)).then(&back);
            let points: Vec<Pt> = read_points(memory, a.u(3), a.u(4), int).into_iter().map(|p| m.apply(p)).collect();
            write_points(memory, a.u(3), &points, int);
            OK
        }
        // ── States and containers ──
        "GdipSaveGraphics" | "GdipBeginContainer2" => {
            let mut id = 0;
            let container = name == "GdipBeginContainer2";
            let s = edit_graphics(ctx, h, |g| {
                id = g.next_save;
                g.next_save += 1;
                g.saved.push((id, g.state.clone()));
                if container {
                    g.state.base = g.state.world.then(&g.state.base);
                    g.state.world = IDENTITY;
                    g.state.base_clip = g.clip();
                    g.state.clip = Region::Infinite;
                }
            });
            write_u32(memory, a.u(1), id);
            s
        }
        // (g, dst rect, src rect, unit, &state)
        "GdipBeginContainer" | "GdipBeginContainerI" => {
            let (dst, src) = (read_rect(memory, a.u(1), int), read_rect(memory, a.u(2), int));
            if src.w == 0.0 || src.h == 0.0 {
                return Some(INVALID_PARAMETER);
            }
            let (sx, sy) = (dst.w / src.w, dst.h / src.h);
            let map = Matrix::translate(-src.x, -src.y).then(&Matrix::scale(sx, sy)).then(&Matrix::translate(dst.x, dst.y));
            let mut id = 0;
            let s = edit_graphics(ctx, h, |g| {
                id = g.next_save;
                g.next_save += 1;
                g.saved.push((id, g.state.clone()));
                g.state.base = map.then(&g.state.world.then(&g.state.base));
                g.state.world = IDENTITY;
                g.state.base_clip = g.clip();
                g.state.clip = Region::Infinite;
            });
            write_u32(memory, a.u(4), id);
            s
        }
        "GdipRestoreGraphics" | "GdipEndContainer" => {
            let id = a.u(1);
            edit_graphics(ctx, h, |g| {
                if let Some(pos) = g.saved.iter().position(|(i, _)| *i == id) {
                    g.state = g.saved[pos].1.clone();
                    g.saved.truncate(pos);
                }
            })
        }
        // ── Clipping ──
        "GdipSetClipRect" | "GdipSetClipRectI" => {
            let r = if int { RectF::new(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32) } else { RectF::new(a.f(1), a.f(2), a.f(3), a.f(4)) };
            set_clip(ctx, h, Region::Rect(r), true, a.u(5))
        }
        "GdipSetClipRegion" => match region_of(ctx, a.u(1)) {
            Some(r) => set_clip(ctx, h, r, true, a.u(2)),
            None => INVALID_PARAMETER,
        },
        "GdipSetClipPath" => match path_of(ctx, a.u(1)) {
            Some(p) => set_clip(ctx, h, Region::Path(p), true, a.u(2)),
            None => INVALID_PARAMETER,
        },
        "GdipSetClipGraphics" => match graphics_of(ctx, a.u(1)) {
            Some(src) => set_clip(ctx, h, src.clip(), false, a.u(2)),
            None => INVALID_PARAMETER,
        },
        "GdipSetClipHrgn" => {
            let rects = match ctx.shared.borrow().gdi.objects.get(&a.u(1)) {
                Some(crate::win32::gdi::GdiObject::Region(r)) => r.rects.clone(),
                _ => return Some(INVALID_PARAMETER),
            };
            let mut region = Region::Empty;
            for r in rects {
                region = region.combine(region::UNION, Region::Rect(RectF::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32))).unwrap_or(Region::Empty);
            }
            set_clip(ctx, h, region, false, a.u(2))
        }
        "GdipResetClip" => edit_graphics(ctx, h, |g| g.state.clip = Region::Infinite),
        "GdipTranslateClip" | "GdipTranslateClipI" => {
            let (dx, dy) = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
            edit_graphics(ctx, h, |g| {
                let (vx, vy) = g.device().apply_vector((dx, dy));
                g.state.clip.translate(vx, vy);
            })
        }
        "GdipGetClip" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let mut clip = g.state.clip.clone();
            if let Some(back) = g.device().invert() {
                clip.transform(&back);
            }
            edit(ctx, a.u(1), |o| match o {
                Object::Region(r) => {
                    *r = clip;
                    Some(OK)
                }
                _ => None,
            })
        }
        "GdipGetClipBounds" | "GdipGetClipBoundsI" | "GdipGetVisibleClipBounds" | "GdipGetVisibleClipBoundsI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let clip = g.clip();
            let mut b = clip.bounds();
            if name.contains("Visible") {
                let canvas = canvas_bounds(ctx, memory, g.target);
                b = if clip.is_infinite() { canvas } else { b.intersect(&canvas) };
            }
            let world = g.device().invert().map_or(b, |back| region::transformed_bounds(&b, &back));
            write_rect(memory, a.u(1), world, name.ends_with('I'));
            OK
        }
        "GdipIsClipEmpty" | "GdipIsVisibleClipEmpty" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let clip = g.clip();
            let empty = if name == "GdipIsClipEmpty" {
                clip.is_empty()
            } else {
                let canvas = canvas_bounds(ctx, memory, g.target);
                canvas.is_empty() || (!clip.is_infinite() && clip.mask(&IDENTITY, region::rect_bounds(canvas)).is_empty())
            };
            put_bool(memory, a.u(1), empty)
        }
        "GdipIsVisiblePoint" | "GdipIsVisiblePointI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let p = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
            let d = g.device().apply(p);
            let canvas = canvas_bounds(ctx, memory, g.target);
            let inside = d.0 >= canvas.x && d.0 < canvas.right() && d.1 >= canvas.y && d.1 < canvas.bottom() && g.clip().contains(d);
            put_bool(memory, a.u(3), inside)
        }
        "GdipIsVisibleRect" | "GdipIsVisibleRectI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let r = if int { RectF::new(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32) } else { RectF::new(a.f(1), a.f(2), a.f(3), a.f(4)) };
            let d = region::transformed_bounds(&r, &g.device());
            let canvas = canvas_bounds(ctx, memory, g.target);
            let area = d.intersect(&canvas);
            let visible = !area.is_empty() && (g.clip().is_infinite() || !Region::Rect(area).combine(region::INTERSECT, g.clip()).map_or(true, |r| r.is_empty()));
            put_bool(memory, a.u(5), visible)
        }
        "GdipGraphicsClear" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let color = a.u(1);
            if let Some(s) = record_on(ctx, &g, |rec| rec.clear(color)) {
                return Some(s);
            }
            let r = Render::of(&g);
            on_canvas(ctx, memory, r.target, |canvas| {
                let mut mask = Mask::full(canvas.bounds());
                if let Some(clip) = r.clip_mask(mask.bounds()) {
                    mask = mask.clipped(&clip);
                }
                paint_mask(canvas, &mask, &Brush::Solid(color), &IDENTITY, true, (0, 0));
            })
        }
        "GdipGetNearestColor" => OK,
        _ => return None,
    })
}

/// Combine a region (world units, or device units with `world` false)
/// into a graphics' clip.
fn set_clip(ctx: &ApiContext, h: u32, mut region: Region, world: bool, mode: u32) -> u32 {
    let Some(g) = graphics_of(ctx, h) else { return INVALID_PARAMETER };
    if world {
        region.transform(&g.device());
    }
    match g.state.clip.clone().combine(mode, region) {
        Some(clip) => edit_graphics(ctx, h, |g| g.state.clip = clip),
        None => INVALID_PARAMETER,
    }
}

// ── Shapes ───────────────────────────────────────────────────────────────

/// Record a drawing call when the graphics draws into a metafile being
/// recorded: None when it draws pixels.
fn record_on(ctx: &ApiContext, g: &Graphics, change: impl FnOnce(&mut metafile::Recording)) -> Option<u32> {
    let Target::Image(img) = g.target else { return None };
    let mut shared = ctx.shared.borrow_mut();
    let Some(Object::Image(b)) = shared.ext.get_mut::<super::State>().objects.get_mut(&img) else { return None };
    let rec = b.metafile.as_mut()?.recording.as_mut()?;
    change(rec);
    Some(OK)
}

fn stroke(ctx: &ApiContext, memory: &mut dyn GuestMemory, g: u32, pen: u32, path: Path) -> u32 {
    let (Some(g), Some(pen)) = (graphics_of(ctx, g), pen_of(ctx, pen)) else { return INVALID_PARAMETER };
    if let Some(s) = record_on(ctx, &g, |rec| rec.draw(&g, &path, &pen)) {
        return s;
    }
    let r = Render::of(&g);
    on_canvas(ctx, memory, r.target, |canvas| r.draw_path(canvas, &path, &pen))
}

fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, g: u32, brush: u32, path: Path) -> u32 {
    let (Some(g), Some(brush)) = (graphics_of(ctx, g), brush_of(ctx, brush)) else { return INVALID_PARAMETER };
    if let Some(s) = record_on(ctx, &g, |rec| rec.fill(&g, &path, &brush)) {
        return s;
    }
    let r = Render::of(&g);
    on_canvas(ctx, memory, r.target, |canvas| r.fill_path(canvas, &path, &brush, r.smooth, None))
}

fn drawing(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
    let (g, tool) = (a.u(0), a.u(1));
    let mut path = Path::new(false);
    let pen = name.starts_with("GdipDraw");
    match name {
        "GdipDrawLine" | "GdipDrawLineI" => path.add_lines(&[(n(2), n(3)), (n(4), n(5))]),
        "GdipDrawLines" | "GdipDrawLinesI" => {
            if a.u(3) < 2 {
                return Some(INVALID_PARAMETER);
            }
            path.add_lines(&read_points(memory, a.u(2), a.u(3), int));
        }
        "GdipDrawRectangle" | "GdipDrawRectangleI" | "GdipFillRectangle" | "GdipFillRectangleI" => path.add_rectangle(RectF::new(n(2), n(3), n(4), n(5))),
        "GdipDrawRectangles" | "GdipDrawRectanglesI" | "GdipFillRectangles" | "GdipFillRectanglesI" => {
            let p = read_points(memory, a.u(2), a.u(3) * 2, int);
            for r in p.chunks_exact(2) {
                path.add_rectangle(RectF::new(r[0].0, r[0].1, r[1].0, r[1].1));
            }
        }
        "GdipDrawEllipse" | "GdipDrawEllipseI" | "GdipFillEllipse" | "GdipFillEllipseI" => path.add_ellipse(RectF::new(n(2), n(3), n(4), n(5))),
        "GdipDrawArc" | "GdipDrawArcI" => path.add_arc(RectF::new(n(2), n(3), n(4), n(5)), a.f(6), a.f(7)),
        "GdipDrawPie" | "GdipDrawPieI" | "GdipFillPie" | "GdipFillPieI" => path.add_pie(RectF::new(n(2), n(3), n(4), n(5)), a.f(6), a.f(7)),
        "GdipDrawBezier" | "GdipDrawBezierI" => path.add_beziers(&[(n(2), n(3)), (n(4), n(5)), (n(6), n(7)), (n(8), n(9))]),
        "GdipDrawBeziers" | "GdipDrawBeziersI" => path.add_beziers(&read_points(memory, a.u(2), a.u(3), int)),
        "GdipDrawPolygon" | "GdipDrawPolygonI" | "GdipFillPolygon2" | "GdipFillPolygon2I" => path.add_polygon(&read_points(memory, a.u(2), a.u(3), int)),
        "GdipFillPolygon" | "GdipFillPolygonI" => {
            path.winding = a.u(4) == 1;
            path.add_polygon(&read_points(memory, a.u(2), a.u(3), int));
        }
        "GdipDrawCurve" | "GdipDrawCurveI" | "GdipDrawCurve2" | "GdipDrawCurve2I" => {
            let tension = if name.contains("Curve2") { a.f(4) } else { 0.5 };
            path.add_curve(&read_points(memory, a.u(2), a.u(3), int), tension);
        }
        // (g, pen, points, count, offset, segments, tension)
        "GdipDrawCurve3" | "GdipDrawCurve3I" => {
            let points = read_points(memory, a.u(2), a.u(3), int);
            let (offset, segments) = (a.u(4) as usize, a.u(5) as usize);
            if points.len() < 2 || offset + segments >= points.len() + usize::from(segments == 0) {
                return Some(INVALID_PARAMETER);
            }
            let bez = geom::curve_beziers(&points, a.f(6), false);
            path.add_beziers(&bez[offset * 3..(offset + segments) * 3 + 1]);
        }
        "GdipDrawClosedCurve" | "GdipDrawClosedCurveI" | "GdipDrawClosedCurve2" | "GdipDrawClosedCurve2I" | "GdipFillClosedCurve"
        | "GdipFillClosedCurveI" | "GdipFillClosedCurve2" | "GdipFillClosedCurve2I" => {
            let tension = if name.contains("Curve2") { a.f(4) } else { 0.5 };
            if name.starts_with("GdipFillClosedCurve2") {
                path.winding = a.u(5) == 1;
            }
            path.add_closed_curve(&read_points(memory, a.u(2), a.u(3), int), tension);
        }
        "GdipDrawPath" | "GdipFillPath" => match path_of(ctx, a.u(2)) {
            Some(p) => path = p,
            None => return Some(INVALID_PARAMETER),
        },
        "GdipFillRegion" => {
            let (Some(gr), Some(brush), Some(region)) = (graphics_of(ctx, g), brush_of(ctx, tool), region_of(ctx, a.u(2))) else { return Some(INVALID_PARAMETER) };
            if let Some(s) = record_on(ctx, &gr, |rec| rec.fill_region(&gr, &region, &brush)) {
                return Some(s);
            }
            let r = Render::of(&gr);
            return Some(on_canvas(ctx, memory, r.target, |canvas| {
                let mut mask = region.mask(&r.raster, canvas.bounds());
                if let Some(clip) = r.clip_mask(mask.bounds()) {
                    mask = mask.clipped(&clip);
                }
                paint_mask(canvas, &mask, &brush, &r.to_world, r.copy, r.origin);
            }));
        }
        _ => return None,
    }
    Some(if pen { stroke(ctx, memory, g, tool, path) } else { fill(ctx, memory, g, tool, path) })
}

// ── Text ─────────────────────────────────────────────────────────────────

/// A font's em in a graphics' world units.
fn em_world(font: &FontObj, page_factor: f32) -> f32 {
    if font.unit == UNIT_WORLD {
        font.size
    } else {
        font.size * unit_pixels(font.unit) / page_factor.max(1e-6)
    }
}

/// Lay a string out: (graphics, string, length, font, layout rect,
/// format) as DrawString and MeasureString take them.
fn layout_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &Args) -> Result<(Graphics, text::TextFont, text::Layout, Vec<u16>), u32> {
    let g = graphics_of(ctx, a.u(0)).ok_or(INVALID_PARAMETER)?;
    let Some(Object::Font(font)) = get(ctx, a.u(3)) else { return Err(INVALID_PARAMETER) };
    if a.u(1) == 0 || a.u(4) == 0 {
        return Err(INVALID_PARAMETER);
    }
    let units = read_text(memory, a.u(1), a.i(2));
    let rect = read_rect(memory, a.u(4), false);
    let format = format_of(ctx, a.u(5));
    let em = em_world(&font, g.page_factor());
    let shared = ctx.shared.borrow();
    let tf = text::realize(&shared.ttfont, &font.family, font.style, em).ok_or(FONT_FAMILY_NOT_FOUND)?;
    let layout = text::layout(&shared.ttfont, &tf, &units, rect, &format);
    Ok((g, tf, layout, units))
}

fn strings(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    Some(match name {
        // (g, string, length, font, rect, format, brush)
        "GdipDrawString" => {
            let Some(brush) = brush_of(ctx, a.u(6)) else { return Some(INVALID_PARAMETER) };
            let (g, tf, layout, _) = match layout_call(ctx, memory, a) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            let path = text::outline(&tf, &layout);
            if let Some(s) = record_on(ctx, &g, |rec| rec.fill_within(&g, &path, &brush, layout.clip)) {
                return Some(s);
            }
            let r = Render::of(&g);
            on_canvas(ctx, memory, r.target, |canvas| {
                let extra = layout.clip.map(|rc| Region::Rect(rc).mask(&r.raster, canvas.bounds()));
                r.fill_path(canvas, &path, &brush, r.text_smooth, extra.as_ref());
            })
        }
        // (g, string, length, font, rect, format, &box, &fitted, &lines)
        "GdipMeasureString" => {
            let (_, _, layout, _) = match layout_call(ctx, memory, a) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if a.u(6) == 0 {
                return Some(INVALID_PARAMETER);
            }
            write_rect(memory, a.u(6), layout.bounds, false);
            write_u32(memory, a.u(7), layout.fitted as u32);
            write_u32(memory, a.u(8), layout.lines as u32);
            OK
        }
        // (g, string, length, font, rect, format, count, regions)
        "GdipMeasureCharacterRanges" => {
            let format = format_of(ctx, a.u(5));
            let (_, _, layout, _) = match layout_call(ctx, memory, a) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if (a.u(6) as usize) < format.ranges.len() {
                return Some(INVALID_PARAMETER);
            }
            let size = memory.ptr_size();
            for (i, &(first, length)) in format.ranges.iter().enumerate() {
                let handle = memory.read_ptr(a.u(7) + i as u32 * size).unwrap_or(0) as u32;
                let (start, end) = if length < 0 { ((first + length).max(0), first) } else { (first, first + length) };
                let mut region = Region::Empty;
                for u in start.max(0) as usize..(end.max(0) as usize).min(layout.boxes.len()) {
                    if let Some(b) = layout.boxes[u] {
                        region = region.combine(region::UNION, Region::Rect(b)).unwrap_or(Region::Empty);
                    }
                }
                edit(ctx, handle, |o| match o {
                    Object::Region(r) => {
                        *r = region;
                        Some(OK)
                    }
                    _ => None,
                });
            }
            OK
        }
        _ => return None,
    })
}

// ── Brushes ──────────────────────────────────────────────────────────────

fn edit_brush(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Brush) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Brush(b) => change(b).then_some(OK),
        _ => None,
    })
}

/// A brush's transform, to change.
fn brush_transform(b: &mut Brush) -> Option<&mut Matrix> {
    match b {
        Brush::Linear(l) => Some(&mut l.transform),
        Brush::Texture { transform, .. } => Some(transform),
        Brush::PathGradient(g) => Some(&mut g.transform),
        _ => None,
    }
}

fn blend_pairs(memory: &mut dyn GuestMemory, values: u32, positions: u32, count: u32) -> Vec<(f32, f32)> {
    let v = read_floats(memory, values, count);
    let p = read_floats(memory, positions, count);
    p.into_iter().zip(v).collect()
}

fn brushes(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    let new_brush = |memory: &mut dyn GuestMemory, out: u32, b: Brush| {
        let handle = add(ctx, Object::Brush(b));
        write_handle(memory, out, handle)
    };
    Some(match name {
        "GdipCreateSolidFill" => new_brush(memory, a.u(1), Brush::Solid(a.u(0))),
        "GdipDeleteBrush" => status(matches!(remove(ctx, h), Some(Object::Brush(_)))),
        "GdipCloneBrush" => match brush_of(ctx, h) {
            Some(b) => new_brush(memory, a.u(1), b),
            None => INVALID_PARAMETER,
        },
        "GdipGetBrushType" => match brush_of(ctx, h) {
            Some(b) => {
                write_u32(memory, a.u(1), b.kind());
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipGetSolidFillColor" => match brush_of(ctx, h) {
            Some(Brush::Solid(c)) => {
                write_u32(memory, a.u(1), c);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetSolidFillColor" => edit_brush(ctx, h, |b| match b {
            Brush::Solid(c) => {
                *c = a.u(1);
                true
            }
            _ => false,
        }),
        // (style, fore, back, &brush)
        "GdipCreateHatchBrush" => {
            if a.u(0) > 52 {
                return Some(INVALID_PARAMETER);
            }
            new_brush(memory, a.u(3), Brush::Hatch { style: a.u(0), fore: a.u(1), back: a.u(2) })
        }
        "GdipGetHatchStyle" | "GdipGetHatchForegroundColor" | "GdipGetHatchBackgroundColor" => match brush_of(ctx, h) {
            Some(Brush::Hatch { style, fore, back }) => {
                write_u32(
                    memory,
                    a.u(1),
                    match name {
                        "GdipGetHatchStyle" => style,
                        "GdipGetHatchForegroundColor" => fore,
                        _ => back,
                    },
                );
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (point1, point2, colour1, colour2, wrap, &brush)
        "GdipCreateLineBrush" | "GdipCreateLineBrushI" => {
            let p = read_points(memory, a.u(0), 1, int).into_iter().chain(read_points(memory, a.u(1), 1, int)).collect::<Vec<_>>();
            if p.len() < 2 || p[0] == p[1] || a.u(4) == paint::WRAP_CLAMP {
                return Some(if p.len() < 2 || a.u(4) == paint::WRAP_CLAMP { INVALID_PARAMETER } else { OUT_OF_MEMORY });
            }
            let rect = RectF::bounding([p[0], p[1]]);
            let l = Linear { rect, colors: [a.u(2), a.u(3)], to_t: paint::t_between(p[0], p[1]), wrap: a.u(4), transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
            new_brush(memory, a.u(5), Brush::Linear(l))
        }
        // (rect, colour1, colour2, mode, wrap, &brush)
        "GdipCreateLineBrushFromRect" | "GdipCreateLineBrushFromRectI" => {
            let rect = read_rect(memory, a.u(0), int);
            if rect.w == 0.0 || rect.h == 0.0 || a.u(3) > 3 {
                return Some(if a.u(3) > 3 { INVALID_PARAMETER } else { OUT_OF_MEMORY });
            }
            let angle = [0.0, 90.0, 45.0, 135.0][a.u(3) as usize];
            let l = Linear { rect, colors: [a.u(1), a.u(2)], to_t: paint::t_at_angle(rect, angle, true), wrap: a.u(4), transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
            new_brush(memory, a.u(5), Brush::Linear(l))
        }
        // (rect, colour1, colour2, angle, scalable, wrap, &brush)
        "GdipCreateLineBrushFromRectWithAngle" | "GdipCreateLineBrushFromRectWithAngleI" => {
            let rect = read_rect(memory, a.u(0), int);
            if rect.w == 0.0 || rect.h == 0.0 {
                return Some(OUT_OF_MEMORY);
            }
            let l = Linear { rect, colors: [a.u(1), a.u(2)], to_t: paint::t_at_angle(rect, a.f(3), a.u(4) != 0), wrap: a.u(5), transform: IDENTITY, blend: vec![], preset: vec![], gamma: false };
            new_brush(memory, a.u(6), Brush::Linear(l))
        }
        "GdipSetLineColors" => edit_brush(ctx, h, |b| match b {
            Brush::Linear(l) => {
                l.colors = [a.u(1), a.u(2)];
                true
            }
            _ => false,
        }),
        "GdipGetLineColors" | "GdipGetLineRect" | "GdipGetLineRectI" | "GdipGetLineBlendCount" | "GdipGetLinePresetBlendCount"
        | "GdipGetLineWrapMode" | "GdipGetLineGammaCorrection" => match brush_of(ctx, h) {
            Some(Brush::Linear(l)) => {
                let out = a.u(1);
                match name {
                    "GdipGetLineColors" => {
                        let _ = memory.write_bytes(out, &[l.colors[0].to_le_bytes(), l.colors[1].to_le_bytes()].concat());
                    }
                    "GdipGetLineRect" | "GdipGetLineRectI" => write_rect(memory, out, l.rect, int),
                    "GdipGetLineBlendCount" => write_u32(memory, out, l.blend.len().max(1) as u32),
                    "GdipGetLinePresetBlendCount" => write_u32(memory, out, l.preset.len() as u32),
                    "GdipGetLineWrapMode" => write_u32(memory, out, l.wrap),
                    _ => write_u32(memory, out, u32::from(l.gamma)),
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (brush, factors, positions, count)
        "GdipSetLineBlend" | "GdipSetPathGradientBlend" => {
            if a.u(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let pairs = blend_pairs(memory, a.u(1), a.u(2), a.u(3));
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) => {
                    l.blend = pairs;
                    l.preset.clear();
                    true
                }
                Brush::PathGradient(g) => {
                    g.blend = pairs;
                    g.preset.clear();
                    true
                }
                _ => false,
            })
        }
        "GdipGetLineBlend" => match brush_of(ctx, h) {
            Some(Brush::Linear(l)) => {
                let blend = if l.blend.is_empty() { vec![(1.0, 1.0)] } else { l.blend };
                if (a.u(3) as usize) < blend.len() {
                    return Some(INSUFFICIENT_BUFFER);
                }
                for (i, (p, f)) in blend.iter().enumerate() {
                    write_f32(memory, a.u(1) + 4 * i as u32, *f);
                    write_f32(memory, a.u(2) + 4 * i as u32, *p);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (brush, colours, positions, count)
        "GdipSetLinePresetBlend" | "GdipSetPathGradientPresetBlend" => {
            if a.u(3) < 2 {
                return Some(INVALID_PARAMETER);
            }
            let colors = read_u32s(memory, a.u(1), a.u(3));
            let positions = read_floats(memory, a.u(2), a.u(3));
            let preset: Vec<(f32, u32)> = positions.into_iter().zip(colors).collect();
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) => {
                    l.preset = preset;
                    true
                }
                Brush::PathGradient(g) => {
                    g.preset = preset;
                    true
                }
                _ => false,
            })
        }
        "GdipGetLinePresetBlend" => match brush_of(ctx, h) {
            Some(Brush::Linear(l)) => {
                if l.preset.is_empty() || (a.u(3) as usize) < l.preset.len() {
                    return Some(if l.preset.is_empty() { GENERIC_ERROR } else { INSUFFICIENT_BUFFER });
                }
                for (i, (p, c)) in l.preset.iter().enumerate() {
                    write_u32(memory, a.u(1) + 4 * i as u32, *c);
                    write_f32(memory, a.u(2) + 4 * i as u32, *p);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetLineSigmaBlend" | "GdipSetLineLinearBlend" | "GdipSetPathGradientSigmaBlend" | "GdipSetPathGradientLinearBlend" => {
            let (focus, scale) = (a.f(1), a.f(2));
            if !(0.0..=1.0).contains(&focus) || !(0.0..=1.0).contains(&scale) {
                return Some(INVALID_PARAMETER);
            }
            let blend = if name.contains("Sigma") { paint::sigma_blend(focus, scale) } else { paint::linear_blend(focus, scale) };
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) => {
                    l.blend = blend;
                    l.preset.clear();
                    true
                }
                Brush::PathGradient(g) => {
                    g.blend = blend;
                    g.preset.clear();
                    true
                }
                _ => false,
            })
        }
        "GdipSetLineWrapMode" | "GdipSetTextureWrapMode" | "GdipSetPathGradientWrapMode" => {
            let wrap = a.u(1);
            if wrap > paint::WRAP_CLAMP {
                return Some(INVALID_PARAMETER);
            }
            edit_brush(ctx, h, |b| match b {
                Brush::Linear(l) if wrap != paint::WRAP_CLAMP => {
                    l.wrap = wrap;
                    true
                }
                Brush::Texture { wrap: w, .. } => {
                    *w = wrap;
                    true
                }
                Brush::PathGradient(g) => {
                    g.wrap = wrap;
                    true
                }
                Brush::Linear(_) => true,
                _ => false,
            })
        }
        "GdipSetLineGammaCorrection" | "GdipSetPathGradientGammaCorrection" => edit_brush(ctx, h, |b| match b {
            Brush::Linear(l) => {
                l.gamma = a.u(1) != 0;
                true
            }
            Brush::PathGradient(g) => {
                g.gamma = a.u(1) != 0;
                true
            }
            _ => false,
        }),
        "GdipSetLineTransform" | "GdipSetTextureTransform" | "GdipSetPathGradientTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = m).is_some()),
            None => INVALID_PARAMETER,
        },
        "GdipGetLineTransform" | "GdipGetTextureTransform" | "GdipGetPathGradientTransform" => {
            let Some(mut b) = brush_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let Some(m) = brush_transform(&mut b).copied() else { return Some(INVALID_PARAMETER) };
            edit(ctx, a.u(1), |o| match o {
                Object::Matrix(out) => {
                    *out = m;
                    Some(OK)
                }
                _ => None,
            })
        }
        "GdipResetLineTransform" | "GdipResetTextureTransform" | "GdipResetPathGradientTransform" => {
            edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = IDENTITY).is_some())
        }
        "GdipMultiplyLineTransform" | "GdipMultiplyTextureTransform" | "GdipMultiplyPathGradientTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = t.combine(&m, a.u(2) == 1)).is_some()),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateLineTransform" | "GdipScaleLineTransform" | "GdipTranslateTextureTransform" | "GdipScaleTextureTransform"
        | "GdipTranslatePathGradientTransform" | "GdipScalePathGradientTransform" => {
            let op = if name.contains("Translate") { Matrix::translate(a.f(1), a.f(2)) } else { Matrix::scale(a.f(1), a.f(2)) };
            edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = t.combine(&op, a.u(3) == 1)).is_some())
        }
        "GdipRotateLineTransform" | "GdipRotateTextureTransform" | "GdipRotatePathGradientTransform" => {
            let op = Matrix::rotate(a.f(1));
            edit_brush(ctx, h, |b| brush_transform(b).map(|t| *t = t.combine(&op, a.u(2) == 1)).is_some())
        }
        // ── Textures ──
        // (image, wrap, &brush)
        "GdipCreateTexture" => match image(ctx, memory, a.u(0)) {
            Some(mut b) => {
                b.external = None;
                b.lock = None;
                new_brush(memory, a.u(2), Brush::Texture { image: b, wrap: a.u(1), transform: IDENTITY })
            }
            None => INVALID_PARAMETER,
        },
        // (image, wrap or attributes, x, y, w, h, &brush)
        "GdipCreateTexture2" | "GdipCreateTexture2I" | "GdipCreateTextureIA" | "GdipCreateTextureIAI" => {
            let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
            let Some(b) = image(ctx, memory, a.u(0)) else { return Some(INVALID_PARAMETER) };
            let Some(mut part) = crop(&b, RectF::new(n(2), n(3), n(4), n(5)), 0) else { return Some(OUT_OF_MEMORY) };
            let wrap = if name.contains("IA") {
                match get(ctx, a.u(1)) {
                    Some(Object::Attributes(at)) => {
                        for p in &mut part.pixels {
                            *p = at.apply(*p);
                        }
                        at.wrap
                    }
                    _ => paint::WRAP_TILE,
                }
            } else {
                a.u(1)
            };
            new_brush(memory, a.u(6), Brush::Texture { image: part, wrap, transform: IDENTITY })
        }
        "GdipGetTextureImage" => match brush_of(ctx, h) {
            Some(Brush::Texture { image, .. }) => {
                let handle = add(ctx, Object::Image(image));
                write_handle(memory, a.u(1), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetTextureWrapMode" | "GdipGetPathGradientWrapMode" => match brush_of(ctx, h) {
            Some(Brush::Texture { wrap, .. }) => {
                write_u32(memory, a.u(1), wrap);
                OK
            }
            Some(Brush::PathGradient(g)) => {
                write_u32(memory, a.u(1), g.wrap);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // ── Path gradients ──
        // (points, count, wrap, &brush)
        // (points, count, wrap, &brush), or (path, &brush): the centre the
        // mean of the points (a path's own points, a curve's control
        // points and a closed figure's repeated end too, as Windows takes
        // it: an ellipse in (0, 0, 100, 50) has its centre at 700/13, 25);
        // black in the middle of points, white in the middle of a path,
        // which clamps and has each figure's curves for its boundary.
        "GdipCreatePathGradient" | "GdipCreatePathGradientI" | "GdipCreatePathGradientFromPath" => {
            let from_path = name == "GdipCreatePathGradientFromPath";
            let (points, boundary, wrap, out) = if from_path {
                let Some(p) = path_of(ctx, a.u(0)) else { return Some(if a.u(1) == 0 { INVALID_PARAMETER } else { OUT_OF_MEMORY }) };
                let boundary = p.flatten_tagged(0.25);
                (p.points, boundary, paint::WRAP_CLAMP, a.u(1))
            } else {
                (read_points(memory, a.u(0), a.u(1), int), Vec::new(), a.u(2), a.u(3))
            };
            if out == 0 {
                return Some(INVALID_PARAMETER);
            }
            if points.len() < 2 {
                return Some(OUT_OF_MEMORY);
            }
            let center = (points.iter().map(|p| p.0).sum::<f32>() / points.len() as f32, points.iter().map(|p| p.1).sum::<f32>() / points.len() as f32);
            let center_color = if from_path { 0xFFFF_FFFF } else { 0xFF00_0000 };
            let g = PathGradient { points, boundary, center, center_color, surround: vec![0xFFFF_FFFF], wrap, transform: IDENTITY, blend: vec![], preset: vec![], focus: (0.0, 0.0), gamma: false };
            new_brush(memory, out, Brush::PathGradient(g))
        }
        "GdipSetPathGradientCenterColor" => edit_brush(ctx, h, |b| match b {
            Brush::PathGradient(g) => {
                g.center_color = a.u(1);
                true
            }
            _ => false,
        }),
        "GdipSetPathGradientCenterPoint" | "GdipSetPathGradientCenterPointI" => {
            let Some(&p) = read_points(memory, a.u(1), 1, int).first() else { return Some(INVALID_PARAMETER) };
            edit_brush(ctx, h, |b| match b {
                Brush::PathGradient(g) => {
                    g.center = p;
                    true
                }
                _ => false,
            })
        }
        // (brush, colours, &count)
        "GdipSetPathGradientSurroundColorsWithCount" => {
            let count = memory.read_u32(a.u(2)).unwrap_or(0);
            let colors = read_u32s(memory, a.u(1), count);
            edit_brush(ctx, h, |b| match b {
                Brush::PathGradient(g) if count >= 1 && count as usize <= g.points.len() => {
                    g.surround = colors;
                    true
                }
                _ => false,
            })
        }
        "GdipSetPathGradientFocusScales" => edit_brush(ctx, h, |b| match b {
            Brush::PathGradient(g) => {
                g.focus = (a.f(1), a.f(2));
                true
            }
            _ => false,
        }),
        "GdipGetPathGradientCenterColor" | "GdipGetPathGradientCenterPoint" | "GdipGetPathGradientCenterPointI" | "GdipGetPathGradientRect"
        | "GdipGetPathGradientRectI" | "GdipGetPathGradientPointCount" | "GdipGetPathGradientSurroundColorCount"
        | "GdipGetPathGradientSurroundColorsWithCount" | "GdipGetPathGradientFocusScales" | "GdipGetPathGradientGammaCorrection" => {
            match brush_of(ctx, h) {
                Some(Brush::PathGradient(g)) => {
                    let out = a.u(1);
                    match name {
                        "GdipGetPathGradientCenterColor" => write_u32(memory, out, g.center_color),
                        "GdipGetPathGradientCenterPoint" | "GdipGetPathGradientCenterPointI" => write_points(memory, out, &[g.center], int),
                        "GdipGetPathGradientRect" | "GdipGetPathGradientRectI" => write_rect(memory, out, RectF::bounding(g.points.iter().copied()), int),
                        "GdipGetPathGradientPointCount" | "GdipGetPathGradientSurroundColorCount" => write_u32(memory, out, g.points.len() as u32),
                        "GdipGetPathGradientFocusScales" => {
                            write_f32(memory, out, g.focus.0);
                            write_f32(memory, a.u(2), g.focus.1);
                        }
                        "GdipGetPathGradientGammaCorrection" => write_u32(memory, out, u32::from(g.gamma)),
                        _ => {
                            let count = memory.read_u32(a.u(2)).unwrap_or(0) as usize;
                            if count < g.surround.len() {
                                return Some(INSUFFICIENT_BUFFER);
                            }
                            for (i, c) in g.surround.iter().enumerate() {
                                write_u32(memory, out + 4 * i as u32, *c);
                            }
                            write_u32(memory, a.u(2), g.surround.len() as u32);
                        }
                    }
                    OK
                }
                _ => INVALID_PARAMETER,
            }
        }
        _ => return None,
    })
}

// ── Pens ─────────────────────────────────────────────────────────────────

fn edit_pen(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Pen) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Pen(p) => change(p).then_some(OK),
        _ => None,
    })
}

fn pens(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    Some(match name {
        // (colour or brush, width, unit, &pen)
        "GdipCreatePen1" | "GdipCreatePen2" => {
            let brush = if name == "GdipCreatePen1" {
                Brush::Solid(a.u(0))
            } else {
                match brush_of(ctx, a.u(0)) {
                    Some(b) => b,
                    None => return Some(INVALID_PARAMETER),
                }
            };
            let pen = Pen { stroke: Stroke { width: a.f(1), ..Stroke::default() }, brush, unit: a.u(2), transform: IDENTITY };
            let handle = add(ctx, Object::Pen(pen));
            write_handle(memory, a.u(3), handle)
        }
        "GdipClonePen" => match pen_of(ctx, h) {
            Some(p) => {
                let handle = add(ctx, Object::Pen(p));
                write_handle(memory, a.u(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipDeletePen" => status(matches!(remove(ctx, h), Some(Object::Pen(_)))),
        "GdipGetPenColor" | "GdipGetPenWidth" | "GdipGetPenUnit" | "GdipGetPenStartCap" | "GdipGetPenEndCap" | "GdipGetPenDashCap197819"
        | "GdipGetPenLineJoin" | "GdipGetPenMiterLimit" | "GdipGetPenDashStyle" | "GdipGetPenDashOffset" | "GdipGetPenDashCount"
        | "GdipGetPenMode" | "GdipGetPenFillType" | "GdipGetPenCompoundCount" => {
            let Some(p) = pen_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let out = a.u(1);
            let s = &p.stroke;
            match name {
                "GdipGetPenColor" => match p.brush {
                    Brush::Solid(c) => write_u32(memory, out, c),
                    _ => return Some(INVALID_PARAMETER),
                },
                "GdipGetPenWidth" => write_f32(memory, out, s.width),
                "GdipGetPenMiterLimit" => write_f32(memory, out, s.miter_limit),
                "GdipGetPenDashOffset" => write_f32(memory, out, s.dash_offset),
                _ => write_u32(
                    memory,
                    out,
                    match name {
                        "GdipGetPenUnit" => p.unit,
                        "GdipGetPenStartCap" => s.start_cap,
                        "GdipGetPenEndCap" => s.end_cap,
                        "GdipGetPenDashCap197819" => s.dash_cap,
                        "GdipGetPenLineJoin" => s.join,
                        "GdipGetPenDashStyle" => s.dash_style,
                        "GdipGetPenDashCount" => {
                            if s.dash_style == geom::DASH_CUSTOM {
                                s.dashes.len() as u32
                            } else {
                                geom::dash_pattern(s.dash_style).len() as u32
                            }
                        }
                        "GdipGetPenMode" => s.alignment,
                        "GdipGetPenCompoundCount" => s.compound.len() as u32,
                        _ => match p.brush {
                            Brush::Solid(_) => 0,
                            ref b => b.kind(),
                        },
                    },
                ),
            }
            OK
        }
        "GdipSetPenColor" => edit_pen(ctx, h, |p| {
            p.brush = Brush::Solid(a.u(1));
            true
        }),
        "GdipSetPenWidth" => edit_pen(ctx, h, |p| {
            p.stroke.width = a.f(1);
            true
        }),
        "GdipSetPenUnit" => {
            if a.u(1) == UNIT_DISPLAY {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.unit = a.u(1);
                true
            })
        }
        "GdipSetPenStartCap" | "GdipSetPenEndCap" | "GdipSetPenDashCap197819" | "GdipSetPenLineJoin" | "GdipSetPenMode" => {
            let v = a.u(1);
            edit_pen(ctx, h, |p| {
                match name {
                    "GdipSetPenStartCap" => p.stroke.start_cap = v,
                    "GdipSetPenEndCap" => p.stroke.end_cap = v,
                    "GdipSetPenDashCap197819" => p.stroke.dash_cap = v,
                    "GdipSetPenLineJoin" => p.stroke.join = v,
                    _ => p.stroke.alignment = v,
                }
                true
            })
        }
        // (pen, start, end, dash)
        "GdipSetPenLineCap197819" => edit_pen(ctx, h, |p| {
            p.stroke.start_cap = a.u(1);
            p.stroke.end_cap = a.u(2);
            p.stroke.dash_cap = a.u(3);
            true
        }),
        "GdipSetPenMiterLimit" => edit_pen(ctx, h, |p| {
            p.stroke.miter_limit = a.f(1).max(1.0);
            true
        }),
        "GdipSetPenDashStyle" => {
            if a.u(1) > geom::DASH_CUSTOM {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.stroke.dash_style = a.u(1);
                if a.u(1) == geom::DASH_CUSTOM && p.stroke.dashes.is_empty() {
                    p.stroke.dashes = vec![1.0, 1.0];
                }
                true
            })
        }
        "GdipSetPenDashOffset" => edit_pen(ctx, h, |p| {
            p.stroke.dash_offset = a.f(1);
            true
        }),
        // (pen, dashes, count)
        "GdipSetPenDashArray" => {
            let dashes = read_floats(memory, a.u(1), a.u(2));
            if dashes.is_empty() || dashes.iter().any(|&d| !(d > 0.0)) {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.stroke.dashes = dashes;
                p.stroke.dash_style = geom::DASH_CUSTOM;
                true
            })
        }
        "GdipGetPenDashArray" | "GdipGetPenCompoundArray" => {
            let Some(p) = pen_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let values: Vec<f32> = if name == "GdipGetPenCompoundArray" {
                p.stroke.compound
            } else if p.stroke.dash_style == geom::DASH_CUSTOM {
                p.stroke.dashes
            } else {
                geom::dash_pattern(p.stroke.dash_style).to_vec()
            };
            if (a.u(2) as usize) < values.len() {
                return Some(INVALID_PARAMETER);
            }
            for (i, v) in values.iter().enumerate() {
                write_f32(memory, a.u(1) + 4 * i as u32, *v);
            }
            OK
        }
        // (pen, positions, count): pairs of positions across the pen, from 0
        // to 1 and rising, each pair a band.
        "GdipSetPenCompoundArray" => {
            let values = read_floats(memory, a.u(1), a.u(2));
            let rising = values.windows(2).all(|w| w[0] <= w[1]);
            if values.len() < 2 || values.len() % 2 != 0 || !rising || values.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return Some(INVALID_PARAMETER);
            }
            edit_pen(ctx, h, |p| {
                p.stroke.compound = values;
                true
            })
        }
        "GdipSetPenBrushFill" => match brush_of(ctx, a.u(1)) {
            Some(b) => edit_pen(ctx, h, |p| {
                p.brush = b;
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipGetPenBrushFill" => match pen_of(ctx, h) {
            Some(p) => {
                let handle = add(ctx, Object::Brush(p.brush));
                write_handle(memory, a.u(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipSetPenTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_pen(ctx, h, |p| {
                p.transform = m;
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipGetPenTransform" => match pen_of(ctx, h) {
            Some(p) => edit(ctx, a.u(1), |o| match o {
                Object::Matrix(m) => {
                    *m = p.transform;
                    Some(OK)
                }
                _ => None,
            }),
            None => INVALID_PARAMETER,
        },
        "GdipResetPenTransform" => edit_pen(ctx, h, |p| {
            p.transform = IDENTITY;
            true
        }),
        "GdipMultiplyPenTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_pen(ctx, h, |p| {
                p.transform = p.transform.combine(&m, a.u(2) == 1);
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipTranslatePenTransform" | "GdipScalePenTransform" | "GdipRotatePenTransform" => {
            let (op, order) = match name {
                "GdipTranslatePenTransform" => (Matrix::translate(a.f(1), a.f(2)), a.u(3)),
                "GdipScalePenTransform" => (Matrix::scale(a.f(1), a.f(2)), a.u(3)),
                _ => (Matrix::rotate(a.f(1)), a.u(2)),
            };
            edit_pen(ctx, h, |p| {
                p.transform = p.transform.combine(&op, order == 1);
                true
            })
        }
        // (pen, custom cap): the cap copied; the end becomes LineCapCustom.
        "GdipSetPenCustomStartCap" | "GdipSetPenCustomEndCap" => {
            let Some(Object::LineCap(cap)) = get(ctx, a.u(1)) else { return Some(INVALID_PARAMETER) };
            let start = name == "GdipSetPenCustomStartCap";
            edit_pen(ctx, h, |p| {
                if start {
                    p.stroke.start_cap = geom::CAP_CUSTOM;
                    p.stroke.custom_start = Some(cap);
                } else {
                    p.stroke.end_cap = geom::CAP_CUSTOM;
                    p.stroke.custom_end = Some(cap);
                }
                true
            })
        }
        // (pen, &cap): a copy of it, or NULL when the pen has none.
        "GdipGetPenCustomStartCap" | "GdipGetPenCustomEndCap" => {
            let Some(p) = pen_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            if a.u(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let cap = if name == "GdipGetPenCustomStartCap" { p.stroke.custom_start } else { p.stroke.custom_end };
            let handle = cap.map_or(0, |c| add(ctx, Object::LineCap(c)));
            let _ = memory.write_ptr(a.u(1), u64::from(handle));
            OK
        }
        _ => return None,
    })
}

// ── Custom line caps ─────────────────────────────────────────────────────

fn edit_cap(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut geom::CustomCap) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::LineCap(c) => change(c).then_some(OK),
        _ => None,
    })
}

fn line_caps(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    let new_cap = |memory: &mut dyn GuestMemory, out: u32, c: geom::CustomCap| {
        if out == 0 {
            return INVALID_PARAMETER;
        }
        let handle = add(ctx, Object::LineCap(c));
        write_handle(memory, out, handle)
    };
    let cap = || match get(ctx, h) {
        Some(Object::LineCap(c)) => Some(c),
        _ => None,
    };
    // Base caps and a stroke's caps are the plain ones.
    let plain = |c: u32| c <= geom::CAP_TRIANGLE;
    Some(match name {
        // (fill path, stroke path, base cap, base inset, &cap)
        "GdipCreateCustomLineCap" => {
            let fill = path_of(ctx, a.u(0));
            let stroke = path_of(ctx, a.u(1));
            if fill.is_none() && stroke.is_none() {
                return Some(INVALID_PARAMETER);
            }
            new_cap(memory, a.u(4), geom::CustomCap::new(fill, stroke, a.u(2), a.f(3)))
        }
        // (height, width, filled, &cap)
        "GdipCreateAdjustableArrowCap" => new_cap(memory, a.u(3), geom::CustomCap::arrow(a.f(0), a.f(1), a.u(2) != 0)),
        "GdipDeleteCustomLineCap" => status(matches!(remove(ctx, h), Some(Object::LineCap(_)))),
        "GdipCloneCustomLineCap" => match cap() {
            Some(c) => new_cap(memory, a.u(1), c),
            None => INVALID_PARAMETER,
        },
        "GdipGetCustomLineCapType" | "GdipGetCustomLineCapBaseCap" | "GdipGetCustomLineCapStrokeJoin" | "GdipGetCustomLineCapBaseInset"
        | "GdipGetCustomLineCapWidthScale" | "GdipGetCustomLineCapStrokeCaps" | "GdipGetAdjustableArrowCapHeight"
        | "GdipGetAdjustableArrowCapWidth" | "GdipGetAdjustableArrowCapMiddleInset" | "GdipGetAdjustableArrowCapFillState" => {
            let Some(c) = cap() else { return Some(INVALID_PARAMETER) };
            let out = a.u(1);
            if out == 0 {
                return Some(INVALID_PARAMETER);
            }
            if name.starts_with("GdipGetAdjustableArrowCap") {
                let Some(arrow) = c.arrow else { return Some(INVALID_PARAMETER) };
                match name {
                    "GdipGetAdjustableArrowCapHeight" => write_f32(memory, out, arrow.height),
                    "GdipGetAdjustableArrowCapWidth" => write_f32(memory, out, arrow.width),
                    "GdipGetAdjustableArrowCapMiddleInset" => write_f32(memory, out, arrow.middle_inset),
                    _ => write_u32(memory, out, u32::from(arrow.filled)),
                }
                return Some(OK);
            }
            match name {
                "GdipGetCustomLineCapType" => write_u32(memory, out, c.kind()),
                "GdipGetCustomLineCapBaseCap" => write_u32(memory, out, c.base_cap),
                "GdipGetCustomLineCapStrokeJoin" => write_u32(memory, out, c.stroke_join),
                "GdipGetCustomLineCapBaseInset" => write_f32(memory, out, c.base_inset),
                "GdipGetCustomLineCapWidthScale" => write_f32(memory, out, c.width_scale),
                _ => {
                    write_u32(memory, out, c.stroke_start);
                    write_u32(memory, a.u(2), c.stroke_end);
                }
            }
            OK
        }
        "GdipSetCustomLineCapStrokeCaps" => {
            let (start, end) = (a.u(1), a.u(2));
            if !plain(start) || !plain(end) {
                return Some(INVALID_PARAMETER);
            }
            edit_cap(ctx, h, |c| {
                c.stroke_start = start;
                c.stroke_end = end;
                true
            })
        }
        "GdipSetCustomLineCapBaseCap" => {
            if !plain(a.u(1)) {
                return Some(INVALID_PARAMETER);
            }
            edit_cap(ctx, h, |c| {
                c.base_cap = a.u(1);
                true
            })
        }
        "GdipSetCustomLineCapStrokeJoin" => edit_cap(ctx, h, |c| {
            c.stroke_join = a.u(1);
            true
        }),
        "GdipSetCustomLineCapBaseInset" => edit_cap(ctx, h, |c| {
            c.base_inset = a.f(1);
            true
        }),
        "GdipSetCustomLineCapWidthScale" => edit_cap(ctx, h, |c| {
            c.width_scale = a.f(1);
            true
        }),
        // An arrow's settings make its shape and base inset again.
        "GdipSetAdjustableArrowCapHeight" | "GdipSetAdjustableArrowCapWidth" | "GdipSetAdjustableArrowCapMiddleInset"
        | "GdipSetAdjustableArrowCapFillState" => edit_cap(ctx, h, |c| {
            let Some(arrow) = c.arrow.as_mut() else { return false };
            match name {
                "GdipSetAdjustableArrowCapHeight" => arrow.height = a.f(1),
                "GdipSetAdjustableArrowCapWidth" => arrow.width = a.f(1),
                "GdipSetAdjustableArrowCapMiddleInset" => arrow.middle_inset = a.f(1),
                _ => arrow.filled = a.u(1) != 0,
            }
            c.update_arrow();
            true
        }),
        _ => return None,
    })
}

// ── Paths ────────────────────────────────────────────────────────────────

fn edit_path(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Path)) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Path(p) => {
            change(p);
            Some(OK)
        }
        _ => None,
    })
}

fn paths(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
    let h = a.u(0);
    Some(match name {
        "GdipCreatePath" => {
            let handle = add(ctx, Object::Path(Path::new(a.u(0) == 1)));
            write_handle(memory, a.u(1), handle)
        }
        // (points, types, count, fill mode, &path)
        "GdipCreatePath2" | "GdipCreatePath2I" => {
            let count = a.u(2);
            let points = read_points(memory, a.u(0), count, int);
            let types = memory.read_bytes(a.u(1), count as usize).unwrap_or_default();
            if points.len() != types.len() {
                return Some(INVALID_PARAMETER);
            }
            let mut path = Path::new(a.u(3) == 1);
            path.points = points;
            path.types = types;
            path.new_figure = path.types.last().is_none_or(|t| t & CLOSE != 0);
            let handle = add(ctx, Object::Path(path));
            write_handle(memory, a.u(4), handle)
        }
        "GdipClonePath" => match path_of(ctx, h) {
            Some(p) => {
                let handle = add(ctx, Object::Path(p));
                write_handle(memory, a.u(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipDeletePath" => status(matches!(remove(ctx, h), Some(Object::Path(_)))),
        "GdipResetPath" => edit_path(ctx, h, |p| *p = Path::new(p.winding)),
        "GdipGetPointCount" | "GdipGetPathFillMode" => match path_of(ctx, h) {
            Some(p) => {
                write_u32(memory, a.u(1), if name == "GdipGetPointCount" { p.points.len() as u32 } else { u32::from(p.winding) });
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipSetPathFillMode" => edit_path(ctx, h, |p| p.winding = a.u(1) == 1),
        "GdipGetPathTypes" | "GdipGetPathPoints" | "GdipGetPathPointsI" => match path_of(ctx, h) {
            Some(p) => {
                if (a.u(2) as usize) < p.points.len() || a.u(1) == 0 {
                    return Some(INSUFFICIENT_BUFFER);
                }
                if name == "GdipGetPathTypes" {
                    let _ = memory.write_bytes(a.u(1), &p.types);
                } else {
                    write_points(memory, a.u(1), &p.points, int);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (path, PathData*): Count, Points*, Types*.
        "GdipGetPathData" => match path_of(ctx, h) {
            Some(p) => {
                let size = memory.ptr_size();
                let points = memory.read_ptr(a.u(1) + size).unwrap_or(0) as u32;
                let types = memory.read_ptr(a.u(1) + 2 * size).unwrap_or(0) as u32;
                write_u32(memory, a.u(1), p.points.len() as u32);
                if points != 0 && types != 0 {
                    write_points(memory, points, &p.points, false);
                    let _ = memory.write_bytes(types, &p.types);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipStartPathFigure" => edit_path(ctx, h, Path::start_figure),
        "GdipClosePathFigure" => edit_path(ctx, h, Path::close_figure),
        "GdipClosePathFigures" => edit_path(ctx, h, Path::close_all),
        "GdipSetPathMarker" => edit_path(ctx, h, |p| {
            if let Some(t) = p.types.last_mut() {
                *t |= geom::MARKER;
            }
        }),
        "GdipClearPathMarkers" => edit_path(ctx, h, |p| p.types.iter_mut().for_each(|t| *t &= !geom::MARKER)),
        "GdipReversePath" => edit_path(ctx, h, Path::reverse),
        "GdipGetPathLastPoint" => match path_of(ctx, h).and_then(|p| p.points.last().copied()) {
            Some(pt) => {
                write_points(memory, a.u(1), &[pt], false);
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipAddPathLine" | "GdipAddPathLineI" => edit_path(ctx, h, |p| p.add_lines(&[(n(1), n(2)), (n(3), n(4))])),
        "GdipAddPathLine2" | "GdipAddPathLine2I" | "GdipAddPathBeziers" | "GdipAddPathBeziersI" | "GdipAddPathPolygon"
        | "GdipAddPathPolygonI" | "GdipAddPathCurve" | "GdipAddPathCurveI" | "GdipAddPathClosedCurve" | "GdipAddPathClosedCurveI"
        | "GdipAddPathCurve2" | "GdipAddPathCurve2I" | "GdipAddPathClosedCurve2" | "GdipAddPathClosedCurve2I" => {
            let points = read_points(memory, a.u(1), a.u(2), int);
            if points.is_empty() {
                return Some(INVALID_PARAMETER);
            }
            let tension = if name.contains("Curve2") { a.f(3) } else { 0.5 };
            edit_path(ctx, h, |p| {
                if name.contains("Line2") {
                    p.add_lines(&points)
                } else if name.contains("Beziers") {
                    p.add_beziers(&points)
                } else if name.contains("Polygon") {
                    p.add_polygon(&points)
                } else if name.contains("ClosedCurve") {
                    p.add_closed_curve(&points, tension)
                } else {
                    p.add_curve(&points, tension)
                }
            })
        }
        // (path, points, count, offset, segments, tension)
        "GdipAddPathCurve3" | "GdipAddPathCurve3I" => {
            let points = read_points(memory, a.u(1), a.u(2), int);
            let (offset, segments) = (a.u(3) as usize, a.u(4) as usize);
            if points.len() < 2 || segments == 0 || offset + segments >= points.len() {
                return Some(INVALID_PARAMETER);
            }
            let bez = geom::curve_beziers(&points, a.f(5), false);
            edit_path(ctx, h, |p| p.add_beziers(&bez[offset * 3..(offset + segments) * 3 + 1]))
        }
        "GdipAddPathRectangle" | "GdipAddPathRectangleI" => edit_path(ctx, h, |p| p.add_rectangle(RectF::new(n(1), n(2), n(3), n(4)))),
        "GdipAddPathRectangles" | "GdipAddPathRectanglesI" => {
            let p = read_points(memory, a.u(1), a.u(2) * 2, int);
            edit_path(ctx, h, |path| {
                for r in p.chunks_exact(2) {
                    path.add_rectangle(RectF::new(r[0].0, r[0].1, r[1].0, r[1].1));
                }
            })
        }
        "GdipAddPathEllipse" | "GdipAddPathEllipseI" => edit_path(ctx, h, |p| p.add_ellipse(RectF::new(n(1), n(2), n(3), n(4)))),
        "GdipAddPathArc" | "GdipAddPathArcI" => edit_path(ctx, h, |p| p.add_arc(RectF::new(n(1), n(2), n(3), n(4)), a.f(5), a.f(6))),
        "GdipAddPathPie" | "GdipAddPathPieI" => edit_path(ctx, h, |p| p.add_pie(RectF::new(n(1), n(2), n(3), n(4)), a.f(5), a.f(6))),
        "GdipAddPathBezier" | "GdipAddPathBezierI" => edit_path(ctx, h, |p| p.add_beziers(&[(n(1), n(2)), (n(3), n(4)), (n(5), n(6)), (n(7), n(8))])),
        "GdipAddPathPath" => match path_of(ctx, a.u(1)) {
            Some(other) => edit_path(ctx, h, |p| p.add_path(&other, a.u(2) != 0)),
            None => INVALID_PARAMETER,
        },
        // (path, string, length, family, style, em size, rect, format)
        "GdipAddPathString" | "GdipAddPathStringI" => {
            let Some(Object::Family(family)) = get(ctx, a.u(3)) else { return Some(INVALID_PARAMETER) };
            let units = read_text(memory, a.u(1), a.i(2));
            let rect = read_rect(memory, a.u(6), int);
            let format = format_of(ctx, a.u(7));
            let outline = {
                let shared = ctx.shared.borrow();
                let Some(tf) = text::realize(&shared.ttfont, &family, a.u(4), a.f(5)) else { return Some(FONT_FAMILY_NOT_FOUND) };
                let layout = text::layout(&shared.ttfont, &tf, &units, rect, &format);
                text::outline(&tf, &layout)
            };
            edit_path(ctx, h, |p| {
                p.new_figure = true;
                p.add_path(&outline, false);
            })
        }
        // (path, matrix, flatness)
        "GdipFlattenPath" => {
            let m = matrix_of(ctx, a.u(1)).unwrap_or(IDENTITY);
            let tolerance = if a.f(2) > 0.0 { a.f(2) } else { 0.25 };
            edit_path(ctx, h, |p| *p = p.flattened(&m, tolerance))
        }
        // (path, pen, matrix, flatness)
        "GdipWidenPath" => {
            let Some(pen) = pen_of(ctx, a.u(1)) else { return Some(INVALID_PARAMETER) };
            let m = matrix_of(ctx, a.u(2)).unwrap_or(IDENTITY);
            let tolerance = if a.f(3) > 0.0 { a.f(3) } else { 0.25 };
            edit_path(ctx, h, |p| {
                let figures = p.flatten(&m, tolerance);
                let polys = geom::widen(&figures, &pen.stroke);
                let mut out = Path::new(true);
                for poly in polys {
                    out.add_polygon(&poly);
                }
                *p = out;
            })
        }
        "GdipTransformPath" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_path(ctx, h, |p| p.transform(&m)),
            None => edit_path(ctx, h, |_| {}),
        },
        // (path, bounds, matrix, pen)
        "GdipGetPathWorldBounds" | "GdipGetPathWorldBoundsI" => match path_of(ctx, h) {
            Some(p) => {
                let m = matrix_of(ctx, a.u(2)).unwrap_or(IDENTITY);
                // Of the points, the Béziers' control points too, as GDI+ gives
                // them (GraphicsPath.GetBounds is known to be loose for curves).
                let mut b = RectF::bounding(p.points.iter().map(|&q| m.apply(q)));
                if let Some(pen) = pen_of(ctx, a.u(3)) {
                    let half = pen.stroke.width * m.scale_factor() / 2.0;
                    b = RectF::new(b.x - half, b.y - half, b.w + 2.0 * half, b.h + 2.0 * half);
                }
                write_rect(memory, a.u(1), b, int);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (path, x, y, graphics, &result)
        "GdipIsVisiblePathPoint" | "GdipIsVisiblePathPointI" => match path_of(ctx, h) {
            Some(p) => {
                let polys: Vec<Vec<Pt>> = p.flatten(&IDENTITY, 0.25).into_iter().map(|(p, _)| p).collect();
                put_bool(memory, a.u(4), geom::polygons_contain(&polys, p.winding, (n(1), n(2))))
            }
            None => INVALID_PARAMETER,
        },
        // (path, x, y, pen, graphics, &result)
        "GdipIsOutlineVisiblePathPoint" | "GdipIsOutlineVisiblePathPointI" => match (path_of(ctx, h), pen_of(ctx, a.u(3))) {
            (Some(p), Some(pen)) => {
                let polys = geom::widen(&p.flatten(&IDENTITY, 0.25), &Stroke { width: pen.stroke.width.max(1.0), ..pen.stroke });
                put_bool(memory, a.u(5), geom::polygons_contain(&polys, true, (n(1), n(2))))
            }
            _ => INVALID_PARAMETER,
        },
        _ => return None,
    })
}

// ── Regions ──────────────────────────────────────────────────────────────

fn edit_region(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Region) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Region(r) => change(r).then_some(OK),
        _ => None,
    })
}

fn regions(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    let new_region = |memory: &mut dyn GuestMemory, out: u32, r: Region| {
        let handle = add(ctx, Object::Region(r));
        write_handle(memory, out, handle)
    };
    let combine = |r: &mut Region, mode: u32, other: Region| match r.clone().combine(mode, other) {
        Some(c) => {
            *r = c;
            true
        }
        None => false,
    };
    Some(match name {
        "GdipCreateRegion" => new_region(memory, a.u(0), Region::Infinite),
        "GdipCreateRegionRect" | "GdipCreateRegionRectI" => {
            let r = read_rect(memory, a.u(0), int);
            new_region(memory, a.u(1), Region::Rect(r))
        }
        "GdipCreateRegionPath" => match path_of(ctx, a.u(0)) {
            Some(p) => new_region(memory, a.u(1), Region::Path(p)),
            None => INVALID_PARAMETER,
        },
        "GdipCreateRegionHrgn" => {
            let rects = match ctx.shared.borrow().gdi.objects.get(&a.u(0)) {
                Some(crate::win32::gdi::GdiObject::Region(r)) => r.rects.clone(),
                _ => return Some(INVALID_PARAMETER),
            };
            let mut region = Region::Empty;
            for r in rects {
                region = region.combine(region::UNION, Region::Rect(RectF::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32))).unwrap_or(Region::Empty);
            }
            new_region(memory, a.u(1), region)
        }
        "GdipCloneRegion" => match region_of(ctx, h) {
            Some(r) => new_region(memory, a.u(1), r),
            None => INVALID_PARAMETER,
        },
        "GdipDeleteRegion" => status(matches!(remove(ctx, h), Some(Object::Region(_)))),
        "GdipSetInfinite" => edit_region(ctx, h, |r| {
            *r = Region::Infinite;
            true
        }),
        "GdipSetEmpty" => edit_region(ctx, h, |r| {
            *r = Region::Empty;
            true
        }),
        "GdipCombineRegionRect" | "GdipCombineRegionRectI" => {
            let rect = read_rect(memory, a.u(1), int);
            edit_region(ctx, h, |r| combine(r, a.u(2), Region::Rect(rect)))
        }
        "GdipCombineRegionPath" => match path_of(ctx, a.u(1)) {
            Some(p) => edit_region(ctx, h, |r| combine(r, a.u(2), Region::Path(p))),
            None => INVALID_PARAMETER,
        },
        "GdipCombineRegionRegion" => match region_of(ctx, a.u(1)) {
            Some(other) => edit_region(ctx, h, |r| combine(r, a.u(2), other)),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateRegion" | "GdipTranslateRegionI" => {
            let (dx, dy) = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
            edit_region(ctx, h, |r| {
                r.translate(dx, dy);
                true
            })
        }
        "GdipTransformRegion" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_region(ctx, h, |r| {
                r.transform(&m);
                true
            }),
            None => INVALID_PARAMETER,
        },
        // (region, graphics, &rect)
        "GdipGetRegionBounds" | "GdipGetRegionBoundsI" => match region_of(ctx, h) {
            Some(r) => {
                write_rect(memory, a.u(2), r.bounds(), int);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (region, graphics, &HRGN)
        "GdipGetRegionHRgn" => match region_of(ctx, h) {
            Some(r) => {
                if r.is_infinite() {
                    let _ = memory.write_ptr(a.u(2), 0);
                    return Some(OK);
                }
                let m = graphics_of(ctx, a.u(1)).map_or(IDENTITY, |g| g.device());
                let rects = r.scans(&m).into_iter().map(|(l, t, rr, b)| gfx::Rect::new(l, t, rr, b)).collect();
                let handle = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Region(gfx::Region { rects }));
                let _ = memory.write_ptr(a.u(2), handle as u64);
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipIsEmptyRegion" | "GdipIsInfiniteRegion" => match region_of(ctx, h) {
            Some(r) => put_bool(memory, a.u(2), if name == "GdipIsEmptyRegion" { r.is_empty() } else { r.is_infinite() }),
            None => INVALID_PARAMETER,
        },
        // (region, other, graphics, &result)
        "GdipIsEqualRegion" => match (region_of(ctx, h), region_of(ctx, a.u(1))) {
            (Some(x), Some(y)) => {
                let equal = if x.is_infinite() || y.is_infinite() {
                    x.is_infinite() && y.is_infinite()
                } else {
                    // Compared as masks of at most EQUAL_REGION_AREA
                    // pixels: big regions are scaled down (their bounds
                    // were up to 8 Mi pixels a side, 64 TiB of mask, #352).
                    let (m, bounds) = region::sampled(x.bounds().union(&y.bounds()), EQUAL_REGION_AREA);
                    let (mx, my) = (x.mask(&m, bounds), y.mask(&m, bounds));
                    mx.combine(&my, bounds, |p, q| u8::from((p >= 128) != (q >= 128))).cov.iter().all(|&c| c == 0)
                };
                put_bool(memory, a.u(3), equal)
            }
            _ => INVALID_PARAMETER,
        },
        // (region, x, y, graphics, &result)
        "GdipIsVisibleRegionPoint" | "GdipIsVisibleRegionPointI" => match region_of(ctx, h) {
            Some(r) => {
                let p = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
                put_bool(memory, a.u(4), r.contains(p))
            }
            None => INVALID_PARAMETER,
        },
        // (region, x, y, w, h, graphics, &result)
        "GdipIsVisibleRegionRect" | "GdipIsVisibleRegionRectI" => match region_of(ctx, h) {
            Some(r) => {
                let rect = if int { RectF::new(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32) } else { RectF::new(a.f(1), a.f(2), a.f(3), a.f(4)) };
                let hit = r.combine(region::INTERSECT, Region::Rect(rect)).is_some_and(|x| !x.is_empty());
                put_bool(memory, a.u(6), hit)
            }
            None => INVALID_PARAMETER,
        },
        // (region, &count, matrix)
        "GdipGetRegionScansCount" => match region_of(ctx, h) {
            Some(r) => {
                let m = matrix_of(ctx, a.u(2)).unwrap_or(IDENTITY);
                write_u32(memory, a.u(1), r.scans(&m).len() as u32);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (region, rects, &count, matrix)
        "GdipGetRegionScans" | "GdipGetRegionScansI" => match region_of(ctx, h) {
            Some(r) => {
                let m = matrix_of(ctx, a.u(3)).unwrap_or(IDENTITY);
                let scans = r.scans(&m);
                for (i, &(l, t, rr, b)) in scans.iter().enumerate() {
                    write_rect(memory, a.u(1) + 16 * i as u32, RectF::new(l as f32, t as f32, (rr - l) as f32, (b - t) as f32), int);
                }
                write_u32(memory, a.u(2), scans.len() as u32);
                OK
            }
            None => INVALID_PARAMETER,
        },
        _ => return None,
    })
}

// ── Matrices ─────────────────────────────────────────────────────────────

fn edit_matrix(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Matrix) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Matrix(m) => change(m).then_some(OK),
        _ => None,
    })
}

fn matrices(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    let new_matrix = |memory: &mut dyn GuestMemory, out: u32, m: Matrix| {
        let handle = add(ctx, Object::Matrix(m));
        write_handle(memory, out, handle)
    };
    Some(match name {
        "GdipCreateMatrix" => new_matrix(memory, a.u(0), IDENTITY),
        "GdipCreateMatrix2" => new_matrix(memory, a.u(6), Matrix([a.f(0), a.f(1), a.f(2), a.f(3), a.f(4), a.f(5)])),
        // (rect, points[3], &matrix): the rectangle onto the parallelogram.
        "GdipCreateMatrix3" | "GdipCreateMatrix3I" => {
            let r = read_rect(memory, a.u(0), int);
            let p = read_points(memory, a.u(1), 3, int);
            if r.w == 0.0 || r.h == 0.0 || p.len() < 3 {
                return Some(INVALID_PARAMETER);
            }
            let (m11, m12) = ((p[1].0 - p[0].0) / r.w, (p[1].1 - p[0].1) / r.w);
            let (m21, m22) = ((p[2].0 - p[0].0) / r.h, (p[2].1 - p[0].1) / r.h);
            let m = Matrix([m11, m12, m21, m22, p[0].0 - r.x * m11 - r.y * m21, p[0].1 - r.x * m12 - r.y * m22]);
            new_matrix(memory, a.u(2), m)
        }
        "GdipCloneMatrix" => match matrix_of(ctx, h) {
            Some(m) => new_matrix(memory, a.u(1), m),
            None => INVALID_PARAMETER,
        },
        "GdipDeleteMatrix" => status(matches!(remove(ctx, h), Some(Object::Matrix(_)))),
        "GdipSetMatrixElements" => edit_matrix(ctx, h, |m| {
            *m = Matrix([a.f(1), a.f(2), a.f(3), a.f(4), a.f(5), a.f(6)]);
            true
        }),
        "GdipGetMatrixElements" => match matrix_of(ctx, h) {
            Some(m) => {
                for (i, v) in m.0.iter().enumerate() {
                    write_f32(memory, a.u(1) + 4 * i as u32, *v);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipMultiplyMatrix" => match matrix_of(ctx, a.u(1)) {
            Some(other) => edit_matrix(ctx, h, |m| {
                *m = m.combine(&other, a.u(2) == 1);
                true
            }),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateMatrix" | "GdipScaleMatrix" | "GdipShearMatrix" => {
            let op = match name {
                "GdipTranslateMatrix" => Matrix::translate(a.f(1), a.f(2)),
                "GdipScaleMatrix" => Matrix::scale(a.f(1), a.f(2)),
                _ => Matrix::shear(a.f(1), a.f(2)),
            };
            edit_matrix(ctx, h, |m| {
                *m = m.combine(&op, a.u(3) == 1);
                true
            })
        }
        "GdipRotateMatrix" => edit_matrix(ctx, h, |m| {
            *m = m.combine(&Matrix::rotate(a.f(1)), a.u(2) == 1);
            true
        }),
        "GdipInvertMatrix" => edit_matrix(ctx, h, |m| match m.invert() {
            Some(inv) => {
                *m = inv;
                true
            }
            None => false,
        }),
        "GdipTransformMatrixPoints" | "GdipTransformMatrixPointsI" | "GdipVectorTransformMatrixPoints" | "GdipVectorTransformMatrixPointsI" => {
            let Some(m) = matrix_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let vector = name.contains("Vector");
            let points: Vec<Pt> = read_points(memory, a.u(1), a.u(2), int).into_iter().map(|p| if vector { m.apply_vector(p) } else { m.apply(p) }).collect();
            write_points(memory, a.u(1), &points, int);
            OK
        }
        "GdipIsMatrixIdentity" | "GdipIsMatrixInvertible" => match matrix_of(ctx, h) {
            Some(m) => put_bool(memory, a.u(1), if name == "GdipIsMatrixIdentity" { m.is_identity() } else { m.invert().is_some() }),
            None => INVALID_PARAMETER,
        },
        "GdipIsMatrixEqual" => match (matrix_of(ctx, h), matrix_of(ctx, a.u(1))) {
            (Some(x), Some(y)) => put_bool(memory, a.u(2), x == y),
            _ => INVALID_PARAMETER,
        },
        _ => return None,
    })
}

// ── Fonts ────────────────────────────────────────────────────────────────

/// Design units of the faces: em, ascent, descent (Segoe UI's).
pub const EM: u16 = 2048;
pub const ASCENT: u16 = 2210;
pub const DESCENT: u16 = 514;

/// A family's design units as GDI+ gives them: em, cell ascent, cell
/// descent (the OS/2 Windows metrics) and line spacing of the font that
/// stands for it (Calibri: Carlito's), else Segoe UI's.
pub fn design_units(family: &str) -> (u16, u16, u16, u16) {
    let db = fonts::db();
    db.family_index(family)
        .and_then(|f| db.best_match(f, 400, 5, 0))
        .filter(|&i| db.faces[i].units_per_em > 0 && db.faces[i].win_ascent > 0)
        .map(|i| {
            let face = &db.faces[i];
            let spacing = text::design_metrics(&db.face_data(i)).3 as u16;
            let cell = face.win_ascent.saturating_add(face.win_descent);
            (face.units_per_em, face.win_ascent, face.win_descent, spacing.max(cell))
        })
        .unwrap_or((EM, ASCENT, DESCENT, ASCENT + DESCENT))
}

/// A font's size in pixels.
fn pixels(size: f32, unit: u32) -> f32 {
    size * unit_pixels(unit)
}

/// The font a LOGFONTW (or LOGFONTA) describes: family, size in pixels,
/// style.
fn from_logfont(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> (String, f32, u32) {
    let height = memory.read_u32(va).unwrap_or(0) as i32;
    let weight = memory.read_u32(va + 16).unwrap_or(400);
    let flags = memory.read_bytes(va + 20, 3).unwrap_or_else(|| vec![0; 3]);
    let face = if wide {
        let units: Vec<u16> = memory.read_bytes(va + 28, 64).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes: Vec<u8> = memory.read_bytes(va + 28, 32).unwrap_or_default().into_iter().take_while(|&b| b != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    // A name FontSubstitutes maps to another is that font, as GDI+ finds
    // it: DEFAULT_GUI_FONT's "MS Shell Dlg" is Microsoft Sans Serif (the
    // .NET Framework's SystemFonts.DefaultFont).
    let face = if face.is_empty() { "Microsoft Sans Serif".into() } else { fonts::substitute(&face).to_string() };
    // A negative height is the em size; a positive one the cell's.
    let (em, ascent, descent, _) = design_units(&face);
    let size = match height {
        0 => 12.0,
        h if h < 0 => -h as f32,
        h => h as f32 * em as f32 / (ascent as f32 + descent as f32),
    };
    let style = u32::from(weight >= 600) | u32::from(flags[0] != 0) << 1 | u32::from(flags[1] != 0) << 2 | u32::from(flags[2] != 0) << 3;
    (face, size, style)
}

/// LOGFONTW (92 bytes) or LOGFONTA (60) of a font.
fn logfont(font: &FontObj, wide: bool) -> Vec<u8> {
    let mut bytes = vec![0u8; if wide { 92 } else { 60 }];
    bytes[0..4].copy_from_slice(&(-(pixels(font.size, font.unit).round() as i32)).to_le_bytes());
    bytes[16..20].copy_from_slice(&(if font.style & 1 != 0 { 700u32 } else { 400 }).to_le_bytes());
    bytes[20] = u8::from(font.style & 2 != 0);
    bytes[21] = u8::from(font.style & 4 != 0);
    bytes[22] = u8::from(font.style & 8 != 0);
    bytes[23] = 1; // DEFAULT_CHARSET
    if wide {
        for (index, unit) in font.family.encode_utf16().take(31).enumerate() {
            bytes[28 + index * 2..30 + index * 2].copy_from_slice(&unit.to_le_bytes());
        }
    } else {
        for (index, byte) in font.family.bytes().take(31).enumerate() {
            bytes[28 + index] = byte;
        }
    }
    bytes
}

/// The families of the installed fonts.
fn installed_families() -> Vec<String> {
    let db = fonts::db();
    let mut names: Vec<String> = db.families.iter().map(|f| f.name.clone()).collect();
    if names.is_empty() {
        names.push("Segoe UI".into());
    }
    names
}

fn fonts_api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    let new_family = |memory: &mut dyn GuestMemory, out: u32, family: String| {
        let handle = add(ctx, Object::Family(family));
        write_handle(memory, out, handle)
    };
    Some(match name {
        // (name, collection, &family): every name is drawn with OTW's own
        // faces, so every name is there.
        "GdipCreateFontFamilyFromName" => {
            let family = String::from_utf16_lossy(&unicode::read_wstr(memory, a.u(0)));
            if family.is_empty() {
                return Some(INVALID_PARAMETER);
            }
            new_family(memory, a.u(2), family)
        }
        "GdipGetGenericFontFamilySansSerif" => new_family(memory, a.u(0), "Microsoft Sans Serif".into()),
        "GdipGetGenericFontFamilySerif" => new_family(memory, a.u(0), "Times New Roman".into()),
        "GdipGetGenericFontFamilyMonospace" => new_family(memory, a.u(0), "Courier New".into()),
        "GdipCloneFontFamily" => match get(ctx, h) {
            Some(Object::Family(f)) => new_family(memory, a.u(1), f),
            _ => INVALID_PARAMETER,
        },
        "GdipDeleteFontFamily" | "GdipDeleteFont" | "GdipDeleteFontCollection" | "GdipDeletePrivateFontCollection" => {
            // A private collection is deleted through a pointer to it.
            let h = if name == "GdipDeletePrivateFontCollection" { memory.read_ptr(h).unwrap_or(0) as u32 } else { h };
            status(remove(ctx, h).is_some())
        }
        "GdipGetFamilyName" => match get(ctx, h) {
            // (family, WCHAR[LF_FACESIZE], language)
            Some(Object::Family(family)) => {
                let units: Vec<u16> = family.encode_utf16().take(31).collect();
                unicode::write_wide(memory, a.u(1), &units, true);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipIsStyleAvailable" => put_bool(memory, a.u(2), true),
        "GdipGetEmHeight" | "GdipGetCellAscent" | "GdipGetCellDescent" | "GdipGetLineSpacing" => {
            // (family, style, &UINT16)
            let family = match get(ctx, h) {
                Some(Object::Family(f)) => f,
                _ => String::new(),
            };
            let (em, ascent, descent, spacing) = design_units(&family);
            let value = match name {
                "GdipGetEmHeight" => em,
                "GdipGetCellAscent" => ascent,
                "GdipGetCellDescent" => descent,
                _ => spacing,
            };
            let _ = memory.write_bytes(a.u(2), &value.to_le_bytes());
            OK
        }
        "GdipNewInstalledFontCollection" | "GdipNewPrivateFontCollection" => {
            let handle = add(ctx, Object::Collection);
            write_handle(memory, a.u(0), handle)
        }
        "GdipGetFontCollectionFamilyCount" => {
            write_u32(memory, a.u(1), installed_families().len() as u32);
            OK
        }
        "GdipGetFontCollectionFamilyList" => {
            // (collection, wanted, families, &found)
            let families = installed_families();
            let count = (a.u(1) as usize).min(families.len());
            let size = memory.ptr_size();
            for (i, family) in families.into_iter().take(count).enumerate() {
                let handle = add(ctx, Object::Family(family));
                let _ = memory.write_ptr(a.u(2) + i as u32 * size, handle as u64);
            }
            write_u32(memory, a.u(3), count as u32);
            OK
        }
        // (collection, file name): the file's fonts for the program.
        "GdipPrivateAddFontFile" => {
            let added = gdi(ctx, memory, "GDI32.dll", "AddFontResourceExW", &[a.u(1), 0x10, 0]);
            if added == 0 {
                FILE_NOT_FOUND
            } else {
                OK
            }
        }
        // (collection, memory, length)
        "GdipPrivateAddMemoryFont" => {
            let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(4) else { return Some(OUT_OF_MEMORY) };
            let handle = gdi(ctx, memory, "GDI32.dll", "AddFontMemResourceEx", &[a.u(1), a.u(2), 0, scratch]);
            ctx.shared.borrow_mut().heap.free(scratch);
            if handle == 0 {
                GENERIC_ERROR
            } else {
                OK
            }
        }
        // (family, em size, style, unit, &font)
        "GdipCreateFont" => match get(ctx, h) {
            Some(Object::Family(family)) => {
                let size = a.f(1);
                if !(size > 0.0) || a.u(3) == UNIT_DISPLAY {
                    return Some(INVALID_PARAMETER);
                }
                let handle = add(ctx, Object::Font(FontObj { family, size, style: a.u(2), unit: a.u(3) }));
                write_handle(memory, a.u(4), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipCreateFontFromLogfontW" | "GdipCreateFontFromLogfontA" => {
            // (hdc, LOGFONT, &font): in world units (pixels), as GDI+ makes it.
            let (family, size, style) = from_logfont(memory, a.u(1), name.ends_with('W'));
            let handle = add(ctx, Object::Font(FontObj { family, size, style, unit: UNIT_WORLD }));
            write_handle(memory, a.u(2), handle)
        }
        "GdipCreateFontFromDC" => {
            // (hdc, &font): the DC's font, read back as a LOGFONT.
            let font_handle = gdi(ctx, memory, "GDI32.dll", "GetCurrentObject", &[a.u(0), 6]);
            let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(92) else { return Some(OUT_OF_MEMORY) };
            gdi(ctx, memory, "GDI32.dll", "GetObjectW", &[font_handle, 92, scratch]);
            let (family, size, style) = from_logfont(memory, scratch, true);
            ctx.shared.borrow_mut().heap.free(scratch);
            let handle = add(ctx, Object::Font(FontObj { family, size, style, unit: UNIT_WORLD }));
            write_handle(memory, a.u(1), handle)
        }
        "GdipCloneFont" => match get(ctx, h) {
            Some(font @ Object::Font(_)) => {
                let handle = add(ctx, font);
                write_handle(memory, a.u(1), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetFamily" => match get(ctx, h) {
            Some(Object::Font(f)) => new_family(memory, a.u(1), f.family),
            _ => INVALID_PARAMETER,
        },
        "GdipGetFontSize" | "GdipGetFontStyle" | "GdipGetFontUnit" => match get(ctx, h) {
            Some(Object::Font(f)) => {
                match name {
                    "GdipGetFontSize" => write_f32(memory, a.u(1), f.size),
                    "GdipGetFontStyle" => write_u32(memory, a.u(1), f.style),
                    _ => write_u32(memory, a.u(1), f.unit),
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (font, graphics, &height) or (font, dpi, &height): the line
        // spacing, in the graphics' unit or at that DPI.
        "GdipGetFontHeight" | "GdipGetFontHeightGivenDPI" => match get(ctx, h) {
            Some(Object::Font(f)) => {
                let (em, _, _, spacing) = design_units(&f.family);
                let height = if name == "GdipGetFontHeightGivenDPI" {
                    pixels(f.size, f.unit) * a.f(1) / DPI * spacing as f32 / em as f32
                } else {
                    let page = graphics_of(ctx, a.u(1)).map_or(1.0, |g| g.page_factor());
                    em_world(&f, page) * spacing as f32 / em as f32
                };
                write_f32(memory, a.u(2), height);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetLogFontW" | "GdipGetLogFontA" => match get(ctx, h) {
            // (font, graphics, LOGFONT)
            Some(Object::Font(f)) => {
                let bytes = logfont(&f, name.ends_with('W'));
                let _ = memory.write_bytes(a.u(2), &bytes);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        _ => return None,
    })
}

// ── String formats ───────────────────────────────────────────────────────

fn edit_format(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut StringFormat)) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Format(f) => {
            change(f);
            Some(OK)
        }
        _ => None,
    })
}

fn formats(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    Some(match name {
        // (flags, language, &format)
        "GdipCreateStringFormat" => {
            let handle = add(ctx, Object::Format(StringFormat { flags: a.u(0), language: a.u(1), ..StringFormat::default() }));
            write_handle(memory, a.u(2), handle)
        }
        "GdipStringFormatGetGenericDefault" | "GdipStringFormatGetGenericTypographic" => {
            let handle = generic_format(ctx, usize::from(name.ends_with("Typographic")));
            write_handle(memory, a.u(0), handle)
        }
        "GdipCloneStringFormat" => match get(ctx, h) {
            Some(Object::Format(f)) => {
                let handle = add(ctx, Object::Format(f));
                write_handle(memory, a.u(1), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipDeleteStringFormat" => {
            if ctx.shared.borrow().ext.get::<super::State>().generic.contains(&h) {
                return Some(OK);
            }
            status(matches!(remove(ctx, h), Some(Object::Format(_))))
        }
        "GdipSetStringFormatFlags" | "GdipSetStringFormatAlign" | "GdipSetStringFormatLineAlign" | "GdipSetStringFormatTrimming"
        | "GdipSetStringFormatHotkeyPrefix" => {
            let v = a.u(1);
            if (name.ends_with("Align") && v > 2) || (name.ends_with("Trimming") && v > 5) {
                return Some(INVALID_PARAMETER);
            }
            edit_format(ctx, h, |f| match name {
                "GdipSetStringFormatFlags" => f.flags = v,
                "GdipSetStringFormatAlign" => f.align = v,
                "GdipSetStringFormatLineAlign" => f.line_align = v,
                "GdipSetStringFormatTrimming" => f.trimming = v,
                _ => f.hotkey = v,
            })
        }
        "GdipGetStringFormatFlags" | "GdipGetStringFormatAlign" | "GdipGetStringFormatLineAlign" | "GdipGetStringFormatTrimming"
        | "GdipGetStringFormatHotkeyPrefix" | "GdipGetStringFormatTabStopCount" | "GdipGetStringFormatMeasurableCharacterRangeCount" => {
            match get(ctx, h) {
                Some(Object::Format(f)) => {
                    write_u32(
                        memory,
                        a.u(1),
                        match name {
                            "GdipGetStringFormatFlags" => f.flags,
                            "GdipGetStringFormatAlign" => f.align,
                            "GdipGetStringFormatLineAlign" => f.line_align,
                            "GdipGetStringFormatTrimming" => f.trimming,
                            "GdipGetStringFormatHotkeyPrefix" => f.hotkey,
                            "GdipGetStringFormatTabStopCount" => f.tabs.len() as u32,
                            _ => f.ranges.len() as u32,
                        },
                    );
                    OK
                }
                _ => INVALID_PARAMETER,
            }
        }
        // (format, first offset, count, stops)
        "GdipSetStringFormatTabStops" => {
            let stops = read_floats(memory, a.u(3), a.u(2));
            let first = a.f(1);
            edit_format(ctx, h, |f| {
                f.tab_first = first;
                f.tabs = stops;
            })
        }
        // (format, count, &first offset, stops)
        "GdipGetStringFormatTabStops" => match get(ctx, h) {
            Some(Object::Format(f)) => {
                write_f32(memory, a.u(2), f.tab_first);
                for (i, s) in f.tabs.iter().take(a.u(1) as usize).enumerate() {
                    write_f32(memory, a.u(3) + 4 * i as u32, *s);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (format, language, substitute)
        "GdipSetStringFormatDigitSubstitution" => edit_format(ctx, h, |f| f.digits = a.u(2)),
        "GdipGetStringFormatDigitSubstitution" => match get(ctx, h) {
            Some(Object::Format(f)) => {
                write_u32(memory, a.u(1), f.language);
                write_u32(memory, a.u(2), f.digits);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (format, count, CharacterRange*: first, length)
        "GdipSetStringFormatMeasurableCharacterRanges" => {
            if a.u(1) > 32 {
                return Some(9); // ValueOverflow
            }
            let values = read_u32s(memory, a.u(2), a.u(1) * 2);
            let ranges = values.chunks_exact(2).map(|c| (c[0] as i32, c[1] as i32)).collect();
            edit_format(ctx, h, |f| f.ranges = ranges)
        }
        _ => return None,
    })
}
