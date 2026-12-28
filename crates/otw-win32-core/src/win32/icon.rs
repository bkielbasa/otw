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

impl Icon {
    /// The icon a mask and a colour bitmap make (CreateIconIndirect's
    /// image, 0xAARRGGBB): one image, whatever its size, shown where it
    /// is at least half opaque.
    pub fn of_pointer(image: &crate::win32::cursor::PointerImage) -> Icon {
        let pixels = image.pixels.iter().map(|&pixel| (pixel >> 24 >= 0x80).then_some(pixel & 0xFF_FFFF)).collect();
        let image = IconImage { width: image.width, height: image.height, pixels };
        Icon { large: image.clone(), small: image }
    }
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
pub fn load(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    module: u32,
    name: &ResName,
    size: i32,
) -> Option<IconImage> {
    Some(scale(&decode_dib(&load_dib(ctx, memory, module, name, size)?)?, size))
}

/// The bytes of the `RT_ICON` image of icon `name` that [`load`] draws
/// at `size`.
pub fn load_dib(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, name: &ResName, size: i32) -> Option<Vec<u8>> {
    // (The group in the language found for the thread, a satellite's
    // too; its image where the group is, #2483.)
    let found = user::find_group(ctx, memory, module, 14, name)?;
    let group = memory.read_bytes(found.va, found.size.min(4096) as usize)?;
    if size > ICON_LARGEST {
        return None;
    }
    let id = pick(&group, size)?;
    let (icon_va, icon_size) = user::find_group_member(ctx, memory, module, &found, 3, id)?;
    memory.read_bytes(icon_va, icon_size.min(0x40000) as usize)
}

/// Keep icon `name`'s planes as `handle`'s at `size` pixels and, with
/// `small`, its 16-pixel image's (#2106).
pub fn remember_resource_planes(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, module: u32, name: &ResName, size: i32, small: bool) {
    if let Some(dib) = load_dib(ctx, memory, module, name, size) {
        let small = if small { load_dib(ctx, memory, module, name, 16) } else { None };
        user::icon_planes::remember_loaded_planes(ctx, handle, &dib, size, None, small.as_deref());
    }
}

/// One image of an icon group in a file: its size and colour depth, its
/// `RT_ICON` id (an `.ico` file's: its place in the file), and its bytes
/// (a DIB with its AND mask, or a PNG).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIconImage {
    pub width: i32,
    pub height: i32,
    pub bits: u32,
    pub id: u32,
    pub data: Vec<u8>,
}

/// An icon group of a file: its resource name (an id, or a string name's
/// directory entry with its high bit set) and its images.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIconGroup {
    pub name: u32,
    pub images: Vec<FileIconImage>,
}

/// The colour depth of an icon image's bytes: a PNG's 32, else the DIB
/// header's bit count (an `.ico` file's directory often says 0).
fn image_bits(data: &[u8], said: u32) -> u32 {
    if crate::win32::png::is_png(data) {
        32
    } else {
        u16_at(data, 14).filter(|&bits| bits != 0).unwrap_or(said)
    }
}

/// The icon groups of a program file (32- or 64-bit PE: its
/// `RT_GROUP_ICON` resources in the directory's order, which is how
/// `ExtractIcon` numbers them) or of an `.ico` file (one group), read
/// from the file without loading it. None: the file is neither.
pub fn file_icon_groups(bytes: &[u8]) -> Option<Vec<FileIconGroup>> {
    use crate::kernel::resources;
    const RT_ICON: u32 = 3;
    const RT_GROUP_ICON: u32 = 14;
    if bytes.starts_with(b"MZ") {
        let image = crate::kernel::pe::PeImage::parse(bytes.to_vec()).ok()?;
        // (`find` gives a type's first resource for a name not there.)
        let icon_ids = resources::names(&image, RT_ICON);
        let groups = resources::names(&image, RT_GROUP_ICON)
            .into_iter()
            .filter_map(|name| {
                let group = resources::find(&image, RT_GROUP_ICON, Some(name))?;
                let count = u16_at(group, 4)? as usize;
                // GRPICONDIRENTRY: width, height, colours, reserved,
                // planes, bit count, bytes, RT_ICON id (14 bytes).
                let images = (0..count.min(256))
                    .filter_map(|index| {
                        let entry = 6 + index * 14;
                        let side = |at: usize| group.get(entry + at).map(|&n| if n == 0 { 256 } else { n as i32 });
                        let id = u16_at(group, entry + 12)?;
                        let data = resources::find(&image, RT_ICON, Some(id)).filter(|_| icon_ids.contains(&id))?.to_vec();
                        Some(FileIconImage { width: side(0)?, height: side(1)?, bits: image_bits(&data, u16_at(group, entry + 6)?), id, data })
                    })
                    .collect::<Vec<_>>();
                (!images.is_empty()).then_some(FileIconGroup { name, images })
            })
            .collect();
        return Some(groups);
    }
    // ICONDIR: reserved 0, type 1 (2 is a cursor), count; ICONDIRENTRY:
    // width, height, colours, reserved, planes, bit count, bytes, offset
    // (16 bytes).
    if u16_at(bytes, 0)? != 0 || u16_at(bytes, 2)? != 1 {
        return None;
    }
    let count = u16_at(bytes, 4)? as usize;
    let images: Vec<FileIconImage> = (0..count.min(256))
        .filter_map(|index| {
            let entry = 6 + index * 16;
            let side = |at: usize| bytes.get(entry + at).map(|&n| if n == 0 { 256 } else { n as i32 });
            let (size, offset) = (u32_at(bytes, entry + 8)? as usize, u32_at(bytes, entry + 12)? as usize);
            let data = bytes.get(offset..offset.checked_add(size)?)?.to_vec();
            Some(FileIconImage { width: side(0)?, height: side(1)?, bits: image_bits(&data, u16_at(bytes, entry + 6)?), id: index as u32, data })
        })
        .collect();
    if images.is_empty() {
        return None;
    }
    Some(vec![FileIconGroup { name: 0, images }])
}

/// The display's colour depth, which the image chosen comes nearest to.
const SCREEN_BITS: i32 = 32;

/// Which of an icon group's images (width, height, bit count) Windows
/// draws at `cx` x `cy`, as `LookupIconIdFromDirectoryEx` chooses: the
/// nearest size (width and height differences added), a larger one
/// before a smaller one as far off (it is scaled down, not up), then the
/// colour depth nearest the display's; the first of equals.
pub fn best_image(images: &[(i32, i32, u32)], cx: i32, cy: i32) -> Option<usize> {
    let mut best: Option<(i32, bool, i32, usize)> = None;
    for (index, &(width, height, bits)) in images.iter().enumerate() {
        let distance = (width - cx).abs() + (height - cy).abs();
        let smaller = width < cx || height < cy;
        let colour = (bits as i32 - SCREEN_BITS).abs();
        let key = (distance, smaller, colour);
        if best.is_none_or(|(d, s, c, _)| key < (d, s, c)) {
            best = Some((distance, smaller, colour, index));
        }
    }
    best.map(|(_, _, _, index)| index)
}

/// The image of `group` drawn at `size`, decoded and scaled.
pub fn group_image(group: &FileIconGroup, size: i32) -> Option<(IconImage, u32)> {
    let chosen = group_chosen(group, size)?;
    Some((scale(&decode_dib(&chosen.data)?, size), chosen.id))
}

/// The image of `group` [`group_image`] draws at `size`.
fn group_chosen(group: &FileIconGroup, size: i32) -> Option<&FileIconImage> {
    let sizes: Vec<(i32, i32, u32)> = group.images.iter().map(|image| (image.width, image.height, image.bits)).collect();
    group.images.get(best_image(&sizes, size, size)?)
}

/// A new icon handle of `group` at `size` pixels (its small image: the
/// group's 16-pixel one, or the same for a smaller size), with the
/// `RT_ICON` id of the image chosen.
pub fn group_handle(ctx: &ApiContext, group: &FileIconGroup, size: i32) -> Option<(u32, u32)> {
    if !(1..=ICON_LARGEST).contains(&size) {
        return None;
    }
    let (large, id) = group_image(group, size)?;
    let small = if size <= 16 { large.clone() } else { group_image(group, 16)?.0 };
    let handle = {
        let mut shared = ctx.shared.borrow_mut();
        let handle = shared.alloc_user_handle();
        shared.gui.icons.insert(handle, Icon { large, small });
        handle
    };
    // Its planes, drawn as Windows draws them (#2106).
    if let Some(chosen) = group_chosen(group, size) {
        let small = if size <= 16 { None } else { group_chosen(group, 16).map(|image| image.data.as_slice()) };
        user::icon_planes::remember_loaded_planes(ctx, handle, &chosen.data, size, None, small);
    }
    Some((handle, id))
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
        // IDI_SHIELD: a shield quartered blue and yellow (a button's
        // BCM_SETSHIELD, #959).
        32518 => concat!(
            ".......kk.......",
            ".....kkbykk.....",
            "..kkkbbbyyykkk..",
            "..kbbbbbyyyyyk..",
            "..kbbbbbyyyyyk..",
            "..kbbbbbyyyyyk..",
            "..kbbbbbyyyyyk..",
            "..kkkkkkkkkkkk..",
            "..kyyyyybbbbbk..",
            "..kyyyyybbbbbk..",
            "...kyyyybbbbk...",
            "...kyyyybbbbk...",
            "....kyyybbbk....",
            ".....kyybbk.....",
            "......kkkk......",
            "................",
        ),
        _ => return None,
    };
    Some(from_art(art))
}

/// The shell's own icons in the system image list (SHGetFileInfo's
/// indexes for a file of no kind, one of a known kind, a folder, an open
/// folder and a drive, #1920): OTW's drawings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellIcon {
    Document,
    KnownDocument,
    Folder,
    OpenFolder,
    Drive,
}

/// The icon of `kind`.
pub fn shell_icon(kind: ShellIcon) -> Icon {
    let art = match kind {
        // A sheet of paper with a folded corner.
        ShellIcon::Document => concat!(
            "..kkkkkkkkk.....",
            "..kwwwwwwwkk....",
            "..kwwwwwwwkwk...",
            "..kwwwwwwwkwwk..",
            "..kwwwwwwwkkkkk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kkkkkkkkkkkkk.",
        ),
        // The sheet with lines of text.
        ShellIcon::KnownDocument => concat!(
            "..kkkkkkkkk.....",
            "..kwwwwwwwkk....",
            "..kwwwwwwwkwk...",
            "..kwbbbbbwkwwk..",
            "..kwwwwwwwkkkkk.",
            "..kwbbbbbbbbbwk.",
            "..kwwwwwwwwwwwk.",
            "..kwbbbbbbbbbwk.",
            "..kwwwwwwwwwwwk.",
            "..kwbbbbbbbbbwk.",
            "..kwwwwwwwwwwwk.",
            "..kwbbbbbbbbbwk.",
            "..kwwwwwwwwwwwk.",
            "..kwbbbbbbwwwwk.",
            "..kwwwwwwwwwwwk.",
            "..kkkkkkkkkkkkk.",
        ),
        // A yellow folder with a tab.
        ShellIcon::Folder => concat!(
            "................",
            "................",
            ".kkkkk..........",
            "kyyyyyk.........",
            "kyyyyyykkkkkkkk.",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kyyyyyyyyyyyyyyk",
            "kkkkkkkkkkkkkkkk",
            "................",
            "................",
        ),
        // The folder open: its front tilted.
        ShellIcon::OpenFolder => concat!(
            "................",
            "................",
            ".kkkkk..........",
            "kyyyyyk.........",
            "kyyyyyykkkkkkk..",
            "kyyyyyyyyyyyyyk.",
            "kyyyykkkkkkkkkkk",
            "kyyykyyyyyyyyyyk",
            "kyyykyyyyyyyyyk.",
            "kyykyyyyyyyyyyk.",
            "kyykyyyyyyyyyk..",
            "kykyyyyyyyyyyk..",
            "kykyyyyyyyyyk...",
            "kkkkkkkkkkkkk...",
            "................",
            "................",
        ),
        // A grey box with a green light.
        ShellIcon::Drive => concat!(
            "................",
            "................",
            "................",
            "................",
            "................",
            "..kkkkkkkkkkkk..",
            ".kwwwwwwwwwwwwk.",
            "kggggggggggggggk",
            "kggggggggggggggk",
            "kggggggggggggGGk",
            "kggggggggggggGGk",
            "kggggggggggggggk",
            "kkkkkkkkkkkkkkkk",
            "................",
            "................",
            "................",
        ),
    };
    // (A folder's yellow is a softer one than the warning sign's.)
    from_art(&art.replace('y', "o"))
}

/// 16x16 art (k black, w white, b blue, y yellow, o a folder's yellow, r
/// red, g grey, G green, anything else clear) drawn at both sizes.
pub(crate) fn from_art(art: &str) -> Icon {
    let pixels = art
        .bytes()
        .map(|code| match code {
            b'k' => Some(0x000000),
            b'w' => Some(0xFFFFFF),
            b'b' => Some(0x000080),
            b'y' => Some(0xFFFF00),
            b'r' => Some(0xFF0000),
            b'g' => Some(0x808080),
            b'G' => Some(0x00C000),
            b'o' => Some(0xF0C850),
            _ => None,
        })
        .collect();
    let small = IconImage {
        width: 16,
        height: 16,
        pixels,
    };
    Icon {
        large: scale(&small, 32),
        small,
    }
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

/// WM_GETICON's and WM_SETICON's kinds.
pub const ICON_SMALL: u32 = 0;
pub const ICON_BIG: u32 = 1;
pub const ICON_SMALL2: u32 = 2;

/// `DefWindowProc`'s part in a window's own icons (#870): WM_SETICON keeps
/// the icon given (ICON_SMALL's or ICON_BIG's) and answers the one it had,
/// and the window's caption is drawn again with it (#875); WM_GETICON
/// answers it (ICON_SMALL2: the small one, else the class's small one).
/// None: another message.
pub fn def_window_proc(ctx: &ApiContext, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    const WM_GETICON: u32 = 0x007F;
    const WM_SETICON: u32 = 0x0080;
    if msg != WM_GETICON && msg != WM_SETICON {
        return None;
    }
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if msg == WM_SETICON {
        let window = gui.window_mut(hwnd)?;
        let kept = match wparam {
            ICON_SMALL => &mut window.icon_small,
            ICON_BIG => &mut window.icon_big,
            _ => return Some(0),
        };
        let before = core::mem::replace(kept, lparam);
        // Its caption shows it (#875), and the taskbar.
        window.nc_dirty |= before != lparam;
        gui.mark_dirty();
        return Some(before);
    }
    let window = gui.window(hwnd)?;
    Some(match wparam {
        ICON_SMALL => window.icon_small,
        ICON_BIG => window.icon_big,
        ICON_SMALL2 if window.icon_small != 0 => window.icon_small,
        ICON_SMALL2 => gui.classes.iter().find(|class| class.name.eq_ignore_ascii_case(&window.class)).map_or(0, crate::win32::GuestClass::small_icon),
        _ => 0,
    })
}

/// A top-level window's own icon, small (16 pixels) and large (32), as
/// its caption (the small one, #875), the taskbar and Alt+Tab's switcher
/// show it (#870): the one WM_SETICON gave it (the small one from
/// ICON_SMALL's when there is one, the large one from ICON_BIG's; either
/// from the other when only one was given), else its class's (the small
/// one from `hIconSm`, the large one from `hIcon`; either from the other
/// likewise). None: it has none (the caption shows the generic icon, the
/// taskbar the program's file's).
pub fn of_window(gui: &crate::win32::GuiState, window: &crate::win32::GuestWindow) -> Option<(IconImage, IconImage)> {
    let (small, large) = window_icon_handles(gui, window)?;
    let (small, large) = (gui.icons.get(&small)?, gui.icons.get(&large)?);
    let sized = |image: &IconImage, other: &IconImage, size: i32| {
        let image = if image.width > 0 && image.height > 0 { image } else { other };
        (image.width > 0 && image.height > 0 && image.pixels.len() >= (image.width * image.height) as usize).then(|| if image.width == size && image.height == size { image.clone() } else { scale(image, size) })
    };
    Some((sized(&small.small, &small.large, 16)?, sized(&large.large, &large.small, 32)?))
}

/// The icon handles [`of_window`] shows the small and the large image of.
pub fn window_icon_handles(gui: &crate::win32::GuiState, window: &crate::win32::GuestWindow) -> Option<(u32, u32)> {
    let known = |handle: u32| (handle != 0 && gui.icons.contains_key(&handle)).then_some(handle);
    let (small, big) = (known(window.icon_small), known(window.icon_big));
    match (small.or(big), big.or(small)) {
        (Some(small), Some(large)) => Some((small, large)),
        _ => {
            let class = gui.classes.iter().find(|class| class.name.eq_ignore_ascii_case(&window.class))?;
            let (small, large) = (known(class.icon_small), known(class.icon));
            Some((small.or(large)?, large.or(small)?))
        }
    }
}

/// Draw an image at (x, y) of a DC, scaled to `size` when given.
pub fn draw_image(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    x: i32,
    y: i32,
    image: &IconImage,
    size: Option<(i32, i32)>,
    disabled: bool,
) {
    draw_image_at(ctx, memory, hdc, x, y, image, size, disabled, 255);
}

/// [`draw_image`] at a constant opacity `alpha` (0-255) over what the DC
/// has (ImageList_DrawIndirect's ILS_ALPHA; a disabled button's one
/// image at 128, #1907): `crate::win32::see_through::mix` a pixel.
#[allow(clippy::too_many_arguments)]
pub fn draw_image_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, image: &IconImage, size: Option<(i32, i32)>, disabled: bool, alpha: u32) {
    let (w, h) = size.filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((image.width, image.height));
    let alpha = alpha.min(255);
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
                let colour = match target.surface.get(px, py) {
                    Some(under) if alpha < 255 => crate::win32::see_through::mix(under, colour, alpha),
                    _ => colour,
                };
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

    /// #870: the icon a window shows by on the taskbar and in Alt+Tab's
    /// switcher is the one it set with WM_SETICON (Notepad++ and Firefox
    /// set theirs so; DefWindowProc keeps it), else its class's.
    #[test]
    fn a_windows_own_icon_is_wm_seticons_or_its_classs() {
        const WM_GETICON: u32 = 0x007F;
        const WM_SETICON: u32 = 0x0080;
        let ctx = ApiContext::default();
        let solid = |size: i32, color: Rgb| IconImage { width: size, height: size, pixels: vec![Some(color); (size * size) as usize] };
        let icon = |color: Rgb| Icon { large: solid(32, color), small: solid(16, color) };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(crate::win32::GuestClass { name: "Plain".into(), ..Default::default() });
            shared.gui.classes.push(crate::win32::GuestClass { name: "Iconed".into(), icon: 0x50_0001, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, class: "Plain".into(), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, class: "ICONED".into(), ..Default::default() });
            shared.gui.icons.insert(0x50_0001, icon(0x0000FF));
            shared.gui.icons.insert(0x50_0002, icon(0x00FF00));
            // (One image only, 48 pixels, as CreateIconIndirect makes.)
            shared.gui.icons.insert(0x50_0003, Icon { large: solid(48, 0xFF0000), small: solid(48, 0xFF0000) });
        }
        let own = |hwnd: u32| {
            let shared = ctx.shared.borrow();
            of_window(&shared.gui, shared.gui.window(hwnd).unwrap()).map(|(small, large)| ((small.width, small.pixels[0]), (large.width, large.pixels[0])))
        };
        // None of its own, none of its class's: its program's file's.
        assert_eq!(own(0x10), None);
        // Its class's.
        assert_eq!(own(0x20), Some(((16, Some(0x0000FF)), (32, Some(0x0000FF)))));
        assert_eq!(def_window_proc(&ctx, 0x20, WM_GETICON, ICON_SMALL, 0), Some(0));
        assert_eq!(def_window_proc(&ctx, 0x20, WM_GETICON, ICON_SMALL2, 0), Some(0x50_0001), "the class's");
        // WM_SETICON(ICON_SMALL): kept, the one before answered; both
        // sizes are of it while no big one is set. The taskbar is drawn
        // again.
        ctx.shared.borrow().gui.take_dirty();
        assert_eq!(def_window_proc(&ctx, 0x20, WM_SETICON, ICON_SMALL, 0x50_0002), Some(0));
        assert!(ctx.shared.borrow().gui.take_dirty());
        assert_eq!(own(0x20), Some(((16, Some(0x00FF00)), (32, Some(0x00FF00)))));
        // ICON_BIG: the large one, scaled to 32 pixels; the small one stays.
        assert_eq!(def_window_proc(&ctx, 0x20, WM_SETICON, ICON_BIG, 0x50_0003), Some(0));
        assert_eq!(own(0x20), Some(((16, Some(0x00FF00)), (32, Some(0xFF0000)))));
        assert_eq!(def_window_proc(&ctx, 0x20, WM_GETICON, ICON_BIG, 0), Some(0x50_0003));
        assert_eq!(def_window_proc(&ctx, 0x20, WM_GETICON, ICON_SMALL2, 0), Some(0x50_0002));
        // The small one taken away (0): the big one's, scaled; the one
        // it had is answered.
        assert_eq!(def_window_proc(&ctx, 0x20, WM_SETICON, ICON_SMALL, 0), Some(0x50_0002));
        assert_eq!(own(0x20), Some(((16, Some(0xFF0000)), (32, Some(0xFF0000)))));
        // A window with no class icon gets one of its own; a handle that
        // is no icon is as none.
        assert_eq!(def_window_proc(&ctx, 0x10, WM_SETICON, ICON_BIG, 0x50_0002), Some(0));
        assert_eq!(own(0x10), Some(((16, Some(0x00FF00)), (32, Some(0x00FF00)))));
        def_window_proc(&ctx, 0x10, WM_SETICON, ICON_BIG, 0x9999);
        assert_eq!(own(0x10), None);
        // Other messages, and other windows, are not its business.
        assert_eq!(def_window_proc(&ctx, 0x20, 0x000F, 0, 0), None);
        assert_eq!(def_window_proc(&ctx, 0x99, WM_SETICON, ICON_BIG, 0x50_0002), None);
        // Through DefWindowProc.
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        assert_eq!(user::def_window_proc(&ctx, &mut memory, 0x20, WM_SETICON, ICON_SMALL, 0x50_0001), 0);
        assert_eq!(user::def_window_proc(&ctx, &mut memory, 0x20, WM_GETICON, ICON_SMALL, 0), 0x50_0001);
    }

    /// #875: a window's caption shows the icon WM_SETICON gave it (VLC's
    /// main window, a Qt one, has no class icon and sets its cone so), else
    /// its class's small one, else its class's icon scaled, else the
    /// generic one; and it is drawn again when the icon changes.
    #[test]
    fn a_caption_shows_the_windows_own_icon_and_is_drawn_again_when_it_changes() {
        use crate::win32::user::{paint_nc, CAPTION_HEIGHT, WS_CAPTION, WS_SYSMENU, WS_VISIBLE};
        const WM_SETICON: u32 = 0x0080;
        const HWND: u32 = 0x20;
        let (class_big, class_small, own_big, own_small): (Rgb, Rgb, Rgb, Rgb) = (0x12_34_56, 0x65_43_21, 0xAB_CD_EF, 0xFE_DC_BA);
        let ctx = ApiContext::default();
        let solid = |size: i32, color: Rgb| IconImage { width: size, height: size, pixels: vec![Some(color); (size * size) as usize] };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: HWND, class: "Main".into(), title: "Okno".into(), style: WS_CAPTION | WS_SYSMENU | WS_VISIBLE, visible: true, width: 300, height: 100, ..Default::default() });
            // (One image only, 48 pixels, as CreateIconIndirect makes; and
            // LoadImage's 16-pixel ones.)
            shared.gui.icons.insert(0x50_0001, Icon { large: solid(48, class_big), small: solid(48, class_big) });
            shared.gui.icons.insert(0x50_0002, Icon { large: solid(16, class_small), small: solid(16, class_small) });
            shared.gui.icons.insert(0x50_0003, Icon { large: solid(32, own_big), small: solid(32, own_big) });
            shared.gui.icons.insert(0x50_0004, Icon { large: solid(16, own_small), small: solid(16, own_small) });
        }
        // How many of the caption's pixels are each icon's colour: 16 by
        // 16 of the one shown, none of the others.
        let shown = || {
            paint_nc(&mut ctx.shared.borrow_mut(), HWND);
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.surfaces.get(&HWND).unwrap();
            let caption: Vec<u32> = (0..CAPTION_HEIGHT + 4).flat_map(|y| (0..300).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap_or(0) & 0xFF_FFFF).collect();
            [class_big, class_small, own_big, own_small].map(|color| caption.iter().filter(|&&pixel| pixel == color).count())
        };
        let class = |set: &dyn Fn(&mut crate::win32::GuestClass)| set(ctx.shared.borrow_mut().gui.classes.iter_mut().find(|c| c.name == "Main").unwrap());
        let dirty = || core::mem::take(&mut ctx.shared.borrow_mut().gui.window_mut(HWND).unwrap().nc_dirty);
        dirty();
        // No icon at all: the generic one.
        assert_eq!(shown(), [0, 0, 0, 0]);
        // The class's hIcon alone, whatever its size: scaled to 16 pixels.
        class(&|c| c.icon = 0x50_0001);
        assert_eq!(shown(), [256, 0, 0, 0]);
        // The class's hIconSm comes before its hIcon.
        class(&|c| c.icon_small = 0x50_0002);
        assert_eq!(shown(), [0, 256, 0, 0]);
        // WM_SETICON(ICON_BIG): the window's own, scaled; the caption is
        // to be drawn again.
        assert_eq!(def_window_proc(&ctx, HWND, WM_SETICON, ICON_BIG, 0x50_0003), Some(0));
        assert!(dirty(), "drawn again");
        assert_eq!(shown(), [0, 0, 256, 0]);
        // ICON_SMALL's comes before ICON_BIG's.
        assert_eq!(def_window_proc(&ctx, HWND, WM_SETICON, ICON_SMALL, 0x50_0004), Some(0));
        assert!(dirty());
        assert_eq!(shown(), [0, 0, 0, 256]);
        // The same one again: nothing to draw.
        assert_eq!(def_window_proc(&ctx, HWND, WM_SETICON, ICON_SMALL, 0x50_0004), Some(0x50_0004));
        assert!(!dirty());
        // Both taken away: the class's again.
        assert_eq!(def_window_proc(&ctx, HWND, WM_SETICON, ICON_SMALL, 0), Some(0x50_0004));
        assert_eq!(def_window_proc(&ctx, HWND, WM_SETICON, ICON_BIG, 0), Some(0x50_0003));
        assert!(dirty());
        assert_eq!(shown(), [0, 256, 0, 0]);
        // The taskbar and the switcher agree: the small one from hIconSm,
        // the large one from hIcon; either from the other when alone.
        let own = || {
            let shared = ctx.shared.borrow();
            of_window(&shared.gui, shared.gui.window(HWND).unwrap()).map(|(small, large)| ((small.width, small.pixels[0]), (large.width, large.pixels[0])))
        };
        assert_eq!(own(), Some(((16, Some(class_small)), (32, Some(class_big)))));
        class(&|c| c.icon = 0);
        assert_eq!(own(), Some(((16, Some(class_small)), (32, Some(class_small)))));
        assert_eq!(shown(), [0, 256, 0, 0]);
    }

    /// #875: an icon made with CreateIconIndirect (as Qt makes a window's:
    /// VLC's cone) has an image to draw, so the window it is given to
    /// with WM_SETICON shows it.
    #[test]
    fn an_icon_made_with_create_icon_indirect_is_one_a_window_shows() {
        use crate::kernel::pe::ImportName;
        const WM_SETICON: u32 = 0x0080;
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut colour = gfx::Surface::new(2, 2, 32);
        colour.alpha = true;
        // (Premultiplied, as Windows keeps a bitmap with alpha.)
        colour.pixels.copy_from_slice(&[0xFF11_2233, 0, 0x8040_2000, 0x4010_1010]);
        let colour = gdi::insert_bitmap(&ctx, colour);
        let mask = gdi::insert_bitmap(&ctx, gfx::Surface::new(2, 2, 1));
        // ICONINFO { fIcon TRUE, hot spot, mask, colour }.
        for (at, value) in [(0, 1), (4, 0), (8, 0), (12, mask), (16, colour)] {
            let _ = memory.write_u32(0x1_0000 + at, value);
        }
        let handle = user::dispatch(&ctx, &mut memory, &ImportName::ByName("CreateIconIndirect".into()), &[0x1_0000], 0).unwrap().value;
        assert_ne!(handle, 0);
        // Shown where it is at least half opaque, in its own colours.
        let made = ctx.shared.borrow().gui.icons.get(&handle).cloned().expect("an icon to draw");
        assert_eq!((made.large.width, made.large.height), (2, 2));
        assert_eq!(made.large.pixels, [Some(0x11_2233), None, Some(0x7F_3F00), None]);
        assert_eq!(made.small, made.large);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, class: "Qt5QWindowIcon".into(), ..Default::default() });
        assert_eq!(def_window_proc(&ctx, 0x20, WM_SETICON, ICON_BIG, handle), Some(0));
        let shared = ctx.shared.borrow();
        let (small, large) = of_window(&shared.gui, shared.gui.window(0x20).unwrap()).expect("the window's own icon");
        assert_eq!((small.width, small.pixels[0], large.width, large.pixels[0]), (16, Some(0x11_2233), 32, Some(0x11_2233)));
    }

    /// #875: RegisterClassEx's hIconSm is kept: GetClassInfoEx,
    /// GetClassLong(GCL_HICONSM) and WM_GETICON(ICON_SMALL2) answer it, or
    /// (none given) the small one made of hIcon; SetClassLong changes
    /// each, and the class's windows' captions are drawn again.
    #[test]
    fn a_classs_small_icon_is_kept_answered_and_changed() {
        use crate::kernel::pe::ImportName;
        const WM_GETICON: u32 = 0x007F;
        const GCL_HICON: u32 = -14i32 as u32;
        const GCL_HICONSM: u32 = -34i32 as u32;
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let user = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            let args = crate::kernel::syscall::Args::narrow(args);
            crate::kernel::syscall::SystemCalls::call(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value as u32
        };
        // WNDCLASSEXA (48 bytes): hIcon at 24, lpszClassName at 40, hIconSm
        // at 44.
        let register = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, at: u32, icon: u32, small: u32| {
            let _ = memory.write_bytes(at + 0x100, &[name.as_bytes(), &[0]].concat());
            for (offset, value) in [(0, 48), (8, 0x40_1000), (20, 0x40_0000), (24, icon), (40, at + 0x100), (44, small)] {
                let _ = memory.write_u32(at + offset, value);
            }
            at + 0x100
        };
        let both = register(&mut memory, "Both", 0x1_0000, 0x50_0001, 0x50_0002);
        assert_ne!(user(&mut memory, "RegisterClassExA", &[0x1_0000]), 0);
        let big_only = register(&mut memory, "BigOnly", 0x2_0000, 0x50_0001, 0);
        assert_ne!(user(&mut memory, "RegisterClassExA", &[0x2_0000]), 0);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, class: "Both".into(), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "BigOnly".into(), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x31, class: "bigonly".into(), ..Default::default() });
        }
        let info = |memory: &mut crate::win32::nt6::testing::Sparse, name: u32| {
            assert_eq!(user(memory, "GetClassInfoExA", &[0x40_0000, name, 0x3_0000]), 1);
            (memory.read_u32(0x3_0000 + 24).unwrap(), memory.read_u32(0x3_0000 + 44).unwrap())
        };
        assert_eq!(info(&mut memory, both), (0x50_0001, 0x50_0002));
        assert_eq!(info(&mut memory, big_only), (0x50_0001, 0x50_0001), "the small one made of hIcon");
        assert_eq!(user(&mut memory, "GetClassLongA", &[0x20, GCL_HICON]), 0x50_0001);
        assert_eq!(user(&mut memory, "GetClassLongA", &[0x20, GCL_HICONSM]), 0x50_0002);
        assert_eq!(user(&mut memory, "GetClassLongW", &[0x30, GCL_HICONSM]), 0x50_0001);
        assert_eq!(def_window_proc(&ctx, 0x20, WM_GETICON, ICON_SMALL2, 0), Some(0x50_0002));
        assert_eq!(def_window_proc(&ctx, 0x30, WM_GETICON, ICON_SMALL2, 0), Some(0x50_0001));
        let dirty = |hwnd: u32| core::mem::take(&mut ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().nc_dirty);
        for hwnd in [0x20, 0x30, 0x31] {
            dirty(hwnd);
        }
        // SetClassLong(GCL_HICONSM): the one given before is answered (none
        // here: the one made of hIcon was not given), the new one kept;
        // hIcon stays. Each window of the class is drawn again.
        assert_eq!(user(&mut memory, "SetClassLongA", &[0x30, GCL_HICONSM, 0x50_0003]), 0);
        assert_eq!(user(&mut memory, "GetClassLongA", &[0x30, GCL_HICONSM]), 0x50_0003);
        assert_eq!(user(&mut memory, "GetClassLongA", &[0x30, GCL_HICON]), 0x50_0001);
        assert_eq!((dirty(0x20), dirty(0x30), dirty(0x31)), (false, true, true));
        // Taken away: made of hIcon again.
        assert_eq!(user(&mut memory, "SetClassLongA", &[0x30, GCL_HICONSM, 0]), 0x50_0003);
        assert_eq!(user(&mut memory, "GetClassLongA", &[0x30, GCL_HICONSM]), 0x50_0001);
        assert_eq!((dirty(0x20), dirty(0x30), dirty(0x31)), (false, true, true));
        // SetClassLong(GCL_HICON): hIcon alone; a given hIconSm stays.
        assert_eq!(user(&mut memory, "SetClassLongA", &[0x20, GCL_HICON, 0x50_0004]), 0x50_0001);
        assert_eq!(info(&mut memory, both), (0x50_0004, 0x50_0002));
        assert_eq!((dirty(0x20), dirty(0x30)), (true, false));
        // The same one again: nothing to draw.
        assert_eq!(user(&mut memory, "SetClassLongA", &[0x20, GCL_HICON, 0x50_0004]), 0x50_0004);
        assert!(!dirty(0x20));
        // RegisterClass (no Ex) has no hIconSm.
        let _ = memory.write_bytes(0x4_0100, b"Plain\0");
        for (offset, value) in [(4, 0x40_1000), (16, 0x40_0000), (20, 0x50_0001), (36, 0x4_0100)] {
            let _ = memory.write_u32(0x4_0000 + offset, value);
        }
        // (Bytes past WNDCLASS's 40 are not its.)
        let _ = memory.write_u32(0x4_0000 + 40, 0x50_0009);
        assert_ne!(user(&mut memory, "RegisterClassA", &[0x4_0000]), 0);
        assert_eq!(ctx.shared.borrow().gui.classes.iter().find(|c| c.name == "Plain").map(|c| (c.icon, c.icon_small)), Some((0x50_0001, 0)));
    }

    #[test]
    fn the_image_drawn_is_the_nearest_size_then_the_deepest_colour() {
        // LookupIconIdFromDirectoryEx's choice (#523).
        let images = [(16, 16, 8), (32, 32, 4), (32, 32, 32), (32, 32, 8), (48, 48, 32), (256, 256, 32)];
        assert_eq!(best_image(&images, 32, 32), Some(2), "32 pixels, 32-bit over 8 and 4");
        assert_eq!(best_image(&images, 16, 16), Some(0));
        assert_eq!(best_image(&images, 40, 40), Some(4), "as far from 32 as from 48: the larger");
        assert_eq!(best_image(&images, 24, 24), Some(2));
        assert_eq!(best_image(&images, 64, 64), Some(4));
        assert_eq!(best_image(&images, 200, 200), Some(5));
        assert_eq!(best_image(&[(32, 32, 8), (32, 32, 8)], 32, 32), Some(0), "the first of equals");
        assert_eq!(best_image(&[], 32, 32), None);
        // VLC's vlc.exe, group "VLC_ICON" as its file has it: 8-bit 32 and
        // 16, a 256 PNG, then 32-bit 48, 32 and 16. ExtractIconExW's large
        // (32) and small (16) are the 32-bit ones; the App Center's 48 too.
        let vlc = [(32, 32, 8), (16, 16, 8), (256, 256, 32), (48, 48, 32), (32, 32, 32), (16, 16, 32)];
        assert_eq!((best_image(&vlc, 32, 32), best_image(&vlc, 16, 16), best_image(&vlc, 48, 48)), (Some(4), Some(5), Some(3)));
        assert_eq!(best_image(&vlc, 256, 256), Some(2));
    }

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
