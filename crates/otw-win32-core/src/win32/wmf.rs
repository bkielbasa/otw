//! Windows metafiles ([MS-WMF]): `SetMetaFileBitsEx` keeps a metafile's
//! bytes, `GetMetaFileBitsEx` gives them back, and `PlayMetaFile` makes
//! each record's GDI call again on a DC.
//!
//! OLE pictures load placeable metafiles (an "Aldus" header, then the
//! metafile) and render them by setting the DC's mapping to the picture's
//! rectangle and playing the metafile, whose own SetWindowOrg/Ext records
//! say where its drawing is (#625). As on Windows (and Wine, the reference
//! here), playing writes the records straight into the DC: its window and
//! viewport, its colours and modes stay as the metafile left them, only
//! the objects the metafile made are deleted at the end and the DC's own
//! pen, brush, font and palette selected back.
//!
//! A record is {size in 16-bit words (u32), function (u16), parameters}.
//! Points are 16-bit, given y first; rectangles bottom, right, top, left.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{gdi::GdiObject, ApiContext, ApiOutcome, GuestMemory};

/// Record functions (META_*).
pub mod meta {
    pub const EOF: u16 = 0x0000;
    pub const SAVEDC: u16 = 0x001E;
    pub const CREATEPALETTE: u16 = 0x00F7;
    pub const SETBKMODE: u16 = 0x0102;
    pub const SETMAPMODE: u16 = 0x0103;
    pub const SETROP2: u16 = 0x0104;
    pub const SETPOLYFILLMODE: u16 = 0x0106;
    pub const SETSTRETCHBLTMODE: u16 = 0x0107;
    pub const SETTEXTCHAREXTRA: u16 = 0x0108;
    pub const RESTOREDC: u16 = 0x0127;
    pub const SELECTCLIPREGION: u16 = 0x012C;
    pub const SELECTOBJECT: u16 = 0x012D;
    pub const SETTEXTALIGN: u16 = 0x012E;
    pub const DIBCREATEPATTERNBRUSH: u16 = 0x0142;
    pub const DELETEOBJECT: u16 = 0x01F0;
    pub const CREATEPATTERNBRUSH: u16 = 0x01F9;
    pub const SETBKCOLOR: u16 = 0x0201;
    pub const SETTEXTCOLOR: u16 = 0x0209;
    pub const SETWINDOWORG: u16 = 0x020B;
    pub const SETWINDOWEXT: u16 = 0x020C;
    pub const SETVIEWPORTORG: u16 = 0x020D;
    pub const SETVIEWPORTEXT: u16 = 0x020E;
    pub const OFFSETWINDOWORG: u16 = 0x020F;
    pub const OFFSETVIEWPORTORG: u16 = 0x0211;
    pub const LINETO: u16 = 0x0213;
    pub const MOVETO: u16 = 0x0214;
    pub const OFFSETCLIPRGN: u16 = 0x0220;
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
    pub const RECTANGLE: u16 = 0x041B;
    pub const SETPIXEL: u16 = 0x041F;
    pub const TEXTOUT: u16 = 0x0521;
    pub const POLYPOLYGON: u16 = 0x0538;
    pub const ROUNDRECT: u16 = 0x061C;
    pub const PATBLT: u16 = 0x061D;
    pub const CREATEREGION: u16 = 0x06FF;
    pub const ARC: u16 = 0x0817;
    pub const PIE: u16 = 0x081A;
    pub const CHORD: u16 = 0x0830;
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

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DeleteMetaFile" => 1,
        "SetMetaFileBitsEx" | "PlayMetaFile" | "CopyMetaFileA" | "CopyMetaFileW" => 2,
        "GetMetaFileBitsEx" => 3,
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

/// A new metafile handle for a metafile's bytes (as SetMetaFileBitsEx
/// takes them); None if they are not one.
pub fn from_bits(ctx: &ApiContext, bits: &[u8]) -> Option<u32> {
    if !is_metafile(bits) {
        return None;
    }
    Some(ctx.shared.borrow_mut().gdi.insert(GdiObject::MetaFile(bits.to_vec())))
}

fn bits_of(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    match ctx.shared.borrow().gdi.objects.get(&handle) {
        Some(GdiObject::MetaFile(bits)) => Some(bits.clone()),
        _ => None,
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |v: u32| Some(ApiOutcome::new(v, count));
    match name {
        // (size in bytes, bits)
        "SetMetaFileBitsEx" => {
            if args[0] & 1 != 0 || (args[0] as usize) < HEADER || args[0] > 64 << 20 {
                return ok(0);
            }
            let bits = memory.read_bytes(args[1], args[0] as usize).unwrap_or_default();
            ok(from_bits(ctx, &bits).unwrap_or(0))
        }
        // (metafile, size of the buffer, buffer): the bytes copied, or
        // needed when there is no buffer.
        "GetMetaFileBitsEx" => {
            let Some(bits) = bits_of(ctx, args[0]) else { return ok(0) };
            if args[2] == 0 {
                return ok(bits.len() as u32);
            }
            let n = bits.len().min(args[1] as usize);
            let _ = memory.write_bytes(args[2], &bits[..n]);
            ok(n as u32)
        }
        // (metafile, file name): a copy in memory (none to a file).
        "CopyMetaFileA" | "CopyMetaFileW" => {
            let Some(bits) = bits_of(ctx, args[0]) else { return ok(0) };
            if args[1] != 0 {
                return ok(0);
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

/// Play the metafile `bits` on `hdc`: every record's call made, then the
/// objects it made deleted and the DC's own selected back.
pub fn play(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, bits: &[u8]) -> bool {
    if !is_metafile(bits) {
        return false;
    }
    let objects = usize::from(u16_at(bits, 12));
    let mut table: Vec<Option<u32>> = vec![None; objects];
    // OBJ_PEN, OBJ_BRUSH, OBJ_FONT, OBJ_PAL.
    let kept: Vec<u32> = [1, 2, 6, 5].iter().map(|&kind| gdi(ctx, memory, "GetCurrentObject", &[hdc, kind])).collect();
    let mut at = usize::from(u16_at(bits, 2)) * 2;
    while at + 6 <= bits.len() {
        let size = u32_at(bits, at) as usize * 2;
        let function = u16_at(bits, at + 4);
        if function == meta::EOF || size < 6 || at + size > bits.len() {
            break;
        }
        record(ctx, memory, hdc, &mut table, function, &bits[at + 6..at + size]);
        at += size;
    }
    for (n, &object) in kept.iter().enumerate().filter(|&(_, &object)| object != 0) {
        if n == 3 {
            gdi(ctx, memory, "SelectPalette", &[hdc, object, 0]);
        } else {
            gdi(ctx, memory, "SelectObject", &[hdc, object]);
        }
    }
    for handle in table.into_iter().flatten() {
        if handle != 0 {
            gdi(ctx, memory, "DeleteObject", &[handle]);
        }
    }
    true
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
        meta::SELECTOBJECT | meta::DELETEOBJECT | meta::SELECTPALETTE | meta::SELECTCLIPREGION => {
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
        // A region: its bounding box (at word 7) as a rectangle.
        meta::CREATEREGION => {
            let region = call(memory, "CreateRectRgn", &[u(p.i(7)), u(p.i(8)), u(p.i(9)), u(p.i(10))]);
            add(table, region);
        }
        // Old-style pattern brushes and palettes: a slot without an
        // object.
        meta::CREATEPATTERNBRUSH | meta::CREATEPALETTE => add(table, 0),
        // (rop, ySrc, xSrc, height, width, yDst, xDst, DIB); without the
        // DIB a reserved word after xSrc, and a pattern blit.
        meta::DIBBITBLT => {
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
        meta::DIBSTRETCHBLT => {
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
        // Escapes, palettes' entries, regions painted: nothing to draw.
        _ => {}
    }
    scratch.free(ctx);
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
}
