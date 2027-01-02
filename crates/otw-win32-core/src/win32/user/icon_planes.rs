//! The bitmaps a program's own icons and cursors are made of
//! (CreateIconIndirect, CreateIcon, CreateCursor) and those loaded from
//! icon images (LoadIcon, LoadImage, LoadCursor, CreateIconFromResource,
//! ExtractIcon, #2106), kept by handle; DrawIcon / DrawIconEx of them as
//! Windows draws them, GetIconInfo of them and their copies (#2081,
//! #2106, measured: `scripts/windows-oracle/icon2081.c`, `icon2106.c`):
//!
//! - DI_NORMAL: the AND mask ANDed onto the destination, then the image
//!   (the colour bitmap, or a monochrome icon's XOR plane) XORed onto it.
//!   Where the mask is 1 the destination XOR the colour shows; a
//!   monochrome icon's AND 1 / XOR 1 pixels invert it. A 32-bit colour
//!   bitmap with any alpha set is blended by its alpha instead
//!   (premultiplied; alpha 0 leaves the destination), the mask not used.
//! - DI_MASK alone: the mask copied, 0 black and 1 white.
//! - DI_IMAGE alone: the image copied, whatever the mask or alpha.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::Arc;

use crate::win32::{gdi, gfx, gfx::Surface, ApiContext, GuestMemory, GuestMemoryAt};

pub const DI_MASK: u32 = 0x0001;
pub const DI_IMAGE: u32 = 0x0002;
pub const DI_NORMAL: u32 = 0x0003;

/// An icon's or cursor's two planes, rows top-down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPlanes {
    pub width: i32,
    pub height: i32,
    /// The AND mask: true where it is 1.
    pub and: Vec<bool>,
    /// The image: the colour bitmap's pixels (0xAARRGGBB as the bitmap
    /// keeps them), a monochrome icon's XOR plane as black and white.
    pub image: Vec<u32>,
    /// A 32-bit colour bitmap with some alpha set: drawn by its alpha.
    pub alpha: bool,
    /// Its colours premultiplied by their alpha (a program's bitmap, as
    /// Windows keeps one); else straight, as an icon image has them and
    /// GetIconInfo gives them back (icon2106.c), premultiplied to draw.
    pub premultiplied: bool,
    /// No colour bitmap: GetIconInfo gives a mask twice as tall, AND
    /// above XOR (a mask alone, CreateIcon of one bit, CreateCursor, a
    /// 1-bit image of black and white, icon2106.c).
    pub mono: bool,
    /// A cursor's hot spot; None for an icon (its centre).
    pub hot: Option<(i32, i32)>,
}

impl IconPlanes {
    /// CreateIconIndirect's: a mask bitmap (set bits white) and a colour
    /// bitmap, or with no colour bitmap a mask twice as tall, AND above
    /// XOR.
    pub fn of_bitmaps(mask: &Surface, colour: Option<&Surface>) -> Option<IconPlanes> {
        let set = |x: i32, y: i32| mask.get(x, y).is_some_and(|p| p & 0xFF_FFFF != 0);
        let (width, height) = match colour {
            Some(colour) => (colour.width, colour.height),
            None => (mask.width, mask.height / 2),
        };
        if width <= 0 || height <= 0 || width > 512 || height > 512 {
            return None;
        }
        let points = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        let and = points().map(|(x, y)| set(x, y)).collect();
        let (image, alpha) = match colour {
            Some(colour) => {
                let image: Vec<u32> = points().map(|(x, y)| colour.get(x, y).unwrap_or(0)).collect();
                let alpha = colour.alpha && colour.bits_per_pixel == 32 && image.iter().any(|p| p >> 24 != 0);
                (image, alpha)
            }
            None => (points().map(|(x, y)| if set(x, y + height) { 0xFF_FFFF } else { 0 }).collect(), false),
        };
        Some(IconPlanes { width, height, and, image, alpha, premultiplied: true, mono: colour.is_none(), hot: None })
    }

    /// An icon image's (an `RT_ICON` resource, an `.ico` file's image, an
    /// `RT_CURSOR`'s after its hot spot): a DIB twice as tall, its XOR
    /// colours of 1, 4, 8, 24 or 32 bits bottom-up, then its AND mask
    /// (#2106, measured: `icon2106.c`). A 32-bit one with any alpha set
    /// is drawn by its alpha (straight), one with all 0 by its mask; a
    /// 1-bit one of black and white is monochrome. A PNG image (Vista's
    /// 256-pixel ones) is a 32-bit one of its straight colours and alpha,
    /// its mask 1 where the alpha is 0 (#2111, measured: `icon2111.c`).
    /// None for what is no such image.
    pub fn of_dib(dib: &[u8]) -> Option<IconPlanes> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(dib.get(at..at + 2)?.try_into().ok()?) as usize);
        let u32_at = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?) as usize);
        if crate::win32::png::is_png(dib) {
            return IconPlanes::of_png(dib);
        }
        let header = u32_at(0)?;
        let (width, height, bits) = (u32_at(4)? as i32, u32_at(8)? as i32 / 2, u16_at(14)?);
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) || ![1, 4, 8, 24, 32].contains(&bits) {
            return None;
        }
        let colours = if bits <= 8 {
            match u32_at(32)? {
                0 => 1 << bits,
                n => n.min(1 << bits),
            }
        } else {
            0
        };
        let entry = |index: usize| -> u32 {
            let at = header + index * 4;
            dib.get(at..at + 3).map_or(0, |c| (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32)
        };
        let xor = header.checked_add(colours * 4)?;
        let (w, h) = (width as usize, height as usize);
        let xor_stride = (w * bits + 31) / 32 * 4;
        let and = xor + xor_stride * h;
        let and_stride = (w + 31) / 32 * 4;
        if dib.len() < and + and_stride * h {
            return None;
        }
        let (mut mask, mut image) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h));
        for y in 0..h {
            let (line, row) = (xor + (h - 1 - y) * xor_stride, and + (h - 1 - y) * and_stride);
            for x in 0..w {
                mask.push(dib[row + x / 8] >> (7 - x % 8) & 1 != 0);
                image.push(match bits {
                    1 | 4 | 8 => {
                        let bit = x * bits;
                        entry((dib[line + bit / 8] >> (8 - bits - bit % 8)) as usize & ((1 << bits) - 1))
                    }
                    _ => {
                        let at = line + x * (bits / 8);
                        let alpha = if bits == 32 { (dib[at + 3] as u32) << 24 } else { 0 };
                        alpha | (dib[at + 2] as u32) << 16 | (dib[at + 1] as u32) << 8 | dib[at] as u32
                    }
                });
            }
        }
        let alpha = bits == 32 && image.iter().any(|p| p >> 24 != 0);
        let mono = bits == 1 && colours == 2 && entry(0) == 0 && entry(1) == 0xFF_FFFF;
        Some(IconPlanes { width, height, and: mask, image, alpha, premultiplied: false, mono, hot: None })
    }

    /// A PNG icon image's: drawn by its alpha, its colours straight as
    /// the file has them (GetIconInfo gives 0x80123456 back of 0x123456 at
    /// 0x80), the mask 1 only where the alpha is 0 (0x40 is still 0).
    fn of_png(png: &[u8]) -> Option<IconPlanes> {
        let decoded = crate::win32::png::decode(png)?;
        let (width, height) = (decoded.width as i32, decoded.height as i32);
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let image: Vec<u32> = decoded.pixels.iter().map(|&[r, g, b, a]| (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32).collect();
        let and = decoded.pixels.iter().map(|&[.., a]| a == 0).collect();
        let alpha = image.iter().any(|p| p >> 24 != 0);
        Some(IconPlanes { width, height, and, image, alpha, premultiplied: false, mono: false, hot: None })
    }

    /// These planes `width` x `height` (nearest neighbour), a hot spot
    /// moved with them.
    pub fn scaled(&self, width: i32, height: i32) -> IconPlanes {
        if (width, height) == (self.width, self.height) || !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return self.clone();
        }
        let at = |x: i32, y: i32| ((y * self.height / height) * self.width + x * self.width / width) as usize;
        let points = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        IconPlanes {
            width,
            height,
            and: points().map(|(x, y)| self.and[at(x, y)]).collect(),
            image: points().map(|(x, y)| self.image[at(x, y)]).collect(),
            // (Rounded: a 32-pixel cursor's 3, 5 at 16 is 2, 3, icon2111.c.)
            hot: self.hot.map(|(x, y)| ((x * width + self.width / 2) / self.width, (y * height + self.height / 2) / self.height)),
            ..self.clone()
        }
    }

    /// CreateIcon's (one plane, one bit) and CreateCursor's: monochrome
    /// AND and XOR planes, each row padded to a WORD.
    pub fn of_bits(width: i32, height: i32, and: &[u8], xor: &[u8]) -> Option<IconPlanes> {
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let stride = (width as usize).div_ceil(16) * 2;
        let bit = |plane: &[u8], x: i32, y: i32| plane.get(y as usize * stride + x as usize / 8).is_some_and(|&b| b >> (7 - x % 8) & 1 != 0);
        let points = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        Some(IconPlanes {
            width,
            height,
            and: points().map(|(x, y)| bit(and, x, y)).collect(),
            image: points().map(|(x, y)| if bit(xor, x, y) { 0xFF_FFFF } else { 0 }).collect(),
            alpha: false,
            premultiplied: false,
            mono: true,
            hot: None,
        })
    }

    /// An icon OTW has only an image of (the system's): its pixels
    /// shown with the mask 0, the rest black with the mask 1.
    pub fn of_image(image: &crate::win32::icon::IconImage) -> IconPlanes {
        let (width, height) = (image.width.max(0), image.height.max(0));
        let pixel = |at: usize| image.pixels.get(at).copied().flatten();
        let count = (width * height) as usize;
        IconPlanes {
            width,
            height,
            and: (0..count).map(|at| pixel(at).is_none()).collect(),
            image: (0..count).map(|at| pixel(at).unwrap_or(0)).collect(),
            alpha: false,
            premultiplied: false,
            mono: false,
            hot: None,
        }
    }

    /// What it draws at its pixel (x, y) over `under` (0x00RRGGBB) with
    /// DrawIconEx's `flags` (none of DI_MASK and DI_IMAGE: DI_NORMAL).
    pub fn pixel(&self, x: i32, y: i32, under: u32, flags: u32) -> u32 {
        self.pixel_argb(x, y, under & 0xFF_FFFF, flags) & 0xFF_FFFF
    }

    /// [`IconPlanes::pixel`] keeping the destination's and alpha icon's
    /// top alpha byte (`icon2106.c`, `icon2934.c`: `Surface::put` drops
    /// it on non-alpha surfaces and keeps it on 32-bit DIB sections).
    pub fn pixel_argb(&self, x: i32, y: i32, under: u32, flags: u32) -> u32 {
        let at = (y * self.width + x) as usize;
        let (and, image) = (self.and.get(at).copied().unwrap_or(true), self.image.get(at).copied().unwrap_or(0));
        match flags & DI_NORMAL {
            DI_MASK => {
                if and {
                    0xFF_FFFF
                } else {
                    0
                }
            }
            DI_IMAGE => if self.alpha { image } else { image & 0xFF_FFFF },
            // (Alpha 0 leaves the destination whatever the colour there,
            // measured: not added to it.)
            _ if self.alpha && image >> 24 == 0 => under,
            _ if self.alpha => {
                // Premultiplied: the colour plus what it leaves of the
                // destination. An icon image's straight colours are
                // premultiplied first, rounded down (0x123456 at 0x80
                // over 0x00FF00: 0x09992B, icon2106.c).
                let a = image >> 24;
                let out_a = (a + ((under >> 24) * (255 - a) + 127) / 255).min(255);
                let colour = |shift: u32| if self.premultiplied { image >> shift & 0xFF } else { (image >> shift & 0xFF) * a / 255 };
                let channel = |shift: u32| (colour(shift) + ((under >> shift & 0xFF) * (255 - a) + 127) / 255).min(255) << shift;
                out_a << 24 | channel(16) | channel(8) | channel(0)
            }
            _ => (if and { under } else { 0 }) ^ (image & 0xFF_FFFF),
        }
    }
}

#[derive(Default)]
struct KeptIconPlanes(HashMap<u32, Arc<IconPlanes>>);

/// A loaded icon's own 16-pixel image, beside the one it was loaded at
/// (LoadIcon's 32 pixels): drawn at 16 or less, as OTW draws its small
/// image there.
#[derive(Default)]
struct KeptSmallIconPlanes(HashMap<u32, Arc<IconPlanes>>);

/// Where an icon or cursor of a module's resources came from, as
/// GetIconInfoEx tells it (#2111, measured: `icon2111.c`): its resource
/// id (0 for a name), its module's whole path (GetModuleFileNameW's; the
/// system's icons: `USER32`), its resource name (empty for an id). A
/// copy, one of an icon image's bytes or of a file has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IconOrigin {
    pub id: u16,
    pub module: Vec<u16>,
    pub name: Vec<u16>,
}

#[derive(Default)]
struct KeptIconOrigins(HashMap<u32, IconOrigin>);

/// Keep where icon or cursor `handle` came from.
pub fn remember_icon_origin(ctx: &ApiContext, handle: u32, origin: IconOrigin) {
    ctx.shared.borrow_mut().ext.get_mut::<KeptIconOrigins>().0.insert(handle, origin);
}

/// Where icon or cursor `handle` came from, if OTW knows.
pub fn icon_origin(ctx: &ApiContext, handle: u32) -> Option<IconOrigin> {
    ctx.shared.borrow().ext.find::<KeptIconOrigins>()?.0.get(&handle).cloned()
}

/// Keep `planes` as icon or cursor `handle`'s.
pub fn remember_icon_planes(ctx: &ApiContext, handle: u32, planes: IconPlanes) {
    ctx.shared.borrow_mut().ext.get_mut::<KeptIconPlanes>().0.insert(handle, Arc::new(planes));
}

/// Keep `planes` as the small image of icon `handle`.
pub fn remember_small_icon_planes(ctx: &ApiContext, handle: u32, planes: IconPlanes) {
    ctx.shared.borrow_mut().ext.get_mut::<KeptSmallIconPlanes>().0.insert(handle, Arc::new(planes));
}

/// Keep the planes of icon image `dib` (an `RT_ICON` or an `.ico`
/// file's image, [`IconPlanes::of_dib`]) as `handle`'s at `size` pixels
/// square (0: its own), with a cursor's hot spot; `small`: its 16-pixel
/// image (#2106).
pub fn remember_loaded_planes(ctx: &ApiContext, handle: u32, dib: &[u8], size: i32, hot: Option<(i32, i32)>, small: Option<&[u8]>) {
    if let Some(mut planes) = IconPlanes::of_dib(dib) {
        planes.hot = hot;
        let planes = if size > 0 { planes.scaled(size, size) } else { planes };
        remember_icon_planes(ctx, handle, planes);
    }
    if let Some(planes) = small.and_then(IconPlanes::of_dib) {
        remember_small_icon_planes(ctx, handle, planes.scaled(16, 16));
    }
}

/// The planes of icon or cursor `handle`, if it has any.
pub fn icon_planes(ctx: &ApiContext, handle: u32) -> Option<Arc<IconPlanes>> {
    ctx.shared.borrow_mut().ext.get_mut::<KeptIconPlanes>().0.get(&handle).cloned()
}

/// The planes of `handle` kept in `shared` (nothing made, for what only
/// reads it): with `small` its 16-pixel image's when it has one.
pub fn planes_in(shared: &crate::win32::SharedState, handle: u32, small: bool) -> Option<Arc<IconPlanes>> {
    let large = shared.ext.find::<KeptIconPlanes>()?.0.get(&handle).cloned()?;
    let small = small.then(|| shared.ext.find::<KeptSmallIconPlanes>().and_then(|kept| kept.0.get(&handle).cloned())).flatten();
    Some(small.unwrap_or(large))
}

/// The planes of `handle` to draw `width` pixels wide: its small image's
/// for 16 or less when it has one.
pub fn icon_planes_at(ctx: &ApiContext, handle: u32, width: i32) -> Option<Arc<IconPlanes>> {
    let large = icon_planes(ctx, handle)?;
    if (1..=16).contains(&width) {
        if let Some(small) = ctx.shared.borrow_mut().ext.get_mut::<KeptSmallIconPlanes>().0.get(&handle).cloned() {
            return Some(small);
        }
    }
    Some(large)
}

/// DestroyIcon / DestroyCursor: forget them (shared system icons stay).
pub fn forget_icon_planes(ctx: &ApiContext, handle: u32) {
    if super::system_icon_planes::is_shared(ctx, handle) {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<KeptIconPlanes>().0.remove(&handle);
    shared.ext.get_mut::<KeptSmallIconPlanes>().0.remove(&handle);
    shared.ext.get_mut::<KeptIconOrigins>().0.remove(&handle);
}

/// DrawIconEx(dc, x, y, icon, cx, cy, step, brush, flags) and DrawIcon
/// (DI_NORMAL at the system's size) of an icon or cursor: false when
/// `handle` has none. A 0 side is the system's (32) with DI_DEFAULTSIZE,
/// else the icon's own.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, handle: u32, (cx, cy): (i32, i32), flags: u32) -> bool {
    const DI_DEFAULTSIZE: u32 = 0x0008;
    let default = flags & DI_DEFAULTSIZE != 0;
    let side = |given: i32, own: i32| if given > 0 { given } else if default { 32 } else { own };
    let target_w = side(cx, 32);
    let image_planes = || {
        let shared = ctx.shared.borrow();
        let icon = shared.gui.icons.get(&handle)?;
        let img = if (1..=16).contains(&target_w) && icon.small.width > 0 { &icon.small } else { &icon.large };
        Some(Arc::new(IconPlanes::of_image(img)))
    };
    // (A system cursor: its art, #2142.)
    let Some(planes) = icon_planes_at(ctx, handle, target_w)
        .or_else(|| super::system_cursor_planes::planes(handle).map(Arc::new))
        .or_else(image_planes)
    else {
        return false;
    };
    let size = (side(cx, planes.width), side(cy, planes.height));
    draw_icon_planes(ctx, memory, hdc, x, y, &planes, size, flags);
    true
}

/// GetIconInfo(icon, &ICONINFO) of an icon or cursor with planes, and
/// GetIconInfoEx's same fields (`ex`: ICONINFOEX, its cbSize first): new
/// bitmaps of them, as Windows gives them (icon2106.c): a 1-bit mask the
/// icon's size and a 32-bit colour bitmap, or for a monochrome one no
/// colour bitmap and a mask twice as tall, AND above XOR; an icon's hot
/// spot its centre. `ex`: GetIconInfoExW's (true) or ExA's, also of an
/// icon with an image alone (the system's), with its resource id and
/// names where OTW knows them ([`IconOrigin`]; ExA cuts the module's to
/// its first character, as Windows does, icon2111.c); its cbSize less
/// than ICONINFOEX's: FALSE, ERROR_INVALID_PARAMETER. False when
/// `handle` has none.
pub fn icon_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, out: u64, ex: Option<bool>) -> bool {
    if let Some(wide) = ex {
        // ICONINFOEX: 16 bytes, two handles, a WORD and two MAX_PATH
        // strings, padded to a handle.
        let ptr = memory.ptr_size() as u32;
        let size = (16 + 2 * ptr + 2 + 2 * 260 * if wide { 2 } else { 1 }).next_multiple_of(ptr);
        if memory.read_u32_at(out).is_some_and(|given| given < size) {
            ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
            return false;
        }
    }
    let image_planes = || ctx.shared.borrow().gui.icons.get(&handle).map(|icon| Arc::new(IconPlanes::of_image(&icon.large)));
    // (A system cursor: its art's, #2142.)
    let system = || super::system_cursor_planes::planes(handle).map(Arc::new);
    let Some(planes) = icon_planes(ctx, handle).or_else(system).or_else(image_planes) else { return false };
    let (w, h) = (planes.width, planes.height);
    let mut mask = Surface::new(w, if planes.mono { 2 * h } else { h }, 1);
    let mut colour = (!planes.mono).then(|| Surface::try_with_alpha(w, h)).flatten();
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) as usize;
            if planes.and[at] {
                mask.put(x, y, 0xFF_FFFF);
            }
            match &mut colour {
                Some(colour) => {
                    // (The top byte kept: a 32-bit bitmap's alpha.)
                    if let Some(pixel) = colour.pixels.get_mut(at) {
                        *pixel = if planes.alpha { planes.image[at] } else { planes.image[at] & 0xFF_FFFF };
                    }
                }
                None if planes.image[at] & 0xFF_FFFF != 0 => mask.put(x, y + h, 0xFF_FFFF),
                None => {}
            }
        }
    }
    let mask = gdi::insert_bitmap(ctx, mask);
    let colour = colour.map_or(0, |colour| gdi::insert_bitmap(ctx, colour));
    let (hot, is_icon) = match planes.hot {
        Some(hot) => (hot, 0),
        None => ((w / 2, h / 2), 1),
    };
    // ICONINFO { BOOL fIcon; DWORD xHotspot, yHotspot; HBITMAP hbmMask,
    // hbmColor } (64-bit: the bitmaps at 16 and 24); ICONINFOEX has its
    // cbSize in front, the bitmaps at 16 and 24 (32-bit: 16 and 20).
    let x64 = memory.ptr_size() == 8;
    let (start, bitmaps) = match (ex, x64) {
        (None, false) => (0, 12),
        (None, true) => (0, 16),
        (Some(_), _) => (4, 16),
    };
    if let Some(wide) = ex {
        // wResID, szModName[MAX_PATH], szResName[MAX_PATH] after the
        // bitmaps.
        let origin = icon_origin(ctx, handle).or_else(|| super::system_cursor_planes::origin(handle)).unwrap_or_default();
        let _ = memory.write_bytes_at(out + bitmaps + 2 * memory.ptr_size() as u64, &origin_bytes(&origin, wide));
    }
    let words = [is_icon, hot.0 as u32, hot.1 as u32];
    for (n, word) in words.iter().enumerate() {
        let _ = memory.write_u32_at(out + start + 4 * n as u64, *word);
    }
    for (n, bitmap) in [mask, colour].iter().enumerate() {
        let at = out + bitmaps + n as u64 * memory.ptr_size() as u64;
        if x64 {
            let _ = memory.write_u64_at(at, u64::from(*bitmap));
        } else {
            let _ = memory.write_u32_at(at, *bitmap);
        }
    }
    true
}

/// ICONINFOEX's wResID, szModName and szResName of `origin`, wide or not:
/// each name cut to MAX_PATH with its NUL, the rest zeros. ExA's module
/// has a NUL for its second character (Windows Server 2022 and 2025 both
/// give "D\0\\a\\..." of "D:\\a\\...", and "U\0ER32" of "USER32").
pub fn origin_bytes(origin: &IconOrigin, wide: bool) -> Vec<u8> {
    let mut bytes = origin.id.to_le_bytes().to_vec();
    let mut name = |units: &[u16], first: bool| {
        let units = &units[..units.len().min(259)];
        let mut field: Vec<u8> = if wide {
            units.iter().flat_map(|u| u.to_le_bytes()).collect()
        } else {
            let mut text = crate::win32::unicode::wide_to_ansi(units);
            text.truncate(259);
            if first && text.len() > 1 {
                text[1] = 0;
            }
            text
        };
        field.resize(260 * if wide { 2 } else { 1 }, 0);
        bytes.extend(field);
    };
    name(&origin.module, true);
    name(&origin.name, false);
    bytes
}

/// CopyIcon, DuplicateIcon, CopyImage(IMAGE_ICON or IMAGE_CURSOR): another
/// handle that draws alike (icon2106.c), `size` (0: as it is) scaled to;
/// None when OTW keeps nothing of `handle` (a system cursor's shared
/// handle).
pub fn copy_icon(ctx: &ApiContext, handle: u32, (cx, cy): (i32, i32)) -> Option<u32> {
    let planes = icon_planes(ctx, handle);
    let small = ctx.shared.borrow_mut().ext.get_mut::<KeptSmallIconPlanes>().0.get(&handle).cloned();
    let pointer = super::resources::cursor_image(ctx, handle);
    let icon = ctx.shared.borrow().gui.icons.get(&handle).cloned();
    if planes.is_none() && pointer.is_none() && icon.is_none() {
        return None;
    }
    let copy = ctx.shared.borrow_mut().alloc_user_handle();
    let system_id = icon_origin(ctx, handle)
        .filter(|o| String::from_utf16_lossy(&o.module).eq_ignore_ascii_case("USER32") && super::system_icon_planes::is_system_id(o.id as u32))
        .map(|o| o.id as u32);
    if let Some(planes) = planes {
        let (w, h) = (if cx > 0 { cx } else { planes.width }, if cy > 0 { cy } else { planes.height });
        let copied = system_id
            .and_then(|id| super::system_icon_planes::planes(id, w, h))
            .unwrap_or_else(|| planes.scaled(w, h));
        remember_icon_planes(ctx, copy, copied);
    }
    if let Some(small) = small.filter(|_| cx <= 0 && cy <= 0) {
        ctx.shared.borrow_mut().ext.get_mut::<KeptSmallIconPlanes>().0.insert(copy, small);
    }
    if let Some(pointer) = pointer {
        ctx.shared.borrow_mut().ext.get_mut::<super::resources::CursorImages>().0.insert(copy, pointer);
    }
    if let Some(mut icon) = icon {
        if cx > 0 {
            icon.large = crate::win32::icon::scale(&icon.large, cx);
        }
        ctx.shared.borrow_mut().gui.icons.insert(copy, icon);
    }
    Some(copy)
}

/// Draw `planes` at (x, y) of DC `hdc`, `size` wide and high (nearest
/// neighbour), with DrawIconEx's `flags`.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon_planes(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, planes: &IconPlanes, size: (i32, i32), flags: u32) {
    let (w, h) = (size.0.max(1), size.1.max(1));
    gdi::with_dc_in(ctx, memory, hdc, |dctx| dctx.picture_reach(x, y, w, h), |target, dctx| {
        for dy in 0..h {
            for dx in 0..w {
                let (sx, sy) = (dx * planes.width / w, dy * planes.height / h);
                let (px, py) = dctx.pt(x + dx, y + dy);
                let Some(under) = target.surface.get(px, py) else { continue };
                target.plot(px, py, planes.pixel_argb(sx, sy, under, flags), gfx::R2_COPYPEN);
            }
        }
    });
}
