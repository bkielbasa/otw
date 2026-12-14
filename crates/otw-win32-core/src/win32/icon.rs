//! Icons: decoding `RT_GROUP_ICON`/`RT_ICON` resources and the system
//! icons, for `LoadIconA`, window captions and the taskbar's notification
//! area.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::{self, sys_color},
    gfx::{self, Rgb},
    user::{self, ResName},
    ApiContext, GuestMemory,
};

/// A decoded icon; `None` pixels are transparent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconImage {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<Option<Rgb>>,
}

/// An icon handle's images: 32x32 for windows and dialogs, 16x16 for
/// captions and the notification area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub large: IconImage,
    pub small: IconImage,
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u16::from_le_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?) as u32)
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

/// The `RT_ICON` id in an icon group (`GRPICONDIR`) closest to `size`,
/// preferring more colours up to 256.
pub fn pick(group: &[u8], size: i32) -> Option<u32> {
    let count = u16_at(group, 4)? as usize;
    let mut best: Option<(i32, u32)> = None;
    for index in 0..count.min(64) {
        let entry = 6 + index * 14;
        let width = match *group.get(entry)? {
            0 => 256,
            w => w as i32,
        };
        let bits = u16_at(group, entry + 6)?;
        let id = u16_at(group, entry + 12)?;
        let score = (width - size).abs() * 64 - if bits <= 8 { bits as i32 } else { 0 };
        if best.map_or(true, |(s, _)| score < s) {
            best = Some((score, id));
        }
    }
    best.map(|(_, id)| id)
}

/// Resize to `size` pixels square (nearest neighbour).
/// The largest icon there is: 256 a side. A size a program asks for past
/// it is no icon (it was `size * size` pixels, overflowing i32, #350).
pub const ICON_LARGEST: i32 = 256;

pub fn scale(bitmap: &IconImage, size: i32) -> IconImage {
    if bitmap.width == size && bitmap.height == size || !(1..=ICON_LARGEST).contains(&size) || bitmap.pixels.is_empty() {
        return bitmap.clone();
    }
    let mut pixels = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            pixels.push(
                bitmap.pixels[((y * bitmap.height / size) * bitmap.width + x * bitmap.width / size)
                    as usize],
            );
        }
    }
    IconImage {
        width: size,
        height: size,
        pixels,
    }
}

/// Decode an icon image: BITMAPINFOHEADER, palette, XOR bits, AND mask.
pub fn decode_dib(dib: &[u8]) -> Option<IconImage> {
    // Vista and later keep some icon images as PNG files.
    if crate::win32::png::is_png(dib) {
        let image = crate::win32::png::decode(dib)?;
        if !(1..=256).contains(&image.width) || !(1..=256).contains(&image.height) {
            return None;
        }
        return Some(IconImage {
            width: image.width as i32,
            height: image.height as i32,
            pixels: image.pixels.iter().map(|&[r, g, b, a]| (a >= 0x80).then_some((r as u32) << 16 | (g as u32) << 8 | b as u32)).collect(),
        });
    }
    let header = u32_at(dib, 0)? as usize;
    let width = u32_at(dib, 4)? as i32;
    let height = u32_at(dib, 8)? as i32 / 2;
    let bits = u16_at(dib, 14)?;
    if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return None;
    }
    let colors = if bits <= 8 {
        match u32_at(dib, 32)? {
            0 => 1 << bits,
            n => n as usize,
        }
    } else {
        0
    };
    let palette = header;
    let xor = palette + colors * 4;
    let xor_stride = ((width as usize * bits as usize + 31) / 32) * 4;
    let and = xor + xor_stride * height as usize;
    let and_stride = ((width as usize + 31) / 32) * 4;
    // A 32-bit image with an alpha channel: the alpha, not the AND mask,
    // says what shows (Windows XP's icons; the mask is often all opaque).
    let alpha = bits == 32
        && (0..height as usize).any(|row| (0..width as usize).any(|x| dib.get(xor + row * xor_stride + x * 4 + 3).is_some_and(|&a| a != 0)));
    let mut pixels = vec![None; (width * height) as usize];
    for y in 0..height as usize {
        let row = height as usize - 1 - y;
        for x in 0..width as usize {
            let hidden = if alpha {
                *dib.get(xor + row * xor_stride + x * 4 + 3)? < 0x80
            } else {
                dib.get(and + row * and_stride + x / 8)? >> (7 - x % 8) & 1 != 0
            };
            if hidden {
                continue;
            }
            let line = xor + row * xor_stride;
            let rgb = match bits {
                1 | 4 | 8 => {
                    let bit = x * bits as usize;
                    let byte = *dib.get(line + bit / 8)?;
                    let index =
                        (byte >> (8 - bits as usize - bit % 8)) & ((1u16 << bits) - 1) as u8;
                    let entry = palette + index as usize * 4;
                    (*dib.get(entry + 2)? as u32) << 16
                        | (*dib.get(entry + 1)? as u32) << 8
                        | *dib.get(entry)? as u32
                }
                24 | 32 => {
                    let at = line + x * (bits as usize / 8);
                    (*dib.get(at + 2)? as u32) << 16
                        | (*dib.get(at + 1)? as u32) << 8
                        | *dib.get(at)? as u32
                }
                _ => return None,
            };
            pixels[y * width as usize + x] = Some(rgb);
        }
    }
    Some(IconImage {
        width,
        height,
        pixels,
    })
}

/// Load icon `name` from a module's resources (or any loaded module when
/// `module` is 0) at `size`.
pub fn load<M: GuestMemory + ?Sized>(
    ctx: &ApiContext,
    memory: &mut M,
    module: u32,
    name: &ResName,
    size: i32,
) -> Option<IconImage> {
    let (group_va, group_size) =
        user::find_resource_any(ctx, memory, module, &ResName::Id(14), name)?;
    let group = memory.read_bytes(group_va, group_size.min(4096) as usize)?;
    if size > ICON_LARGEST {
        return None;
    }
    let id = pick(&group, size)?;
    let (icon_va, icon_size) =
        user::find_resource_any(ctx, memory, module, &ResName::Id(3), &ResName::Id(id))?;
    let dib = memory.read_bytes(icon_va, icon_size.min(0x40000) as usize)?;
    Some(scale(&decode_dib(&dib)?, size))
}

/// The icons `LoadIconA(NULL, IDI_*)` returns.
pub fn system_icon(id: u32) -> Option<Icon> {
    // 16x16 art, drawn at both sizes: k black, w white, b blue, y yellow,
    // r red, g grey.
    let art: &str = match id {
        // IDI_APPLICATION: a window.
        32512 | 32517 => concat!(
            "................",
            "kkkkkkkkkkkkkkkk",
            "kbbbbbbbbbbbbbbk",
            "kbwbbbbbbbbbbbbk",
            "kkkkkkkkkkkkkkkk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kwwwwwwwwwwwwwwk",
            "kkkkkkkkkkkkkkkk",
            "................",
        ),
        // IDI_HAND: a red stop sign with a white cross.
        32513 => concat!(
            ".....kkkkkk.....",
            "...kkrrrrrrkk...",
            "..krrrrrrrrrrk..",
            ".krrrrrrrrrrrrk.",
            ".krrwrrrrrrwrrk.",
            "krrrrwrrrrwrrrrk",
            "krrrrrwrrwrrrrrk",
            "krrrrrrwwrrrrrrk",
            "krrrrrrwwrrrrrrk",
            "krrrrrwrrwrrrrrk",
            "krrrrwrrrrwrrrrk",
            ".krrwrrrrrrwrrk.",
            ".krrrrrrrrrrrrk.",
            "..krrrrrrrrrrk..",
            "...kkrrrrrrkk...",
            ".....kkkkkk.....",
        ),
        // IDI_QUESTION and IDI_ASTERISK: a white bubble with ? or i.
        32514 | 32516 => {
            if id == 32514 {
                concat!(
                    ".....kkkkkk.....",
                    "...kkwwwwwwkk...",
                    "..kwwwwwwwwwwk..",
                    ".kwwwwbbbbwwwwk.",
                    ".kwwwbbwwbbwwwk.",
                    "kwwwwwwwwbbwwwwk",
                    "kwwwwwwwbbwwwwwk",
                    "kwwwwwwbbwwwwwwk",
                    "kwwwwwwbbwwwwwwk",
                    "kwwwwwwwwwwwwwwk",
                    ".kwwwwwbbwwwwwk.",
                    ".kwwwwwbbwwwwwk.",
                    "..kwwwwwwwwwwk..",
                    "...kkwwwwwwkk...",
                    ".....kkkkkk.....",
                    "................",
                )
            } else {
                concat!(
                    ".....kkkkkk.....",
                    "...kkwwwwwwkk...",
                    "..kwwwwbbwwwwk..",
                    ".kwwwwwbbwwwwwk.",
                    ".kwwwwwwwwwwwwk.",
                    "kwwwwwbbbwwwwwwk",
                    "kwwwwwwbbwwwwwwk",
                    "kwwwwwwbbwwwwwwk",
                    "kwwwwwwbbwwwwwwk",
                    "kwwwwwwbbwwwwwwk",
                    ".kwwwwbbbbwwwwk.",
                    ".kwwwwwwwwwwwwk.",
                    "..kwwwwwwwwwwk..",
                    "...kkwwwwwwkk...",
                    ".....kkkkkk.....",
                    "................",
                )
            }
        }
        // IDI_EXCLAMATION: a yellow triangle with !.
        32515 => concat!(
            ".......kk.......",
            "......kyyk......",
            "......kyyk......",
            ".....kyyyyk.....",
            ".....kykkyk.....",
            "....kyykkyyk....",
            "....kyykkyyk....",
            "...kyyykkyyyk...",
            "...kyyykkyyyk...",
            "..kyyyykkyyyyk..",
            "..kyyyyyyyyyyk..",
            ".kyyyyykkyyyyyk.",
            ".kyyyyykkyyyyyk.",
            "kyyyyyyyyyyyyyyk",
            "kkkkkkkkkkkkkkkk",
            "................",
        ),
        _ => return None,
    };
    let pixels = art
        .bytes()
        .map(|code| match code {
            b'k' => Some(0x000000),
            b'w' => Some(0xFFFFFF),
            b'b' => Some(0x000080),
            b'y' => Some(0xFFFF00),
            b'r' => Some(0xFF0000),
            b'g' => Some(0x808080),
            _ => None,
        })
        .collect();
    let small = IconImage {
        width: 16,
        height: 16,
        pixels,
    };
    Some(Icon {
        large: scale(&small, 32),
        small,
    })
}

/// An icon handle's image `width` pixels wide (the small one for 16 or
/// less, scaled when neither fits; 0: as it is).
pub fn icon_image(ctx: &ApiContext, hicon: u32, width: i32) -> Option<IconImage> {
    let shared = ctx.shared.borrow();
    let icon = shared.gui.icons.get(&hicon)?;
    if width > ICON_LARGEST {
        return None;
    }
    let image = if width <= 16 && icon.small.width > 0 { &icon.small } else { &icon.large };
    Some(if image.width == width || width <= 0 { image.clone() } else { scale(image, width) })
}

/// Draw an image at (x, y) of a DC, scaled to `size` when given.
pub fn draw_image<M: GuestMemory + ?Sized>(
    ctx: &ApiContext,
    memory: &mut M,
    hdc: u32,
    x: i32,
    y: i32,
    image: &IconImage,
    size: Option<(i32, i32)>,
    disabled: bool,
) {
    let (w, h) = size.filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((image.width, image.height));
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        for dy in 0..h {
            for dx in 0..w {
                let sx = dx * image.width / w.max(1);
                let sy = dy * image.height / h.max(1);
                let Some(Some(colour)) = image.pixels.get((sy * image.width + sx) as usize) else {
                    continue;
                };
                let colour = if disabled { grey(*colour) } else { *colour };
                let (px, py) = dctx.pt(x + dx, y + dy);
                target.plot(px, py, colour, gfx::R2_COPYPEN);
            }
        }
    });
}

/// A disabled image's pixel: light grey, darker where the image is dark.
fn grey(colour: Rgb) -> Rgb {
    let (r, g, b) = ((colour >> 16) & 0xFF, (colour >> 8) & 0xFF, colour & 0xFF);
    if (r * 30 + g * 59 + b * 11) / 100 < 160 {
        sys_color(16)
    } else {
        sys_color(15)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn an_icon_is_never_scaled_past_256() {
        // #350: LoadIconWithScaleDown and friends: `size * size` pixels of
        // the program's size, overflowing i32.
        let one = IconImage { width: 1, height: 1, pixels: vec![Some(0x123456)] };
        assert_eq!(scale(&one, 4).pixels.len(), 16);
        assert_eq!(scale(&one, 0x10000).width, 1);
        assert_eq!(scale(&one, -5).width, 1);
        assert_eq!(scale(&one, ICON_LARGEST).pixels.len(), 256 * 256);
    }

    /// An icon image's DIB: BITMAPINFOHEADER (height doubled), 32-bit
    /// pixels bottom row first, then the AND mask.
    fn dib32(width: i32, height: i32, bgra: &[[u8; 4]], and: u8) -> Vec<u8> {
        let mut out = Vec::new();
        for value in [40u32, width as u32, (height * 2) as u32] {
            out.extend(value.to_le_bytes());
        }
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend([0u8; 24]);
        for row in (0..height).rev() {
            for x in 0..width {
                out.extend(bgra[(row * width + x) as usize]);
            }
        }
        let and_stride = ((width as usize + 31) / 32) * 4;
        out.extend(vec![and; and_stride * height as usize]);
        out
    }

    #[test]
    fn alpha_decides_what_shows_in_32_bit_icons() {
        // An all-opaque AND mask, as such icons often have: the alpha wins.
        let dib = dib32(2, 1, &[[10, 20, 30, 0xFF], [0, 0, 0, 0]], 0);
        let image = decode_dib(&dib).unwrap();
        assert_eq!(image.pixels, vec![Some(0x1E140A), None]);
    }

    #[test]
    fn without_alpha_the_mask_decides() {
        let dib = dib32(2, 1, &[[1, 2, 3, 0], [4, 5, 6, 0]], 0b0100_0000);
        let image = decode_dib(&dib).unwrap();
        assert_eq!(image.pixels, vec![Some(0x030201), None]);
    }

    #[test]
    fn png_icon_images() {
        // Notepad++ keeps its tab close buttons as 11x11 PNG icons.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let chunk = |out: &mut Vec<u8>, kind: &[u8], body: &[u8]| {
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(kind);
            out.extend(body);
            out.extend([0; 4]);
        };
        chunk(&mut png, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        let raw = [0u8, 255, 0, 0, 255, 0, 0, 0, 0];
        let mut z = vec![0x78, 0x01, 0x01, raw.len() as u8, 0, !(raw.len() as u8), 0xFF];
        z.extend(raw);
        z.extend([0; 4]);
        chunk(&mut png, b"IDAT", &z);
        chunk(&mut png, b"IEND", &[]);
        let image = decode_dib(&png).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.pixels, vec![Some(0xFF0000), None]);
    }
}
