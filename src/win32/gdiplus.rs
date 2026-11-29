//! GDI+'s flat API, the part programs use to load pictures as bitmaps
//! (WiX's bootstrapper applications show their logo this way): start-up,
//! bitmaps from PNG files and streams, GDI bitmaps made from them, and
//! GDI+'s memory functions. Decoding is `png`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{gfx::Surface, png::Rgba, ApiContext, ApiOutcome, GuestMemory};

/// GpStatus.
const OK: u32 = 0;
const INVALID_PARAMETER: u32 = 2;
const OUT_OF_MEMORY: u32 = 3;
const FILE_NOT_FOUND: u32 = 10;
const UNKNOWN_IMAGE_FORMAT: u32 = 13;

#[derive(Debug, Default)]
pub struct GdiplusState {
    /// Images by their GpImage pointer.
    images: HashMap<u32, Rgba>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GdiplusShutdown" | "GdipDisposeImage" | "GdipAlloc" | "GdipFree" | "GdiplusNotificationHook"
        | "GdiplusNotificationUnhook" => 1,
        "GdipCreateBitmapFromFile" | "GdipCreateBitmapFromStream" | "GdipCloneImage" | "GdipGetImageWidth"
        | "GdipGetImageHeight" => 2,
        "GdiplusStartup" | "GdipCreateHBITMAPFromBitmap" => 3,
        _ => return None,
    })
}

fn add_image(ctx: &ApiContext, image: Rgba) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.heap.alloc(16).unwrap_or(0);
    if handle != 0 {
        shared.gdiplus.images.insert(handle, image);
    }
    handle
}

/// The picture in `bytes`, as GDI+ status and image.
fn decode(bytes: &[u8]) -> Result<Rgba, u32> {
    crate::win32::png::decode(bytes).ok_or(UNKNOWN_IMAGE_FORMAT)
}

/// The whole of an IStream, read through its vtable (Read is method 3).
fn read_stream<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, stream: u32) -> Option<Vec<u8>> {
    let size = memory.ptr_size();
    let vtable = memory.read_ptr(stream)? as u32;
    let read = memory.read_ptr(vtable + 3 * size)? as u32;
    let buffer = ctx.shared.borrow_mut().heap.alloc(0x1_0004)?;
    let mut data = Vec::new();
    loop {
        let _ = memory.write_u32(buffer + 0x1_0000, 0);
        let status = memory.call_guest(read, &[stream, buffer, 0x1_0000, buffer + 0x1_0000]);
        let got = memory.read_u32(buffer + 0x1_0000).unwrap_or(0);
        data.extend(memory.read_bytes(buffer, got as usize).unwrap_or_default());
        if status.is_none_or(|s| s & 0x8000_0000 != 0) || got == 0 || data.len() > 64 << 20 {
            break;
        }
    }
    ctx.shared.borrow_mut().heap.free(buffer);
    Some(data)
}

/// A GDI bitmap of the image over `background` (ARGB): alpha blended.
fn to_surface(image: &Rgba, background: u32) -> Surface {
    let mut surface = Surface::new(image.width as i32, image.height as i32, 32);
    let (br, bg, bb) = ((background >> 16) & 0xFF, (background >> 8) & 0xFF, background & 0xFF);
    for (out, &[r, g, b, a]) in surface.pixels.iter_mut().zip(&image.pixels) {
        let mix = |c: u8, under: u32| (c as u32 * a as u32 + under * (255 - a as u32)) / 255;
        *out = mix(r, br) << 16 | mix(g, bg) << 8 | mix(b, bb);
    }
    surface
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let value = match name {
        // (&token, input, &output): nothing runs in the background. A
        // program that asks for no background thread gets the hooks it is
        // to call instead (output).
        "GdiplusStartup" => {
            if args[0] == 0 || args[1] == 0 {
                INVALID_PARAMETER
            } else {
                let _ = memory.write_ptr(args[0], 1);
                let size = memory.ptr_size();
                let suppress = memory.read_u32(args[1] + 2 * size).unwrap_or(0) != 0;
                if args[2] != 0 {
                    let hook = if suppress { crate::win32::kernel32::import_thunk(ctx, "gdiplus.dll", "GdiplusNotificationHook").unwrap_or(0) } else { 0 };
                    let unhook = if suppress { crate::win32::kernel32::import_thunk(ctx, "gdiplus.dll", "GdiplusNotificationUnhook").unwrap_or(0) } else { 0 };
                    let _ = memory.write_ptr(args[2], u64::from(hook));
                    let _ = memory.write_ptr(args[2] + size, u64::from(unhook));
                }
                OK
            }
        }
        "GdiplusNotificationHook" => {
            let _ = memory.write_ptr(args[0], 1);
            OK
        }
        "GdiplusNotificationUnhook" => 0,
        "GdiplusShutdown" => 0,
        "GdipAlloc" => ctx.shared.borrow_mut().heap.alloc(args[0]).unwrap_or(0),
        "GdipFree" => {
            if args[0] != 0 {
                ctx.shared.borrow_mut().heap.free(args[0]);
            }
            0
        }
        // (file name, &bitmap)
        "GdipCreateBitmapFromFile" => {
            let path = crate::win32::unicode::wide_to_ansi(&crate::win32::unicode::read_wstr(memory, args[0]));
            match crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::read(host).ok()) {
                None => FILE_NOT_FOUND,
                Some(bytes) => match decode(&bytes) {
                    Ok(image) => {
                        let _ = memory.write_ptr(args[1], u64::from(add_image(ctx, image)));
                        OK
                    }
                    Err(status) => status,
                },
            }
        }
        // (stream, &bitmap)
        "GdipCreateBitmapFromStream" => match read_stream(ctx, memory, args[0]).map(|b| decode(&b)) {
            Some(Ok(image)) => {
                let _ = memory.write_ptr(args[1], u64::from(add_image(ctx, image)));
                OK
            }
            Some(Err(status)) => status,
            None => INVALID_PARAMETER,
        },
        "GdipCloneImage" => {
            let image = ctx.shared.borrow().gdiplus.images.get(&args[0]).cloned();
            match image {
                Some(image) => {
                    let _ = memory.write_ptr(args[1], u64::from(add_image(ctx, image)));
                    OK
                }
                None => INVALID_PARAMETER,
            }
        }
        "GdipGetImageWidth" | "GdipGetImageHeight" => {
            let size = ctx.shared.borrow().gdiplus.images.get(&args[0]).map(|i| if name.ends_with("Width") { i.width } else { i.height });
            match size {
                Some(size) => {
                    let _ = memory.write_u32(args[1], size);
                    OK
                }
                None => INVALID_PARAMETER,
            }
        }
        // (bitmap, &HBITMAP, background ARGB)
        "GdipCreateHBITMAPFromBitmap" => {
            let image = ctx.shared.borrow().gdiplus.images.get(&args[0]).cloned();
            match image {
                Some(image) => {
                    let handle = crate::win32::gdi::insert_bitmap(ctx, to_surface(&image, args[2]));
                    let _ = memory.write_ptr(args[1], u64::from(handle));
                    if handle == 0 {
                        OUT_OF_MEMORY
                    } else {
                        OK
                    }
                }
                None => INVALID_PARAMETER,
            }
        }
        "GdipDisposeImage" => {
            let known = ctx.shared.borrow_mut().gdiplus.images.remove(&args[0]).is_some();
            if known {
                ctx.shared.borrow_mut().heap.free(args[0]);
                OK
            } else {
                INVALID_PARAMETER
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn pictures_blend_over_the_background() {
        let image = Rgba { width: 2, height: 1, pixels: vec![[255, 0, 0, 255], [0, 0, 255, 0]] };
        let surface = to_surface(&image, 0xFF00_FF00);
        assert_eq!(surface.pixels, [0xFF0000, 0x00FF00]);
        let half = Rgba { width: 1, height: 1, pixels: vec![[255, 255, 255, 128]] };
        assert_eq!(to_surface(&half, 0xFF00_0000).pixels, [0x808080]);
    }

    #[test]
    fn images_come_and_go() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let image = add_image(&ctx, Rgba { width: 3, height: 2, pixels: vec![[0, 0, 0, 255]; 6] });
        let call = |memory: &mut _, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&mut memory, "GdipGetImageWidth", &[image, 0x100]), OK);
        assert_eq!(memory.read_u32(0x100), Some(3));
        assert_eq!(call(&mut memory, "GdipCreateHBITMAPFromBitmap", &[image, 0x104, 0]), OK);
        assert_ne!(memory.read_u32(0x104), Some(0));
        assert_eq!(call(&mut memory, "GdipDisposeImage", &[image]), OK);
        assert_eq!(call(&mut memory, "GdipDisposeImage", &[image]), INVALID_PARAMETER);
        assert_eq!(call(&mut memory, "GdipCreateBitmapFromFile", &[0x200, 0x104]), FILE_NOT_FOUND);
    }
}
