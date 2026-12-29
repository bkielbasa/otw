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
//! - LR_CREATEDIBSECTION gives a DIB section of the picture's own depth,
//!   and CopyImage of a bitmap a new one (#2882, measured:
//!   `scripts/windows-oracle/dib2882.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const LR_COPYDELETEORG: u32 = 0x8;
const LR_CREATEDIBSECTION: u32 = 0x2000;
const LR_LOADFROMFILE: u32 = 0x10;
const LR_LOADTRANSPARENT: u32 = 0x20;
const LR_LOADMAP3DCOLORS: u32 = 0x1000;

/// LoadImage(`instance`, the name at `name_va`, IMAGE_BITMAP, `cx`, `cy`,
/// `flags`): the bitmap, 0 when there is none.
pub(super) fn load_image_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u64, (cx, cy): (i32, i32), flags: u32) -> u32 {
    let mut layout = None;
    let prepare = |info: &mut gdi::DibInfo, data: &[u8]| {
        load_colours(info, data, flags);
        let colors = if info.bpp <= 8 { info.colors.clone() } else { Vec::new() };
        layout = Some(Layout { bpp: info.bpp, colors, masks: info.masks });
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
    match layout.filter(|_| flags & LR_CREATEDIBSECTION != 0) {
        Some(layout) => insert_section(ctx, memory, picture, layout),
        None => gdi::insert_bitmap(ctx, picture),
    }
}

/// CopyImage(image, type, cx, cy, flags) of a bitmap (type 0): always
/// another one, of `cx` x `cy` where given. With LR_CREATEDIBSECTION a
/// DIB section, of the source's depth when that is one and of 32 bits
/// otherwise; without it a bitmap with no bits of the program's, whatever
/// the source (LR_COPYRETURNORG too). Another type keeps its handle.
pub(crate) fn copy_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let (source, kind, cx, cy, flags) = (args[0], args[1], args[2] as i32, args[3] as i32, args[4]);
    if kind != 0 {
        return source;
    }
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        // (The program may have written a section's bits since.)
        gdi::sync_in(memory, &mut shared, source);
        match shared.gdi.objects.get(&source) {
            Some(gdi::GdiObject::Bitmap(bitmap)) => {
                let layout = bitmap.dib.as_ref().map(|d| Layout { bpp: d.bpp, colors: d.colors.clone(), masks: d.masks });
                Some((bitmap.surface.clone(), layout))
            }
            _ => None,
        }
    };
    let Some((picture, layout)) = found else {
        ctx.shared.borrow_mut().last_error = 6; // ERROR_INVALID_HANDLE
        return 0;
    };
    let (w, h) = (if cx > 0 { cx } else { picture.width }, if cy > 0 { cy } else { picture.height });
    if (w, h) != (picture.width, picture.height) && !gfx::surface_fits(w, h) {
        ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
        return 0;
    }
    // (A bitmap that is no section has 32 bits.)
    let thirty_two = layout.as_ref().map_or(true, |l| l.bpp == 32);
    let picture = if thirty_two { blended(&picture, w, h) } else { gdi::scaled_surface(&picture, w, h) };
    let copy = if flags & LR_CREATEDIBSECTION != 0 {
        insert_section(ctx, memory, picture, layout.unwrap_or(Layout { bpp: 32, colors: Vec::new(), masks: None }))
    } else {
        gdi::insert_bitmap(ctx, picture)
    };
    if copy != 0 && flags & LR_COPYDELETEORG != 0 {
        let _ = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::named("DeleteObject"), &[source], 0);
    }
    copy
}

/// How a DIB section's pixels are laid out.
struct Layout {
    bpp: u16,
    colors: Vec<Rgb>,
    masks: Option<(u32, u32, u32)>,
}

/// A bottom-up DIB section holding `picture`: its bits are on the
/// process's heap, as CreateDIBSection's.
fn insert_section(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut picture: Surface, layout: Layout) -> u32 {
    let Layout { bpp, colors, mut masks } = layout;
    if bpp == 16 && masks.is_none() {
        masks = Some(gdi::MASKS_555);
    }
    let stride = (picture.width.max(0) as usize * usize::from(bpp)).div_ceil(32) * 4;
    let mut rows = vec![0u8; stride * picture.height.max(0) as usize];
    for (y, row) in rows.chunks_mut(stride.max(1)).enumerate() {
        let at = picture.height - 1 - y as i32;
        for x in 0..picture.width {
            put_pixel(row, x as usize, bpp, picture.get(x, at).unwrap_or(0), &colors, masks);
        }
    }
    let Some(bits) = crate::win32::vmem::heap_alloc(ctx, memory, (rows.len() as u32).max(4)).filter(|&bits| bits != 0) else {
        return 0;
    };
    let _ = memory.write_bytes(bits, &rows);
    let section = gdi::DibSection { bits, bpp, width: picture.width, height: picture.height, colors, masks };
    picture.alpha = gdi::has_alpha_byte(&section);
    ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: picture, dib: Some(section) }))
}

/// Pixel `x` of a DIB row of `bpp` bits.
fn put_pixel(row: &mut [u8], x: usize, bpp: u16, colour: u32, colors: &[Rgb], masks: Option<(u32, u32, u32)>) {
    let index = || colors.iter().position(|&c| c == colour & 0x00FF_FFFF).unwrap_or(0) as u8;
    let packed = |mask: u32, channel: u32| {
        let width = mask.count_ones().min(8);
        if width == 0 { 0 } else { (channel >> (8 - width)) << mask.trailing_zeros() }
    };
    match bpp {
        1 => row[x / 8] |= (index() & 1) << (7 - x % 8),
        4 => row[x / 2] |= (index() & 15) << if x % 2 == 0 { 4 } else { 0 },
        8 => row[x] = index(),
        16 => {
            let (r, g, b) = masks.unwrap_or(gdi::MASKS_555);
            let value = packed(r, colour >> 16 & 0xFF) | packed(g, colour >> 8 & 0xFF) | packed(b, colour & 0xFF);
            row[x * 2..x * 2 + 2].copy_from_slice(&(value as u16).to_le_bytes());
        }
        24 => row[x * 3..x * 3 + 3].copy_from_slice(&colour.to_le_bytes()[..3]),
        32 => row[x * 4..x * 4 + 4].copy_from_slice(&colour.to_le_bytes()),
        _ => {}
    }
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
