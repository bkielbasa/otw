//! Drop descriptions, the default drag image (#710) and reading a data object's bytes and file contents.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const TYMED_ISTREAM: u32 = 4;

// ── Drop descriptions and default drag images (#710) ─────────────────────

/// CFSTR_DROPDESCRIPTION: what a target says the drop would do.
pub const DROP_DESCRIPTION: &str = "DropDescription";

/// A DROPDESCRIPTION { DROPIMAGETYPE type; WCHAR szMessage[MAX_PATH];
/// WCHAR szInsert[MAX_PATH] }: "Copy to %1", %1 the insert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropDescription {
    pub kind: i32,
    pub message: String,
    pub insert: String,
}

impl DropDescription {
    pub fn parse(bytes: &[u8]) -> Option<DropDescription> {
        let kind = i32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
        let text = |at: usize| {
            let units: Vec<u16> = bytes.get(at..).unwrap_or_default().chunks_exact(2).take(260).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        };
        Some(DropDescription { kind, message: text(4), insert: text(4 + 520) })
    }

    /// Whether it shows anything: DROPIMAGE_INVALID asks for none (the
    /// pointer alone), as does no text.
    pub fn shows(&self) -> bool {
        self.kind != crate::win32::cursor::DROPIMAGE_INVALID && !self.message.is_empty()
    }

    /// Its text in parts, `%1` replaced by the insert (the parts that are
    /// it marked).
    pub fn parts(&self) -> Vec<(String, bool)> {
        let mut parts = Vec::new();
        let mut rest = self.message.as_str();
        while let Some(at) = rest.find("%1") {
            if at > 0 {
                parts.push((rest[..at].to_string(), false));
            }
            parts.push((self.insert.clone(), true));
            rest = &rest[at + 2..];
        }
        if !rest.is_empty() {
            parts.push((rest.to_string(), false));
        }
        parts.retain(|p| !p.0.is_empty());
        parts
    }

    /// The drag image `base` with it under the pointer.
    pub fn image(&self, base: Option<&crate::win32::cursor::PointerImage>) -> crate::win32::cursor::PointerImage {
        crate::win32::cursor::PointerImage::described(base, self.kind, &self.parts())
    }
}

/// The shell's drop description over the desktop for `effect`, as
/// Explorer's desktop gives one.
pub fn shell_description(effect: u32) -> Option<DropDescription> {
    use crate::win32::cursor::{DROPIMAGE_COPY, DROPIMAGE_LINK, DROPIMAGE_MOVE};
    let (kind, message) = if effect & DROPEFFECT_MOVE != 0 {
        (DROPIMAGE_MOVE, "Move to %1")
    } else if effect & DROPEFFECT_COPY != 0 {
        (DROPIMAGE_COPY, "Copy to %1")
    } else if effect & DROPEFFECT_LINK != 0 {
        (DROPIMAGE_LINK, "Create link in %1")
    } else {
        return None;
    };
    Some(DropDescription { kind, message: message.into(), insert: "Desktop".into() })
}

/// The image Windows' drag image helper makes of what is dragged when
/// it is given none (#710): a page for each of up to three files (any
/// data: one), stacked, with their number on the top one when there are
/// more. None when nothing is offered.
pub fn default_image(entries: &[(ClipFormat, Vec<u8>)]) -> Option<crate::win32::cursor::PointerImage> {
    if entries.is_empty() {
        return None;
    }
    let count = files_of(entries).len().max(virtual_files(entries).len()).max(1);
    // A page: white, a grey edge, its top right corner folded, lines of text.
    const SIDE: i32 = 32;
    let page = |x: i32, y: i32| -> u32 {
        const EDGE: u32 = 0xFF70_7070;
        let (left, right, top, bottom, fold) = (4, 27, 1, 30, 8);
        if x < left || x > right || y < top || y > bottom {
            return 0;
        }
        // The folded corner: cut off above its diagonal, the flap below it.
        let (dx, dy) = (x - (right - fold), y - top);
        if dx >= 0 && dy <= fold {
            return match dx.cmp(&dy) {
                core::cmp::Ordering::Greater => 0,
                core::cmp::Ordering::Equal => EDGE,
                core::cmp::Ordering::Less if dx == 0 || dy == fold => EDGE,
                core::cmp::Ordering::Less => 0xFFD8_D8D8,
            };
        }
        if x == left || x == right || y == top || y == bottom {
            return EDGE;
        }
        if (8..=23).contains(&x) && (12..=26).contains(&y) && y % 4 == 0 {
            return 0xFFA0_B4C8;
        }
        0xFFFF_FFFF
    };
    let shown = count.min(3) as i32;
    let (width, height) = (SIDE + 3 * (shown - 1), SIDE + 3 * (shown - 1));
    let mut pixels = vec![0u32; (width * height) as usize];
    // Back to front: each page 3 pixels up and to the left of the one behind.
    for index in (0..shown).rev() {
        let (ox, oy) = (3 * index, 3 * (shown - 1 - index));
        let (ox, oy) = (width - SIDE - ox, oy);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let pixel = page(x, y);
                if pixel != 0 {
                    pixels[((oy + y) * width + ox + x) as usize] = pixel;
                }
            }
        }
    }
    if count > 1 {
        // The number, white on blue, at the front page's bottom right.
        let face = crate::win32::gfx::pick_face(13, true);
        let text = count.to_string().into_bytes();
        let text_width: i32 = text.iter().map(|&b| face.advance(b)).sum();
        let (bw, bh) = (text_width + 6, face.height + 2);
        let (bx, by) = (width - bw, height - bh);
        for y in 0..bh {
            for x in 0..bw {
                pixels[((by + y) * width + bx + x) as usize] = 0xFF2F_7ED8;
            }
        }
        let mut pen = bx + 3;
        for &byte in &text {
            for gy in 0..face.height {
                for gx in 0..face.advance(byte) {
                    if face.pixel(byte, gx, gy) {
                        pixels[((by + 1 + gy) * width + pen + gx) as usize] = 0xFFFF_FFFF;
                    }
                }
            }
            pen += face.advance(byte);
        }
    }
    // The pointer at the middle of the front page, as Windows holds a
    // default image.
    Some(crate::win32::cursor::PointerImage { width, height, hot: (width - SIDE + SIDE / 2, SIDE / 2), pixels })
}

/// The bytes of `format` a data object of this process gives in global
/// memory (GetData), if it does.
pub(super) fn object_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, format: &str) -> Option<Vec<u8>> {
    let layout = OleLayout::of(memory);
    let cf = clipboard::id_of(ctx, &ClipFormat::Named(format.into()));
    let scratch = ctx.shared.borrow_mut().heap.alloc(64)?;
    let (formatetc, medium) = (scratch, scratch + 32);
    let _ = memory.write_bytes(formatetc, &layout.formatetc(cf, TYMED_HGLOBAL));
    layout.write_medium(memory, medium, 0, 0);
    let mut out = None;
    if com_call(memory, data, 3, &[formatetc, medium]) == Some(S_OK) {
        let (tymed, handle, _) = layout.read_medium(memory, medium);
        if tymed == TYMED_HGLOBAL {
            out = clipboard::global_bytes(ctx, memory, handle);
        }
        clipboard::release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    out
}


/// FORMATETC.lindex of the FORMATETC at `at` (its whole address: a 64-bit
/// program's may be above 4 GiB).
pub(super) fn read_lindex(layout: OleLayout, memory: &mut dyn GuestMemory, at: u64) -> i32 {
    let at = at + if layout.x64 { 20 } else { 12 };
    memory.read_bytes_at(at, 4).map_or(-1, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The bytes of file `index` of a data object of this process
/// (GetData of FileContents with that lindex, in global memory or a
/// stream), at most `limit` of them.
pub(super) fn object_file_contents(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, index: u32, limit: Option<u64>) -> Option<Vec<u8>> {
    const CHUNK: u32 = 0x10000;
    const MOST: usize = 512 << 20;
    let layout = OleLayout::of(memory);
    let cf = clipboard::id_of(ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
    let scratch = ctx.shared.borrow_mut().heap.alloc(64 + 8 + CHUNK)?;
    let (format, medium, got, buffer) = (scratch, scratch + 32, scratch + 64, scratch + 72);
    let mut bytes = layout.formatetc(cf, TYMED_HGLOBAL | TYMED_ISTREAM);
    let at = if layout.x64 { 20 } else { 12 };
    bytes[at..at + 4].copy_from_slice(&index.to_le_bytes());
    let _ = memory.write_bytes(format, &bytes);
    layout.write_medium(memory, medium, 0, 0);
    let mut out = None;
    let hr = com_call(memory, data, 3, &[format, medium]);
    if trace() {
        let (tymed, handle, _) = layout.read_medium(memory, medium);
        eprintln!("[dragdrop] GetData(FileContents, lindex {index}): {hr:x?}, tymed {tymed} handle {handle:#x}");
    }
    if hr == Some(S_OK) {
        let (tymed, global, release) = layout.read_medium(memory, medium);
        // (The stream whole: a 64-bit program's may be above 4 GiB.)
        let handle = if tymed == TYMED_ISTREAM { layout.medium_object(memory, medium.into()) } else { u64::from(global) };
        match tymed {
            TYMED_HGLOBAL => out = clipboard::global_bytes(ctx, memory, global),
            TYMED_ISTREAM if handle != 0 => {
                // IStream::Read until it gives no more.
                let mut read = Vec::new();
                loop {
                    let _ = memory.write_u32(got, 0);
                    let hr = com_call(memory, handle, 3, &[buffer, CHUNK, got]).unwrap_or(E_INVALIDARG);
                    let n = memory.read_u32(got).unwrap_or(0).min(CHUNK);
                    if n > 0 {
                        read.extend_from_slice(&memory.read_bytes(buffer, n as usize).unwrap_or_default());
                    }
                    if hr & 0x8000_0000 != 0 || n == 0 || read.len() >= MOST || memory.stopping() {
                        if trace() {
                            eprintln!("[dragdrop] the stream gave {} bytes, its last Read {hr:#x}", read.len());
                        }
                        break;
                    }
                }
                out = Some(read);
            }
            _ => {}
        }
        // ReleaseStgMedium: the stream let go of too.
        if release == 0 && tymed == TYMED_ISTREAM && handle != 0 {
            com_call(memory, handle, 2, &[]);
            layout.write_medium(memory, medium, 0, 0);
        }
        clipboard::release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    if let (Some(bytes), Some(limit)) = (out.as_mut(), limit) {
        bytes.truncate(limit.min(usize::MAX as u64) as usize);
    }
    out
}

/// What the source offers with each of its virtual files' bytes
/// (FileContents) added, for a drop that saves them.
pub(super) fn with_contents(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, mut entries: Vec<(ClipFormat, Vec<u8>)>) -> Vec<(ClipFormat, Vec<u8>)> {
    // Files on a disk are what the shell takes first: their contents are
    // not asked for (Firefox's picture comes both ways).
    if !matches!(shell_takes(&entries), ShellTakes::Virtual(_)) {
        return entries;
    }
    let files = virtual_files(&entries);
    // (What the copy took of FileContents without an index is no file's.)
    entries.retain(|(f, _)| *f != ClipFormat::Named(FILE_CONTENTS.into()));
    for (index, file) in files.iter().enumerate() {
        let bytes = if file.dir { None } else { object_file_contents(ctx, memory, data, index as u32, file.size) };
        if trace() {
            eprintln!("[dragdrop] FileContents {index} ({}): {:?} bytes", file.name, bytes.as_ref().map(Vec::len));
        }
        entries.push((ClipFormat::Named(FILE_CONTENTS.into()), bytes.unwrap_or_default()));
    }
    entries
}
