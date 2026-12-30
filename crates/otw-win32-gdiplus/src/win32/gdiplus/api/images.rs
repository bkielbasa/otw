//! Images: loading, saving with encoder parameters, properties, frames, pixels and drawing them on a graphics.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
fn write_property(memory: &mut dyn GuestMemory, va: u64, p: &image::Property, value_at: u64) {
    let mut head = Vec::with_capacity(24);
    head.extend_from_slice(&p.id.to_le_bytes());
    head.extend_from_slice(&(p.value.len() as u32).to_le_bytes());
    head.extend_from_slice(&p.kind.to_le_bytes());
    head.extend_from_slice(&[0, 0]);
    let _ = memory.write_bytes_at(va, &head);
    let at = va + if memory.ptr_size() == 8 { 16 } else { 12 };
    write_pointer(memory, at, value_at);
    let _ = memory.write_bytes_at(value_at, &p.value);
}

/// Encoder parameter GUIDs.
/// The most pixels GdipIsEqualRegion compares regions in.
pub(super) const EQUAL_REGION_AREA: f32 = 4_000_000.0;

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
fn read_params(memory: &mut dyn GuestMemory, va: u64) -> image::Params {
    let mut params = image::Params::default();
    if va == 0 {
        return params;
    }
    let ptr = memory.ptr_size();
    let count = read_dword(memory, va).unwrap_or(0).min(64);
    let (start, size) = if ptr == 8 { (8, 32) } else { (4, 28) };
    for i in 0..u64::from(count) {
        let p = va + start + i * size;
        let guid = memory.read_bytes_at(p, 16).unwrap_or_default();
        let (n, kind) = (read_dword(memory, p + 16).unwrap_or(0), read_dword(memory, p + 20).unwrap_or(0));
        let value = read_pointer(memory, p + 24);
        if n == 0 || value == 0 {
            continue;
        }
        // Quantization tables: 64 SHORTs.
        if kind == 3 && n == 64 && (guid == ENCODER_LUMINANCE_TABLE || guid == ENCODER_CHROMINANCE_TABLE) {
            let bytes = memory.read_bytes_at(value, 128).unwrap_or_default();
            if bytes.len() == 128 {
                let table: [u16; 64] = core::array::from_fn(|i| u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
                params.tables[usize::from(guid == ENCODER_CHROMINANCE_TABLE)] = Some(table);
            }
            continue;
        }
        if kind != 4 {
            continue;
        }
        let v = read_dword(memory, value).unwrap_or(0);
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
            (ENCODER_LUMINANCE_TABLE, 3, shorts(&super::super::jpegenc::LUMINANCE), 64),
            (ENCODER_CHROMINANCE_TABLE, 3, shorts(&super::super::jpegenc::CHROMINANCE), 64),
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
fn encoder_param_bytes(list: &[([u8; 16], u32, Vec<u8>, u32)], base: u64, ptr: u32) -> Vec<u8> {
    let (start, size) = if ptr == 8 { (8usize, 32usize) } else { (4, 28) };
    let mut out = vec![0u8; start + size * list.len()];
    out[0..4].copy_from_slice(&(list.len() as u32).to_le_bytes());
    for (i, (guid, kind, values, n)) in list.iter().enumerate() {
        let at = start + size * i;
        let value_at = base + out.len() as u64;
        out[at..at + 16].copy_from_slice(guid);
        out[at + 16..at + 20].copy_from_slice(&n.to_le_bytes());
        out[at + 20..at + 24].copy_from_slice(&kind.to_le_bytes());
        // The value pointer, of the process's width.
        let width = if ptr == 8 { 8 } else { 4 };
        out[at + 24..at + 24 + width].copy_from_slice(&value_at.to_le_bytes()[..width]);
        out.extend_from_slice(values);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

/// Write a file where a save goes.
pub(super) fn save_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, sink: &metafile::Sink, bytes: &[u8]) -> u32 {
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
fn encode_pages(saving: &super::super::Saving) -> Option<Vec<u8>> {
    let pages: Vec<&Bitmap> = saving.pages.iter().collect();
    if saving.clsid == image::CLSID_TIFF {
        Some(super::super::tiff::encode(&pages, saving.params.compression != Some(6)))
    } else if saving.clsid == image::CLSID_GIF {
        Some(super::super::gif::encode_frames(&pages))
    } else {
        image::encode(saving.pages.first()?, &saving.clsid, &saving.params)
    }
}

/// Write a multi-page save as far as it has come, to a file or a stream
/// alike, each time a page is added: a file anew; a stream from the first
/// byte that differs from what it was given before (an earlier page's
/// link to the next, or a GIF's trailer), so what a program reads from it
/// between pages is a whole file.
fn save_pages(ctx: &ApiContext, memory: &mut dyn GuestMemory, saving: &mut super::super::Saving) -> u32 {
    let Some(bytes) = encode_pages(saving) else { return UNKNOWN_IMAGE_FORMAT };
    let ok = match saving.sink {
        metafile::Sink::Stream(stream) => {
            let same = saving.written.iter().zip(&bytes).take_while(|(a, b)| a == b).count();
            if saving.written.is_empty() {
                saving.start = super::super::seek_stream(ctx, memory, stream, 0, 1).unwrap_or(0);
            } else if super::super::seek_stream(ctx, memory, stream, (saving.start + same as u64) as i64, 0).is_none() {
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
    let Some(mut saving) = ctx.shared.borrow().ext.get::<super::super::State>().saves.get(&image).cloned() else { return WRONG_STATE };
    saving.pages.push(page);
    let s = save_pages(ctx, memory, &mut saving);
    let mut shared = ctx.shared.borrow_mut();
    if last {
        shared.ext.get_mut::<super::super::State>().saves.remove(&image);
    } else {
        shared.ext.get_mut::<super::super::State>().saves.insert(image, saving);
    }
    s
}

/// The host path a file name argument writes to.
fn write_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> Option<std::path::PathBuf> {
    let path = crate::win32::crt::wide_path(&read_wide(memory, va));
    crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write).ok()
}

fn read_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> Option<Vec<u8>> {
    let path = crate::win32::crt::wide_path(&read_wide(memory, va));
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

fn new_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, bitmap: Option<Bitmap>, missing: u32) -> u32 {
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

pub(super) fn images(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    Some(match name {
        "GdipLoadImageFromFile" | "GdipLoadImageFromFileICM" | "GdipCreateBitmapFromFile" | "GdipCreateBitmapFromFileICM" => {
            if a.p(0) == 0 || a.p(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            match read_file(ctx, memory, a.p(0)) {
                None => FILE_NOT_FOUND,
                Some(bytes) => new_image(ctx, memory, a.p(1), decode_as(&bytes, name), UNKNOWN_IMAGE_FORMAT),
            }
        }
        "GdipLoadImageFromStream" | "GdipLoadImageFromStreamICM" | "GdipCreateBitmapFromStream" | "GdipCreateBitmapFromStreamICM" => {
            if a.p(0) == 0 || a.p(1) == 0 {
                return Some(INVALID_PARAMETER);
            }
            match read_stream(ctx, memory, a.p(0)) {
                None => INVALID_PARAMETER,
                Some(bytes) => new_image(ctx, memory, a.p(1), decode_as(&bytes, name), UNKNOWN_IMAGE_FORMAT),
            }
        }
        // (width, height, stride, format, scan0, &bitmap)
        "GdipCreateBitmapFromScan0" => {
            let (w, h, stride, format, scan0) = (a.i(0), a.i(1), a.i(2), a.u(3), a.p(4));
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
            new_image(ctx, memory, a.p(5), Some(b), OUT_OF_MEMORY)
        }
        // (width, height, graphics, &bitmap)
        "GdipCreateBitmapFromGraphics" => {
            let (w, h) = (a.i(0), a.i(1));
            if w <= 0 || h <= 0 || graphics_of(ctx, a.h(2)).is_none() {
                return Some(INVALID_PARAMETER);
            }
            new_image(ctx, memory, a.p(3), Bitmap::try_blank(w as u32, h as u32, image::FORMAT_32BPP_PARGB), OUT_OF_MEMORY)
        }
        // (HBITMAP, HPALETTE, &bitmap)
        "GdipCreateBitmapFromHBITMAP" => match gdi::bitmap_pixels(ctx, memory, a.u(0)) {
            Some(surface) => {
                let format = if surface.bits_per_pixel == 32 { image::FORMAT_32BPP_RGB } else { image::FORMAT_24BPP_RGB };
                let b = Bitmap::new(surface.width as u32, surface.height as u32, format, surface.pixels.iter().map(|&p| p | 0xFF00_0000).collect());
                new_image(ctx, memory, a.p(2), Some(b), OUT_OF_MEMORY)
            }
            None => INVALID_PARAMETER,
        },
        "GdipCreateBitmapFromHICON" => {
            let icon = ctx.shared.borrow().gui.icons.get(&a.u(0)).map(|i| i.large.clone());
            match icon {
                Some(img) => {
                    let pixels = img.pixels.iter().map(|p| p.map_or(0, |c| 0xFF00_0000 | c)).collect();
                    new_image(ctx, memory, a.p(1), Some(Bitmap::new(img.width as u32, img.height as u32, image::FORMAT_32BPP_ARGB, pixels)), OUT_OF_MEMORY)
                }
                None => INVALID_PARAMETER,
            }
        }
        "GdipCreateBitmapFromResource" => NOT_IMPLEMENTED,
        // (bitmap, &HBITMAP, background ARGB)
        "GdipCreateHBITMAPFromBitmap" => match image(ctx, memory, a.h(0)) {
            Some(b) => {
                let handle = hbitmap::create(ctx, memory, &b, a.u(2));
                write_pointer(memory, a.p(1), u64::from(handle));
                if handle == 0 {
                    OUT_OF_MEMORY
                } else {
                    OK
                }
            }
            None => INVALID_PARAMETER,
        },
        "GdipCreateHICONFromBitmap" => match image(ctx, memory, a.h(0)) {
            Some(b) => {
                let pixels = b.pixels.iter().map(|&p| (p >> 24 >= 128).then_some(p & 0xFF_FFFF)).collect();
                let img = crate::win32::icon::IconImage { width: b.width as i32, height: b.height as i32, pixels };
                let mut shared = ctx.shared.borrow_mut();
                let handle = shared.alloc_user_handle();
                shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: img.clone(), small: img });
                drop(shared);
                write_handle(memory, a.p(1), handle)
            }
            None => INVALID_PARAMETER,
        },
        "GdipCloneImage" => match image(ctx, memory, a.h(0)) {
            Some(mut b) => {
                b.external = None;
                b.lock = None;
                new_image(ctx, memory, a.p(1), Some(b), OUT_OF_MEMORY)
            }
            None => INVALID_PARAMETER,
        },
        // (x, y, w, h, format, source, &bitmap)
        "GdipCloneBitmapArea" | "GdipCloneBitmapAreaI" => {
            let r = if int { RectF::new(a.i(0) as f32, a.i(1) as f32, a.i(2) as f32, a.i(3) as f32) } else { RectF::new(a.f(0), a.f(1), a.f(2), a.f(3)) };
            match image(ctx, memory, a.h(5)).and_then(|b| crop(&b, r, a.u(4))) {
                Some(b) => new_image(ctx, memory, a.p(6), Some(b), OUT_OF_MEMORY),
                None => INVALID_PARAMETER,
            }
        }
        // (The image whole: one above 4 GiB is none of OTW's, `Args::h`.)
        "GdipDisposeImage" => match remove(ctx, a.h(0)) {
            Some(Object::Image(b)) => {
                if let Some(lock) = b.lock.filter(|l| l.owned) {
                    ctx.shared.borrow_mut().heap.free(lock.buffer as u32);
                }
                OK
            }
            Some(other) => {
                ctx.shared.borrow_mut().ext.get_mut::<super::super::State>().objects.insert(a.h(0), other);
                INVALID_PARAMETER
            }
            None => INVALID_PARAMETER,
        },
        "GdipImageForceValidation" => status(image(ctx, memory, a.h(0)).is_some()),
        "GdipGetImageWidth" | "GdipGetImageHeight" | "GdipGetImagePixelFormat" | "GdipGetImageType" | "GdipGetImageFlags"
        | "GdipGetImageHorizontalResolution" | "GdipGetImageVerticalResolution" | "GdipGetImagePaletteSize"
        | "GdipGetPropertyCount" | "GdipImageGetFrameDimensionsCount" | "GdipGetImageRawFormat" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let out = a.p(1);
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
                    let _ = memory.write_bytes_at(out, &b.raw_format);
                }
            }
            OK
        }
        // (image, &width, &height) as REALs
        "GdipGetImageDimension" => match get(ctx, a.h(0)) {
            Some(Object::Image(b)) => {
                write_f32(memory, a.p(1), b.width as f32);
                write_f32(memory, a.p(2), b.height as f32);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (image, &rect, &unit)
        "GdipGetImageBounds" => match get(ctx, a.h(0)) {
            Some(Object::Image(b)) => {
                write_rect(memory, a.p(1), RectF::new(0.0, 0.0, b.width as f32, b.height as f32), false);
                write_u32(memory, a.p(2), UNIT_PIXEL);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipBitmapSetResolution" => {
            let (x, y) = (a.f(1), a.f(2));
            if !(x > 0.0 && y > 0.0) {
                return Some(INVALID_PARAMETER);
            }
            edit(ctx, a.h(0), |o| match o {
                Object::Image(b) => {
                    b.dpi = (x, y);
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, ColorPalette*, size)
        "GdipGetImagePalette" => match get(ctx, a.h(0)) {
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
                let _ = memory.write_bytes_at(a.p(1), &bytes);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetImagePalette" => {
            let count = read_dword(memory, a.p(1) + 4).unwrap_or(0).min(256);
            let colors = read_u32s(memory, a.p(1) + 8, count);
            edit(ctx, a.h(0), |o| match o {
                Object::Image(b) => {
                    b.palette = colors;
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, count, PROPID*)
        "GdipGetPropertyIdList" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            if a.u(1) as usize != b.properties.len() || a.p(2) == 0 {
                return Some(if b.properties.is_empty() { OK } else { INVALID_PARAMETER });
            }
            for (i, p) in b.properties.iter().enumerate() {
                write_u32(memory, a.p(2) + 4 * i as u64, p.id);
            }
            OK
        }
        // (image, &total size, &count)
        "GdipGetPropertySize" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let item = property_header(memory.ptr_size());
            let total: usize = b.properties.iter().map(|p| item + p.value.len()).sum();
            write_u32(memory, a.p(1), total as u32);
            write_u32(memory, a.p(2), b.properties.len() as u32);
            OK
        }
        // (image, id, &size)
        "GdipGetPropertyItemSize" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            match b.properties.iter().find(|p| p.id == a.u(1)) {
                Some(p) => {
                    let size = (property_header(memory.ptr_size()) + p.value.len()) as u32;
                    write_u32(memory, a.p(2), size);
                    OK
                }
                None => PROPERTY_NOT_FOUND,
            }
        }
        // (image, id, size, PropertyItem*)
        "GdipGetPropertyItem" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let Some(p) = b.properties.iter().find(|p| p.id == a.u(1)) else { return Some(PROPERTY_NOT_FOUND) };
            let ptr = memory.ptr_size();
            if (a.u(2) as usize) != property_header(ptr) + p.value.len() || a.p(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let head = property_header(ptr) as u64;
            write_property(memory, a.p(3), p, a.p(3) + head);
            OK
        }
        // (image, total size, count, PropertyItem*): the items, then
        // their values.
        "GdipGetAllPropertyItems" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let ptr = memory.ptr_size();
            let head = property_header(ptr);
            let total: usize = b.properties.iter().map(|p| head + p.value.len()).sum();
            if a.u(1) as usize != total || a.u(2) as usize != b.properties.len() || a.p(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let mut value_at = a.p(3) + (head * b.properties.len()) as u64;
            for (i, p) in b.properties.iter().enumerate() {
                write_property(memory, a.p(3) + (head * i) as u64, p, value_at);
                value_at += p.value.len() as u64;
            }
            OK
        }
        "GdipRemovePropertyItem" => {
            let id = a.u(1);
            let mut found = false;
            let s = edit(ctx, a.h(0), |o| match o {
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
            let va = a.p(1);
            if va == 0 {
                return Some(INVALID_PARAMETER);
            }
            let ptr = memory.ptr_size();
            let (id, length, kind) = (read_dword(memory, va).unwrap_or(0), read_dword(memory, va + 4).unwrap_or(0), read_dword(memory, va + 8).unwrap_or(0) as u16);
            let value_ptr = read_pointer(memory, va + if ptr == 8 { 16 } else { 12 });
            if !matches!(kind, 1..=5 | 7 | 9 | 10) || length > 1 << 20 {
                return Some(INVALID_PARAMETER);
            }
            let value = if length == 0 { Vec::new() } else { memory.read_bytes_at(value_ptr, length as usize).unwrap_or_default() };
            let property = image::Property { id, kind, value };
            edit(ctx, a.h(0), |o| match o {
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
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            if a.u(2) < 1 {
                return Some(INVALID_PARAMETER);
            }
            let _ = memory.write_bytes_at(a.p(1), &b.frame_dim);
            OK
        }
        // (image, GUID*, &count)
        "GdipImageGetFrameCount" => {
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let dim = memory.read_bytes_at(a.p(1), 16).unwrap_or_default();
            if a.p(1) != 0 && dim != b.frame_dim && !b.frames.is_empty() {
                return Some(INVALID_PARAMETER);
            }
            write_u32(memory, a.p(2), image::frame_count(&b) as u32);
            OK
        }
        // (image, GUID*, index)
        "GdipImageSelectActiveFrame" => {
            let index = a.u(2) as usize;
            edit(ctx, a.h(0), |o| match o {
                Object::Image(b) if b.lock.is_none() => image::select_frame(b, index).then_some(OK),
                _ => None,
            })
        }
        "GdipImageRotateFlip" => {
            let kind = a.u(1);
            edit(ctx, a.h(0), |o| match o {
                Object::Image(b) if b.lock.is_none() && b.external.is_none() => {
                    *b = rotate_flip(b, kind);
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, width, height, &thumbnail, callback, data)
        "GdipGetImageThumbnail" => match image(ctx, memory, a.h(0)) {
            Some(b) => {
                let (w, h) = (if a.u(1) == 0 { 120 } else { a.u(1) }, if a.u(2) == 0 { 120 } else { a.u(2) });
                let Some(mut thumb) = Bitmap::try_blank(w, h, image::FORMAT_32BPP_PARGB) else {
                    return Some(OUT_OF_MEMORY);
                };
                draw_image(&mut BitmapCanvas(&mut thumb), &b, RectF::new(0.0, 0.0, b.width as f32, b.height as f32), [(0.0, 0.0), (w as f32, 0.0), (0.0, h as f32)], 3, None, None, 0.0, true);
                new_image(ctx, memory, a.p(3), Some(thumb), OUT_OF_MEMORY)
            }
            None => INVALID_PARAMETER,
        },
        // (bitmap, x, y, &argb)
        "GdipBitmapGetPixel" => match image(ctx, memory, a.h(0)) {
            Some(b) => match b.get(a.i(1), a.i(2)) {
                Some(p) => {
                    write_u32(memory, a.p(3), p);
                    OK
                }
                None => INVALID_PARAMETER,
            },
            None => INVALID_PARAMETER,
        },
        "GdipBitmapSetPixel" => {
            let (x, y, color) = (a.i(1), a.i(2), a.u(3));
            let Some(mut b) = image(ctx, memory, a.h(0)) else { return Some(INVALID_PARAMETER) };
            if b.get(x, y).is_none() {
                return Some(INVALID_PARAMETER);
            }
            b.set(x, y, color);
            sync_out(memory, &b);
            edit(ctx, a.h(0), |o| match o {
                Object::Image(old) => {
                    *old = b;
                    Some(OK)
                }
                _ => None,
            })
        }
        // (bitmap, rect or NULL, flags, format, BitmapData*)
        "GdipBitmapLockBits" => {
            let Some(b) = image(ctx, memory, a.h(0)) else { return Some(INVALID_PARAMETER) };
            if b.lock.is_some() {
                return Some(WRONG_STATE);
            }
            let (flags, format, data) = (a.u(2), a.u(3), a.p(4));
            if data == 0 || !image::lockable(format) {
                return Some(if data == 0 { INVALID_PARAMETER } else { NOT_IMPLEMENTED });
            }
            let rect = if a.p(1) == 0 {
                (0, 0, b.width as i32, b.height as i32)
            } else {
                let r = read_rect(memory, a.p(1), true);
                (r.x as i32, r.y as i32, r.w as i32, r.h as i32)
            }
            .into_rect(b.width, b.height);
            let Some(rect) = rect else { return Some(INVALID_PARAMETER) };
            let ptr = memory.ptr_size();
            let (buffer, stride, owned) = if flags & 4 != 0 {
                (read_pointer(memory, data + 16), read_dword(memory, data + 8).unwrap_or(0) as i32, false)
            } else {
                let stride = image::stride_of(rect.2, format);
                let Some(buffer) = ctx.shared.borrow_mut().heap.alloc((stride * rect.3 as usize).max(4) as u32) else { return Some(OUT_OF_MEMORY) };
                (u64::from(buffer), stride as i32, true)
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
                    let va = (buffer as i64 + y as i64 * stride as i64) as u64;
                    let _ = memory.write_bytes_at(va, &bytes[y * row..(y + 1) * row]);
                }
            }
            let mut out = Vec::with_capacity(32);
            for v in [rect.2, rect.3, stride as u32, format] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            let _ = memory.write_bytes_at(data, &out);
            write_pointer(memory, data + 16, buffer);
            write_pointer(memory, data + 16 + u64::from(ptr), 0);
            let lock = Lock { rect, mode: flags, format, buffer, stride, owned };
            edit(ctx, a.h(0), |o| match o {
                Object::Image(b) => {
                    b.lock = Some(lock);
                    Some(OK)
                }
                _ => None,
            })
        }
        "GdipBitmapUnlockBits" => {
            let Some(mut b) = image(ctx, memory, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let Some(lock) = b.lock.take() else { return Some(WRONG_STATE) };
            if lock.mode & 2 != 0 {
                let row = image::stride_of(lock.rect.2, lock.format);
                let mut bytes = Vec::with_capacity(row * lock.rect.3 as usize);
                for y in 0..lock.rect.3 as usize {
                    let va = (lock.buffer as i64 + y as i64 * lock.stride as i64) as u64;
                    let mut r = memory.read_bytes_at(va, row).unwrap_or_default();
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
                ctx.shared.borrow_mut().heap.free(lock.buffer as u32);
            }
            edit(ctx, a.h(0), |o| match o {
                Object::Image(old) => {
                    *old = b;
                    Some(OK)
                }
                _ => None,
            })
        }
        // (image, file name, encoder CLSID, parameters)
        "GdipSaveImageToFile" | "GdipSaveImageToStream" => {
            let Some(b) = image(ctx, memory, a.h(0)) else { return Some(INVALID_PARAMETER) };
            if b.metafile.as_ref().is_some_and(|m| m.recording.is_some()) {
                return Some(WRONG_STATE);
            }
            let clsid = memory.read_bytes_at(a.p(2), 16).unwrap_or_default();
            let params = read_params(memory, a.p(3));
            let sink = if name == "GdipSaveImageToStream" {
                metafile::Sink::Stream(a.p(1))
            } else {
                match write_path(ctx, memory, a.p(1)) {
                    Some(host) => metafile::Sink::File(host),
                    None => return Some(GENERIC_ERROR),
                }
            };
            if params.save_flag == Some(image::SAVE_MULTI_FRAME) && (clsid == image::CLSID_TIFF || clsid == image::CLSID_GIF) {
                let mut saving = super::super::Saving { clsid, sink, pages: vec![b], params, start: 0, written: Vec::new() };
                let s = save_pages(ctx, memory, &mut saving);
                if s == OK {
                    ctx.shared.borrow_mut().ext.get_mut::<super::super::State>().saves.insert(a.h(0), saving);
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
            let params = read_params(memory, a.p(1));
            if !ctx.shared.borrow().ext.get::<super::super::State>().saves.contains_key(&a.h(0)) {
                return Some(WRONG_STATE);
            }
            match params.save_flag {
                Some(image::SAVE_FRAME_TIME | image::SAVE_FRAME_PAGE) => {
                    let Some(page) = image(ctx, memory, a.h(0)) else { return Some(INVALID_PARAMETER) };
                    add_page(ctx, memory, a.h(0), page, false)
                }
                Some(image::SAVE_FLUSH | image::SAVE_LAST_FRAME) => {
                    // Every page is written already.
                    ctx.shared.borrow_mut().ext.get_mut::<super::super::State>().saves.remove(&a.h(0));
                    OK
                }
                _ => OK,
            }
        }
        // (image, new page, parameters)
        "GdipSaveAddImage" => {
            let Some(page) = image(ctx, memory, a.h(1)) else { return Some(INVALID_PARAMETER) };
            let params = read_params(memory, a.p(2));
            add_page(ctx, memory, a.h(0), page, params.save_flag == Some(image::SAVE_LAST_FRAME))
        }
        // (image, encoder CLSID, &size)
        "GdipGetEncoderParameterListSize" => {
            let clsid = memory.read_bytes_at(a.p(1), 16).unwrap_or_default();
            let Some(list) = encoder_params(&clsid) else { return Some(NOT_IMPLEMENTED) };
            let size = encoder_param_bytes(&list, 0, memory.ptr_size()).len() as u32;
            write_u32(memory, a.p(2), size);
            OK
        }
        // (image, encoder CLSID, size, EncoderParameters*)
        "GdipGetEncoderParameterList" => {
            let clsid = memory.read_bytes_at(a.p(1), 16).unwrap_or_default();
            let Some(list) = encoder_params(&clsid) else { return Some(NOT_IMPLEMENTED) };
            let bytes = encoder_param_bytes(&list, a.p(3), memory.ptr_size());
            if (a.u(2) as usize) < bytes.len() || a.p(3) == 0 {
                return Some(INVALID_PARAMETER);
            }
            let _ = memory.write_bytes_at(a.p(3), &bytes);
            OK
        }
        // (&count, &size)
        "GdipGetImageEncodersSize" | "GdipGetImageDecodersSize" => {
            let codecs = if name.contains("Encoders") { image::ENCODERS } else { image::DECODERS };
            let size = image::codec_info(codecs, 0, memory.ptr_size() as usize).len();
            write_u32(memory, a.p(0), codecs.len() as u32);
            write_u32(memory, a.p(1), size as u32);
            OK
        }
        // (count, size, ImageCodecInfo*)
        "GdipGetImageEncoders" | "GdipGetImageDecoders" => {
            let codecs = if name.contains("Encoders") { image::ENCODERS } else { image::DECODERS };
            let bytes = image::codec_info(codecs, a.p(2), memory.ptr_size() as usize);
            if a.u(0) != codecs.len() as u32 || (a.u(1) as usize) < bytes.len() || a.p(2) == 0 {
                return Some(GENERIC_ERROR);
            }
            let _ = memory.write_bytes_at(a.p(2), &bytes);
            OK
        }
        // Metafiles. (file name or stream, &metafile)
        "GdipCreateMetafileFromFile" | "GdipCreateMetafileFromStream" => {
            let bytes = if name.ends_with("File") { read_file(ctx, memory, a.p(0)) } else { read_stream(ctx, memory, a.p(0)) };
            let Some(bytes) = bytes else { return Some(if name.ends_with("File") { FILE_NOT_FOUND } else { INVALID_PARAMETER }) };
            match metafile::decode(&bytes) {
                Some(b) => {
                    let h = add(ctx, Object::Image(b));
                    write_handle(memory, a.p(1), h)
                }
                None => GENERIC_ERROR,
            }
        }
        // ([file name or stream,] reference hdc, type, frame, frame unit,
        // description, &metafile)
        "GdipRecordMetafile" | "GdipRecordMetafileI" | "GdipRecordMetafileFileName" | "GdipRecordMetafileFileNameI" | "GdipRecordMetafileStream" | "GdipRecordMetafileStreamI" => {
            let shift = usize::from(!name.starts_with("GdipRecordMetafileI") && name != "GdipRecordMetafile");
            let sink = if name.contains("FileName") {
                match write_path(ctx, memory, a.p(0)) {
                    Some(host) => metafile::Sink::File(host),
                    None => return Some(GENERIC_ERROR),
                }
            } else if name.contains("Stream") {
                if a.p(0) == 0 {
                    return Some(INVALID_PARAMETER);
                }
                metafile::Sink::Stream(a.p(0))
            } else {
                metafile::Sink::Memory
            };
            let (kind, frame_va, unit, out) = (a.u(1 + shift), a.p(2 + shift), a.u(3 + shift), a.p(5 + shift));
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
            let Some(Object::Image(b)) = get(ctx, a.h(0)) else { return Some(INVALID_PARAMETER) };
            let Some(mf) = b.metafile.as_ref() else { return Some(INVALID_PARAMETER) };
            let _ = memory.write_bytes_at(a.p(1), &metafile::header_bytes(mf));
            OK
        }
        "GdipGetMetafileHeaderFromFile" | "GdipGetMetafileHeaderFromStream" => {
            let bytes = if name.ends_with("File") { read_file(ctx, memory, a.p(0)) } else { read_stream(ctx, memory, a.p(0)) };
            let Some(mf) = bytes.as_deref().and_then(metafile::header) else { return Some(GENERIC_ERROR) };
            let _ = memory.write_bytes_at(a.p(1), &metafile::header_bytes(&mf));
            OK
        }
        "GdipSetMetafileDownLevelRasterizationLimit" | "GdipGetMetafileDownLevelRasterizationLimit" => match get(ctx, a.h(0)) {
            Some(Object::Image(b)) if b.metafile.is_some() => {
                if name.starts_with("GdipGet") {
                    write_u32(memory, a.p(1), 96);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetImageGraphicsContext" => match get(ctx, a.h(0)) {
            Some(Object::Image(b)) => {
                if image::bits_per_pixel(b.format) < 16 && b.format & 0x10000 != 0 {
                    return Some(OUT_OF_MEMORY);
                }
                let g = add(ctx, Object::Graphics(Graphics::new(Target::Image(a.h(0)))));
                write_handle(memory, a.p(1), g)
            }
            _ => INVALID_PARAMETER,
        },
        // Image attributes.
        "GdipCreateImageAttributes" => {
            let h = add(ctx, Object::Attributes(Attributes::default()));
            write_handle(memory, a.p(0), h)
        }
        "GdipCloneImageAttributes" => match get(ctx, a.h(0)) {
            Some(o @ Object::Attributes(_)) => {
                let h = add(ctx, o);
                write_handle(memory, a.p(1), h)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipDisposeImageAttributes" => status(matches!(remove(ctx, a.h(0)), Some(Object::Attributes(_)))),
        "GdipResetImageAttributes" | "GdipSetImageAttributesColorMatrix" | "GdipSetImageAttributesColorKeys"
        | "GdipSetImageAttributesWrapMode" | "GdipSetImageAttributesRemapTable" | "GdipSetImageAttributesNoOp"
        | "GdipSetImageAttributesGamma" | "GdipSetImageAttributesThreshold" | "GdipSetImageAttributesOutputChannel" => {
            // (attributes, type, enable, ...)
            let enable = a.u(2) != 0;
            let matrix = if name == "GdipSetImageAttributesColorMatrix" && enable && a.p(3) != 0 {
                let v = read_floats(memory, a.p(3), 25);
                let mut m = [[0f32; 5]; 5];
                for (i, row) in m.iter_mut().enumerate() {
                    row.copy_from_slice(&v[i * 5..i * 5 + 5]);
                }
                Some(m)
            } else {
                None
            };
            let remap = if name == "GdipSetImageAttributesRemapTable" && enable {
                read_u32s(memory, a.p(4), a.u(3).min(256) * 2).chunks_exact(2).map(|c| (c[0], c[1])).collect()
            } else {
                Vec::new()
            };
            edit(ctx, a.h(0), |o| match o {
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
    // (Attributes above 4 GiB are none of OTW's, `Args::h`: not drawn
    // as if none were given, #2225.)
    if attrs == u32::MAX {
        return INVALID_PARAMETER;
    }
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
    let [p0, p1, p2] = device;
    let corners = [p0, p1, p2, (p1.0 + p2.0 - p0.0, p1.1 + p2.1 - p0.1)];
    on_canvas_around(ctx, memory, r.target, Some(&corners), |canvas| {
        draw_image(canvas, &b, src, device, r.interpolation, attrs.as_ref(), Some(&r.clip), r.offset, r.copy);
    })
}

fn rect_points(x: f32, y: f32, w: f32, h: f32) -> [Pt; 3] {
    [(x, y), (x + w, y), (x, y + h)]
}

pub(super) fn draw_images(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let n = |i: usize| if int { a.i(i) as f32 } else { a.f(i) };
    // (The graphics, the image and the attributes whole: one above
    // 4 GiB is none of OTW's, not the object at its low half, #2225.)
    let (g, img) = (a.h(0), a.h(1));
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
            let p = read_points(memory, a.p(2), 3, int);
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
            draw_image_call(ctx, memory, g, img, Some(rect_points(n(2), n(3), n(4), n(5))), Some(src), a.h(11))
        }
        // (g, image, points, count, src x, y, w, h, unit, attributes, callback, data)
        "GdipDrawImagePointsRect" | "GdipDrawImagePointsRectI" => {
            if a.u(3) != 3 {
                return Some(INVALID_PARAMETER);
            }
            let p = read_points(memory, a.p(2), 3, int);
            let src = to_pixels(RectF::new(n(4), n(5), n(6), n(7)), a.u(8));
            draw_image_call(ctx, memory, g, img, Some([p[0], p[1], p[2]]), Some(src), a.h(9))
        }
        _ => return None,
    })
}

/// A source rectangle in a unit, in pixels.
fn to_pixels(r: RectF, unit: u32) -> RectF {
    let f = if unit == UNIT_WORLD { 1.0 } else { unit_pixels(unit) };
    RectF::new(r.x * f, r.y * f, r.w * f, r.h * f)
}
