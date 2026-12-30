//! DIBs and bitmaps' bits: headers read, pixels decoded and encoded, DIB sections kept in step with guest memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── DIB encoding ───────────────────────────────────────────────────────────

/// A parsed BITMAPINFO.
#[derive(Clone, Debug)]
pub struct DibInfo {
    pub width: i32,
    pub height: i32,
    pub bpp: u16,
    pub compression: u32,
    pub size_image: u32,
    pub header_size: u32,
    pub colors: Vec<Rgb>,
    pub color_count: usize,
    pub masks: Option<(u32, u32, u32)>,
    /// Address of the colour table in guest memory, whole (#2028).
    pub table_va: u64,
}

impl DibInfo {
    pub fn stride(&self) -> usize {
        ((self.width.unsigned_abs() as usize)
            .saturating_mul(self.bpp as usize)
            .saturating_add(31)
            / 32)
            .saturating_mul(4)
    }

    /// The size of the bits: run-length encoded bitmaps give theirs in the
    /// header (and may be larger than the decoded rows).
    pub fn image_size(&self) -> usize {
        if (self.compression == 1 || self.compression == 2) && self.size_image != 0 {
            return self.size_image as usize;
        }
        self.stride()
            .saturating_mul(self.height.unsigned_abs() as usize)
    }
}

/// Read a BITMAPINFO (or BITMAPCOREINFO) and its colour table. `usage` 1
/// (`DIB_PAL_COLORS`) maps 16-bit palette indexes through `palette`.
/// `va` is whole: a 64-bit program's BITMAPINFO may be above 4 GiB (#2028).
pub fn read_dib_info(
    memory: &mut dyn GuestMemory,
    va: u64,
    usage: u32,
    palette: &[Rgb],
) -> Option<DibInfo> {
    if va == 0 {
        return None;
    }
    let u16_at = |memory: &mut dyn GuestMemory, at: u64| memory.read_u16_at(at).unwrap_or(0);
    let header_size = memory.read_u32_at(va)?;
    let (width, height, bpp, compression, size_image, clr_used, table_va, quad) =
        if header_size == 12 {
            (
                u16_at(memory, va + 4) as i16 as i32,
                u16_at(memory, va + 6) as i16 as i32,
                u16_at(memory, va + 10),
                0,
                0,
                0,
                va + 12,
                false,
            )
        } else {
            (
                memory.read_u32_at(va + 4).unwrap_or(0) as i32,
                memory.read_u32_at(va + 8).unwrap_or(0) as i32,
                u16_at(memory, va + 14),
                memory.read_u32_at(va + 16)?,
                memory.read_u32_at(va + 20)?,
                memory.read_u32_at(va + 32)?,
                va + u64::from(header_size),
                true,
            )
        };
    // GDI rejects headers with impossible dimensions or depths.
    if width <= 0
        || width > 32768
        || height == 0
        || height.unsigned_abs() > 32768
        || !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32)
        // (A picture larger than a surface may be is not made either: up
        // to 4 GiB of pixels from a header's numbers, #348.)
        || !crate::win32::gfx::surface_fits(width, height.saturating_abs())
    {
        return None;
    }
    let mut masks = None;
    let mut table_va = table_va;
    if compression == 3 {
        // BI_BITFIELDS is for 16 and 32 bits a pixel only (Wine's tests
        // of every depth and compression: Windows fails the others).
        if bpp != 16 && bpp != 32 {
            return None;
        }
        // The masks are where a BITMAPINFO's colours start, even in a
        // BITMAPV4/V5 header (its bV4RedMask..bV4BlueMask are there);
        // what follows them starts after the larger of the two (#269).
        let r = memory.read_u32_at(va + 40)?;
        let g = memory.read_u32_at(va + 44)?;
        let b = memory.read_u32_at(va + 48)?;
        masks = Some((r, g, b));
        table_va = va + u64::from(header_size.max(52));
    }
    let color_count = if bpp <= 8 {
        if clr_used == 0 || clr_used > (1 << bpp) {
            1usize << bpp
        } else {
            clr_used as usize
        }
    } else {
        clr_used as usize
    };
    // Only a table of 2, 16 or 256 colours is read. Above 8 bits a pixel
    // biClrUsed counts an optional table GDI does not use, and programs
    // leave it as it was: Windows 95 Paint's 24-bit section came with
    // 0x7FB77A72, and room for that many colours, 8 GiB asked of the
    // bare-metal kernel's heap, stopped OTW (#336).
    let mut colors = Vec::with_capacity(if bpp <= 8 { color_count } else { 0 });
    if bpp <= 8 {
        if usage == 1 {
            for index in 0..color_count {
                let entry = u16_at(memory, table_va + index as u64 * 2) as usize;
                colors.push(palette.get(entry).copied().unwrap_or(0));
            }
        } else {
            let entry_size = if quad { 4 } else { 3 };
            let bytes = memory.read_bytes_at(table_va, color_count * entry_size)?;
            for chunk in bytes.chunks(entry_size) {
                colors.push((chunk[2] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[0] as u32);
            }
        }
    }
    Some(DibInfo {
        width,
        height,
        bpp,
        compression,
        size_image,
        header_size,
        colors,
        color_count,
        masks,
        table_va,
    })
}

/// A packed DIB (a BITMAPINFO followed by its pixels) at `va`, decoded
/// into a bitmap surface: 1 bit per pixel when it is plain black and white,
/// as Windows keeps such bitmaps monochrome. `bits_va` says where the
/// pixels start when they do not follow the colour table (bitmap files).
pub fn surface_from_dib(
    memory: &mut dyn GuestMemory,
    va: u32,
    bits_va: Option<u32>,
) -> Option<Surface> {
    prepared_dib(memory, va, bits_va, |_, _| false)
}

/// `surface_from_dib`, `prepare` given its header (the colour table to
/// change: LoadImage's LR_LOADMAP3DCOLORS and LR_LOADTRANSPARENT) and
/// its bits before they are decoded; its answer is whether the surface
/// keeps an alpha byte (`Surface::alpha`).
pub fn prepared_dib(
    memory: &mut dyn GuestMemory,
    va: u32,
    bits_va: Option<u32>,
    prepare: impl FnOnce(&mut DibInfo, &[u8]) -> bool,
) -> Option<Surface> {
    let mut info = read_dib_info(memory, u64::from(va), 0, &default_palette())?;
    let table = if info.bpp <= 8 {
        info.color_count as u32 * if info.header_size == 12 { 3 } else { 4 }
    } else {
        0
    };
    let bits_va = bits_va.unwrap_or(info.table_va as u32 + table);
    let size = if info.compression == 1 || info.compression == 2 {
        info.size_image as usize
    } else {
        info.image_size()
    };
    let bits = memory.read_bytes(bits_va, size).unwrap_or_default();
    let alpha = prepare(&mut info, &bits);
    let mono =
        info.bpp == 1 && info.colors.first() == Some(&0) && info.colors.get(1) == Some(&0xFFFFFF);
    let mut surface = if alpha {
        Surface::with_alpha(info.width.abs(), info.height.abs())
    } else {
        Surface::new(info.width.abs(), info.height.abs(), if mono { 1 } else { 24 })
    };
    decode_dib(&info, &bits, &mut surface, 0, info.height.unsigned_abs() as usize);
    Some(surface)
}

/// The picture in a `.bmp` file (`LoadImage` with `LR_LOADFROMFILE`).
pub fn surface_from_bmp_file(bytes: &[u8]) -> Option<Surface> {
    prepared_bmp_file(bytes, |_, _| false)
}

/// `surface_from_bmp_file`, prepared as [`prepared_dib`]'s.
pub fn prepared_bmp_file(bytes: &[u8], prepare: impl FnOnce(&mut DibInfo, &[u8]) -> bool) -> Option<Surface> {
    /// A file's bytes seen as guest memory, from address 0x1000 on.
    struct FileBytes<'a>(&'a [u8]);
    impl GuestMemory for FileBytes<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            let start = va.checked_sub(0x1000)? as usize;
            let end = start.checked_add(len)?.min(self.0.len());
            // Short pixel data reads what there is; the rest stays black,
            // as far as a surface's pixels go (an RLE bitmap's
            // biSizeImage, up to 4 GiB, was padded whatever the file,
            // #350; its decoder stops where the data does).
            let mut out = self.0.get(start..end)?.to_vec();
            out.resize(len.min(4 * crate::win32::gfx::SURFACE_LARGEST).max(out.len()), 0);
            Some(out)
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
    }
    if bytes.len() < 14 + 12 || &bytes[..2] != b"BM" {
        return None;
    }
    let offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
    let mut memory = FileBytes(bytes);
    prepared_dib(&mut memory, 0x1000 + 14, (offset != 0).then(|| 0x1000 + offset), prepare)
}

/// `surface` scaled to `width` x `height`: the pixel under each new
/// pixel's middle, as LoadImage scales a bitmap (#2554, npp2554.c: 4
/// across to 5 takes 0, 1, 2, 2, 3; to 3 takes 0, 2, 3).
/// (Not past a surface's budget: the caller checks `surface_fits` first.)
pub fn scaled_surface(surface: &Surface, width: i32, height: i32) -> Surface {
    if (width, height) == (surface.width, surface.height) || width <= 0 || height <= 0 || !crate::win32::gfx::surface_fits(width, height) {
        return surface.clone();
    }
    let mut out = Surface::new(width, height, surface.bits_per_pixel);
    for y in 0..height {
        let sy = ((2 * y as i64 + 1) * surface.height as i64 / (2 * height as i64)) as i32;
        for x in 0..width {
            let sx = ((2 * x as i64 + 1) * surface.width as i64 / (2 * width as i64)) as i32;
            if let Some(color) = surface.get(sx, sy) {
                out.put(x, y, color);
            }
        }
    }
    out
}

/// A BI_BITFIELDS colour mask as GDI reads it: where its lowest run of
/// set bits starts and how long the run is (a mask of 0: an empty field).
/// GDI takes any mask (#269): 565, 555, 888, 10-10-10, or bits that do
/// not even look like a colour; only CreateDIBSection and SetDIBits
/// refuse a mask of 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub(super) shift: u32,
    pub(super) len: u32,
}

impl Field {
    pub fn of(mask: u32) -> Field {
        if mask == 0 {
            return Field { shift: 0, len: 0 };
        }
        let shift = mask.trailing_zeros();
        Field { shift, len: (mask >> shift).trailing_ones() }
    }

    /// The top bits of an 8-bit channel the field keeps (all 8 when it
    /// is longer, the rest of it 0).
    pub(super) fn top(self) -> u32 {
        match self.len {
            0 => 0,
            1..=7 => (0xFF00 >> self.len) & 0xFF,
            _ => 0xFF,
        }
    }

    /// The 8-bit channel in `pixel`: the field's top 8 bits, a shorter
    /// field's bits repeated into the low ones (Wine's dibdrv get_field,
    /// what Windows' tests of it pin down).
    pub fn get(self, pixel: u32) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let shift = self.shift as i32 + self.len as i32 - 8;
        let value = (if shift < 0 { pixel << -shift } else { pixel >> shift }) & self.top();
        if self.len < 8 { value | value >> self.len } else { value }
    }

    /// An 8-bit channel put into the field: its top bits, a longer
    /// field's low bits 0 (Wine's put_field).
    pub fn put(self, channel: u32) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let shift = self.shift as i32 + self.len as i32 - 8;
        let value = channel & self.top();
        if shift < 0 { value >> -shift } else { value << shift }
    }
}

/// The three fields of a 16- or 32-bit pixel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fields(pub(super) [Field; 3]);

impl Fields {
    pub fn of((red, green, blue): (u32, u32, u32)) -> Fields {
        Fields([Field::of(red), Field::of(green), Field::of(blue)])
    }

    /// A pixel as 0x00RRGGBB.
    pub fn rgb(self, pixel: u32) -> u32 {
        let [r, g, b] = self.0;
        r.get(pixel) << 16 | g.get(pixel) << 8 | b.get(pixel)
    }

    /// 0x00RRGGBB as a pixel.
    pub fn pixel(self, rgb: u32) -> u32 {
        let [r, g, b] = self.0;
        r.put((rgb >> 16) & 0xFF) | g.put((rgb >> 8) & 0xFF) | b.put(rgb & 0xFF)
    }
}

/// The masks of a 16-bit BI_RGB pixel (5-5-5).
pub const MASKS_555: (u32, u32, u32) = (0x7C00, 0x03E0, 0x001F);

/// The masks a DIB of `bpp` bits with `masks` lays its pixels out by:
/// its own for BI_BITFIELDS, BI_RGB's (555, 888) otherwise.
pub(super) fn masks_of(bpp: u16, masks: Option<(u32, u32, u32)>) -> (u32, u32, u32) {
    masks.unwrap_or(if bpp == 16 { MASKS_555 } else { STANDARD_MASKS })
}

pub(super) fn expand(value: u32, mask: u32) -> u32 {
    Field::of(mask).get(value)
}

/// Decode DIB rows `start..start+lines` (bottom-up numbering for positive
/// heights) into `surface`.
pub fn decode_dib(info: &DibInfo, bits: &[u8], surface: &mut Surface, start: usize, lines: usize) {
    let width = info.width.unsigned_abs() as usize;
    let height = info.height.unsigned_abs() as usize;
    let bottom_up = info.height > 0;
    if info.compression == 1 || info.compression == 2 {
        decode_rle(info, bits, surface);
        return;
    }
    let stride = info.stride();
    let plain_rows = !surface.is_mono() && (info.bpp == 24 || (info.bpp == 32 && info.masks.is_none_or(|masks| masks == STANDARD_MASKS)));
    // A 32-bit pixel's alpha byte, into a surface that keeps it (#264).
    let keep = surface.keep();
    // Where a 16- or 32-bit pixel's colours are (#269).
    let fields = Fields::of(masks_of(info.bpp, info.masks));
    for line in start..(start + lines).min(height) {
        let row_offset = (line - start) * stride;
        let y = if bottom_up { height - 1 - line } else { line };
        if row_offset + stride > bits.len() {
            break;
        }
        let row = &bits[row_offset..row_offset + stride];
        // 24- and 32-bit rows (a window's backing store) straight into the
        // surface's row: a 1080p BitBlt decodes two million pixels (#212).
        if plain_rows {
            let surface_width = surface.width.max(0) as usize;
            if y >= surface.height.max(0) as usize {
                continue;
            }
            let out = &mut surface.pixels[y * surface_width..y * surface_width + width.min(surface_width)];
            if info.bpp == 32 {
                for (to, from) in out.iter_mut().zip(row.chunks_exact(4)) {
                    *to = u32::from_le_bytes([from[0], from[1], from[2], from[3]]) & keep;
                }
            } else {
                for (to, from) in out.iter_mut().zip(row.chunks_exact(3)) {
                    *to = u32::from_le_bytes([from[0], from[1], from[2], 0]);
                }
            }
            continue;
        }
        for x in 0..width {
            let color = match info.bpp {
                1 => {
                    let index = (row[x / 8] >> (7 - x % 8)) & 1;
                    info.colors
                        .get(index as usize)
                        .copied()
                        .unwrap_or(if index == 0 { 0 } else { 0xFFFFFF })
                }
                4 => {
                    let byte = row[x / 2];
                    let index = if x % 2 == 0 { byte >> 4 } else { byte & 0xF };
                    info.colors.get(index as usize).copied().unwrap_or(0)
                }
                8 => info.colors.get(row[x] as usize).copied().unwrap_or(0),
                16 => fields.rgb(u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) as u32),
                24 => {
                    (row[x * 3 + 2] as u32) << 16 | (row[x * 3 + 1] as u32) << 8 | row[x * 3] as u32
                }
                32 => {
                    let value = u32::from_le_bytes([
                        row[x * 4],
                        row[x * 4 + 1],
                        row[x * 4 + 2],
                        row[x * 4 + 3],
                    ]);
                    fields.rgb(value)
                }
                _ => 0,
            };
            surface.put(x as i32, y as i32, color);
        }
    }
}

fn decode_rle(info: &DibInfo, bits: &[u8], surface: &mut Surface) {
    let height = info.height.unsigned_abs() as i32;
    let four = info.compression == 2;
    let (mut x, mut line) = (0i32, 0i32);
    let mut index = 0usize;
    let put = |x: i32, line: i32, value: u8, surface: &mut Surface| {
        let y = height - 1 - line;
        let color = info.colors.get(value as usize).copied().unwrap_or(0);
        surface.put(x, y, color);
    };
    while index + 1 < bits.len() {
        let count = bits[index];
        let value = bits[index + 1];
        index += 2;
        if count > 0 {
            for n in 0..count {
                let v = if four {
                    if n % 2 == 0 {
                        value >> 4
                    } else {
                        value & 0xF
                    }
                } else {
                    value
                };
                put(x, line, v, surface);
                x += 1;
            }
            continue;
        }
        match value {
            0 => {
                x = 0;
                line += 1;
            }
            1 => break,
            2 => {
                if index + 1 < bits.len() {
                    x += bits[index] as i32;
                    line += bits[index + 1] as i32;
                    index += 2;
                }
            }
            absolute => {
                let n = absolute as usize;
                let bytes = if four { n.div_ceil(2) } else { n };
                for k in 0..n {
                    let v = if four {
                        let byte = *bits.get(index + k / 2).unwrap_or(&0);
                        if k % 2 == 0 {
                            byte >> 4
                        } else {
                            byte & 0xF
                        }
                    } else {
                        *bits.get(index + k).unwrap_or(&0)
                    };
                    put(x, line, v, surface);
                    x += 1;
                }
                index += bytes + (bytes & 1);
            }
        }
    }
}

/// Encode surface rows into DIB bits for `info`'s format.
pub fn encode_dib(info: &DibInfo, surface: &Surface, start: usize, lines: usize) -> Vec<u8> {
    let width = info.width.unsigned_abs() as usize;
    let height = info.height.unsigned_abs() as usize;
    let bottom_up = info.height > 0;
    let stride = info.stride();
    let lines = lines.min(height.saturating_sub(start));
    let mut out = vec![0u8; stride * lines];
    let mut cache: HashMap<Rgb, u8> = HashMap::new();
    // A surface's alpha bytes go into 32-bit pixels that have them
    // (BI_RGB, the standard masks); else they are 0 (#264).
    let standard = info.masks.is_none_or(|masks| masks == STANDARD_MASKS);
    let keep = surface.keep();
    // Where a 16- or 32-bit pixel's colours go (#269).
    let fields = Fields::of(masks_of(info.bpp, info.masks));
    for line in start..start + lines {
        let y = if bottom_up { height - 1 - line } else { line };
        let row = &mut out[(line - start) * stride..(line - start + 1) * stride];
        for x in 0..width {
            let color = surface.get(x as i32, y as i32).unwrap_or(0);
            match info.bpp {
                1 => {
                    let index = if info.colors.len() >= 2 {
                        *cache
                            .entry(color)
                            .or_insert_with(|| nearest_index(&info.colors, color) as u8)
                    } else {
                        u8::from(color == 0xFFFFFF)
                    };
                    if index != 0 {
                        row[x / 8] |= 0x80 >> (x % 8);
                    }
                }
                4 => {
                    let index = *cache
                        .entry(color)
                        .or_insert_with(|| nearest_index(&info.colors, color) as u8);
                    if x % 2 == 0 {
                        row[x / 2] |= index << 4;
                    } else {
                        row[x / 2] |= index & 0xF;
                    }
                }
                8 => {
                    row[x] = *cache
                        .entry(color)
                        .or_insert_with(|| nearest_index(&info.colors, color) as u8);
                }
                16 => {
                    let value = fields.pixel(color) as u16;
                    row[x * 2..x * 2 + 2].copy_from_slice(&value.to_le_bytes());
                }
                24 => {
                    row[x * 3] = color as u8;
                    row[x * 3 + 1] = (color >> 8) as u8;
                    row[x * 3 + 2] = (color >> 16) as u8;
                }
                32 => {
                    // BI_RGB's layout (most 32-bit DIBs, VLC's) as it is;
                    // other masks a field at a time (#269).
                    let value = if standard { color & keep } else { fields.pixel(color) };
                    row[x * 4..x * 4 + 4].copy_from_slice(&value.to_le_bytes());
                }
                _ => {}
            }
        }
    }
    out
}

pub(super) fn dib_section_info(section: &DibSection) -> DibInfo {
    DibInfo {
        width: section.width,
        height: section.height,
        bpp: section.bpp,
        compression: if section.masks.is_some() { 3 } else { 0 },
        size_image: 0,
        header_size: 40,
        colors: section.colors.clone(),
        color_count: section.colors.len(),
        masks: section.masks,
        table_va: 0,
    }
}

/// Refresh a DIB section's host surface from its guest bits.
pub(crate) fn sync_in(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        if let Some(section) = &bitmap.dib {
            let info = dib_section_info(section);
            if let Some(bits) = memory.read_bytes(section.bits, info.image_size()) {
                let lines = info.height.unsigned_abs() as usize;
                decode_dib(&info, &bits, &mut bitmap.surface, 0, lines);
            }
        }
    }
}

/// Refresh rows `top..bottom` (of the surface, top-down) of a DIB
/// section's host surface from its guest bits: what a blit reads of it.
/// Qt flushes a few rows of its window's backing store (a DIB section as
/// large as the window) at a time; reading and decoding all of it for
/// each flush held VLC's process lock 5 ms a BitBlt (#176).
pub(super) fn sync_in_rows(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32, top: i32, bottom: i32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        if let Some(section) = &bitmap.dib {
            let info = dib_section_info(section);
            let height = info.height.unsigned_abs() as i32;
            let (top, bottom) = (top.clamp(0, height), bottom.clamp(0, height));
            if top >= bottom {
                return;
            }
            // DIB lines count from the bottom row in a bottom-up section.
            let first = if info.height > 0 { height - bottom } else { top } as usize;
            let lines = (bottom - top) as usize;
            let stride = info.stride();
            if let Some(bits) = memory.read_bytes(section.bits + (first * stride) as u32, lines * stride) {
                decode_dib(&info, &bits, &mut bitmap.surface, first, lines);
            }
        }
    }
}

/// A blit's source rows of at least this many bytes are read and decoded
/// without the process's lock (`sync_in_rows_unlocked`); for less, giving
/// the lock up and taking it back costs more than it saves.
const UNLOCKED_DIB_BYTES: usize = 64 * 1024;

/// What `sync_in_rows_unlocked` decoded: the section, its bits, the rows
/// (of the surface, top-down) and their pixels.
pub(super) struct DecodedRows {
    pub(super) handle: u32,
    pub(super) bits: u32,
    pub(super) top: i32,
    pub(super) bottom: i32,
    pub(super) pixels: Vec<Rgb>,
}

/// [`sync_in_rows`]' reading and decoding, done without the process's lock
/// where the memory can be read so (`GuestMemory::read_bytes_unlocked`):
/// Qt flushes its window's backing store (a DIB section as large as the
/// window) with BitBlt, 260 times in 5 seconds of a 1080p video in VLC,
/// 1.4 ms of vlc.exe's lock each (#212). The rows are put into the
/// section's surface later, with the lock (`put_decoded_rows`). None when
/// they could not be read so (or are too few to be worth it): the caller
/// reads them with the lock. The program's pixels are its own memory:
/// another of its threads changing them meanwhile is a race in the
/// program, as on Windows.
pub(super) fn sync_in_rows_unlocked(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, top: i32, bottom: i32) -> Option<DecodedRows> {
    let (info, bits, top, bottom, bpp) = {
        let shared = ctx.shared.borrow();
        let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return None };
        let section = bitmap.dib.as_ref()?;
        let info = dib_section_info(section);
        let height = info.height.unsigned_abs() as i32;
        // (Run-length encoded and odd sections: the usual way.)
        if bitmap.surface.width != info.width.abs() || bitmap.surface.height != height || info.compression == 1 || info.compression == 2 {
            return None;
        }
        (info, section.bits, top.clamp(0, height), bottom.clamp(0, height), (bitmap.surface.bits_per_pixel, bitmap.surface.alpha))
    };
    let lines = (bottom - top).max(0) as usize;
    let stride = info.stride();
    if lines * stride < UNLOCKED_DIB_BYTES {
        return None;
    }
    let height = info.height.unsigned_abs() as i32;
    let first = if info.height > 0 { height - bottom } else { top } as usize;
    let pixels = crate::win32::slow::rendering(ctx, || {
        let data = memory.read_bytes_unlocked(bits + (first * stride) as u32, lines * stride)?;
        // (32-bit rows as they are, into a buffer not zeroed first, #1785.)
        if info.bpp == 32 && bpp.0 != 1 && info.masks.is_none_or(|masks| masks == STANDARD_MASKS) {
            let keep = if bpp.1 { u32::MAX } else { 0xFF_FFFF };
            if let Some(pixels) = dib_rows::plain_rows(&data, info.width.unsigned_abs() as usize, lines, info.height > 0, keep) {
                return Some(pixels);
            }
        }
        // The rows as a section of their own, `lines` high: its row 0 is
        // the surface's row `top`, bottom-up or top-down alike.
        let mut part_info = info.clone();
        part_info.height = if info.height > 0 { lines as i32 } else { -(lines as i32) };
        let mut part = Surface::new(info.width.abs(), lines as i32, bpp.0);
        part.alpha = bpp.1;
        decode_dib(&part_info, &data, &mut part, 0, lines);
        Some(part.pixels)
    })?;
    Some(DecodedRows { handle, bits, top, bottom, pixels })
}

/// Put rows `sync_in_rows_unlocked` decoded into their section's surface:
/// false if the section changed meanwhile (gone, other bits, another
/// size), and the caller reads them again with the lock.
pub(super) fn put_decoded_rows(shared: &mut SharedState, rows: &DecodedRows) -> bool {
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&rows.handle) else { return false };
    let Some(section) = &bitmap.dib else { return false };
    let width = bitmap.surface.width.max(0) as usize;
    let span = rows.top.max(0) as usize * width..rows.bottom.max(0) as usize * width;
    if section.bits != rows.bits || section.width.abs() != bitmap.surface.width || rows.pixels.len() != span.len() || span.end > bitmap.surface.pixels.len() {
        return false;
    }
    bitmap.surface.pixels[span].copy_from_slice(&rows.pixels);
    true
}

/// A copy of a bitmap's pixels (DIB sections read from guest memory),
/// their colour only (0x00RRGGBB).
pub fn bitmap_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, handle);
    let mut surface = shared.gdi.bitmap_surface(handle)?.clone();
    if surface.alpha {
        surface.alpha = false;
        surface.pixels.iter_mut().for_each(|pixel| *pixel &= 0xFF_FFFF);
    }
    Some(surface)
}

/// A copy of a bitmap's pixels with their alpha, when it keeps one
/// (`Surface::alpha`: a 32-bit bitmap's top byte).
pub fn bitmap_argb(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, handle);
    shared.gdi.bitmap_surface(handle).cloned()
}

/// A new device-dependent bitmap object holding `surface`.
pub fn insert_bitmap(ctx: &ApiContext, surface: Surface) -> u32 {
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }))
}

/// Write a DIB section's host surface back to its guest bits. A section
/// whose pixels do not all survive a trip through 8 bits a channel keeps
/// the bits of the pixels not drawn ([`keep_undrawn`]).
pub(super) fn sync_out(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        let drawn = bitmap.surface.drawn.take();
        if let Some(section) = &bitmap.dib {
            let drawn = drawn.filter(|_| bitmap.surface.width == section.width.abs() && bitmap.surface.height == section.height.abs());
            let info = dib_section_info(section);
            let lines = info.height.unsigned_abs() as usize;
            let mut bits = encode_dib(&info, &bitmap.surface, 0, lines);
            if let Some(fields) = lossy_fields(section) {
                if let Some(old) = memory.read_bytes(section.bits, bits.len()) {
                    keep_undrawn(fields, (section.bpp, section.width, section.height), drawn.as_deref(), &old, &mut bits);
                }
            }
            let _ = memory.write_bytes(section.bits, &bits);
        }
    }
}

/// Start noting which pixels of a DIB section's surface a drawing call
/// writes, if it is one whose pixels do not all survive a trip through 8
/// bits a channel ([`sync_out`] writes it back by them).
pub(super) fn track_drawing(shared: &mut SharedState, handle: u32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        if bitmap.dib.as_ref().is_some_and(|section| lossy_fields(section).is_some()) {
            bitmap.surface.track_drawing();
        }
    }
}

/// The fields of a section whose pixels do not all survive a trip through
/// 8 bits a channel: 16-bit ones (the bit 555 leaves over) and 32-bit ones
/// with masks other than 888 (fields longer than 8 bits, bits no field
/// has). Not BI_RGB's 32 bits, which go as they are.
pub(super) fn lossy_fields(section: &DibSection) -> Option<Fields> {
    let standard = section.masks.is_none_or(|masks| masks == STANDARD_MASKS);
    (section.bpp == 16 || (section.bpp == 32 && !standard)).then(|| Fields::of(masks_of(section.bpp, section.masks)))
}

/// Each `bpp`-bit pixel of `new` (a section's bits encoded from its
/// surface) that was not drawn goes back to its `old` pixel: GDI on
/// Windows leaves the pixels it does not draw as they are, the low bits of
/// a 10-bit field and bits outside the masks with them (#269), and writes
/// a drawn one whole, the fields and 0 elsewhere, even in the colour it
/// already had (#321). `drawn` has a bit a pixel, set for the drawn ones;
/// without it (a surface changed in a way not tracked) a pixel whose
/// colour is its old pixel's counts as not drawn.
pub(super) fn keep_undrawn(fields: Fields, (bpp, width, height): (u16, i32, i32), drawn: Option<&[u64]>, old: &[u8], new: &mut [u8]) {
    let size = bpp as usize / 8;
    let width = width.unsigned_abs() as usize;
    let lines = height.unsigned_abs() as usize;
    let stride = (width * bpp as usize).div_ceil(32) * 4;
    let pixel = |bytes: &[u8]| bytes.iter().rev().fold(0u32, |value, &byte| value << 8 | byte as u32);
    for (line, (new, old)) in new.chunks_exact_mut(stride).zip(old.chunks_exact(stride)).enumerate().take(lines) {
        // (The surface's rows go top-down, a bottom-up section's lines up.)
        let y = if height > 0 { lines - 1 - line } else { line };
        // (A row's padding is no pixel's: it stays as it was.)
        new[width * size..].copy_from_slice(&old[width * size..]);
        for (x, (new, old)) in new.chunks_exact_mut(size).zip(old.chunks_exact(size)).take(width).enumerate() {
            let index = y * width + x;
            let undrawn = match drawn {
                Some(drawn) => drawn.get(index / 64).is_some_and(|word| word & (1 << (index % 64)) == 0),
                None => pixel(new) != pixel(old) && fields.rgb(pixel(new)) == fields.rgb(pixel(old)),
            };
            if undrawn {
                new.copy_from_slice(old);
            }
        }
    }
}

/// A bitmap's pixels as GetBitmapBits and SetBitmapBits lay them out:
/// its own bits per pixel, rows top-down, each a whole number of 16-bit
/// words; the DibInfo (top-down, rows of 32-bit words) its rows encode
/// and decode with, and the bytes of a row.
fn bitmap_bits_layout(bitmap: &Bitmap) -> (DibInfo, usize) {
    let surface = &bitmap.surface;
    let (bpp, colors, masks) = match &bitmap.dib {
        Some(section) => (section.bpp, section.colors.clone(), section.masks),
        None => (ddb_bpp(surface), if surface.is_mono() { vec![0, 0xFF_FFFF] } else { Vec::new() }, None),
    };
    let info = DibInfo {
        width: surface.width,
        height: -surface.height,
        bpp,
        compression: if masks.is_some() { 3 } else { 0 },
        size_image: 0,
        header_size: 40,
        color_count: colors.len(),
        colors,
        masks,
        table_va: 0,
    };
    let stride = (surface.width.max(0) as usize * bpp as usize).div_ceil(16) * 2;
    (info, stride)
}

/// `GetBitmapBits(bitmap, count, bits)`: up to `count` bytes of the
/// bitmap's pixels (a negative or larger count: all of them) into
/// `bits`, as [`bitmap_bits_layout`] lays them out: a 32-bit bitmap's
/// alpha bytes too (#265). The bytes copied; with no `bits` the size of
/// them all; 0 for a handle that is not a bitmap. (Wine's
/// NtGdiGetBitmapBits.)
pub(super) fn get_bitmap_bits(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, count: i32, bits: u64) -> i32 {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, handle);
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return 0 };
    let (info, stride) = bitmap_bits_layout(bitmap);
    let all = stride * bitmap.surface.height.max(0) as usize;
    if bits == 0 {
        return all as i32;
    }
    let count = if count < 0 || count as usize > all { all } else { count as usize };
    let lines = count.div_ceil(stride.max(1));
    let encoded = encode_dib(&info, &bitmap.surface, 0, lines);
    let words = info.stride();
    let mut out = Vec::with_capacity(lines * stride);
    for row in encoded.chunks(words.max(1)) {
        out.extend_from_slice(&row[..stride.min(row.len())]);
    }
    out.truncate(count);
    // (`bits` whole: a 64-bit program's above 4 GiB, #2028.)
    if memory.write_bytes_at(bits, &out).is_none() {
        return 0;
    }
    count as i32
}

/// `SetBitmapBits(bitmap, count, bits)`: the bitmap's pixels from up to
/// `count` bytes at `bits` (a negative count taken as positive), laid
/// out as [`bitmap_bits_layout`] says: a 32-bit bitmap's alpha bytes
/// too (#265). Of a last row given in part only its whole pixels change.
/// The bytes used; 0 without bits or a bitmap. (Wine's
/// NtGdiSetBitmapBits.)
pub(super) fn set_bitmap_bits(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, count: i32, bits: u64) -> i32 {
    if bits == 0 {
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return 0 };
    let (info, stride) = bitmap_bits_layout(bitmap);
    let count = (count.unsigned_abs() as usize).min(stride * bitmap.surface.height.max(0) as usize);
    let Some(data) = memory.read_bytes_at(bits, count) else { return 0 };
    let lines = count.div_ceil(stride.max(1));
    // (Its first rows, the last of them perhaps in part.)
    let rows = Reach::inside(Rect::new(0, 0, bitmap.surface.width, lines as i32));
    let clip = Region::from_rect(bitmap.surface.bounds());
    let held = dib_part::Held::bring_in(memory, shared, handle, &clip, Some(rows));
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) else { return 0 };
    let words = info.stride();
    let mut rows = vec![0u8; lines * words];
    for (to, from) in rows.chunks_mut(words.max(1)).zip(data.chunks(stride.max(1))) {
        to[..from.len()].copy_from_slice(from);
    }
    let width = bitmap.surface.width.max(0) as usize;
    let mut decoded = Surface::new(width as i32, lines as i32, bitmap.surface.bits_per_pixel);
    decoded.alpha = bitmap.surface.alpha;
    let mut part = info.clone();
    part.height = -(lines as i32);
    decode_dib(&part, &rows, &mut decoded, 0, lines);
    // The whole pixels the bytes cover.
    let pixels = ((count / stride.max(1)) * width + ((count % stride.max(1)) * 8 / info.bpp.max(1) as usize).min(width)).min(decoded.pixels.len());
    bitmap.surface.pixels[..pixels].copy_from_slice(&decoded.pixels[..pixels]);
    bitmap.surface.mark_drawn(0..pixels);
    held.write_back(memory, shared);
    count as i32
}

/// A device-dependent bitmap's bits per pixel: 1 (monochrome), 32 (it
/// keeps alpha) or 24.
pub(super) fn ddb_bpp(surface: &Surface) -> u16 {
    match () {
        _ if surface.is_mono() => 1,
        _ if surface.alpha => 32,
        _ => 24,
    }
}

/// The DIB section behind a bitmap handle.
pub(super) fn section_of(shared: &SharedState, handle: u32) -> Option<DibSection> {
    match shared.gdi.objects.get(&handle) {
        Some(GdiObject::Bitmap(Bitmap { dib: Some(section), .. })) => Some(section.clone()),
        _ => None,
    }
}

/// Whether a DIB section's pixels have an alpha byte: 32 bits, BI_RGB or
/// the standard BI_BITFIELDS masks.
pub(crate) fn has_alpha_byte(section: &DibSection) -> bool {
    section.bpp == 32 && section.masks.is_none_or(|masks| masks == STANDARD_MASKS)
}
