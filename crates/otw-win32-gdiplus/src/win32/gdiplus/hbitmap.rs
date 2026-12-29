//! GdipCreateHBITMAPFromBitmap's bitmap, as Windows makes it (#2844;
//! `hbm2844.c`): a bottom-up 32-bit DIB section of premultiplied pixels
//! that keep the picture's alpha. The background's colour shows through
//! by what each pixel lets through; the background's own alpha is not
//! looked at. WinDirStat gives such bitmaps to image lists and icons.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::image::{premultiply, Bitmap};
use super::{gdi, ApiContext, GuestMemory};

/// A pixel (straight ARGB) over `background`'s colour, premultiplied, with
/// the pixel's own alpha.
fn over(background: u32, pixel: u32) -> u32 {
    let through = 255 - (pixel >> 24);
    let front = premultiply(pixel);
    let channel = |shift: u32| {
        let behind = ((background >> shift & 0xFF) * through + 127) / 255;
        ((front >> shift & 0xFF) + behind).min(255) << shift
    };
    front & 0xFF00_0000 | channel(16) | channel(8) | channel(0)
}

/// The HBITMAP of `image`; 0 where there is no memory for one.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, image: &Bitmap, background: u32) -> u32 {
    // A BITMAPINFOHEADER, and after it where the section's bits are.
    let Some(info) = crate::win32::vmem::heap_alloc(ctx, memory, 48) else { return 0 };
    let mut header = [0u8; 48];
    header[..4].copy_from_slice(&40u32.to_le_bytes());
    header[4..8].copy_from_slice(&image.width.to_le_bytes());
    header[8..12].copy_from_slice(&image.height.to_le_bytes());
    header[12..14].copy_from_slice(&1u16.to_le_bytes());
    header[14..16].copy_from_slice(&32u16.to_le_bytes());
    let _ = memory.write_bytes(info, &header);
    let handle = gdi(ctx, memory, "GDI32.dll", "CreateDIBSection", &[0, info, 0, info + 40, 0, 0]);
    let bits = memory.read_u32(info + 40).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(info);
    if handle == 0 || bits == 0 {
        return 0;
    }
    let rows = image.pixels.chunks_exact(image.width.max(1) as usize).rev();
    let pixels: Vec<u8> = rows.flatten().flat_map(|&p| over(background, p).to_le_bytes()).collect();
    let _ = memory.write_bytes(bits, &pixels);
    handle
}
