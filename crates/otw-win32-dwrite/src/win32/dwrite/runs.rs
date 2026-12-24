//! Glyph runs: analyses drawn into coverage, outlines fed to a geometry sink, the text MapCharacters reads, and colour glyph runs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::typeinfo::read_ptr;

/// A DWORD of the program's at its whole address.
pub(super) fn u32_at(memory: &mut dyn GuestMemory, at: u64) -> Option<u32> {
    memory.read_bytes_at(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A glyph run analysis: the run's glyphs drawn into coverage.
#[allow(clippy::too_many_arguments)]
pub(super) fn analyse(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    run: u64,
    pixels_per_dip: f32,
    transform: u64,
    mode: u32,
    origin: (f32, f32),
) -> Option<Object> {
    let m: [f32; 6] = if transform != 0 {
        let bytes = memory.read_bytes_at(transform, 24)?;
        std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4])))
    } else {
        IDENTITY
    };
    let rendered = render_run(ctx, memory, run, pixels_per_dip, m, origin)?;
    Some(Object::Analysis { rendered, aliased: mode == 1 })
}

/// A DWRITE_MATRIX that changes nothing.
pub(super) const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// A glyph run drawn into coverage at `origin` (DIPs), in pixels of
/// `pixels_per_dip` and then through the matrix `m`: None for a run
/// whose face is not OTW's.
pub(super) fn render_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, run: u64, pixels_per_dip: f32, m: [f32; 6], origin: (f32, f32)) -> Option<fonts::Rendered> {
    // DWRITE_GLYPH_RUN: face, em size, count, indices, advances, offsets
    // (pointers of the process's size), the run and its arrays at their
    // whole addresses (a 64-bit program's may be above 4 GiB, #1666).
    let size = u64::from(memory.ptr_size());
    let face_va = read_ptr(memory, run);
    let em = f32::from_bits(u32_at(memory, run + size)?);
    let count = u32_at(memory, run + size + 4)? as usize;
    let (indices, advances, offsets) = (read_ptr(memory, run + size + 8), read_ptr(memory, run + 2 * size + 8), read_ptr(memory, run + 3 * size + 8));
    let Some((Object::Face(face, _), set)) = object_in(ctx, face_va) else { return None };
    let db = db_of(ctx, set);
    let data = face_data(ctx, &db, face);
    let coords = coords_of(ctx, face_va as u32, &data);
    let ppd = if pixels_per_dip > 0.0 { pixels_per_dip } else { 1.0 };
    let scale = em * ppd / data.units_per_em as f32;
    let mut glyphs = Vec::with_capacity(count.min(4096));
    let mut pen = 0.0f32;
    for i in 0..count.min(4096) {
        let i = i as u64;
        let glyph = memory.read_bytes_at(indices + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
        let advance = if advances != 0 {
            f32::from_bits(u32_at(memory, advances + i * 4).unwrap_or(0))
        } else {
            data.advance_at(glyph, &coords) as f32 * em / data.units_per_em as f32
        };
        let (dx, dy) = if offsets != 0 {
            (f32::from_bits(u32_at(memory, offsets + i * 8).unwrap_or(0)), f32::from_bits(u32_at(memory, offsets + i * 8 + 4).unwrap_or(0)))
        } else {
            (0.0, 0.0)
        };
        // Position in DIPs, then pixels, then the transform.
        let (x, y) = ((origin.0 + pen + dx) * ppd, (origin.1 - dy) * ppd);
        let (tx, ty) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        glyphs.push((glyph, tx, ty));
        pen += advance;
    }
    // Font units to pixels with the transform's 2×2 part (font y is up:
    // the y components are negated in `render`).
    let s = [scale * m[0], -scale * m[1], -scale * m[2], scale * m[3]];
    Some(fonts::render_at(&data, &glyphs, s, &coords))
}

/// Hand figures to a program's ID2D1SimplifiedGeometrySink: SetFillMode,
/// then for each figure BeginFigure, runs of AddLines and AddBeziers, and
/// EndFigure (closed). The sink, its vtable and methods whole (#1666).
pub(super) fn feed_sink(ctx: &ApiContext, memory: &mut dyn GuestMemory, sink: u64, figures: &[Figure]) {
    const SET_FILL_MODE: u32 = 3;
    const BEGIN_FIGURE: u32 = 5;
    const ADD_LINES: u32 = 6;
    const ADD_BEZIERS: u32 = 7;
    const END_FIGURE: u32 = 8;
    if sink == 0 || read_ptr(memory, sink) == 0 {
        return;
    }
    let size = memory.ptr_size();
    let point = |p: (f32, f32)| p.0.to_bits() as u64 | (p.1.to_bits() as u64) << 32;
    let most = figures.iter().map(|f| f.segments.len()).max().unwrap_or(0) as u32;
    // Room for the longest run of Béziers (three points of 8 bytes each).
    let buffer = ctx.shared.borrow_mut().heap.alloc((most * 24).max(24)).unwrap_or(0);
    if buffer == 0 {
        return;
    }
    let call = |memory: &mut dyn GuestMemory, slot: u32, args: &[u64]| {
        let _ = crate::win32::clipboard::com_call_wide(memory, sink, slot, args);
    };
    call(memory, SET_FILL_MODE, &[1]); // D2D1_FILL_MODE_WINDING
    for figure in figures {
        // The start point, a D2D1_POINT_2F by value: one register for x64
        // code, two stack slots for 32-bit code.
        let (x, y) = (u64::from(figure.start.0.to_bits()), u64::from(figure.start.1.to_bits()));
        let start: &[u64] = if size == 4 { &[x, y, 0] } else { &[point(figure.start), 0] };
        call(memory, BEGIN_FIGURE, start); // FILLED
        let mut i = 0;
        while i < figure.segments.len() {
            let lines = matches!(figure.segments[i], Segment::Line(_));
            let mut bytes = Vec::new();
            let mut n = 0u64;
            while i < figure.segments.len() && matches!(figure.segments[i], Segment::Line(_)) == lines {
                match figure.segments[i] {
                    Segment::Line(p) => bytes.extend_from_slice(&point(p).to_le_bytes()),
                    Segment::Bezier(a, b, c) => {
                        for p in [a, b, c] {
                            bytes.extend_from_slice(&point(p).to_le_bytes());
                        }
                    }
                }
                n += 1;
                i += 1;
            }
            let _ = memory.write_bytes(buffer, &bytes);
            call(memory, if lines { ADD_LINES } else { ADD_BEZIERS }, &[buffer as u64, n]);
        }
        call(memory, END_FIGURE, &[1]); // D2D1_FIGURE_END_CLOSED
    }
    ctx.shared.borrow_mut().heap.free(buffer);
}

/// The size of a LOGFONTW.
pub(super) const LOGFONTW_SIZE: u32 = 92;

/// The face that best matches the LOGFONTW at `at` (its face name, else
/// Arial, else any; its weight and italic).
pub(super) fn face_for_logfont(memory: &mut dyn GuestMemory, at: u64) -> Option<usize> {
    let db = fonts::db();
    let name: Vec<u16> = memory.read_bytes_at(at + 28, 64).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    let name = String::from_utf16_lossy(&name);
    let weight = u32_at(memory, at + 16).unwrap_or(400);
    let italic = memory.read_bytes_at(at + 20, 1).and_then(|b| b.first().copied()).unwrap_or(0) != 0;
    let family = db.family_index(&name).or_else(|| db.family_index("Arial")).or(if db.families.is_empty() { None } else { Some(0) });
    family.and_then(|f| db.best_match(f, if weight == 0 { 400 } else { weight }, 5, if italic { 2 } else { 0 }))
}

/// Up to `length` code units of a program's IDWriteTextAnalysisSource
/// from `position` on: GetTextAtPosition (slot 3) as many times as it
/// takes, each giving a pointer to its text and how many units there are.
pub(super) fn analysis_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32, length: u32) -> Vec<u16> {
    const GET_TEXT_AT_POSITION: u32 = 3;
    // The source, its vtable and method whole (#1666).
    let size = u64::from(memory.ptr_size());
    let table = if source == 0 { 0 } else { read_ptr(memory, source) };
    let method = if table == 0 { 0 } else { read_ptr(memory, table + u64::from(GET_TEXT_AT_POSITION) * size) };
    if method == 0 {
        return Vec::new();
    }
    let out = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    if out == 0 {
        return Vec::new();
    }
    let length = length.min(1 << 16);
    let mut text = Vec::new();
    while (text.len() as u32) < length {
        let at = position + text.len() as u32;
        let _ = memory.write_bytes(out, &[0; 16]);
        memory.call_guest_at(method, &[source, at as u64, out as u64, out as u64 + 8]);
        let (va, count) = (read_ptr(memory, out.into()), memory.read_u32(out + 8).unwrap_or(0));
        let count = count.min(length - text.len() as u32);
        if va == 0 || count == 0 {
            break;
        }
        let units: Vec<u16> = memory.read_bytes_at(va, count as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        if units.is_empty() {
            break;
        }
        text.extend(units);
    }
    ctx.shared.borrow_mut().heap.free(out);
    text
}

/// IDWriteFontFallback::MapCharacters over `text`: how many code units
/// from its start one font draws, and that font — the base family's face
/// when it has the first character, else the first of the families linked
/// to it (`fontlink`, as GDI links them) that has; None, for the run of
/// characters no font has. No base family (or one not found) is Segoe
/// UI's.
pub(crate) fn map_characters(
    db: &FontDb,
    data: &dyn Fn(usize) -> std::sync::Arc<fonts::FaceData>,
    family: &str,
    weight: u32,
    style: u32,
    stretch: u32,
    text: &[u16],
) -> (u32, Option<usize>) {
    let (weight, stretch) = (if weight == 0 { 400 } else { weight }, if stretch == 0 { 5 } else { stretch });
    let face_of = |name: &str| db.family_index(name).and_then(|f| db.best_match(f, weight, stretch, style));
    let base = face_of(family).or_else(|| face_of("Segoe UI"));
    // The faces to try, in order, with the family each stands for.
    let mut faces: Vec<(String, usize)> = Vec::new();
    if let Some(base) = base {
        let face = &db.faces[base];
        faces.push((face.family.clone(), base));
        for name in crate::win32::fontlink::links(&face.family, face.symbol) {
            if let Some(linked) = face_of(name).filter(|&f| db.faces[f].family.eq_ignore_ascii_case(name)) {
                faces.push((name.to_string(), linked));
            }
        }
    }
    let mut loaded: Vec<Option<std::sync::Arc<fonts::FaceData>>> = vec![None; faces.len()];
    let mut pick = |code: u32| -> Option<usize> {
        (0..faces.len()).find(|&k| {
            let d = loaded[k].get_or_insert_with(|| data(faces[k].1));
            crate::win32::fontlink::covers(&faces[k].0, d, code)
        })
    };
    let points = crate::win32::fontlink::code_points(text);
    let end = |i: usize| points.get(i + 1).map_or(text.len(), |p| p.0) as u32;
    let first = points[0].1;
    let chosen = if crate::win32::fontlink::invisible(first) { Some(0) } else { pick(first) };
    let mut mapped = end(0);
    for (i, &(_, code)) in points.iter().enumerate().skip(1) {
        let this = if crate::win32::fontlink::invisible(code) && chosen.is_some() { chosen } else { pick(code) };
        // A font's run goes on while it is the first to have each
        // character (the base's characters stay the base's); no font's
        // run while no font has them.
        if this != chosen {
            break;
        }
        mapped = end(i);
    }
    (mapped, chosen.and_then(|k| faces.get(k)).map(|f| f.1))
}

/// The size of DWRITE_COLOR_GLYPH_RUN1 (DWRITE_COLOR_GLYPH_RUN and the
/// format and measuring mode after it) for pointers of `ps` bytes: 96
/// for 64-bit programs, 72 for 32-bit ones.
pub(super) fn colour_run_size(ps: u32) -> u32 {
    colour_run_base(ps) + 8
}

/// The size of DWRITE_COLOR_GLYPH_RUN: a DWRITE_GLYPH_RUN, the
/// description's pointer, the origin, a DWRITE_COLOR_F and a UINT16
/// palette index, padded to a pointer: 88 or 64.
pub(super) fn colour_run_base(ps: u32) -> u32 {
    (glyph_run_size(ps) + ps + 26).div_ceil(ps) * ps
}

/// The size of DWRITE_GLYPH_RUN: the face, a FLOAT, a count, three
/// pointers, two UINT32s: 48 or 32.
pub(super) fn glyph_run_size(ps: u32) -> u32 {
    4 * ps + 16
}

/// IDWriteFactory2::TranslateColorGlyphRun (#369): (x, y, run,
/// description, measuring mode, transform, palette, &enumerator). The
/// run's glyphs broken into colour runs (`colr::translate`), laid out in
/// one block as DWRITE_COLOR_GLYPH_RUN1s with their arrays after them,
/// for an enumerator to hand out. Glyphs go at their natural places (the
/// transform is not applied: it changes only GDI-measured ones).
pub(super) fn translate_colour_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let origin = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
    let arm64 = memory.is_arm64();
    // The run, its arrays and the out pointer whole (#1666).
    let at = |position: usize| a.get(if arm64 { position - 2 } else { position }).copied().unwrap_or(0);
    let (run, measuring, palette, out) = (at(3), at(5) as u32, at(7) as u32, at(8));
    let put_out = |memory: &mut dyn GuestMemory, value: u32| {
        if out != 0 {
            crate::win32::nt6::typeinfo::write_ptr(memory, out, u64::from(value));
        }
    };
    put_out(memory, 0);
    let ps = memory.ptr_size();
    let field = |memory: &mut dyn GuestMemory, offset: u32| u32_at(memory, run.wrapping_add(u64::from(offset))).unwrap_or(0);
    let face_va = if run == 0 { 0 } else { read_ptr(memory, run) };
    let em = f32::from_bits(field(memory, ps));
    let count = field(memory, ps + 4).min(1 << 16);
    let pointer = |memory: &mut dyn GuestMemory, offset: u32| read_ptr(memory, run.wrapping_add(u64::from(offset)));
    let (indices, advances_at, offsets_at) = (pointer(memory, ps + 8), pointer(memory, 2 * ps + 8), pointer(memory, 3 * ps + 8));
    let (sideways, bidi) = (field(memory, 4 * ps + 8), field(memory, 4 * ps + 12));
    let Some((Object::Face(face, _), set)) = object_in(ctx, face_va) else { return E_INVALIDARG };
    if run == 0 || (count > 0 && indices == 0) {
        return E_INVALIDARG;
    }
    let db = db_of(ctx, set);
    let data = face_data(ctx, &db, face);
    let (Some(colr_table), Some(cpal)) = (data.table(b"COLR"), data.table(b"CPAL")) else { return DWRITE_E_NOCOLOR };
    if !is_colour(&data) {
        return DWRITE_E_NOCOLOR;
    }
    if palette >= u32::from(colr::palettes(cpal).map_or(0, |p| p.0)) {
        return E_INVALIDARG;
    }
    let bytes = memory.read_bytes_at(indices, count as usize * 2).unwrap_or_default();
    let glyphs: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let floats = |memory: &mut dyn GuestMemory, at: u64, n: usize| -> Vec<f32> {
        memory.read_bytes_at(at, n * 4).unwrap_or_default().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    };
    let advances: Vec<f32> = if advances_at != 0 {
        floats(memory, advances_at, glyphs.len())
    } else {
        let scale = em / f32::from(data.units_per_em.max(1));
        let coords = coords_of(ctx, face_va as u32, &data);
        glyphs.iter().map(|&g| data.glyph_metrics_at(g, &coords)[if sideways != 0 { 4 } else { 1 }] as f32 * scale).collect()
    };
    let offsets: Vec<(f32, f32)> = if offsets_at != 0 { floats(memory, offsets_at, glyphs.len() * 2).chunks_exact(2).map(|c| (c[0], c[1])).collect() } else { Vec::new() };
    let Some(runs) = colr::translate(&glyphs, &advances, &offsets, bidi & 1 != 0, sideways != 0, |g| colr::layers(colr_table, g)) else {
        if trace() {
            eprintln!("[dwrite] TranslateColorGlyphRun {glyphs:?}: no colour glyphs");
        }
        return DWRITE_E_NOCOLOR;
    };
    // The runs, then each one's advances, offsets and glyphs.
    let stride = colour_run_size(ps);
    let arrays: u32 = runs.iter().map(|r| (r.glyphs.len() as u32 * 14).next_multiple_of(4)).sum();
    let size = stride * runs.len() as u32 + arrays;
    let block = ctx.shared.borrow_mut().heap.alloc(size.max(1)).unwrap_or(0);
    if block == 0 {
        return 0x8007_000E; // E_OUTOFMEMORY
    }
    let mut bytes = vec![0u8; size as usize];
    let mut array = stride * runs.len() as u32;
    let base = colour_run_base(ps);
    let outline = outline_format(&data);
    for (i, r) in runs.iter().enumerate() {
        let n = r.glyphs.len() as u32;
        let (advances, offsets, glyphs) = (array, array + 4 * n, array + 12 * n);
        let mut put = |offset: u32, value: &[u8]| {
            let at = offset as usize;
            bytes[at..at + value.len()].copy_from_slice(value);
        };
        for (j, &advance) in r.advances.iter().enumerate() {
            put(advances + 4 * j as u32, &advance.to_le_bytes());
        }
        for (j, &(x, y)) in r.offsets.iter().enumerate() {
            put(offsets + 8 * j as u32, &[x.to_le_bytes(), y.to_le_bytes()].concat());
        }
        for (j, &glyph) in r.glyphs.iter().enumerate() {
            put(glyphs + 2 * j as u32, &glyph.to_le_bytes());
        }
        array += (n * 14).next_multiple_of(4);
        let s = i as u32 * stride;
        let pointer = |value: u64| if ps == 8 { value.to_le_bytes().to_vec() } else { (value as u32).to_le_bytes().to_vec() };
        put(s, &pointer(face_va));
        put(s + ps, &em.to_le_bytes());
        put(s + ps + 4, &n.to_le_bytes());
        put(s + ps + 8, &pointer(u64::from(block + glyphs)));
        put(s + 2 * ps + 8, &pointer(u64::from(block + advances)));
        put(s + 3 * ps + 8, &pointer(u64::from(block + offsets)));
        put(s + 4 * ps + 8, &sideways.to_le_bytes());
        put(s + 4 * ps + 12, &bidi.to_le_bytes());
        // No description: it would be of the original run's text.
        let g = s + glyph_run_size(ps) + ps;
        put(g, &(origin.0 + r.origin.0).to_le_bytes());
        put(g + 4, &(origin.1 + r.origin.1).to_le_bytes());
        let colour = if r.entry == colr::FOREGROUND { None } else { colr::colour(cpal, palette as u16, r.entry) };
        let colour: Vec<u8> = colour.unwrap_or_default().iter().flat_map(|v| v.to_le_bytes()).collect();
        put(g + 8, &colour);
        put(g + 24, &r.entry.to_le_bytes());
        put(s + base, &(if r.layer { FORMAT_COLR } else { outline }).to_le_bytes());
        put(s + base + 4, &measuring.to_le_bytes());
    }
    let _ = memory.write_bytes(block, &bytes);
    if trace() {
        eprintln!("[dwrite] TranslateColorGlyphRun {} glyphs: {} colour runs", glyphs.len(), runs.len());
    }
    let enumerator = new_object(ctx, memory, set, Object::ColorRuns { block, count: runs.len() as u32, stride, current: None });
    put_out(memory, enumerator);
    S_OK
}

/// Coverage made two-level for an aliased texture (DWRITE_TEXTURE_ALIASED_1x1):
/// a pixel half covered or more is on. Outlines are not hinted, so a stem
/// thinner than a pixel can fall across two rows (or columns) and cover
/// neither's half: Segoe UI's crossbar of "T" at 9 points (Selawik's, 0.94
/// of a pixel) vanished, and Firefox's "New Tab" read "New 1ab". As a
/// rasterizer's dropout control does, the pixel of such a pair that holds
/// more of the stem (the first of two equal ones) is on.
pub(super) fn aliased_coverage(coverage: &[u8], width: usize) -> Vec<u8> {
    let height = if width == 0 { 0 } else { coverage.len() / width };
    let at = |x: usize, y: usize, dx: isize, dy: isize| -> u32 {
        let (x, y) = (x as isize + dx, y as isize + dy);
        if x < 0 || y < 0 || x >= width as isize || y >= height as isize {
            0
        } else {
            u32::from(coverage[y as usize * width + x as usize])
        }
    };
    // `v` in a line of five (above to below, or left to right): the
    // stronger of a pair neither of which is half covered, that together
    // cover three quarters of a pixel or more, with little on either side
    // (a thin stem across the line, not a run along it).
    let thin = |v: u32, other: u32, outside: [u32; 2]| other < 128 && v + other >= 192 && outside.iter().all(|&o| o < 64);
    let dropout = |[b2, b1, v, a1, a2]: [u32; 5]| (thin(v, a1, [b1, a2]) && v >= a1) || (thin(v, b1, [b2, a1]) && v > b1);
    (0..height * width)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let v = u32::from(coverage[i]);
            let column = [-2, -1, 0, 1, 2].map(|d| at(x, y, 0, d));
            let row = [-2, -1, 0, 1, 2].map(|d| at(x, y, d, 0));
            let on = v >= 128 || (v >= 64 && (dropout(column) || dropout(row)));
            if on { 255 } else { 0 }
        })
        .collect()
}
