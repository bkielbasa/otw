//! LoadImage(IMAGE_BITMAP) of a bitmap resource or a `.bmp` file, as
//! Windows gives it (#2554, measured: `scripts/windows-oracle/npp2554.c`,
//! run 52387855603, Windows Server 2022 and 2025 alike). Notepad++ loads
//! its toolbar's 16 x 16 pictures so, at 20 x 20 on a 125 % screen.
//!
//! - cx and cy scale it, a side of 0 the picture's own (LR_DEFAULTSIZE
//!   changes nothing): the nearest pixel ([`gdi::scaled_surface`]), but
//!   of 32 bits blended between its pixels, corner on corner, its alpha
//!   too, which the bitmap keeps.
//! - LR_LOADMAP3DCOLORS puts the window colours into the table of a 4 or
//!   8-bit one: 0x808080 the shadow, 0xC0C0C0 the face, 0xDFDFDF the
//!   light. LR_LOADTRANSPARENT makes one entry the window's colour, or
//!   with LR_LOADMAP3DCOLORS the face's, and then nothing else is
//!   mapped: the entry the low bits of the picture's first byte name,
//!   so the bottom left pixel's of 8 bits and the one right of it of 4.
//!   One of 1, 24 or 32 bits keeps its colours.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const LR_LOADFROMFILE: u32 = 0x10;
const LR_LOADTRANSPARENT: u32 = 0x20;
const LR_LOADMAP3DCOLORS: u32 = 0x1000;

/// LoadImage(`instance`, the name at `name_va`, IMAGE_BITMAP, `cx`, `cy`,
/// `flags`): the bitmap, 0 when there is none.
pub(super) fn load_image_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u64, (cx, cy): (i32, i32), flags: u32) -> u32 {
    let prepare = |info: &mut gdi::DibInfo, data: &[u8]| {
        load_colours(info, data, flags);
        info.bpp == 32
    };
    let picture = if flags & LR_LOADFROMFILE != 0 {
        let path = crate::win32::crt::read_path_at(ctx, memory, name_va);
        let bytes = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok());
        bytes.and_then(|bytes| gdi::prepared_bmp_file(&bytes, prepare))
    } else if instance == 0 {
        super::system_bitmaps::picture(&res_name_at(memory, name_va))
    } else {
        let name = res_name_at(memory, name_va);
        find_resource_any(ctx, memory, instance, &ResName::Id(2), &name).and_then(|(va, _)| gdi::prepared_dib(memory, va, None, prepare))
    };
    let Some(picture) = picture else { return 0 };
    let (w, h) = (if cx > 0 { cx } else { picture.width }, if cy > 0 { cy } else { picture.height });
    // (The program's cx and cy: a picture larger than a surface may be is
    // NULL, as Windows fails it, #350.)
    if (w, h) != (picture.width, picture.height) && !gfx::surface_fits(w, h) {
        ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
        return 0;
    }
    let picture = if picture.alpha { blended(&picture, w, h) } else { gdi::scaled_surface(&picture, w, h) };
    gdi::insert_bitmap(ctx, picture)
}

/// LR_LOADMAP3DCOLORS and LR_LOADTRANSPARENT in a DIB's colour table.
fn load_colours(info: &mut gdi::DibInfo, data: &[u8], flags: u32) {
    if !matches!(info.bpp, 4 | 8) {
        return;
    }
    let mapped = flags & LR_LOADMAP3DCOLORS != 0;
    if flags & LR_LOADTRANSPARENT != 0 {
        let index = data.first().map_or(0, |&byte| usize::from(byte) & ((1 << info.bpp) - 1));
        if let Some(colour) = info.colors.get_mut(index) {
            // COLOR_3DFACE, COLOR_WINDOW.
            *colour = sys_color(if mapped { 15 } else { 5 });
        }
    } else if mapped {
        for colour in &mut info.colors {
            // COLOR_3DSHADOW, COLOR_3DFACE, COLOR_3DLIGHT.
            *colour = match *colour {
                0x808080 => sys_color(16),
                0xC0C0C0 => sys_color(15),
                0xDFDFDF => sys_color(22),
                other => other,
            };
        }
    }
}

/// `picture` (0xAARRGGBB) at `width` x `height`, each pixel blended of
/// the four round it, the corners on the corners (4 across to 5: 0, 3/4,
/// 1 1/2, 2 1/4, 3), across and then down, rounded down each time. Windows' own is up
/// to 2 of 255 off where the steps are no whole parts of 256 (4 to 8).
fn blended(picture: &Surface, width: i32, height: i32) -> Surface {
    if (width, height) == (picture.width, picture.height) || picture.width <= 0 || picture.height <= 0 {
        return picture.clone();
    }
    // A new pixel's place: the pixel before it, and how far on of `steps`.
    let place = |at: i32, new: i32, old: i32| {
        let steps = i64::from((new - 1).max(1));
        let on = i64::from(at) * i64::from(old - 1);
        ((on / steps) as i32, on % steps, steps)
    };
    let mut out = Surface::with_alpha(width, height);
    for y in 0..height {
        let (top, down, rows) = place(y, height, picture.height);
        for x in 0..width {
            let (left, across, columns) = place(x, width, picture.width);
            let corner = |dx: i32, dy: i32| picture.get((left + dx).min(picture.width - 1), (top + dy).min(picture.height - 1)).unwrap_or(0);
            let corners = [[corner(0, 0), corner(1, 0)], [corner(0, 1), corner(1, 1)]];
            let channel = |shift: u32| {
                let [above, below] = corners.map(|row| {
                    let [left, right] = row.map(|colour| i64::from(colour >> shift & 0xFF));
                    (left * (columns - across) + right * across) / columns
                });
                (((above * (rows - down) + below * down) / rows) as u32) << shift
            };
            out.put(x, y, channel(24) | channel(16) | channel(8) | channel(0));
        }
    }
    out
}
