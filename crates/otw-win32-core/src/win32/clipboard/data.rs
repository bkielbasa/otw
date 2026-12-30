//! The clipboard's data: stored, converted between the formats Windows synthesises and handed out as handles.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Pack a surface as a 24-bit bottom-up DIB (BITMAPINFOHEADER + bits).
pub fn surface_to_dib(surface: &Surface) -> Vec<u8> {
    let info = DibInfo {
        width: surface.width,
        height: surface.height,
        bpp: 24,
        compression: 0,
        size_image: 0,
        header_size: 40,
        colors: Vec::new(),
        color_count: 0,
        masks: None,
        table_va: 0,
    };
    let bits = gdi::encode_dib(&info, surface, 0, surface.height.max(0) as usize);
    let mut out = Vec::with_capacity(40 + bits.len());
    for value in [40u32, surface.width as u32, surface.height as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for value in [0u32, bits.len() as u32, 3780, 3780, 0, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&bits);
    out
}

/// Decode a packed DIB held in host memory.
pub fn dib_to_surface(bytes: &[u8]) -> Option<Surface> {
    let u32_at = |i: usize| {
        bytes
            .get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u16_at = |i: usize| {
        bytes
            .get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let header_size = u32_at(0)?;
    let (width, height, bpp, compression, clr_used, quad) = if header_size == 12 {
        (
            u16_at(4)? as i16 as i32,
            u16_at(6)? as i16 as i32,
            u16_at(10)?,
            0,
            0,
            false,
        )
    } else {
        (
            u32_at(4)? as i32,
            u32_at(8)? as i32,
            u16_at(14)?,
            u32_at(16)?,
            u32_at(32)?,
            true,
        )
    };
    if width <= 0 || height == 0 || width > 16384 || height.abs() > 16384 {
        return None;
    }
    let mut offset = header_size as usize;
    let mut masks = None;
    if compression == 3 && (bpp == 16 || bpp == 32) {
        // At a BITMAPINFO's colours even in a CF_DIBV5's header, which
        // has them as its own fields (#269).
        masks = Some((u32_at(40)?, u32_at(44)?, u32_at(48)?));
        offset = offset.max(52);
    }
    let count = if bpp <= 8 {
        if clr_used == 0 {
            1usize << bpp
        } else {
            clr_used as usize
        }
    } else {
        clr_used as usize
    };
    let entry = if quad { 4 } else { 3 };
    let mut colors = Vec::new();
    if bpp <= 8 {
        for index in 0..count {
            let c = bytes.get(offset + index * entry..offset + index * entry + 3)?;
            colors.push((c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32);
        }
    }
    offset += if bpp <= 8 { count * entry } else { count * 4 };
    let info = DibInfo {
        width,
        height,
        bpp,
        compression,
        size_image: bytes.len().saturating_sub(offset) as u32,
        header_size,
        colors: colors.clone(),
        color_count: colors.len(),
        masks,
        table_va: 0,
    };
    let mut surface = Surface::new(width, height.abs(), 24);
    gdi::decode_dib(
        &info,
        bytes.get(offset..)?,
        &mut surface,
        0,
        height.unsigned_abs() as usize,
    );
    Some(surface)
}

/// A bitmap's pixels, a DIB section's as the program's bits are now.
pub(super) fn bitmap_surface(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Surface> {
    gdi::bitmap_argb(ctx, memory, handle)
}

/// Bytes of a global memory block: a fixed one's own, a moveable one's
/// (GMEM_MOVEABLE, as programs give SetClipboardData) where its handle
/// says (#661).
pub(crate) fn global_bytes(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    handle: u32,
) -> Option<Vec<u8>> {
    let (data, size) = ctx.shared.borrow().heap.global_data(handle)?;
    memory.read_bytes(data, size as usize)
}

pub(super) fn text_of(bytes: &[u8]) -> Vec<u8> {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    bytes[..end].to_vec()
}

/// Remove all data (EmptyClipboard).
pub fn empty(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    empty_as(ctx, memory, 0);
}

/// Remove all data, `owner` owning the clipboard from now.
pub(super) fn empty_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32) {
    sync(ctx, memory);
    snapshot_host(ctx, memory);
    let (handles, source) = {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        clipboard.entries.clear();
        clipboard.delayed.clear();
        let handles: Vec<(u32, u32)> = clipboard.handles.drain().collect();
        let source = std::mem::take(&mut clipboard.ole_source);
        (handles, source)
    };
    // The owner (of any process) hears that its contents went.
    let previous = ctx.shared.borrow().clipboard.system.with(|s| s.owner);
    if previous != 0 {
        tell(ctx, memory, previous, WM_DESTROYCLIPBOARD, 0, 0, false);
    }
    for (cf, handle) in handles {
        free_handle(ctx, memory, cf, handle);
    }
    if source != 0 {
        com_call(memory, source, 2, &[]);
    }
    ctx.shared.borrow_mut().clipboard.owner = owner;
    publish(ctx, memory);
}

pub(super) fn free_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32, handle: u32) {
    if cf == CF_METAFILEPICT {
        // The METAFILEPICT's metafile goes with it.
        if let Some((_, _, _, metafile)) = read_picture(ctx, memory, handle) {
            ctx.shared.borrow_mut().gdi.objects.remove(&metafile);
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    if cf == CF_BITMAP || cf == CF_ENHMETAFILE {
        shared.gdi.objects.remove(&handle);
    } else {
        shared.heap.global_free(handle);
    }
}

/// Store data for `cf` given a guest handle (SetClipboardData).
pub fn set_data(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    cf: u32,
    handle: u32,
) -> bool {
    if handle == 0 {
        // Delayed rendering: the owner promises the format, and renders it
        // when asked (WM_RENDERFORMAT). Only while it has the clipboard
        // open.
        if ctx.shared.borrow().clipboard.open == 0 {
            return false;
        }
        // (As promised: the owner is asked for that very format.)
        let format = format_of(ctx, cf);
        {
            let mut shared = ctx.shared.borrow_mut();
            let clipboard = &mut shared.clipboard;
            clipboard.entries.retain(|(f, _)| *f != format);
            if !clipboard.delayed.contains(&format) {
                clipboard.delayed.push(format);
            }
        }
        publish(ctx, memory);
        return true;
    }
    let (format, bytes) = match cf {
        CF_BITMAP => match bitmap_surface(ctx, memory, handle) {
            Some(surface) => (ClipFormat::Standard(CF_DIB), surface_to_dib(&surface)),
            None => return false,
        },
        // The metafile's file is kept.
        CF_ENHMETAFILE => match crate::win32::emfdc::clipboard_bytes(ctx, handle) {
            Some(bytes) => (ClipFormat::Standard(CF_ENHMETAFILE), bytes),
            None => return false,
        },
        // A METAFILEPICT: its mapping mode and extents, and its
        // metafile's bytes.
        CF_METAFILEPICT => match picture_bytes(ctx, memory, handle) {
            Some(bytes) => (ClipFormat::Standard(CF_METAFILEPICT), bytes),
            None => return false,
        },
        CF_TEXT | CF_OEMTEXT => match global_bytes(ctx, memory, handle) {
            Some(bytes) => (ClipFormat::Standard(CF_TEXT), text_of(&bytes)),
            None => return false,
        },
        CF_UNICODETEXT => match global_bytes(ctx, memory, handle) {
            Some(bytes) => {
                // Kept as Unicode too: readers of CF_UNICODETEXT get the
                // characters outside the ANSI code page.
                let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
                let wide: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                ctx.shared.borrow_mut().clipboard.entries.retain(|(f, _)| *f != ClipFormat::Standard(CF_UNICODETEXT));
                ctx.shared.borrow_mut().clipboard.entries.push((ClipFormat::Standard(CF_UNICODETEXT), wide));
                let code_page = locale_code_page(&text_locale(ctx));
                (ClipFormat::Standard(CF_TEXT), crate::win32::unicode::wide_to_cp(code_page, &units))
            }
            None => return false,
        },
        _ => match global_bytes(ctx, memory, handle) {
            Some(bytes) => (format_of(ctx, cf), bytes),
            None => return false,
        },
    };
    let is_text = format == ClipFormat::Standard(CF_TEXT);
    let asked = format_of(ctx, cf);
    let rendering = {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        // A promise kept: WM_RENDERFORMAT's or WM_RENDERALLFORMATS's
        // answer, from whichever process asked.
        let kept = clipboard.delayed.contains(&format) || clipboard.delayed.contains(&asked);
        clipboard.entries.retain(|(f, _)| *f != format);
        clipboard.delayed.retain(|f| *f != format && *f != asked);
        if format == ClipFormat::Standard(CF_TEXT) {
            // The text's Unicode form is what was promised, if it was.
            clipboard.delayed.retain(|f| *f != ClipFormat::Standard(CF_UNICODETEXT));
        }
        clipboard.entries.push((format, bytes.clone()));
        // The caller's handle now belongs to the clipboard.
        clipboard.handles.insert(cf, handle);
        clipboard.rendering.is_some() || kept
    };
    if is_text {
        // (Text has a locale, #696.)
        keep_locale(ctx);
    }
    if rendering {
        // Data the owner promised: the contents did not change, they
        // arrived.
        publish_quietly(ctx);
    } else {
        publish(ctx, memory);
    }
    if is_text && host_enabled(memory) {
        push_host(ctx, &bytes);
    }
    true
}

/// The locale of the clipboard's text (CF_LOCALE): the one stored, else
/// the program's input language's, which is stored, as Windows stores it
/// when the clipboard closes with text but no locale (#696). Returns it.
fn text_locale(ctx: &ApiContext) -> Vec<u8> {
    stored(ctx, &ClipFormat::Standard(CF_LOCALE)).unwrap_or_else(|| (crate::win32::kbdapi::layout(ctx) & 0xFFFF).to_le_bytes().to_vec())
}

/// Store the text's locale (`text_locale`) if none is: after the text.
fn keep_locale(ctx: &ApiContext) {
    let locale = text_locale(ctx);
    let mut shared = ctx.shared.borrow_mut();
    let entries = &mut shared.clipboard.entries;
    if !entries.iter().any(|(f, _)| *f == ClipFormat::Standard(CF_LOCALE)) {
        entries.push((ClipFormat::Standard(CF_LOCALE), locale));
    }
}

/// The ANSI code page of a CF_LOCALE (an LCID): what text on the
/// clipboard converts between CF_TEXT and CF_UNICODETEXT in, as Windows
/// converts it (Windows-1250 for Polish's 0x0415, #696).
pub fn locale_code_page(locale: &[u8]) -> u32 {
    match locale.get(..4) {
        Some(b) => crate::win32::unicode::code_page_of_language(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 0xFFFF),
        None => crate::win32::unicode::ACP,
    }
}

/// Put text on the clipboard directly (used by the EDIT control).
pub fn set_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    owner: u32,
    text: &[u8],
) {
    set_texts(ctx, memory, owner, text, None);
}

/// Empty the clipboard and put text there, its Unicode form too if given;
/// the listeners hear of it once.
fn set_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &[u8], wide: Option<&[u16]>) {
    // (As one change: not as an empty clipboard first.)
    let open = std::mem::replace(&mut ctx.shared.borrow_mut().clipboard.open, owner.max(1));
    empty(ctx, memory);
    // (The text's locale: the input language's, #696.)
    let locale = text_locale(ctx);
    let converted;
    let text = match wide {
        Some(units) => {
            converted = crate::win32::unicode::wide_to_cp(locale_code_page(&locale), units);
            &converted[..]
        }
        None => text,
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        // (The Unicode form first: what a reader should prefer.)
        if let Some(units) = wide {
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            clipboard.entries.push((ClipFormat::Standard(CF_UNICODETEXT), bytes));
        }
        clipboard.entries.push((ClipFormat::Standard(CF_TEXT), text.to_vec()));
        clipboard.entries.push((ClipFormat::Standard(CF_LOCALE), locale));
        clipboard.owner = owner;
        clipboard.open = open;
        clipboard.dirty = false;
    }
    publish(ctx, memory);
    if host_enabled(memory) {
        push_host(ctx, text);
    }
}

/// Clipboard text, if any (used by the EDIT control): the ANSI form.
pub fn get_text(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<Vec<u8>> {
    available_formats(ctx, memory);
    if ask_owner(ctx, memory, CF_TEXT) {
        return None;
    }
    if let Some(text) = stored(ctx, &ClipFormat::Standard(CF_TEXT)) {
        return Some(text);
    }
    let code_page = stored(ctx, &ClipFormat::Standard(CF_LOCALE)).map_or(crate::win32::unicode::ACP, |l| locale_code_page(&l));
    stored(ctx, &ClipFormat::Standard(CF_UNICODETEXT)).map(|wide| crate::win32::unicode::wide_to_cp(code_page, &units_of(&wide)))
}

/// UTF-16 code units of stored bytes, up to the first NUL.
pub(super) fn units_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect()
}

/// Put Unicode text on the clipboard (the console's copy): its UTF-16 form
/// and the ANSI form for programs that ask for CF_TEXT.
pub fn set_unicode_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    owner: u32,
    units: &[u16],
) {
    // (CF_TEXT in the code page of the input language, `set_texts`.)
    set_texts(ctx, memory, owner, &[], Some(units));
}

/// Clipboard text as UTF-16 (the console's paste): the Unicode form when
/// there is one, else the ANSI text.
pub fn get_unicode_text(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<Vec<u16>> {
    available_formats(ctx, memory);
    if ask_owner(ctx, memory, CF_UNICODETEXT) {
        return None;
    }
    if let Some(wide) = stored(ctx, &ClipFormat::Standard(CF_UNICODETEXT)) {
        return Some(units_of(&wide));
    }
    let code_page = stored(ctx, &ClipFormat::Standard(CF_LOCALE)).map_or(crate::win32::unicode::ACP, |l| locale_code_page(&l));
    stored(ctx, &ClipFormat::Standard(CF_TEXT)).map(|text| crate::win32::unicode::cp_to_wide(code_page, &text))
}

/// The bytes of memory format `cf` given what the clipboard stores
/// (`stored`), made from another format when Windows would synthesise
/// it: text with its terminating NUL in the code page or UTF-16 asked
/// for, the locale of text, either DIB from the other.
pub fn convert(cf: u32, stored: &dyn Fn(u32) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    use crate::win32::unicode::{cp_to_wide, wide_to_cp};
    // (Text converts in its locale's code page, #696.)
    let code_page = || stored(CF_LOCALE).map_or(crate::win32::unicode::ACP, |l| locale_code_page(&l));
    Some(match cf {
        CF_UNICODETEXT => {
            let units = match stored(CF_UNICODETEXT) {
                Some(wide) => units_of(&wide),
                None => cp_to_wide(code_page(), &text_of(&stored(CF_TEXT)?)),
            };
            units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect()
        }
        CF_TEXT | CF_OEMTEXT => {
            let text = match stored(CF_TEXT) {
                Some(text) => text_of(&text),
                None => wide_to_cp(code_page(), &units_of(&stored(CF_UNICODETEXT)?)),
            };
            text.into_iter().chain([0]).collect()
        }
        CF_LOCALE => match stored(CF_LOCALE) {
            Some(locale) => locale,
            None if stored(CF_TEXT).is_some() || stored(CF_UNICODETEXT).is_some() => 0x0409u32.to_le_bytes().to_vec(),
            None => return None,
        },
        CF_DIB => match stored(CF_DIB) {
            Some(dib) => dib,
            None => dibv5_to_dib(&stored(CF_DIBV5)?)?,
        },
        CF_DIBV5 => match stored(CF_DIBV5) {
            Some(dib) => dib,
            None => dib_to_dibv5(&stored(CF_DIB)?)?,
        },
        _ => stored(cf)?,
    })
}

/// Where a packed DIB's colour table (or a BITMAPINFOHEADER's bit-field
/// masks) and its pixels start, and its header's fields: header size,
/// bits per pixel, compression, colours used.
fn dib_layout(bytes: &[u8]) -> Option<(usize, usize, u32, u16, u32, u32)> {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = u32_at(0)?;
    if header < 40 {
        return None;
    }
    let bpp = bytes.get(14..16).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    let colors = if bpp <= 8 { if used == 0 { 1usize << bpp } else { used as usize } } else { used as usize };
    // A BITMAPINFOHEADER's masks follow it; a V4/V5 header holds them.
    let masks = if header == 40 && compression == 3 { 12 } else { 0 };
    let table = header as usize;
    let bits = table + masks + colors * 4;
    (bits <= bytes.len()).then_some((table, bits, header, bpp, compression, used))
}

/// A CF_DIBV5 (BITMAPV5HEADER) as a CF_DIB (BITMAPINFOHEADER): the same
/// pixels, bit-field masks after the header.
pub fn dibv5_to_dib(bytes: &[u8]) -> Option<Vec<u8>> {
    let (table, _, header, _, compression, _) = dib_layout(bytes)?;
    if header == 40 {
        return Some(bytes.to_vec());
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&bytes[4..40]);
    if compression == 3 {
        out.extend_from_slice(&bytes[40..52]);
    }
    out.extend_from_slice(&bytes[table..]);
    Some(out)
}

/// A CF_DIB as a CF_DIBV5: a BITMAPV5HEADER (sRGB, its masks inside it),
/// the same colour table and pixels.
pub fn dib_to_dibv5(bytes: &[u8]) -> Option<Vec<u8>> {
    let (table, bits, header, bpp, compression, _) = dib_layout(bytes)?;
    if header >= 124 {
        return Some(bytes.to_vec());
    }
    let mut out = Vec::with_capacity(bytes.len() + 124);
    out.extend_from_slice(&124u32.to_le_bytes());
    out.extend_from_slice(&bytes[4..40]);
    let masks: [u32; 4] = if compression == 3 && header == 40 {
        let m = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        [m(40), m(44), m(48), 0]
    } else if compression == 3 {
        let m = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        [m(40), m(44), m(48), if header >= 56 { m(52) } else { 0 }]
    } else if bpp == 32 {
        [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0]
    } else {
        [0; 4]
    };
    for mask in masks {
        out.extend_from_slice(&mask.to_le_bytes());
    }
    out.extend_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB
    out.extend_from_slice(&[0u8; 36]); // endpoints
    out.extend_from_slice(&[0u8; 12]); // gamma
    out.extend_from_slice(&4u32.to_le_bytes()); // LCS_GM_IMAGES
    out.extend_from_slice(&[0u8; 12]); // profile data, size, reserved
    let colors = bits - table - if header == 40 && compression == 3 { 12 } else { 0 };
    out.extend_from_slice(&bytes[bits - colors..]);
    Some(out)
}

// ── Metafile pictures (CF_METAFILEPICT, #658) ───────────────────────────

/// A METAFILEPICT { mm, xExt, yExt, hMF } in global memory, as a 32-bit
/// (16 bytes) or 64-bit process (24: the handle 8-aligned) lays it out:
/// (mm, xExt, yExt, hMF).
fn read_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<(i32, i32, i32, u32)> {
    let bytes = global_bytes(ctx, memory, handle)?;
    let at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let metafile = if memory.ptr_size() == 8 { at(16)? } else { at(12)? };
    Some((at(0)? as i32, at(4)? as i32, at(8)? as i32, metafile))
}

/// What the clipboard keeps of a METAFILEPICT: its mode and extents,
/// then its metafile's bytes.
pub(super) fn picture_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Vec<u8>> {
    let (mode, x, y, metafile) = read_picture(ctx, memory, handle)?;
    let bits = crate::win32::wmf::clipboard_bytes(ctx, metafile)?;
    Some(join_picture(mode, x, y, &bits))
}

fn join_picture(mode: i32, x: i32, y: i32, bits: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + bits.len());
    for v in [mode, x, y] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(bits);
    out
}

/// (mode, x extent, y extent, metafile bytes) of a kept picture.
pub(super) fn split_picture(bytes: &[u8]) -> Option<(i32, i32, i32, &[u8])> {
    let at = |i: usize| bytes.get(i..i + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    Some((at(0)?, at(4)?, at(8)?, bytes.get(12..)?))
}

/// A new METAFILEPICT in global memory for a kept picture, with a new
/// metafile handle.
pub(super) fn picture_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, picture: &[u8]) -> Option<u32> {
    let (mode, x, y, bits) = split_picture(picture)?;
    let metafile = crate::win32::wmf::from_bits(ctx, bits)?;
    let mut out = Vec::with_capacity(24);
    for v in [mode, x, y] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    if memory.ptr_size() == 8 {
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&u64::from(metafile).to_le_bytes());
    } else {
        out.extend_from_slice(&metafile.to_le_bytes());
    }
    let handle = ctx.shared.borrow_mut().heap.alloc(out.len() as u32)?;
    memory.write_bytes(handle, &out)?;
    Some(handle)
}

/// Allocate a fresh guest handle holding the data for `cf`.
pub fn render(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> Option<u32> {
    poll_host(ctx, memory);
    // A promised text or DIB may come in another form.
    if ask_owner(ctx, memory, cf) {
        return None;
    }
    match cf {
        CF_BITMAP => {
            let bytes = convert(CF_DIB, &|id| stored(ctx, &ClipFormat::Standard(id)))?;
            let surface = dib_to_surface(&bytes)?;
            Some(
                ctx.shared
                    .borrow_mut()
                    .gdi
                    .insert(GdiObject::Bitmap(Bitmap { surface, dib: None })),
            )
        }
        CF_ENHMETAFILE => match stored(ctx, &ClipFormat::Standard(CF_ENHMETAFILE)) {
            Some(bytes) => crate::win32::emfdc::clipboard_handle(ctx, &bytes),
            // Made from the METAFILEPICT, as SetWinMetaFileBits makes it.
            None => {
                let picture = stored(ctx, &ClipFormat::Standard(CF_METAFILEPICT))?;
                let (mode, x, y, bits) = split_picture(&picture)?;
                crate::win32::wmf::clipboard_to_enhanced(ctx, memory, bits, (mode, x, y))
            }
        },
        CF_METAFILEPICT => {
            let picture = match stored(ctx, &ClipFormat::Standard(CF_METAFILEPICT)) {
                Some(picture) => picture,
                // Made from the enhanced metafile: MM_ANISOTROPIC, its
                // frame's size, GetWinMetaFileBits' metafile.
                None => {
                    let bytes = stored(ctx, &ClipFormat::Standard(CF_ENHMETAFILE))?;
                    let emf = crate::win32::emfdc::clipboard_handle(ctx, &bytes)?;
                    let made = crate::win32::wmf::clipboard_from_enhanced(ctx, memory, emf);
                    ctx.shared.borrow_mut().gdi.objects.remove(&emf);
                    let (mode, x, y, bits) = made?;
                    join_picture(mode, x, y, &bits)
                }
            };
            picture_handle(ctx, memory, &picture)
        }
        _ => {
            let bytes = if cf >= 0xC000 {
                stored(ctx, &format_of(ctx, cf))?
            } else {
                convert(cf, &|id| stored(ctx, &ClipFormat::Standard(id)))?
            };
            let handle = ctx
                .shared
                .borrow_mut()
                .heap
                .alloc(bytes.len().max(1) as u32)?;
            memory.write_bytes(handle, &bytes)?;
            Some(handle)
        }
    }
}

/// GetClipboardData: the handle stays owned by the clipboard.
pub fn get_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) -> u32 {
    if !is_available(ctx, memory, cf) {
        return 0;
    }
    // A promised format: rendered by its owner first. (The thread came
    // off the CPU waiting for another process's owner: the call is made
    // again, its result unused.)
    if ask_owner(ctx, memory, cf) {
        return 0;
    }
    if let Some(handle) = ctx.shared.borrow().clipboard.handles.get(&cf).copied() {
        return handle;
    }
    match render(ctx, memory, cf) {
        Some(handle) => {
            ctx.shared.borrow_mut().clipboard.handles.insert(cf, handle);
            handle
        }
        None => 0,
    }
}
