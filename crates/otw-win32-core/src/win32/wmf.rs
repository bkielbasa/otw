//! Windows metafiles ([MS-WMF]): `SetMetaFileBitsEx` keeps a metafile's
//! bytes, `GetMetaFileBitsEx` gives them back, `GetMetaFile` reads a .wmf
//! file, `PlayMetaFile` makes each record's GDI call again on a DC (and
//! `EnumMetaFile` hands each record to the program, which plays it with
//! `PlayMetaFileRecord`), a metafile DC records them (`record`, #650),
//! and `SetWinMetaFileBits` / `GetWinMetaFileBits` turn one into an
//! enhanced metafile and back.
//!
//! OLE pictures load placeable metafiles (an "Aldus" header, then the
//! metafile) and render them by setting the DC's mapping to the picture's
//! rectangle and playing the metafile, whose own SetWindowOrg/Ext records
//! say where its drawing is (#625). As on Windows (and Wine, the reference
//! here), playing writes the records straight into the DC: its window and
//! viewport, its colours and modes stay as the metafile left them, only
//! the objects the metafile made are deleted at the end and the DC's own
//! pen, brush, font, palette and clip put back.
//!
//! A record is {size in 16-bit words (u32), function (u16), parameters}.
//! Points are 16-bit, given y first; rectangles bottom, right, top, left.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{gdi::GdiObject, unicode, ApiContext, ApiOutcome, GuestMemory};

mod record;
pub use record::{intercept, is_recording, region_bytes, Recorder};

/// Record functions (META_*).
pub mod meta {
    pub const EOF: u16 = 0x0000;
    pub const SAVEDC: u16 = 0x001E;
    pub const REALIZEPALETTE: u16 = 0x0035;
    pub const SETPALENTRIES: u16 = 0x0037;
    pub const CREATEPALETTE: u16 = 0x00F7;
    pub const SETBKMODE: u16 = 0x0102;
    pub const SETMAPMODE: u16 = 0x0103;
    pub const SETROP2: u16 = 0x0104;
    pub const SETRELABS: u16 = 0x0105;
    pub const SETPOLYFILLMODE: u16 = 0x0106;
    pub const SETSTRETCHBLTMODE: u16 = 0x0107;
    pub const SETTEXTCHAREXTRA: u16 = 0x0108;
    pub const RESTOREDC: u16 = 0x0127;
    pub const INVERTREGION: u16 = 0x012A;
    pub const PAINTREGION: u16 = 0x012B;
    pub const SELECTCLIPREGION: u16 = 0x012C;
    pub const SELECTOBJECT: u16 = 0x012D;
    pub const SETTEXTALIGN: u16 = 0x012E;
    pub const RESIZEPALETTE: u16 = 0x0139;
    pub const DIBCREATEPATTERNBRUSH: u16 = 0x0142;
    pub const SETLAYOUT: u16 = 0x0149;
    pub const DELETEOBJECT: u16 = 0x01F0;
    pub const CREATEPATTERNBRUSH: u16 = 0x01F9;
    pub const SETBKCOLOR: u16 = 0x0201;
    pub const SETTEXTCOLOR: u16 = 0x0209;
    pub const SETTEXTJUSTIFICATION: u16 = 0x020A;
    pub const SETWINDOWORG: u16 = 0x020B;
    pub const SETWINDOWEXT: u16 = 0x020C;
    pub const SETVIEWPORTORG: u16 = 0x020D;
    pub const SETVIEWPORTEXT: u16 = 0x020E;
    pub const OFFSETWINDOWORG: u16 = 0x020F;
    pub const OFFSETVIEWPORTORG: u16 = 0x0211;
    pub const LINETO: u16 = 0x0213;
    pub const MOVETO: u16 = 0x0214;
    pub const OFFSETCLIPRGN: u16 = 0x0220;
    pub const FILLREGION: u16 = 0x0228;
    pub const SETMAPPERFLAGS: u16 = 0x0231;
    pub const SELECTPALETTE: u16 = 0x0234;
    pub const CREATEPENINDIRECT: u16 = 0x02FA;
    pub const CREATEFONTINDIRECT: u16 = 0x02FB;
    pub const CREATEBRUSHINDIRECT: u16 = 0x02FC;
    pub const POLYGON: u16 = 0x0324;
    pub const POLYLINE: u16 = 0x0325;
    pub const SCALEWINDOWEXT: u16 = 0x0410;
    pub const SCALEVIEWPORTEXT: u16 = 0x0412;
    pub const EXCLUDECLIPRECT: u16 = 0x0415;
    pub const INTERSECTCLIPRECT: u16 = 0x0416;
    pub const ELLIPSE: u16 = 0x0418;
    pub const FLOODFILL: u16 = 0x0419;
    pub const RECTANGLE: u16 = 0x041B;
    pub const SETPIXEL: u16 = 0x041F;
    pub const FRAMEREGION: u16 = 0x0429;
    pub const ANIMATEPALETTE: u16 = 0x0436;
    pub const TEXTOUT: u16 = 0x0521;
    pub const POLYPOLYGON: u16 = 0x0538;
    pub const EXTFLOODFILL: u16 = 0x0548;
    pub const ROUNDRECT: u16 = 0x061C;
    pub const PATBLT: u16 = 0x061D;
    pub const ESCAPE: u16 = 0x0626;
    pub const CREATEREGION: u16 = 0x06FF;
    pub const ARC: u16 = 0x0817;
    pub const PIE: u16 = 0x081A;
    pub const CHORD: u16 = 0x0830;
    pub const BITBLT: u16 = 0x0922;
    pub const STRETCHBLT: u16 = 0x0B23;
    pub const DIBBITBLT: u16 = 0x0940;
    pub const EXTTEXTOUT: u16 = 0x0A32;
    pub const DIBSTRETCHBLT: u16 = 0x0B41;
    pub const SETDIBTODEV: u16 = 0x0D33;
    pub const STRETCHDIB: u16 = 0x0F43;
}

/// METAHEADER: mtType, mtHeaderSize (9 words), mtVersion, mtSize (words),
/// mtNoObjects, mtMaxRecord, mtNoParameters.
const HEADER: usize = 18;

/// The placeable metafile's ("Aldus") header key, and its size.
pub const APM_KEY: u32 = 0x9AC6_CDD7;
pub const APM_HEADER: usize = 22;

/// The escape a metafile made by GetWinMetaFileBits keeps its enhanced
/// metafile in (MFCOMMENT), and the comment's key ("WMFC").
const MFCOMMENT: u16 = 15;
const WMFC: u32 = 0x4346_4D57;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DeleteMetaFile" | "CreateMetaFileA" | "CreateMetaFileW" | "CloseMetaFile" | "GetMetaFileA" | "GetMetaFileW" => 1,
        "SetMetaFileBitsEx" | "PlayMetaFile" | "CopyMetaFileA" | "CopyMetaFileW" => 2,
        "GetMetaFileBitsEx" => 3,
        "EnumMetaFile" | "PlayMetaFileRecord" | "SetWinMetaFileBits" => 4,
        "GetWinMetaFileBits" => 5,
        _ => return None,
    })
}

/// Whether `bits` begin as a metafile does: a memory or disk metafile's
/// header of 9 words, version 1 or 3.
pub fn is_metafile(bits: &[u8]) -> bool {
    bits.len() >= HEADER && matches!(u16_at(bits, 0), 1 | 2) && u16_at(bits, 2) == 9 && matches!(u16_at(bits, 4), 0x100 | 0x300)
}

/// A placeable metafile's header: its bounding box in its units and how
/// many of them make an inch. None if `bits` do not start with one.
pub fn placeable(bits: &[u8]) -> Option<([i16; 4], u16)> {
    if bits.len() < APM_HEADER || u32_at(bits, 0) != APM_KEY {
        return None;
    }
    let bounds = [i16_at(bits, 6), i16_at(bits, 8), i16_at(bits, 10), i16_at(bits, 12)];
    Some((bounds, u16_at(bits, 14)))
}

/// A placeable header for a metafile `bounds` (left, top, right, bottom)
/// in units of which `inch` make an inch, its checksum the XOR of its
/// first ten words.
pub fn placeable_header(bounds: [i16; 4], inch: u16) -> Vec<u8> {
    let mut header = APM_KEY.to_le_bytes().to_vec();
    header.extend_from_slice(&0u16.to_le_bytes());
    for v in bounds {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&inch.to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes());
    let checksum = header.chunks_exact(2).fold(0u16, |acc, c| acc ^ u16::from_le_bytes([c[0], c[1]]));
    header.extend_from_slice(&checksum.to_le_bytes());
    header
}

/// A new metafile handle for a metafile's bytes (as SetMetaFileBitsEx
/// takes them, its size theirs); None if they are not one. A disk
/// metafile's type is made a memory one's.
pub fn from_bits(ctx: &ApiContext, bits: &[u8]) -> Option<u32> {
    if !is_metafile(bits) || bits.len() % 2 != 0 {
        return None;
    }
    let mut bits = bits.to_vec();
    bits[0] = 1;
    let words = (bits.len() / 2) as u32;
    bits[6..10].copy_from_slice(&words.to_le_bytes());
    Some(ctx.shared.borrow_mut().gdi.insert(GdiObject::MetaFile(bits)))
}

/// A .wmf file's metafile: as long as its header says.
fn from_file(ctx: &ApiContext, bytes: &[u8]) -> Option<u32> {
    if !is_metafile(bytes) {
        return None;
    }
    let size = u32_at(bytes, 6) as usize * 2;
    from_bits(ctx, bytes.get(..size)?)
}

/// A metafile handle's bytes (the clipboard keeps a METAFILEPICT's).
pub fn clipboard_bytes(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    bits_of(ctx, handle)
}

/// The enhanced metafile Windows synthesises on the clipboard from a
/// CF_METAFILEPICT (`mode`, extents in HIMETRIC, the metafile): what
/// SetWinMetaFileBits makes of it for the screen (#658).
pub fn clipboard_to_enhanced(ctx: &ApiContext, memory: &mut dyn GuestMemory, bits: &[u8], picture: (i32, i32, i32)) -> Option<u32> {
    to_enhanced(ctx, memory, bits, 0, Some(picture))
}

/// The CF_METAFILEPICT Windows synthesises on the clipboard from a
/// CF_ENHMETAFILE (#658): MM_ANISOTROPIC, the frame's size in HIMETRIC
/// as its extents, the metafile GetWinMetaFileBits writes of it for the
/// screen. As (mode, x extent, y extent, metafile bytes).
pub fn clipboard_from_enhanced(ctx: &ApiContext, memory: &mut dyn GuestMemory, emf_handle: u32) -> Option<(i32, i32, i32, Vec<u8>)> {
    let frame = match ctx.shared.borrow().gdi.objects.get(&emf_handle) {
        Some(GdiObject::EnhMetaFile(file)) => crate::win32::emf::Header::parse(file)?.frame,
        _ => return None,
    };
    let bits = from_enhanced(ctx, memory, emf_handle, 8)?;
    Some((8, frame[2] - frame[0], frame[3] - frame[1], bits))
}

fn bits_of(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    match ctx.shared.borrow().gdi.objects.get(&handle) {
        Some(GdiObject::MetaFile(bits)) => Some(bits.clone()),
        _ => None,
    }
}

/// A file name argument, as the program's ANSI bytes (`va` whole: a
/// 64-bit program's may be above 4 GiB, #2028).
fn guest_path(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u8> {
    if wide {
        unicode::wide_to_ansi(&unicode::read_wstr_at(memory, va))
    } else {
        crate::win32::read_cstr_at(memory, va)
    }
}

/// The host file a program's name for one to write is.
fn file_to_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<std::path::PathBuf> {
    let path = guest_path(memory, va, wide);
    crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write).ok()
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |v: u32| Some(ApiOutcome::new(v, count));
    let wide = name.ends_with('W');
    // A 64-bit program's pointers whole: above 4 GiB with a low half of 0
    // is no NULL (#2028).
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    match name {
        // (file name or NULL): a metafile DC.
        "CreateMetaFileA" | "CreateMetaFileW" => {
            let file = if w(0) != 0 {
                match file_to_write(ctx, memory, w(0), wide) {
                    Some(path) => Some(path),
                    None => return ok(0),
                }
            } else {
                None
            };
            ok(record::create(ctx, file))
        }
        "CloseMetaFile" => {
            let Some(bits) = record::close(ctx, args[0]) else { return ok(0) };
            ok(ctx.shared.borrow_mut().gdi.insert(GdiObject::MetaFile(bits)))
        }
        // (file name): a .wmf file's metafile (not a placeable one).
        "GetMetaFileA" | "GetMetaFileW" => {
            if w(0) == 0 {
                return ok(0);
            }
            let path = guest_path(memory, w(0), wide);
            let bytes = crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::read(host).ok());
            ok(bytes.and_then(|b| from_file(ctx, &b)).unwrap_or(0))
        }
        // (size in bytes, bits)
        "SetMetaFileBitsEx" => {
            if args[0] & 1 != 0 || (args[0] as usize) < HEADER || args[0] > 64 << 20 {
                return ok(0);
            }
            let bits = memory.read_bytes_at(w(1), args[0] as usize).unwrap_or_default();
            ok(from_bits(ctx, &bits).unwrap_or(0))
        }
        // (metafile, size of the buffer, buffer): the bytes copied, or
        // needed when there is no buffer.
        "GetMetaFileBitsEx" => {
            let Some(bits) = bits_of(ctx, args[0]) else { return ok(0) };
            if w(2) == 0 {
                return ok(bits.len() as u32);
            }
            let n = bits.len().min(args[1] as usize);
            let _ = memory.write_bytes_at(w(2), &bits[..n]);
            ok(n as u32)
        }
        // (metafile, file name): a copy in memory, also written to the
        // file when there is one.
        "CopyMetaFileA" | "CopyMetaFileW" => {
            let Some(bits) = bits_of(ctx, args[0]) else { return ok(0) };
            if w(1) != 0 {
                let written = file_to_write(ctx, memory, w(1), wide).is_some_and(|host| std::fs::write(host, &bits).is_ok());
                if !written {
                    return ok(0);
                }
            }
            ok(ctx.shared.borrow_mut().gdi.insert(GdiObject::MetaFile(bits)))
        }
        "DeleteMetaFile" => {
            let removed = ctx.shared.borrow_mut().gdi.objects.remove(&args[0]);
            ok(u32::from(matches!(removed, Some(GdiObject::MetaFile(_)))))
        }
        // (DC, metafile)
        "PlayMetaFile" => {
            let Some(bits) = bits_of(ctx, args[1]) else { return ok(0) };
            ok(u32::from(play(ctx, memory, args[0], &bits)))
        }
        // (DC, metafile, MFENUMPROC, data)
        "EnumMetaFile" => {
            let Some(bits) = bits_of(ctx, args[1]) else { return ok(0) };
            // (The callback a thunk below 4 GiB; its data, an LPARAM, whole.)
            ok(u32::from(enumerate(ctx, memory, args[0], &bits, args[2], w(3))))
        }
        // (DC, HANDLETABLE, record, handles)
        "PlayMetaFileRecord" => {
            use crate::win32::GuestMemoryAt;
            let size = memory.read_u32_at(w(2)).unwrap_or(0).min(32 << 20) as usize * 2;
            if size < 6 {
                return ok(0);
            }
            let Some(rec) = memory.read_bytes_at(w(2), size) else { return ok(0) };
            let mut table = GuestTable::read(memory, w(1), args[3]);
            let function = u16_at(&rec, 4);
            if function != meta::EOF {
                self::record(ctx, memory, args[0], &mut table.slots, function, &rec[6..]);
            }
            table.write(memory);
            ok(1)
        }
        // (size, bits, reference DC, METAFILEPICT)
        "SetWinMetaFileBits" => {
            let bits = memory.read_bytes_at(w(1), (args[0] as usize).min(64 << 20)).unwrap_or_default();
            let picture = (w(3) != 0).then(|| memory.read_bytes_at(w(3), 12)).flatten().map(|b| (u32_at(&b, 0) as i32, u32_at(&b, 4) as i32, u32_at(&b, 8) as i32));
            ok(to_enhanced(ctx, memory, &bits, args[2], picture).unwrap_or(0))
        }
        // (enhanced metafile, buffer size, buffer, map mode, reference
        // DC): the bytes, or their size without a buffer.
        "GetWinMetaFileBits" => {
            let Some(bits) = from_enhanced(ctx, memory, args[0], args[3]) else { return ok(0) };
            if w(2) == 0 {
                return ok(bits.len() as u32);
            }
            let n = bits.len().min(args[1] as usize);
            let _ = memory.write_bytes_at(w(2), &bits[..n]);
            ok(n as u32)
        }
        _ => None,
    }
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |v| u16::from_le_bytes([v[0], v[1]]))
}

fn i16_at(b: &[u8], at: usize) -> i16 {
    u16_at(b, at) as i16
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

/// A GDI function, called as the program would.
fn gdi(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// The reference device: (pixels across, down; millimetres across,
/// down), the DC's or else the screen's (as GetDeviceCaps gives them).
fn reference(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32) -> (i32, i32, i32, i32) {
    if hdc != 0 {
        // HORZRES, VERTRES, HORZSIZE, VERTSIZE.
        let caps = [8, 10, 4, 6].map(|index| gdi(ctx, memory, "GetDeviceCaps", &[hdc, index]) as i32);
        if caps.iter().all(|&c| c > 0) {
            return (caps[0], caps[1], caps[2], caps[3]);
        }
    }
    let (w, h) = ctx.shared.borrow().gui.screen;
    (w, h, super::gdi::screen_mm(w), super::gdi::screen_mm(h))
}

/// MulDiv: `a * b / c` rounded half away from zero.
fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return -1;
    }
    let (p, c) = (i64::from(a) * i64::from(b), i64::from(c));
    let (p, c) = if c < 0 { (-p, -c) } else { (p, c) };
    (if p >= 0 { (p + c / 2) / c } else { (p - c / 2) / c }) as i32
}

/// The enhanced metafile a metafile made by GetWinMetaFileBits carries in
/// its MFCOMMENT escapes ("WMFC" chunks), if every record before the
/// last chunk is one and the metafile's words add up to 0.
fn carried_emf(bits: &[u8]) -> Option<Vec<u8>> {
    let mut emf = Vec::new();
    let (mut size, mut chunks) = (None, 0u32);
    for (function, rec) in records(bits) {
        let p = &rec[6..];
        if function != meta::ESCAPE || u16_at(p, 0) != MFCOMMENT || u32_at(p, 4) != WMFC {
            return None;
        }
        // (escape, size, then the comment: key, type, version, checksum
        // (a word), flags, chunks, this chunk's size, what remains after
        // it, the whole EMF's size, the chunk.)
        let comment = &p[4..];
        let (count, chunk, remaining, total) = (u32_at(comment, 18), u32_at(comment, 22) as usize, u32_at(comment, 26) as usize, u32_at(comment, 30) as usize);
        if size.is_none() {
            size = Some(total);
            chunks = count;
        }
        let data = comment.get(34..34 + chunk)?;
        emf.extend_from_slice(data);
        if total.checked_sub(emf.len()) != Some(remaining) {
            return None;
        }
        chunks = chunks.saturating_sub(1);
        if chunks == 0 {
            break;
        }
    }
    let sum = bits.chunks_exact(2).fold(0u16, |acc, w| acc.wrapping_add(u16::from_le_bytes([w[0], w[1]])));
    (size.is_some() && chunks == 0 && sum == 0).then_some(emf)
}

/// `SetWinMetaFileBits`: an enhanced metafile of the metafile `bits`, as
/// Windows (and Wine) makes it: the one GetWinMetaFileBits carried if it
/// is that, else an enhanced metafile DC (its frame the METAFILEPICT's
/// extents in MM_ISOTROPIC and MM_ANISOTROPIC) with the metafile in a
/// GDICOMMENT_WINDOWS_METAFILE comment, its mapping mode set and the
/// metafile played into it at one logical unit a pixel.
fn to_enhanced(ctx: &ApiContext, memory: &mut dyn GuestMemory, bits: &[u8], reference_dc: u32, picture: Option<(i32, i32, i32)>) -> Option<u32> {
    if !is_metafile(bits) || bits.len() % 2 != 0 {
        return None;
    }
    if let Some(emf) = carried_emf(bits) {
        return crate::win32::emfdc::from_bits(ctx, &emf);
    }
    let (mode, mut x, mut y) = picture.unwrap_or((8, 0, 0));
    let mut scratch = Scratch { blocks: Vec::new() };
    let mut frame = 0;
    // MM_ISOTROPIC, MM_ANISOTROPIC: the extents (HIMETRIC) are the frame.
    if mode == 7 || mode == 8 {
        if x < 0 || y < 0 {
            (x, y) = (0, 0);
        }
        if x != 0 && y != 0 {
            frame = scratch.put(ctx, memory, &words(&[0, 0, x, y]));
        }
    }
    let hdc = gdi(ctx, memory, "CreateEnhMetaFileW", &[reference_dc, 0, frame, 0]);
    if hdc == 0 {
        scratch.free(ctx);
        return None;
    }
    // MM_TEXT keeps no copy of the metafile.
    if mode != 1 {
        let mut comment = Vec::with_capacity(24 + bits.len());
        // GDICOMMENT_IDENTIFIER, GDICOMMENT_WINDOWS_METAFILE, version,
        // checksum, flags, size.
        for v in [0x4349_4447u32, 0x8000_0001, 0x300, 0, 0, bits.len() as u32] {
            comment.extend_from_slice(&v.to_le_bytes());
        }
        comment.extend_from_slice(bits);
        let at = scratch.put(ctx, memory, &comment);
        gdi(ctx, memory, "GdiComment", &[hdc, comment.len() as u32, at]);
        gdi(ctx, memory, "SetMapMode", &[hdc, mode as u32]);
    }
    let (horz_res, vert_res, horz_size, vert_size) = reference(ctx, memory, reference_dc);
    let (x, y) = if x == 0 || y == 0 { (horz_res, vert_res) } else { (mul_div(x, horz_res, 100 * horz_size), mul_div(y, vert_res, 100 * vert_size)) };
    gdi(ctx, memory, "SetViewportExtEx", &[hdc, x as u32, y as u32, 0]);
    gdi(ctx, memory, "SetWindowExtEx", &[hdc, x as u32, y as u32, 0]);
    play(ctx, memory, hdc, bits);
    scratch.free(ctx);
    Some(gdi(ctx, memory, "CloseEnhMetaFile", &[hdc])).filter(|&h| h != 0)
}

/// Wine's muldiv for GetWinMetaFileBits: half added always, an exact .5
/// rounded towards zero.
fn muldiv_half_down(a: i32, b: i32, d: i32) -> i32 {
    if d == 0 {
        return 0;
    }
    let (p, d) = (i64::from(a) * i64::from(b), i64::from(d));
    let mut r = (p + d / 2) / d;
    if p * 2 == (2 * r - 1) * d {
        r += if r > 0 { -1 } else { 1 };
    }
    r as i32
}

/// `GetWinMetaFileBits`: a Windows metafile of an enhanced one, as
/// Windows (and Wine) writes it: the enhanced metafile kept in MFCOMMENT
/// escapes of 8 KiB (so that SetWinMetaFileBits gets it back whole, the
/// first one's checksum making the metafile's words add up to 0), the
/// mapping mode, the window from the frame, and the records played into
/// the metafile DC.
fn from_enhanced(ctx: &ApiContext, memory: &mut dyn GuestMemory, emf_handle: u32, mode: u32) -> Option<Vec<u8>> {
    let emf = match ctx.shared.borrow().gdi.objects.get(&emf_handle) {
        Some(GdiObject::EnhMetaFile(file)) => file.clone(),
        _ => return None,
    };
    let header = crate::win32::emf::Header::parse(&emf)?;
    let hdc = record::create(ctx, None);
    const CHUNK: usize = 0x2000;
    let chunks = emf.len().div_ceil(CHUNK).max(1);
    let mut remaining = emf.len();
    for data in emf.chunks(CHUNK) {
        remaining -= data.len();
        let mut comment = Vec::with_capacity(34 + data.len());
        comment.extend_from_slice(&WMFC.to_le_bytes());
        comment.extend_from_slice(&1u32.to_le_bytes());
        comment.extend_from_slice(&0x1_0000u32.to_le_bytes());
        comment.extend_from_slice(&0u16.to_le_bytes());
        for v in [0, chunks as u32, data.len() as u32, remaining as u32, emf.len() as u32] {
            comment.extend_from_slice(&v.to_le_bytes());
        }
        comment.extend_from_slice(data);
        let mut params = [MFCOMMENT, comment.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        params.extend(comment);
        ctx.shared.borrow_mut().gdi.wmf.get_mut(&hdc)?.push_bytes(meta::ESCAPE, &params);
    }
    gdi(ctx, memory, "SetMapMode", &[hdc, mode]);
    let (horz_res, vert_res, horz_size, vert_size) = reference(ctx, memory, 0);
    let f = header.frame;
    let (ox, oy) = match mode {
        1 | 7 | 8 => (muldiv_half_down(f[0], horz_res, horz_size * 100), muldiv_half_down(f[1], vert_res, vert_size * 100)),
        2 => (muldiv_half_down(f[0], 1, 10), muldiv_half_down(-f[1], 1, 10) + 1),
        3 => (if f[0] >= 0 { f[0] } else { f[0] + 1 }, -f[1] + 1),
        4 => (muldiv_half_down(f[0], 10, 254), muldiv_half_down(-f[1], 10, 254) + 1),
        5 => (muldiv_half_down(f[0], 100, 254), muldiv_half_down(-f[1], 100, 254) + 1),
        6 => (muldiv_half_down(f[0], 72 * 20, 2540), muldiv_half_down(-f[1], 72 * 20, 2540) + 1),
        _ => {
            record::close(ctx, hdc);
            return None;
        }
    };
    gdi(ctx, memory, "SetWindowOrgEx", &[hdc, ox as u32, oy as u32, 0]);
    let (ex, ey) = (muldiv_half_down(f[2] - f[0], horz_res, horz_size * 100), muldiv_half_down(f[3] - f[1], vert_res, vert_size * 100));
    gdi(ctx, memory, "SetWindowExtEx", &[hdc, ex as u32, ey as u32, 0]);
    // Played over the frame in the reference device's pixels.
    let mut scratch = Scratch { blocks: Vec::new() };
    let rect = scratch.put(ctx, memory, &words(&[ox, oy, ox + ex, oy + ey]));
    gdi(ctx, memory, "PlayEnhMetaFile", &[hdc, emf_handle, rect]);
    scratch.free(ctx);
    let mut bits = record::close(ctx, hdc)?;
    // The first comment's checksum: the words then add up to 0.
    let sum = bits.chunks_exact(2).fold(0u16, |acc, w| acc.wrapping_add(u16::from_le_bytes([w[0], w[1]])));
    let at = HEADER + 6 + 2 * 8;
    let old = u16_at(&bits, at);
    bits[at..at + 2].copy_from_slice(&old.wrapping_sub(sum).to_le_bytes());
    Some(bits)
}

/// Guest memory for one record's structures, freed after it.
struct Scratch {
    blocks: Vec<u32>,
}

impl Scratch {
    fn put(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(4) as u32) else { return 0 };
        let _ = memory.write_bytes(at, bytes);
        self.blocks.push(at);
        at
    }

    fn free(&mut self, ctx: &ApiContext) {
        for block in self.blocks.drain(..) {
            ctx.shared.borrow_mut().heap.free(block);
        }
    }
}

fn words(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A parameter list of 16-bit words.
struct Params<'a>(&'a [u8]);

impl Params<'_> {
    /// Word `n`, signed, widened.
    fn i(&self, n: usize) -> i32 {
        i32::from(i16_at(self.0, 2 * n))
    }

    fn u(&self, n: usize) -> u32 {
        u32::from(u16_at(self.0, 2 * n))
    }

    /// Words `n` and `n + 1` as one 32-bit value (a COLORREF, a ROP).
    fn dword(&self, n: usize) -> u32 {
        u32_at(self.0, 2 * n)
    }

    fn len(&self) -> usize {
        self.0.len() / 2
    }

    /// `count` 16-bit points from word `n`, as 32-bit POINTs.
    fn points(&self, n: usize, count: usize) -> Vec<i32> {
        (0..2 * count).map(|k| self.i(n + k)).collect()
    }
}

/// A packed DIB's colour table size in bytes.
fn dib_colors(dib: &[u8], usage: u32) -> usize {
    let header = u32_at(dib, 0) as usize;
    if header == 12 {
        // BITMAPCOREHEADER: RGBTRIPLEs.
        let bits = u16_at(dib, 10);
        return if bits <= 8 { 3 << bits } else { 0 };
    }
    let bits = u16_at(dib, 14);
    let compression = u32_at(dib, 16);
    let used = u32_at(dib, 32) as usize;
    let entries = if used != 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    entries * if usage == 1 { 2 } else { 4 } + masks
}

/// The objects selected into a DC a metafile played on it changes: its
/// pen, brush, font and palette and a copy of its clip region (0: none),
/// put back after.
struct Kept {
    objects: [u32; 4],
    clip: Option<u32>,
}

impl Kept {
    fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, clip: bool) -> Kept {
        // OBJ_PEN, OBJ_BRUSH, OBJ_FONT, OBJ_PAL.
        let objects = [1, 2, 6, 5].map(|kind| gdi(ctx, memory, "GetCurrentObject", &[hdc, kind]));
        let clip = clip.then(|| {
            let region = gdi(ctx, memory, "CreateRectRgn", &[0, 0, 0, 0]);
            if region != 0 && gdi(ctx, memory, "GetClipRgn", &[hdc, region]) != 1 {
                gdi(ctx, memory, "DeleteObject", &[region]);
                return 0;
            }
            region
        });
        Kept { objects, clip }
    }

    fn restore(self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32) {
        for (n, &object) in self.objects.iter().enumerate().filter(|&(_, &object)| object != 0) {
            if n == 3 {
                gdi(ctx, memory, "SelectPalette", &[hdc, object, 0]);
            } else {
                gdi(ctx, memory, "SelectObject", &[hdc, object]);
            }
        }
        if let Some(region) = self.clip {
            gdi(ctx, memory, "SelectClipRgn", &[hdc, region]);
            if region != 0 {
                gdi(ctx, memory, "DeleteObject", &[region]);
            }
        }
    }
}

/// The records of a metafile after its header, up to META_EOF: (their
/// function, their parameters).
fn records(bits: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let mut at = usize::from(u16_at(bits, 2)) * 2;
    while at + 6 <= bits.len() {
        let size = u32_at(bits, at) as usize * 2;
        let function = u16_at(bits, at + 4);
        if function == meta::EOF || size < 6 || at + size > bits.len() {
            break;
        }
        out.push((function, &bits[at..at + size]));
        at += size;
    }
    out
}

/// Play the metafile `bits` on `hdc`: every record's call made, then the
/// objects it made deleted and the DC's own objects and clip put back
/// (on a metafile DC the records are only recorded again).
pub fn play(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, bits: &[u8]) -> bool {
    if !is_metafile(bits) {
        return false;
    }
    let metadc = is_recording(ctx, hdc);
    let objects = usize::from(u16_at(bits, 12));
    let mut table: Vec<Option<u32>> = vec![None; objects];
    let kept = (!metadc).then(|| Kept::save(ctx, memory, hdc, true));
    for (function, rec) in records(bits) {
        record(ctx, memory, hdc, &mut table, function, &rec[6..]);
    }
    if let Some(kept) = kept {
        kept.restore(ctx, memory, hdc);
    }
    for handle in table.into_iter().flatten() {
        if handle != 0 {
            gdi(ctx, memory, "DeleteObject", &[handle]);
        }
    }
    true
}

/// A program's HANDLETABLE (pointer-sized handles), read for a record
/// and written back after it.
struct GuestTable {
    /// Whole: a 64-bit program's HANDLETABLE may be above 4 GiB (#2028).
    at: u64,
    slots: Vec<Option<u32>>,
}

impl GuestTable {
    fn read(memory: &mut dyn GuestMemory, at: u64, handles: u32) -> GuestTable {
        use crate::win32::GuestMemoryAt;
        let ptr = u64::from(memory.ptr_size());
        let slots = (0..handles.min(0xFFFF)).map(|i| memory.read_ptr_at(at + ptr * u64::from(i)).map(|h| h as u32).filter(|&h| h != 0)).collect();
        GuestTable { at, slots }
    }

    fn write(&self, memory: &mut dyn GuestMemory) {
        use crate::win32::GuestMemoryAt;
        let ptr = u64::from(memory.ptr_size());
        for (i, slot) in self.slots.iter().enumerate() {
            let _ = memory.write_ptr_at(self.at + ptr * i as u64, u64::from(slot.unwrap_or(0)));
        }
    }
}

/// `EnumMetaFile`: each record (up to META_EOF) handed to the program's
/// MFENUMPROC (DC, handle table, record, handles, data) until it returns
/// 0; the DC's pen, brush and font put back and the table's objects
/// deleted after, as Windows does.
/// `data` whole: a 64-bit program's LPARAM (#2028).
fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, bits: &[u8], callback: u32, data: u64) -> bool {
    if !is_metafile(bits) || callback == 0 {
        return false;
    }
    let handles = u32::from(u16_at(bits, 12));
    let ptr = memory.ptr_size();
    let mut scratch = Scratch { blocks: Vec::new() };
    let table = scratch.put(ctx, memory, &vec![0u8; (ptr * handles.max(1)) as usize]);
    let kept = Kept::save(ctx, memory, hdc, false);
    let mut result = true;
    for (_, rec) in records(bits) {
        let at = scratch.put(ctx, memory, rec);
        let args = [u64::from(hdc), u64::from(table), u64::from(at), u64::from(handles), data];
        if memory.call_guest_wide(callback, &args).map_or(0, |value| value as u32) == 0 {
            result = false;
            break;
        }
    }
    kept.restore(ctx, memory, hdc);
    for i in 0..handles {
        if let Some(h) = memory.read_ptr(table + ptr * i).filter(|&h| h != 0) {
            gdi(ctx, memory, "DeleteObject", &[h as u32]);
        }
    }
    scratch.free(ctx);
    result
}

/// An object made by a record: in the table's first free slot (a slot
/// is taken even when OTW could not make the object, so that the indices
/// after it are right).
fn add(table: &mut Vec<Option<u32>>, handle: u32) {
    match table.iter_mut().find(|slot| slot.is_none()) {
        Some(slot) => *slot = Some(handle),
        None => table.push(Some(handle)),
    }
}

/// A META_CREATEREGION record's region ([MS-WMF] 2.2.1.5): its bands,
/// each a count of x coordinates, the band's top and bottom, the
/// coordinates in left/right pairs and the count again.
fn region_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &Params) -> u32 {
    let region = gdi(ctx, memory, "CreateRectRgn", &[0, 0, 0, 0]);
    let bands = p.u(5) as usize;
    let mut at = 11;
    for _ in 0..bands {
        let count = p.u(at) as usize;
        if count % 2 != 0 || at + 3 + count >= p.len() || p.u(at + 3 + count) as usize != count {
            break;
        }
        let (top, bottom) = (p.i(at + 1), p.i(at + 2));
        for pair in 0..count / 2 {
            let (left, right) = (p.i(at + 3 + 2 * pair), p.i(at + 4 + 2 * pair));
            let part = gdi(ctx, memory, "CreateRectRgn", &[left as u32, top as u32, right as u32, bottom as u32]);
            // RGN_OR.
            gdi(ctx, memory, "CombineRgn", &[region, region, part, 2]);
            gdi(ctx, memory, "DeleteObject", &[part]);
        }
        at += count + 4;
    }
    region
}

fn record(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, table: &mut Vec<Option<u32>>, function: u16, params: &[u8]) {
    let p = Params(params);
    let mut scratch = Scratch { blocks: Vec::new() };
    let h = hdc;
    let call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| gdi(ctx, memory, name, args);
    let u = |v: i32| v as u32;
    match function {
        meta::SAVEDC => {
            call(memory, "SaveDC", &[h]);
        }
        meta::RESTOREDC => {
            call(memory, "RestoreDC", &[h, u(p.i(0))]);
        }
        meta::SETBKMODE => {
            call(memory, "SetBkMode", &[h, p.u(0)]);
        }
        meta::SETMAPMODE => {
            call(memory, "SetMapMode", &[h, p.u(0)]);
        }
        meta::SETROP2 => {
            call(memory, "SetROP2", &[h, p.u(0)]);
        }
        meta::SETPOLYFILLMODE => {
            call(memory, "SetPolyFillMode", &[h, p.u(0)]);
        }
        meta::SETSTRETCHBLTMODE => {
            call(memory, "SetStretchBltMode", &[h, p.u(0)]);
        }
        meta::SETTEXTCHAREXTRA => {
            call(memory, "SetTextCharacterExtra", &[h, u(p.i(0))]);
        }
        meta::SETTEXTALIGN => {
            call(memory, "SetTextAlign", &[h, p.u(0)]);
        }
        meta::SETBKCOLOR => {
            call(memory, "SetBkColor", &[h, p.dword(0)]);
        }
        meta::SETTEXTCOLOR => {
            call(memory, "SetTextColor", &[h, p.dword(0)]);
        }
        // (y, x)
        meta::SETWINDOWORG | meta::SETWINDOWEXT | meta::SETVIEWPORTORG | meta::SETVIEWPORTEXT | meta::OFFSETWINDOWORG | meta::OFFSETVIEWPORTORG => {
            let name = match function {
                meta::SETWINDOWORG => "SetWindowOrgEx",
                meta::SETWINDOWEXT => "SetWindowExtEx",
                meta::SETVIEWPORTORG => "SetViewportOrgEx",
                meta::SETVIEWPORTEXT => "SetViewportExtEx",
                meta::OFFSETWINDOWORG => "OffsetWindowOrgEx",
                _ => "OffsetViewportOrgEx",
            };
            call(memory, name, &[h, u(p.i(1)), u(p.i(0)), 0]);
        }
        // (yDenom, yNum, xDenom, xNum)
        meta::SCALEWINDOWEXT | meta::SCALEVIEWPORTEXT => {
            let name = if function == meta::SCALEWINDOWEXT { "ScaleWindowExtEx" } else { "ScaleViewportExtEx" };
            call(memory, name, &[h, u(p.i(3)), u(p.i(2)), u(p.i(1)), u(p.i(0)), 0]);
        }
        meta::MOVETO => {
            call(memory, "MoveToEx", &[h, u(p.i(1)), u(p.i(0)), 0]);
        }
        meta::LINETO => {
            call(memory, "LineTo", &[h, u(p.i(1)), u(p.i(0))]);
        }
        meta::OFFSETCLIPRGN => {
            call(memory, "OffsetClipRgn", &[h, u(p.i(1)), u(p.i(0))]);
        }
        // (bottom, right, top, left)
        meta::EXCLUDECLIPRECT | meta::INTERSECTCLIPRECT | meta::ELLIPSE | meta::RECTANGLE => {
            let name = match function {
                meta::EXCLUDECLIPRECT => "ExcludeClipRect",
                meta::INTERSECTCLIPRECT => "IntersectClipRect",
                meta::ELLIPSE => "Ellipse",
                _ => "Rectangle",
            };
            call(memory, name, &[h, u(p.i(3)), u(p.i(2)), u(p.i(1)), u(p.i(0))]);
        }
        // (height, width, bottom, right, top, left)
        meta::ROUNDRECT => {
            call(memory, "RoundRect", &[h, u(p.i(5)), u(p.i(4)), u(p.i(3)), u(p.i(2)), u(p.i(1)), u(p.i(0))]);
        }
        // (yEnd, xEnd, yStart, xStart, bottom, right, top, left)
        meta::ARC | meta::PIE | meta::CHORD => {
            let name = match function {
                meta::ARC => "Arc",
                meta::PIE => "Pie",
                _ => "Chord",
            };
            call(memory, name, &[h, u(p.i(7)), u(p.i(6)), u(p.i(5)), u(p.i(4)), u(p.i(3)), u(p.i(2)), u(p.i(1)), u(p.i(0))]);
        }
        // (colour, y, x)
        meta::SETPIXEL => {
            call(memory, "SetPixelV", &[h, u(p.i(3)), u(p.i(2)), p.dword(0)]);
        }
        // (rop, height, width, y, x)
        meta::PATBLT => {
            call(memory, "PatBlt", &[h, u(p.i(5)), u(p.i(4)), u(p.i(3)), u(p.i(2)), p.dword(0)]);
        }
        // (count, points)
        meta::POLYGON | meta::POLYLINE => {
            let count = p.u(0) as usize;
            if 1 + 2 * count > p.len() {
                return;
            }
            let points = scratch.put(ctx, memory, &words(&p.points(1, count)));
            call(memory, if function == meta::POLYGON { "Polygon" } else { "Polyline" }, &[h, points, count as u32]);
        }
        // (polygons, their counts, the points)
        meta::POLYPOLYGON => {
            let polygons = p.u(0) as usize;
            let counts: Vec<i32> = (0..polygons).map(|k| p.u(1 + k) as i32).collect();
            let total: usize = counts.iter().map(|&c| c as usize).sum();
            if 1 + polygons + 2 * total > p.len() {
                return;
            }
            let counts_at = scratch.put(ctx, memory, &words(&counts));
            let points = scratch.put(ctx, memory, &words(&p.points(1 + polygons, total)));
            call(memory, "PolyPolygon", &[h, points, counts_at, polygons as u32]);
        }
        // (count, the string padded to words, y, x)
        meta::TEXTOUT => {
            let count = p.u(0) as usize;
            let words_of_text = count.div_ceil(2);
            if 1 + words_of_text + 2 > p.len() {
                return;
            }
            let text = scratch.put(ctx, memory, &params[2..2 + count]);
            let (y, x) = (p.i(1 + words_of_text), p.i(2 + words_of_text));
            call(memory, "TextOutA", &[h, u(x), u(y), text, count as u32]);
        }
        // (y, x, count, options, [rectangle], string, [advances])
        meta::EXTTEXTOUT => {
            let (y, x, count, options) = (p.i(0), p.i(1), p.u(2) as usize, p.u(3));
            let mut word = 4;
            let rect = if options & 6 != 0 && p.len() >= 8 {
                word = 8;
                scratch.put(ctx, memory, &words(&[p.i(4), p.i(5), p.i(6), p.i(7)]))
            } else {
                0
            };
            if word + count.div_ceil(2) > p.len() {
                return;
            }
            let text = scratch.put(ctx, memory, &params[2 * word..2 * word + count]);
            let after = word + count.div_ceil(2);
            let dx = if p.len() >= after + count && count > 0 {
                let advances: Vec<i32> = (0..count).map(|k| p.i(after + k)).collect();
                scratch.put(ctx, memory, &words(&advances))
            } else {
                0
            };
            call(memory, "ExtTextOutA", &[h, u(x), u(y), options, rect, text, count as u32, dx]);
        }
        // A region of index 0 is none: the clip taken away.
        meta::SELECTCLIPREGION if p.u(0) == 0 => {
            call(memory, "SelectClipRgn", &[h, 0]);
        }
        meta::SELECTOBJECT | meta::DELETEOBJECT | meta::SELECTPALETTE | meta::SELECTCLIPREGION | meta::PAINTREGION | meta::INVERTREGION => {
            let index = p.u(0) as usize;
            let Some(Some(handle)) = table.get(index).copied() else { return };
            match function {
                meta::SELECTOBJECT if handle != 0 => {
                    call(memory, "SelectObject", &[h, handle]);
                }
                meta::SELECTPALETTE if handle != 0 => {
                    call(memory, "SelectPalette", &[h, handle, 0]);
                }
                meta::SELECTCLIPREGION => {
                    call(memory, "SelectClipRgn", &[h, handle]);
                }
                meta::PAINTREGION | meta::INVERTREGION if handle != 0 => {
                    call(memory, if function == meta::PAINTREGION { "PaintRgn" } else { "InvertRgn" }, &[h, handle]);
                }
                meta::DELETEOBJECT => {
                    if handle != 0 {
                        call(memory, "DeleteObject", &[handle]);
                    }
                    table[index] = None;
                }
                _ => {}
            }
        }
        // (style, width as a point, colour)
        meta::CREATEPENINDIRECT => {
            let logpen = scratch.put(ctx, memory, &words(&[p.u(0) as i32, p.i(1), p.i(2), p.dword(3) as i32]));
            let pen = call(memory, "CreatePenIndirect", &[logpen]);
            add(table, pen);
        }
        // (style, colour, hatch)
        meta::CREATEBRUSHINDIRECT => {
            let mut logbrush = words(&[p.u(0) as i32, p.dword(1) as i32, p.u(3) as i32]);
            logbrush.resize(if memory.ptr_size() == 8 { 16 } else { 12 }, 0);
            let logbrush = scratch.put(ctx, memory, &logbrush);
            let brush = call(memory, "CreateBrushIndirect", &[logbrush]);
            add(table, brush);
        }
        // LOGFONT16: height, width, escapement, orientation, weight (16
        // bits each), then the bytes as LOGFONTA has them.
        meta::CREATEFONTINDIRECT => {
            let mut logfont = words(&[p.i(0), p.i(1), p.i(2), p.i(3), p.i(4)]);
            let mut rest = params.get(10..).unwrap_or_default().to_vec();
            rest.resize(8 + 32, 0);
            rest[8 + 31] = 0;
            logfont.extend_from_slice(&rest);
            let logfont = scratch.put(ctx, memory, &logfont);
            let font = call(memory, "CreateFontIndirectA", &[logfont]);
            add(table, font);
        }
        // (style, usage, the packed DIB)
        meta::DIBCREATEPATTERNBRUSH => {
            let dib = scratch.put(ctx, memory, params.get(4..).unwrap_or_default());
            let brush = call(memory, "CreateDIBPatternBrushPt", &[dib, p.u(1)]);
            add(table, brush);
        }
        meta::CREATEREGION => {
            let region = region_of(ctx, memory, &p);
            add(table, region);
        }
        // LOGPALETTE.
        meta::CREATEPALETTE => {
            let logpalette = scratch.put(ctx, memory, params);
            let palette = call(memory, "CreatePalette", &[logpalette]);
            add(table, palette);
        }
        // Old-style pattern brushes: a slot without an object.
        meta::CREATEPATTERNBRUSH => add(table, 0),
        meta::REALIZEPALETTE => {
            call(memory, "RealizePalette", &[h]);
        }
        // (start, count, PALETTEENTRYs): into the DC's palette.
        meta::SETPALENTRIES | meta::ANIMATEPALETTE => {
            let palette = call(memory, "GetCurrentObject", &[h, 5]);
            let entries = scratch.put(ctx, memory, params.get(4..).unwrap_or_default());
            call(memory, "SetPaletteEntries", &[palette, p.u(0), p.u(1), entries]);
        }
        meta::RESIZEPALETTE => {
            let palette = call(memory, "GetCurrentObject", &[h, 5]);
            call(memory, "ResizePalette", &[palette, p.u(0)]);
        }
        // (brush, region)
        meta::FILLREGION => {
            let (Some(Some(region)), Some(Some(brush))) = (table.get(p.u(1) as usize).copied(), table.get(p.u(0) as usize).copied()) else { return };
            call(memory, "FillRgn", &[h, region, brush]);
        }
        // (height, width, brush, region)
        meta::FRAMEREGION => {
            let (Some(Some(region)), Some(Some(brush))) = (table.get(p.u(3) as usize).copied(), table.get(p.u(2) as usize).copied()) else { return };
            call(memory, "FrameRgn", &[h, region, brush, u(p.i(1)), u(p.i(0))]);
        }
        // (escape, size, its bytes): made again, but not the ones that
        // answer (or set an abort procedure), as Windows filters them.
        meta::ESCAPE => {
            let (escape, size) = (p.u(0), p.u(1) as usize);
            // SETABORTPROC, GETPHYSPAGESIZE, GETPRINTINGOFFSET,
            // GETSCALINGFACTOR.
            if matches!(escape, 9 | 12 | 13 | 14) {
                return;
            }
            let data = scratch.put(ctx, memory, params.get(4..4 + size).unwrap_or_default());
            call(memory, "Escape", &[h, escape, size as u32, data, 0]);
        }
        meta::SETMAPPERFLAGS => {
            call(memory, "SetMapperFlags", &[h, p.dword(0)]);
        }
        meta::SETLAYOUT => {
            call(memory, "SetLayout", &[h, p.dword(0)]);
        }
        // (breaks, extra)
        meta::SETTEXTJUSTIFICATION => {
            call(memory, "SetTextJustification", &[h, u(p.i(1)), u(p.i(0))]);
        }
        // (colour, y, x)
        meta::FLOODFILL => {
            call(memory, "FloodFill", &[h, u(p.i(3)), u(p.i(2)), p.dword(0)]);
        }
        // (fill type, colour, y, x)
        meta::EXTFLOODFILL => {
            call(memory, "ExtFloodFill", &[h, u(p.i(4)), u(p.i(3)), p.dword(1), p.u(0)]);
        }
        // Relative coordinates are not in Win32's GDI: nothing.
        meta::SETRELABS => {}
        // Windows 3.0's forms ([MS-WMF] 2.3.1.1, 2.3.1.5): DIBBITBLT's and
        // DIBSTRETCHBLT's words with a Bitmap16 (a device-dependent
        // bitmap) for the DIB; without it the same records as theirs.
        // (rop, ySrc, xSrc, height, width, yDst, xDst, Bitmap16)
        meta::BITBLT if p.len() > 9 => {
            let (ys, xs, height, width, yd, xd) = (p.i(2), p.i(3), p.i(4), p.i(5), p.i(6), p.i(7));
            blt_bitmap16(ctx, memory, &mut scratch, h, params.get(16..).unwrap_or_default(), [xd, yd, width, height], None, [xs, ys], p.dword(0));
        }
        // (rop, srcHeight, srcWidth, ySrc, xSrc, destHeight, destWidth,
        // yDst, xDst, Bitmap16)
        meta::STRETCHBLT if p.len() > 11 => {
            let (sh, sw, ys, xs, dh, dw, yd, xd) = (p.i(2), p.i(3), p.i(4), p.i(5), p.i(6), p.i(7), p.i(8), p.i(9));
            blt_bitmap16(ctx, memory, &mut scratch, h, params.get(20..).unwrap_or_default(), [xd, yd, dw, dh], Some([sw, sh]), [xs, ys], p.dword(0));
        }
        // (rop, ySrc, xSrc, height, width, yDst, xDst, DIB); without the
        // DIB a reserved word after xSrc, and a pattern blit.
        meta::DIBBITBLT | meta::BITBLT => {
            let rop = p.dword(0);
            if p.len() == 9 {
                call(memory, "PatBlt", &[h, u(p.i(8)), u(p.i(7)), u(p.i(6)), u(p.i(5)), rop]);
                return;
            }
            let (ys, xs, height, width, yd, xd) = (p.i(2), p.i(3), p.i(4), p.i(5), p.i(6), p.i(7));
            stretch_dib(ctx, memory, &mut scratch, h, params.get(16..).unwrap_or_default(), [xd, yd, width, height], [xs, ys, width, height], 0, rop);
        }
        // (rop, srcHeight, srcWidth, ySrc, xSrc, destHeight, destWidth,
        // yDst, xDst, DIB); without the DIB a reserved word after xSrc.
        meta::DIBSTRETCHBLT | meta::STRETCHBLT => {
            let rop = p.dword(0);
            if p.len() == 11 {
                call(memory, "PatBlt", &[h, u(p.i(10)), u(p.i(9)), u(p.i(8)), u(p.i(7)), rop]);
                return;
            }
            let (sh, sw, ys, xs, dh, dw, yd, xd) = (p.i(2), p.i(3), p.i(4), p.i(5), p.i(6), p.i(7), p.i(8), p.i(9));
            stretch_dib(ctx, memory, &mut scratch, h, params.get(20..).unwrap_or_default(), [xd, yd, dw, dh], [xs, ys, sw, sh], 0, rop);
        }
        // (rop, usage, srcHeight, srcWidth, ySrc, xSrc, destHeight,
        // destWidth, yDst, xDst, DIB)
        meta::STRETCHDIB => {
            let (rop, usage) = (p.dword(0), p.u(2));
            let (sh, sw, ys, xs, dh, dw, yd, xd) = (p.i(3), p.i(4), p.i(5), p.i(6), p.i(7), p.i(8), p.i(9), p.i(10));
            stretch_dib(ctx, memory, &mut scratch, h, params.get(22..).unwrap_or_default(), [xd, yd, dw, dh], [xs, ys, sw, sh], usage, rop);
        }
        // (usage, scans, start scan, yDib, xDib, height, width, yDst,
        // xDst, DIB)
        meta::SETDIBTODEV => {
            let dib = params.get(18..).unwrap_or_default();
            if dib.len() < 12 {
                return;
            }
            let usage = p.u(0);
            let bmi = scratch.put(ctx, memory, dib);
            let bits = bmi + (u32_at(dib, 0) as usize + dib_colors(dib, usage)) as u32;
            call(memory, "SetDIBitsToDevice", &[h, u(p.i(8)), u(p.i(7)), u(p.i(6)), u(p.i(5)), u(p.i(4)), u(p.i(3)), p.u(2), p.u(1), bits, bmi, usage]);
        }
        _ => {}
    }
    scratch.free(ctx);
}

/// BitBlt (`size` None) or StretchBlt of a record's Bitmap16 ([MS-WMF]
/// 2.2.2.1: type, width, height, width in bytes, planes and bits per
/// pixel in a byte each, the rows word-aligned, as CreateBitmap takes
/// them), from a memory DC it is selected into, as Windows plays them
/// (Wine's PlayMetaFileRecord).
#[allow(clippy::too_many_arguments)]
fn blt_bitmap16(ctx: &ApiContext, memory: &mut dyn GuestMemory, scratch: &mut Scratch, hdc: u32, bitmap: &[u8], dst: [i32; 4], size: Option<[i32; 2]>, src: [i32; 2], rop: u32) {
    if bitmap.len() < 10 {
        return;
    }
    let (width, height) = (i32::from(i16_at(bitmap, 2)), i32::from(i16_at(bitmap, 4)));
    let (planes, bits_pixel) = (u32::from(bitmap[8]), u32::from(bitmap[9]));
    if width <= 0 || height <= 0 {
        return;
    }
    let stride = (width as usize * (planes.max(1) * bits_pixel.max(1)) as usize).div_ceil(16) * 2;
    let mut bits = bitmap[10..].to_vec();
    bits.resize(stride * height as usize, 0);
    let bits = scratch.put(ctx, memory, &bits);
    let u = |v: i32| v as u32;
    let made = gdi(ctx, memory, "CreateBitmap", &[u(width), u(height), planes, bits_pixel, bits]);
    let source = gdi(ctx, memory, "CreateCompatibleDC", &[hdc]);
    if made != 0 && source != 0 {
        let old = gdi(ctx, memory, "SelectObject", &[source, made]);
        match size {
            None => gdi(ctx, memory, "BitBlt", &[hdc, u(dst[0]), u(dst[1]), u(dst[2]), u(dst[3]), source, u(src[0]), u(src[1]), rop]),
            Some([sw, sh]) => gdi(ctx, memory, "StretchBlt", &[hdc, u(dst[0]), u(dst[1]), u(dst[2]), u(dst[3]), source, u(src[0]), u(src[1]), u(sw), u(sh), rop]),
        };
        gdi(ctx, memory, "SelectObject", &[source, old]);
    }
    if source != 0 {
        gdi(ctx, memory, "DeleteDC", &[source]);
    }
    if made != 0 {
        gdi(ctx, memory, "DeleteObject", &[made]);
    }
}

/// StretchDIBits of a record's packed DIB.
#[allow(clippy::too_many_arguments)]
fn stretch_dib(ctx: &ApiContext, memory: &mut dyn GuestMemory, scratch: &mut Scratch, hdc: u32, dib: &[u8], dst: [i32; 4], src: [i32; 4], usage: u32, rop: u32) {
    if dib.len() < 12 {
        return;
    }
    let bmi = scratch.put(ctx, memory, dib);
    let bits = bmi + (u32_at(dib, 0) as usize + dib_colors(dib, usage)) as u32;
    let u = |v: i32| v as u32;
    gdi(ctx, memory, "StretchDIBits", &[hdc, u(dst[0]), u(dst[1]), u(dst[2]), u(dst[3]), u(src[0]), u(src[1]), u(src[2]), u(src[3]), bits, bmi, usage, rop]);
}

#[cfg(test)]
#[path = "wmf_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    /// A metafile of `records` ({function, parameter words}), with a
    /// header counting `objects`.
    pub fn metafile(records: &[(u16, Vec<u16>)], objects: u16) -> Vec<u8> {
        let mut body = Vec::new();
        let mut largest = 3u32;
        for (function, params) in records.iter().chain([(meta::EOF, Vec::new())].iter()) {
            let size = 3 + params.len() as u32;
            largest = largest.max(size);
            body.extend_from_slice(&size.to_le_bytes());
            body.extend_from_slice(&function.to_le_bytes());
            for word in params {
                body.extend_from_slice(&word.to_le_bytes());
            }
        }
        let mut file = Vec::new();
        for word in [1u16, 9, 0x300] {
            file.extend_from_slice(&word.to_le_bytes());
        }
        file.extend_from_slice(&((HEADER + body.len()) as u32 / 2).to_le_bytes());
        file.extend_from_slice(&objects.to_le_bytes());
        file.extend_from_slice(&largest.to_le_bytes());
        file.extend_from_slice(&0u16.to_le_bytes());
        file.extend_from_slice(&body);
        file
    }

    fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// A 40 x 40 white DIB section selected into a memory DC.
    fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        let mut bmi = Vec::new();
        for v in [40u32, 40, (-40i32) as u32] {
            bmi.extend_from_slice(&v.to_le_bytes());
        }
        bmi.extend_from_slice(&1u16.to_le_bytes());
        bmi.extend_from_slice(&32u16.to_le_bytes());
        bmi.resize(40, 0);
        memory.write_bytes(0x00F0_0000, &bmi);
        let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x00F0_0000, 0, 0x00F0_0100, 0, 0]);
        gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
        gdi(ctx, memory, "PatBlt", &[dc, 0, 0, 40, 40, 0x00FF_0062]);
        dc
    }

    fn colour(v: u32) -> [u16; 2] {
        [v as u16, (v >> 16) as u16]
    }

    /// A red square with a blue border (window 0,0 - 100,100), a green
    /// line and a yellow pixel: the objects in slots 0 and 1, the pen
    /// deleted and a new one taking its slot.
    fn scene() -> Vec<u8> {
        let red = colour(0x0000_00FF);
        let blue = colour(0x00FF_0000);
        let green = colour(0x0000_FF00);
        let yellow = colour(0x0000_FFFF);
        metafile(
            &[
                (meta::SETWINDOWORG, vec![0, 0]),
                (meta::SETWINDOWEXT, vec![100, 100]),
                (meta::CREATEBRUSHINDIRECT, vec![0, red[0], red[1], 0]),
                (meta::SELECTOBJECT, vec![0]),
                (meta::CREATEPENINDIRECT, vec![0, 1, 0, blue[0], blue[1]]),
                (meta::SELECTOBJECT, vec![1]),
                // bottom, right, top, left
                (meta::RECTANGLE, vec![50, 50, 0, 0]),
                (meta::DELETEOBJECT, vec![1]),
                (meta::CREATEPENINDIRECT, vec![0, 1, 0, green[0], green[1]]),
                (meta::SELECTOBJECT, vec![1]),
                // (y, x)
                (meta::MOVETO, vec![0, 75]),
                (meta::LINETO, vec![99, 75]),
                (meta::SETPIXEL, vec![yellow[0], yellow[1], 90, 90]),
            ],
            2,
        )
    }

    #[test]
    fn a_played_metafile_draws_through_the_dcs_mapping() {
        // #625: an OLE picture of a placeable metafile renders by mapping
        // the metafile's window onto the rectangle asked for; its own
        // SetWindowOrg/Ext records say where its drawing is. Here the
        // viewport is the canvas (40 x 40) and the metafile's window
        // 100 x 100: everything at 0.4 scale.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let dc = canvas(&ctx, &mut memory);
        let bits = scene();
        memory.write_bytes(0x5000, &bits);
        let handle = gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[bits.len() as u32, 0x5000]);
        assert_ne!(handle, 0);
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[handle]), 9, "OBJ_METAFILE");
        let pen = gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 1]);
        let brush = gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 2]);
        gdi(&ctx, &mut memory, "SetMapMode", &[dc, 8]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[dc, 40, 40, 0]);
        assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFile", &[dc, handle]), 1);
        gdi(&ctx, &mut memory, "SetMapMode", &[dc, 1]);
        let pixel = |memory: &mut Sparse, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[dc, x, y]);
        assert_eq!(pixel(&mut memory, 10, 10), 0x0000_00FF, "the red fill");
        assert_eq!(pixel(&mut memory, 0, 10), 0x00FF_0000, "the blue border");
        assert_eq!(pixel(&mut memory, 30, 10), 0x0000_FF00, "the green line at x 75 * 0.4");
        assert_eq!(pixel(&mut memory, 36, 36), 0x0000_FFFF, "the yellow pixel at 90 * 0.4");
        assert_eq!(pixel(&mut memory, 25, 25), 0x00FF_FFFF, "outside the square");
        // The DC's own pen and brush selected back; the metafile's objects
        // deleted (two slots, the first pen deleted by its record).
        assert_eq!((gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 1]), gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 2])), (pen, brush));
        let objects = ctx.shared.borrow().gdi.objects.len();
        assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFile", &[dc, handle]), 1);
        assert_eq!(ctx.shared.borrow().gdi.objects.len(), objects, "nothing left behind by a second play");
    }

    #[test]
    fn metafile_bits_go_in_and_out_as_windows_checks_them() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let bits = scene();
        memory.write_bytes(0x5000, &bits);
        let handle = gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[bits.len() as u32, 0x5000]);
        // GetMetaFileBitsEx: the size without a buffer, the bytes with one.
        assert_eq!(gdi(&ctx, &mut memory, "GetMetaFileBitsEx", &[handle, 0, 0]), bits.len() as u32);
        assert_eq!(gdi(&ctx, &mut memory, "GetMetaFileBitsEx", &[handle, 0x1000, 0x8000]), bits.len() as u32);
        assert_eq!(memory.read_bytes(0x8000, bits.len()).unwrap(), bits);
        let copy = gdi(&ctx, &mut memory, "CopyMetaFileA", &[handle, 0]);
        assert_ne!(copy, handle);
        assert_eq!(gdi(&ctx, &mut memory, "DeleteMetaFile", &[handle]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetMetaFileBitsEx", &[handle, 0, 0]), 0, "deleted");
        assert_eq!(gdi(&ctx, &mut memory, "GetMetaFileBitsEx", &[copy, 0, 0]), bits.len() as u32);
        // Not a metafile: a placeable one's header in front, a wrong
        // header size, an odd size.
        let mut placeable = vec![0xD7, 0xCD, 0xC6, 0x9A];
        placeable.resize(22, 0);
        placeable.extend_from_slice(&bits);
        memory.write_bytes(0x5000, &placeable);
        assert_eq!(gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[placeable.len() as u32, 0x5000]), 0);
        assert!(super::placeable(&placeable).is_some());
        let mut wrong = bits.clone();
        wrong[2] = 8;
        memory.write_bytes(0x5000, &wrong);
        assert_eq!(gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[wrong.len() as u32, 0x5000]), 0);
        memory.write_bytes(0x5000, &bits);
        assert_eq!(gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[bits.len() as u32 - 1, 0x5000]), 0);
    }

    #[test]
    fn text_polygons_and_dibs_play_as_their_calls() {
        // TEXTOUT's string padded to a word, a polygon's 16-bit points, a
        // STRETCHDIB's packed DIB (a 2 x 2 24-bit one, stretched to 8 x 8).
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let dc = canvas(&ctx, &mut memory);
        let black = colour(0);
        let mut dib: Vec<u16> = Vec::new();
        let mut header = Vec::new();
        for v in [40u32, 2, 2] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&24u16.to_le_bytes());
        header.resize(40, 0);
        // Bottom row: blue, green; top row: red, white (BGR, rows of 8).
        header.extend_from_slice(&[0xFF, 0, 0, 0, 0xFF, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0]);
        for pair in header.chunks(2) {
            dib.push(u16::from_le_bytes([pair[0], pair[1]]));
        }
        let srccopy = colour(0x00CC_0020);
        let mut stretch = vec![srccopy[0], srccopy[1], 0, 2, 2, 0, 0, 8, 8, 30, 30];
        stretch.extend_from_slice(&dib);
        let bits = metafile(
            &[
                (meta::CREATEBRUSHINDIRECT, vec![0, black[0], black[1], 0]),
                (meta::SELECTOBJECT, vec![0]),
                (meta::POLYGON, vec![3, 2, 2, 12, 2, 2, 12]),
                (meta::TEXTOUT, vec![1, u16::from(b'A'), 20, 2]),
                (meta::STRETCHDIB, stretch),
            ],
            1,
        );
        memory.write_bytes(0x5000, &bits);
        let handle = gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[bits.len() as u32, 0x5000]);
        assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFile", &[dc, handle]), 1);
        let pixel = |memory: &mut Sparse, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[dc, x, y]);
        assert_eq!(pixel(&mut memory, 4, 4), 0, "inside the triangle");
        assert_eq!(pixel(&mut memory, 11, 11), 0x00FF_FFFF, "outside it");
        let text = (20..36).flat_map(|y| (2..14).map(move |x| (x, y))).filter(|&(x, y)| pixel(&mut memory, x, y) == 0).count();
        assert!(text > 5, "the letter drawn: {text} dark pixels");
        assert_eq!(pixel(&mut memory, 31, 31), 0x0000_00FF, "the DIB's top left, red");
        assert_eq!(pixel(&mut memory, 36, 36), 0x0000_FF00, "its bottom right, green");
    }

    /// A Bitmap16 ([MS-WMF] 2.2.2.1) as words: type 0, its size, bytes
    /// per row (word-aligned), one plane and `bits_pixel`, its rows.
    fn bitmap16(width: u16, height: u16, bits_pixel: u8, rows: &[u8]) -> Vec<u16> {
        let stride = (usize::from(width) * usize::from(bits_pixel)).div_ceil(16) * 2;
        assert_eq!(rows.len(), stride * usize::from(height));
        let mut bytes = Vec::new();
        for word in [0, width, height, stride as u16] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, bits_pixel]);
        bytes.extend_from_slice(rows);
        bytes.chunks(2).map(|pair| u16::from_le_bytes([pair[0], *pair.get(1).unwrap_or(&0)])).collect()
    }

    #[test]
    fn old_bitblt_and_stretchblt_records_play_their_bitmap16() {
        // #657: Windows 3.0's META_BITBLT and META_STRETCHBLT, a
        // device-dependent Bitmap16 as their source; without it a
        // pattern blit, as their DIB forms.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let dc = canvas(&ctx, &mut memory);
        let srccopy = colour(0x00CC_0020);
        let patcopy = colour(0x00F0_0021);
        let blue = colour(0x00FF_0000);
        // BITBLT (rop, ySrc, xSrc, height, width, yDst, xDst, Bitmap16):
        // a 2 x 2 24-bit bitmap (rows top down, BGR, each 6 bytes) at
        // (4, 4), from its pixel (1, 0): its right column.
        let colour_rows = [0, 0, 0xFF, 0, 0xFF, 0, /* red, green */ 0xFF, 0, 0, 0, 0xFF, 0xFF /* blue, yellow */];
        let mut bitblt = vec![srccopy[0], srccopy[1], 0, 1, 2, 1, 4, 4];
        bitblt.extend(bitmap16(2, 2, 24, &colour_rows));
        // STRETCHBLT (rop, srcHeight, srcWidth, ySrc, xSrc, destHeight,
        // destWidth, yDst, xDst, Bitmap16): a 2 x 1 monochrome bitmap
        // (white, black) stretched to 8 x 8 at (20, 20).
        let mut stretchblt = vec![srccopy[0], srccopy[1], 1, 2, 0, 0, 8, 8, 20, 20];
        stretchblt.extend(bitmap16(2, 1, 1, &[0b1000_0000, 0]));
        let bits = metafile(
            &[
                (meta::BITBLT, bitblt),
                (meta::STRETCHBLT, stretchblt),
                (meta::CREATEBRUSHINDIRECT, vec![0, blue[0], blue[1], 0]),
                (meta::SELECTOBJECT, vec![0]),
                // Without a bitmap: (rop, ySrc, xSrc, reserved, height,
                // width, yDst, xDst), and for STRETCHBLT (rop, srcHeight,
                // srcWidth, ySrc, xSrc, reserved, destHeight, destWidth,
                // yDst, xDst): the brush.
                (meta::BITBLT, vec![patcopy[0], patcopy[1], 0, 0, 0, 3, 3, 30, 4]),
                (meta::STRETCHBLT, vec![patcopy[0], patcopy[1], 0, 0, 0, 0, 0, 3, 3, 30, 10]),
            ],
            1,
        );
        memory.write_bytes(0x5000, &bits);
        let handle = gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[bits.len() as u32, 0x5000]);
        let objects = ctx.shared.borrow().gdi.objects.len();
        assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFile", &[dc, handle]), 1);
        assert_eq!(ctx.shared.borrow().gdi.objects.len(), objects, "the bitmaps and their DCs deleted");
        let pixel = |memory: &mut Sparse, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[dc, x, y]);
        assert_eq!(pixel(&mut memory, 4, 4), 0x0000_FF00, "the bitmap's top right, green");
        assert_eq!(pixel(&mut memory, 4, 5), 0x0000_FFFF, "its bottom right, yellow");
        assert_eq!(pixel(&mut memory, 5, 4), 0x00FF_FFFF, "one column only");
        assert_eq!(pixel(&mut memory, 21, 21), 0x00FF_FFFF, "the monochrome bitmap's set bit: the background colour");
        assert_eq!(pixel(&mut memory, 26, 27), 0, "its clear bit, stretched: the text colour");
        assert_eq!(pixel(&mut memory, 28, 21), 0x00FF_FFFF, "past it");
        assert_eq!(pixel(&mut memory, 5, 31), 0x00FF_0000, "BITBLT without a bitmap: the brush");
        assert_eq!(pixel(&mut memory, 11, 31), 0x00FF_0000, "STRETCHBLT without one");
        assert_eq!(pixel(&mut memory, 8, 31), 0x00FF_FFFF, "between them");
    }

    /// The bytes of an enhanced metafile (GetEnhMetaFileBits).
    fn emf_bits(ctx: &ApiContext, memory: &mut Sparse, hemf: u32) -> Vec<u8> {
        let size = gdi(ctx, memory, "GetEnhMetaFileBits", &[hemf, 0, 0]);
        assert!(size > 0);
        gdi(ctx, memory, "GetEnhMetaFileBits", &[hemf, size, 0x0090_0000]);
        memory.read_bytes(0x0090_0000, size as usize).unwrap()
    }

    #[test]
    fn set_win_metafile_bits_keeps_the_metafile_in_a_comment_and_plays_it() {
        // Windows (Wine's SetWinMetaFileBits): a GDICOMMENT_WINDOWS_METAFILE
        // with the metafile whole, the mapping mode of the METAFILEPICT,
        // then the records played.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let bits = scene();
        memory.write_bytes(0x5000, &bits);
        // METAFILEPICT: MM_ANISOTROPIC, no extents.
        memory.write_bytes(0x6000, &words(&[8, 0, 0, 0]));
        let hemf = gdi(&ctx, &mut memory, "SetWinMetaFileBits", &[bits.len() as u32, 0x5000, 0, 0x6000]);
        assert_ne!(hemf, 0);
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[hemf]), 13, "OBJ_ENHMETAFILE");
        let file = emf_bits(&ctx, &mut memory, hemf);
        let records = crate::win32::emf::records(&file);
        let comment = records.iter().find(|(kind, _)| *kind == 70).expect("a GDICOMMENT").1;
        assert_eq!(u32_at(comment, 8) as usize, 24 + bits.len(), "the comment's size");
        assert_eq!([u32_at(comment, 12), u32_at(comment, 16), u32_at(comment, 20), u32_at(comment, 32)], [0x4349_4447, 0x8000_0001, 0x300, bits.len() as u32]);
        assert_eq!(&comment[36..36 + bits.len()], bits.as_slice(), "the metafile in it");
        let mode = records.iter().find(|(kind, _)| *kind == 17).expect("EMR_SETMAPMODE").1;
        assert_eq!(u32_at(mode, 8), 8);
        assert!(records.iter().any(|(kind, _)| *kind == 43), "the rectangle, as EMR_RECTANGLE");
        // Not a metafile: no enhanced one.
        memory.write_bytes(0x5000, &[0u8; 24]);
        assert_eq!(gdi(&ctx, &mut memory, "SetWinMetaFileBits", &[24, 0x5000, 0, 0]), 0);
    }

    #[test]
    fn get_win_metafile_bits_carries_the_enhanced_metafile_and_draws_it() {
        // Windows' GetWinMetaFileBits: the EMF in MFCOMMENT "WMFC"
        // escapes (the metafile's words adding up to 0), the mapping mode
        // and window, then the drawing; SetWinMetaFileBits of that gives
        // the EMF back byte for byte.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let edc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
        let red = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0xFF]);
        gdi(&ctx, &mut memory, "SelectObject", &[edc, red]);
        gdi(&ctx, &mut memory, "Rectangle", &[edc, 0, 0, 20, 20]);
        let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[edc]);
        let original = emf_bits(&ctx, &mut memory, hemf);
        let size = gdi(&ctx, &mut memory, "GetWinMetaFileBits", &[hemf, 0, 0, 8, 0]);
        assert!(size as usize > original.len());
        assert_eq!(gdi(&ctx, &mut memory, "GetWinMetaFileBits", &[hemf, size, 0x5000, 8, 0]), size);
        let bits = memory.read_bytes(0x5000, size as usize).unwrap();
        assert!(is_metafile(&bits));
        let sum = bits.chunks_exact(2).fold(0u16, |a, w| a.wrapping_add(u16::from_le_bytes([w[0], w[1]])));
        assert_eq!(sum, 0, "the checksum");
        let functions: Vec<u16> = records(&bits).iter().map(|(f, _)| *f).collect();
        assert_eq!(&functions[..3], [meta::ESCAPE, meta::SETMAPMODE, meta::SETWINDOWORG]);
        assert!(functions.contains(&meta::RECTANGLE));
        let escape = records(&bits)[0].1;
        assert_eq!((u16_at(escape, 6), u32_at(escape, 10)), (MFCOMMENT, WMFC));
        // Back: the enhanced metafile it carries.
        let back = gdi(&ctx, &mut memory, "SetWinMetaFileBits", &[size, 0x5000, 0, 0]);
        assert_eq!(emf_bits(&ctx, &mut memory, back), original);
        // A changed word: not carried, played instead.
        let mut changed = bits.clone();
        let at = changed.len() - 8;
        changed[at] ^= 1;
        memory.write_bytes(0x5000, &changed);
        let played = gdi(&ctx, &mut memory, "SetWinMetaFileBits", &[size, 0x5000, 0, 0]);
        assert_ne!(emf_bits(&ctx, &mut memory, played), original);
        // The metafile draws the rectangle where the EMF had it: played
        // onto a viewport the size of its window, a pixel a unit, read
        // back in MM_TEXT.
        memory.write_bytes(0x5000, &bits);
        let handle = gdi(&ctx, &mut memory, "SetMetaFileBitsEx", &[size, 0x5000]);
        let dc = canvas(&ctx, &mut memory);
        let window = records(&bits).iter().find(|(f, _)| *f == meta::SETWINDOWEXT).map(|(_, r)| (u16_at(r, 8), u16_at(r, 6))).unwrap();
        gdi(&ctx, &mut memory, "SetMapMode", &[dc, 8]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[dc, u32::from(window.0), u32::from(window.1), 0]);
        assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFile", &[dc, handle]), 1);
        gdi(&ctx, &mut memory, "SetMapMode", &[dc, 1]);
        gdi(&ctx, &mut memory, "SetWindowOrgEx", &[dc, 0, 0, 0]);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 10, 10]), 0xFF);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 30, 30]), 0xFF_FFFF);
        // Not an enhanced metafile, or no mapping mode: nothing.
        assert_eq!(gdi(&ctx, &mut memory, "GetWinMetaFileBits", &[handle, 0, 0, 8, 0]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "GetWinMetaFileBits", &[hemf, 0, 0, 0, 0]), 0);
    }

    #[test]
    fn regions_palettes_and_escapes_play() {
        // The records PlayMetaFile used to skip: a region made and painted
        // (PAINTREGION with the selected brush, FILLREGION with its own,
        // INVERTREGION), a palette made, selected, realized and its
        // entries set, and an escape passed on.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let dc = gdi(&ctx, &mut memory, "CreateMetaFileA", &[0]);
        let blue = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0xFF_0000]);
        let green = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0xFF00]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, blue]);
        let a = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 0, 10, 10]);
        let b = gdi(&ctx, &mut memory, "CreateRectRgn", &[10, 0, 20, 10]);
        let c = gdi(&ctx, &mut memory, "CreateRectRgn", &[20, 0, 30, 10]);
        let d = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 20, 10, 30]);
        assert_eq!(gdi(&ctx, &mut memory, "PaintRgn", &[dc, a]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "FillRgn", &[dc, b, green]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "InvertRgn", &[dc, c]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "FrameRgn", &[dc, d, green, 1, 1]), 1);
        // LOGPALETTE: version 0x300, two entries.
        memory.write_bytes(0x3000, &[0, 3, 2, 0, 1, 2, 3, 0, 4, 5, 6, 0]);
        let palette = gdi(&ctx, &mut memory, "CreatePalette", &[0x3000]);
        assert_ne!(gdi(&ctx, &mut memory, "SelectPalette", &[dc, palette, 0]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "RealizePalette", &[dc]), 1);
        memory.write_bytes(0x3100, b"hi");
        assert_eq!(gdi(&ctx, &mut memory, "Escape", &[dc, 15, 2, 0x3100, 0]), 1);
        let mf = gdi(&ctx, &mut memory, "CloseMetaFile", &[dc]);
        let size = gdi(&ctx, &mut memory, "GetMetaFileBitsEx", &[mf, 0, 0]);
        gdi(&ctx, &mut memory, "GetMetaFileBitsEx", &[mf, size, 0x8000]);
        let bits = memory.read_bytes(0x8000, size as usize).unwrap();
        let functions: Vec<u16> = records(&bits).iter().map(|(f, _)| *f).collect();
        for f in [meta::CREATEREGION, meta::PAINTREGION, meta::FILLREGION, meta::INVERTREGION, meta::FRAMEREGION, meta::CREATEPALETTE, meta::SELECTPALETTE, meta::REALIZEPALETTE, meta::ESCAPE] {
            assert!(functions.contains(&f), "{f:#x} recorded: {functions:x?}");
        }
        let target = canvas(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "PatBlt", &[target, 20, 0, 10, 10, 0x0042]);
        assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFile", &[target, mf]), 1);
        let pixel = |memory: &mut Sparse, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[target, x, y]);
        assert_eq!(pixel(&mut memory, 5, 5), 0xFF_0000, "PAINTREGION: the selected brush");
        assert_eq!(pixel(&mut memory, 15, 5), 0xFF00, "FILLREGION: its own");
        assert_eq!(pixel(&mut memory, 25, 5), 0xFF_FFFF, "INVERTREGION: black made white");
        assert_eq!(pixel(&mut memory, 0, 25), 0xFF00, "FRAMEREGION: the edge");
        assert_eq!(pixel(&mut memory, 5, 25), 0xFF_FFFF, "not the inside");
        assert_eq!(pixel(&mut memory, 35, 35), 0xFF_FFFF);
    }

    #[test]
    fn enum_metafile_and_play_metafile_record_play_each_record() {
        // EnumMetaFile without a callback in the guest cannot run here:
        // PlayMetaFileRecord with a guest handle table does each record,
        // the table's slots filled as objects are made.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let dc = canvas(&ctx, &mut memory);
        let bits = scene();
        memory.write_bytes(0x7000, &[0u8; 8]);
        for (_, rec) in records(&bits) {
            memory.write_bytes(0x6000, rec);
            assert_eq!(gdi(&ctx, &mut memory, "PlayMetaFileRecord", &[dc, 0x7000, 0x6000, 2]), 1);
        }
        let brush = memory.read_u32(0x7000).unwrap();
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectType", &[brush]), 2, "the brush in slot 0");
        assert_ne!(memory.read_u32(0x7004).unwrap(), 0, "the second pen in slot 1");
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 25, 25]), 0xFF, "the red square, unmapped");
    }
}
