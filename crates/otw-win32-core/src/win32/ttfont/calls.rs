//! The GDI and USER calls this module answers: its own functions
//! (`dispatch`, `font_call`) and the text functions it takes over from the
//! bitmap faces (`intercept`, `intercept_user`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use super::*;
use crate::win32::GuestMemoryAt;

// ── The API ──────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AddFontResourceA" | "AddFontResourceW" | "RemoveFontResourceA" | "RemoveFontResourceW" | "RemoveFontMemResourceEx" | "GetFontLanguageInfo" => 1,
        "GetOutlineTextMetricsA" | "GetOutlineTextMetricsW" | "GetKerningPairsA" | "GetKerningPairsW" | "GetKerningPairs" | "AddFontResourceExA"
        | "AddFontResourceExW" | "RemoveFontResourceExA" | "RemoveFontResourceExW" => 3,
        "GetCharABCWidthsFloatA" | "GetCharABCWidthsFloatW" | "GetCharWidthFloatA" | "GetCharWidthFloatW" | "AddFontMemResourceEx"
        | "GetTextExtentPointI" => 4,
        "GetFontData" | "GetCharWidthI" | "GetCharABCWidthsI" | "GetGlyphIndicesA" | "GetGlyphIndicesW" => 5,
        "GetGlyphOutlineA" | "GetGlyphOutlineW" | "GetGlyphOutline" | "GetTextExtentExPointI" => 7,
        _ => return None,
    })
}

/// `count` WORDs at `va`, a whole address (a 64-bit program's may be
/// above 4 GiB, #2064).
pub(super) fn read_u16s(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Vec<u16> {
    memory.read_bytes_at(va, count.min(1 << 16) as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// The glyphs a call names: `count` indices at `va`, or from `first` on.
pub(super) fn glyph_list(memory: &mut dyn GuestMemory, first: u32, count: u32, va: u64) -> Vec<u16> {
    if va != 0 {
        read_u16s(memory, va, count)
    } else {
        (0..count.min(1 << 16)).map(|i| (first + i) as u16).collect()
    }
}

/// A character code of an A or W function as Unicode.
pub(super) fn code_point(code: u32, wide: bool) -> u32 {
    if wide || code > 0xFF {
        code
    } else {
        unicode::ansi_to_wide(&[code as u8])[0] as u32
    }
}

/// A file name argument at its whole address (a 64-bit program's may be
/// above 4 GiB, #1710).
fn text_arg(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        crate::win32::nt6::typeinfo::wide_at(memory, va)
    } else {
        let mut bytes = Vec::new();
        while bytes.len() < 520 {
            match memory.read_bytes_at(va + bytes.len() as u64, 1) {
                Some(b) if b[0] != 0 => bytes.push(b[0]),
                _ => break,
            }
        }
        unicode::ansi_to_string(&bytes)
    }
}

/// Add a font file's faces (AddFontResourceEx).
fn add_file(ctx: &ApiContext, name: &str, flags: u32) -> u32 {
    let mut candidates = vec![name.to_string()];
    if !name.contains('\\') && !name.contains('/') && !name.contains(':') {
        candidates.push(format!("C:\\WINDOWS\\FONTS\\{name}"));
    }
    let Some(bytes) = candidates.iter().find_map(|c| crate::win32::crt::host_path_in(ctx, unicode::string_to_ansi(c).as_slice()).and_then(|p| std::fs::read(p).ok())) else {
        return 0;
    };
    let faces = parse_faces(bytes);
    let count = faces.len() as u32;
    if count > 0 {
        ctx.shared.borrow_mut().ttfont.add_file_faces(name, flags & FR_NOT_ENUM == 0, faces);
    }
    count
}

/// TrueType families for EnumFontFamilies beyond its own list: the
/// enumerable fonts the program added, and (asked for by its lower-case
/// name) any family OTW has.
pub fn more_families(ctx: &ApiContext, filter: Option<&[u8]>) -> Vec<Vec<u8>> {
    let shared = ctx.shared.borrow();
    let mut out: Vec<Vec<u8>> = Vec::new();
    for private in shared.ttfont.private.iter().filter(|p| p.enumerable) {
        for (face, _) in &private.faces {
            let name = unicode::string_to_ansi(&face.win_family);
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    let db = fonts::db();
    // The fonts a user or a setup program installed (#2445).
    for name in fonts::installed::families(db) {
        let name = unicode::string_to_ansi(&name);
        if !out.contains(&name) {
            out.push(name);
        }
    }
    if let Some(filter) = filter {
        let wanted = unicode::ansi_to_string(filter);
        let found = db
            .faces
            .iter()
            .map(|f| &f.win_family)
            // (A removed font's face has no name.)
            .find(|n| !n.is_empty() && n.eq_ignore_ascii_case(&wanted))
            .or_else(|| db.family_index(&wanted).map(|f| &db.families[f].name));
        if let Some(name) = found {
            out.push(unicode::string_to_ansi(name));
        }
    }
    out
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let wide = !name.ends_with('A');
    // The font functions' pointers whole (#1710, #2064).
    let whole = crate::win32::x64::whole_args(ctx, &args[..count]);
    let value = match name {
        "AddFontResourceA" | "AddFontResourceW" | "AddFontResourceExA" | "AddFontResourceExW" => {
            let file = text_arg(memory, whole[0], wide);
            let flags = if name.contains("Ex") { args[1] } else { 0 };
            add_file(ctx, &file, flags)
        }
        "RemoveFontResourceA" | "RemoveFontResourceW" | "RemoveFontResourceExA" | "RemoveFontResourceExW" => {
            let file = text_arg(memory, whole[0], wide);
            let mut shared = ctx.shared.borrow_mut();
            let before = shared.ttfont.private.len();
            shared.ttfont.private.retain(|p| !p.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&file)));
            shared.ttfont.changes += 1;
            u32::from(shared.ttfont.private.len() < before)
        }
        "AddFontMemResourceEx" => {
            let (va, size, installed) = (whole[0], args[1], whole[3]);
            let bytes = if va == 0 || size == 0 || size > 64 << 20 { None } else { memory.read_bytes_at(va, size as usize) };
            let faces = bytes.map(parse_faces).unwrap_or_default();
            if faces.is_empty() || installed == 0 {
                0
            } else {
                let _ = memory.write_bytes_at(installed, &(faces.len() as u32).to_le_bytes());
                let mut shared = ctx.shared.borrow_mut();
                shared.ttfont.next += 1;
                let handle = 0x7F00_0000 | shared.ttfont.next;
                // Not enumerable, as on Windows.
                shared.ttfont.private.push(Private { handle, name: None, enumerable: false, faces });
                shared.ttfont.changes += 1;
                handle
            }
        }
        "RemoveFontMemResourceEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let before = shared.ttfont.private.len();
            shared.ttfont.private.retain(|p| args[0] == 0 || p.handle != args[0]);
            shared.ttfont.changes += 1;
            u32::from(args[0] != 0 && shared.ttfont.private.len() < before)
        }
        "GetFontLanguageInfo" => match dc_font(ctx, args[0]).filter(|_| is_truetype(ctx, args[0])) {
            Some((font, attrs)) => {
                let charset = ctx.shared.borrow().gdi.font(attrs.font).charset;
                font_language_info(font.data.table(b"kern").is_some(), charset)
            }
            // A raster font: nothing (the System font on Windows: 0).
            None => 0,
        },
        _ => {
            let Some((font, attrs)) = dc_font(ctx, args[0]) else {
                return Some(ApiOutcome::new(if name.starts_with("GetGlyphOutline") || name == "GetFontData" { GDI_ERROR } else { 0 }, count));
            };
            let bitmap = (!is_truetype(ctx, args[0])).then(|| ctx.shared.borrow().gdi.dc_font(&attrs));
            match (&bitmap, name) {
                (Some(face), "GetCharWidthI" | "GetCharABCWidthsI") => bitmap_widths(ctx, memory, args, face, name == "GetCharABCWidthsI"),
                _ => font_call(memory, name, args, &whole, &font, &attrs, wide, bitmap.as_ref()),
            }
        }
    };
    Some(ApiOutcome::new(value, count))
}

/// GetFontLanguageInfo of a TrueType font, as measured on Windows 10.0.26100
/// (#829, scripts/windows-oracle/uspprobe.c): FLI_GLYPHS, GCP_USEKERNING
/// when the font has a `kern` table (Tahoma, DejaVu Sans and Liberation
/// Sans: 0x40008; Carlito, Caladea and MS Shell Dlg, which kern in GPOS or
/// not at all: 0x40000), and for a font asked for in HEBREW_CHARSET or
/// ARABIC_CHARSET the language pack's GCP_REORDER, GCP_GLYPHSHAPE,
/// GCP_LIGATE, GCP_DIACRITIC and GCP_KASHIDA too (Tahoma in
/// HEBREW_CHARSET: 0x4053A).
pub fn font_language_info(kern_table: bool, charset: u8) -> u32 {
    const FLI_GLYPHS: u32 = 0x0004_0000;
    const GCP_USEKERNING: u32 = 0x0008;
    const COMPLEX: u32 = 0x0002 | 0x0010 | 0x0020 | 0x0100 | 0x0400;
    let mut info = FLI_GLYPHS;
    if kern_table {
        info |= GCP_USEKERNING;
    }
    if matches!(charset, 177 | 178) {
        info |= COMPLEX | GCP_USEKERNING;
    }
    info
}

/// Copy `bytes` to a buffer of `size` at `va` the GetGlyphOutline way:
/// no buffer asks the size; a short one fails.
fn copy_out(memory: &mut dyn GuestMemory, va: u64, size: u32, bytes: &[u8]) -> u32 {
    if va == 0 || size == 0 {
        bytes.len() as u32
    } else if (size as usize) < bytes.len() {
        GDI_ERROR
    } else {
        let _ = memory.write_bytes_at(va, bytes);
        bytes.len() as u32
    }
}

/// `at` holds `args` whole: the pointers a 64-bit program hands over, which
/// may be above 4 GiB (#2064).
#[allow(clippy::too_many_arguments)]
fn font_call(memory: &mut dyn GuestMemory, name: &str, args: &[u32], at: &[u64], font: &Font, attrs: &DcAttrs, wide: bool, bitmap: Option<&LogFont>) -> u32 {
    match name {
        "GetFontData" => {
            let (table, offset, va, size) = (args[1], args[2] as usize, at[3], args[4]);
            let data = &font.data.data;
            let bytes: &[u8] = match table {
                // (`ttcf` of a CFF font that is no collection fails, `cff`.)
                0x6663_7474 if font.data.is_cff() && !data.starts_with(b"ttcf") => return GDI_ERROR,
                0 | 0x6663_7474 => data,
                tag => match font.data.table(&tag.to_le_bytes()) {
                    Some(t) => t,
                    None => return GDI_ERROR,
                },
            };
            if offset > bytes.len() {
                return GDI_ERROR;
            }
            let rest = &bytes[offset..];
            if va == 0 || size == 0 {
                return rest.len() as u32;
            }
            let n = rest.len().min(size as usize);
            let _ = memory.write_bytes_at(va, &rest[..n]);
            n as u32
        }
        "GetGlyphOutlineA" | "GetGlyphOutlineW" | "GetGlyphOutline" => {
            let (code, format, gm_va, size, va, mat_va) = (args[1], args[2], at[3], args[4], at[5], at[6]);
            if mat_va == 0 || gm_va == 0 {
                return GDI_ERROR;
            }
            let Some(mat) = memory.read_bytes_at(mat_va, 16) else { return GDI_ERROR };
            let fixed = |i: usize| i32::from_le_bytes([mat[i * 4], mat[i * 4 + 1], mat[i * 4 + 2], mat[i * 4 + 3]]) as f32 / 65536.0;
            let mat2 = [fixed(0), fixed(1), fixed(2), fixed(3)];
            // (A font made on a scaled DC's device has the world
            // transform's scale in its size already, and one that only
            // scales or flips is made there: its flips mirror the glyph
            // after the MAT2, `device_flip`.)
            let flip = device_flip(attrs);
            let flips = flip.0 || flip.1;
            let identity = mat2 == [1.0, 0.0, 0.0, 1.0];
            let extra = match world_up(attrs) {
                _ if font.turn != Turn::Upright => mul(mat2, font.turned_extra(attrs)),
                Some(world) if !font.scaled() && !flips && (world[1] != 0.0 || world[2] != 0.0) => mul(mat2, world),
                _ if flips && !identity => mul(mat2, [if flip.0 { -1.0 } else { 1.0 }, 0.0, 0.0, if flip.1 { -1.0 } else { 1.0 }]),
                _ => mat2,
            };
            let glyph = if format & GGO_GLYPH_INDEX != 0 { code as u16 } else { font.glyph(code_point(code, wide)) };
            let kind = format & !(GGO_GLYPH_INDEX | GGO_UNHINTED);
            // GGO_BITMAP's box is the black-and-white bitmap's and the
            // outline (GGO_NATIVE, GGO_BEZIER) the one fitted for it; a
            // grey bitmap's box is its own; GGO_METRICS' the font's.
            let parts = match kind {
                GGO_BITMAP | GGO_NATIVE | GGO_BEZIER => 1,
                GGO_GRAY2_BITMAP => 2,
                GGO_GRAY4_BITMAP => 4,
                GGO_GRAY8_BITMAP => 8,
                _ if font.data.is_cff() => 1,
                _ => font.parts(),
            };
            let metrics = font.glyph_metrics_as(glyph, Some(extra), true, parts, format & GGO_UNHINTED == 0);
            // (The upright glyph's box and pixels mirrored: 'W' of DejaVu
            // Sans at -16 under a world transform of (2, -1) is (2, 1)'s
            // 30 by 12 from (1, 12) mirrored to (1, 0); under (-2, 1) from
            // (-31, 12), advancing -32; hfont1254.c, #1354.)
            let metrics = if flips && identity { metrics.mirrored(flip.0, flip.1) } else { metrics };
            // A CFF glyph's own lines and curves (`cff`).
            let own = if matches!(kind, GGO_NATIVE | GGO_BEZIER) { font.cff_native(glyph, Some(extra), if identity { flip } else { (false, false) }, kind == GGO_BEZIER) } else { None };
            let metrics = if own.is_some() { font.cff_outline_box(metrics) } else { metrics };
            let result = match kind {
                GGO_METRICS => 1,
                // The size first, without drawing: the program's MAT2 and
                // lfWidth scale the black box to any size (#350). A box
                // past a surface's pixels is GDI_ERROR.
                GGO_BITMAP | GGO_GRAY2_BITMAP..=GGO_GRAY8_BITMAP => {
                    let need = metrics.bitmap_size(kind);
                    let (w, h) = metrics.black;
                    if !crate::win32::gfx::surface_fits(w.min(i32::MAX as u32) as i32, h.min(i32::MAX as u32) as i32) || need > u32::MAX as usize {
                        GDI_ERROR
                    } else if va == 0 || size == 0 {
                        need as u32
                    } else if (size as usize) < need {
                        GDI_ERROR
                    } else {
                        copy_out(memory, va, size, &metrics.bitmap(kind))
                    }
                }
                GGO_NATIVE | GGO_BEZIER => copy_out(memory, va, size, &own.unwrap_or_else(|| metrics.native(kind == GGO_BEZIER))),
                _ => return GDI_ERROR,
            };
            if result != GDI_ERROR {
                let _ = memory.write_bytes_at(gm_va, &metrics.bytes());
            }
            result
        }
        "GetCharWidthI" => {
            let glyphs = glyph_list(memory, args[1], args[2], at[3]);
            let out: Vec<u8> = glyphs.iter().flat_map(|&g| font.advance(g).to_le_bytes()).collect();
            u32::from(at[4] != 0 && memory.write_bytes_at(at[4], &out).is_some())
        }
        "GetCharABCWidthsI" => {
            let glyphs = glyph_list(memory, args[1], args[2], at[3]);
            let mut out = Vec::with_capacity(glyphs.len() * 12);
            for &g in &glyphs {
                let (a, b, c) = font.abc(g);
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
            u32::from(at[4] != 0 && memory.write_bytes_at(at[4], &out).is_some())
        }
        "GetCharABCWidthsFloatA" | "GetCharABCWidthsFloatW" | "GetCharWidthFloatA" | "GetCharWidthFloatW" => {
            let (first, last, va) = (args[1], args[2], at[3]);
            if last < first || va == 0 || last - first > 0xFFFF {
                return 0;
            }
            let mut out = Vec::new();
            for code in first..=last {
                let glyph = font.glyph(code_point(code, wide));
                if name.starts_with("GetCharWidth") {
                    // A TrueType font's widths come back in sixteenths:
                    // Lucida Console -16's 'A', 10 pixels wide, is 0.625
                    // (`gdi2210.c`, #2210); mintty sets its cells' width
                    // to sixteen times it.
                    out.extend_from_slice(&(font.advance(glyph) as f32 / 16.0).to_le_bytes());
                } else {
                    let (a, b, c) = font.abc(glyph);
                    for v in [a as f32, b as f32, c as f32] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            u32::from(memory.write_bytes_at(va, &out).is_some())
        }
        "GetOutlineTextMetricsA" | "GetOutlineTextMetricsW" => {
            let bytes = font.outline_text_metrics(wide, memory.ptr_size() == 8);
            let (size, va) = (args[1], at[2]);
            if va == 0 {
                bytes.len() as u32
            } else {
                let n = bytes.len().min(size as usize);
                let _ = memory.write_bytes_at(va, &bytes[..n]);
                n as u32
            }
        }
        "GetKerningPairsA" | "GetKerningPairsW" | "GetKerningPairs" => {
            let pairs = font.kerning_pairs(wide);
            let (wanted, va) = (args[1], at[2]);
            if va == 0 || wanted == 0 {
                return pairs.len() as u32;
            }
            let n = pairs.len().min(wanted as usize);
            let mut out = Vec::with_capacity(n * 8);
            for &(a, b, amount) in &pairs[..n] {
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&amount.to_le_bytes());
            }
            let _ = memory.write_bytes_at(va, &out);
            n as u32
        }
        "GetGlyphIndicesA" | "GetGlyphIndicesW" => {
            let (text, count, out_va, flags) = (at[1], args[2].min(1 << 16), at[3], args[4]);
            let codes: Vec<u32> = if wide {
                read_u16s(memory, text, count).into_iter().map(u32::from).collect()
            } else {
                unicode::ansi_to_wide(&memory.read_bytes_at(text, count as usize).unwrap_or_default()).into_iter().map(u32::from).collect()
            };
            // A bitmap face's glyphs are its bytes (Windows, #852, run
            // 50334625634, System font: "abc" 97 98 99, and with
            // GGI_MARK_NONEXISTING_GLYPHS "a zhe b" 97 65535 98).
            let out: Vec<u8> = codes
                .iter()
                .flat_map(|&c| {
                    let g = match bitmap {
                        Some(face) => bitmap_glyph_index(face, c, flags & 1 != 0),
                        None => font.glyph(c),
                    };
                    // GGI_MARK_NONEXISTING_GLYPHS.
                    (if g == 0 && flags & 1 != 0 { 0xFFFF } else { g }).to_le_bytes()
                })
                .collect();
            if out_va == 0 || memory.write_bytes_at(out_va, &out).is_none() {
                GDI_ERROR
            } else {
                codes.len() as u32
            }
        }
        "GetTextExtentPointI" | "GetTextExtentExPointI" => {
            let (glyph_va, n) = (at[1], args[2]);
            let glyphs = read_u16s(memory, glyph_va, n);
            let tm = font.text_metrics();
            let mut width = 0;
            let mut extents = Vec::new();
            let (max, fit_va, dx_va, size_va) = if name == "GetTextExtentPointI" { (i32::MAX, 0, 0, at[3]) } else { (args[3] as i32, at[4], at[5], at[6]) };
            let mut fit = 0u32;
            let pixels: Vec<i32> = glyphs.iter().map(|&g| font.device_sixteenths(g)).collect();
            for advance in font.logical_advances(&pixels) {
                width += advance;
                extents.push(width);
                if width <= max || fit_va == 0 {
                    fit += 1;
                }
            }
            if fit_va != 0 {
                let _ = memory.write_u32_at(fit_va, fit);
            }
            if dx_va != 0 {
                let out: Vec<u8> = extents.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(dx_va, &out);
            }
            if size_va == 0 {
                return 0;
            }
            let _ = memory.write_u32_at(size_va, width as u32);
            let _ = memory.write_u32_at(size_va + 4, if glyphs.is_empty() { 0 } else { tm.height } as u32);
            1
        }
        _ => 0,
    }
}

/// Text in a font naming a TrueType family (`truetype_dc`) — TextOut,
/// ExtTextOut, the text extents, GetTextMetrics, GetCharWidth(32) and
/// GetCharABCWidths, A and W — goes here, so that what is measured is
/// what is drawn; so do text by glyph index, and wide text GDI's bitmap
/// faces cannot draw (`beyond_bitmap`) in any font. The rest stays with
/// the bitmap faces.
pub fn intercept(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let wide = name.ends_with('W');
    // The text, advances, RECTs and outs whole: a 64-bit program's may be
    // above 4 GiB (#2028, #2064).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        "ExtTextOutW" | "ExtTextOutA" if args.len() >= 8 => {
            let glyphs = args[3] & ETO_GLYPH_INDEX != 0;
            // A bitmap face's glyphs are bytes, drawn as their characters
            // (`gdi::mixed::bitmap_drawn_char`; on Windows ScriptTextOut's
            // pixels in every face, #1442), unshaped.
            if glyphs && !is_truetype(ctx, args[0]) {
                if let Some(face) = gdi::mixed::raster_on_dc(ctx, args[0]) {
                    let units: Vec<u16> = read_u16s(memory, arg(5), args[6].min(8192)).into_iter().map(|g| gdi::mixed::bitmap_drawn_char(&face.font, g)).collect();
                    let pdy = args[3] & ETO_PDY != 0;
                    let dx = (arg(7) != 0).then(|| i32s(memory, arg(7), units.len() * if pdy { 2 } else { 1 }));
                    let rect = gdi::read_rect_at(memory, arg(4));
                    let options = (args[3] & !ETO_GLYPH_INDEX) | lpk::ETO_IGNORELANGUAGE;
                    return Some(ApiOutcome::new(gdi::mixed::gdi_text_out(ctx, memory, args[0], args[1] as i32, args[2] as i32, options, rect, &units, dx.as_deref()), 8));
                }
            }
            if !glyphs && !is_truetype(ctx, args[0]) {
                let units = read_u16s(memory, arg(5), args[6].min(8192));
                let rtl = args[3] & (lpk::ETO_IGNORELANGUAGE | ETO_PDY) == 0 && dc_reads_rtl(ctx, args[0], args[3] & lpk::ETO_RTLREADING != 0, &units);
                if !wide || !bitmap_goes_wide(&units, rtl) {
                    return None;
                }
                // The bitmap face, and TrueType for what it lacks.
                // ETO_PDY's pairs: the x of each, and how far up the pen
                // moves after it (`mixed::laid_with_dx`).
                let pdy = args[3] & ETO_PDY != 0;
                let dx = (arg(7) != 0).then(|| i32s(memory, arg(7), units.len() * if pdy { 2 } else { 1 }));
                let rect = gdi::read_rect_at(memory, arg(4));
                return Some(ApiOutcome::new(gdi::mixed::gdi_text_out(ctx, memory, args[0], args[1] as i32, args[2] as i32, args[3], rect, &units, dx.as_deref()), 8));
            }
            dc_font(ctx, args[0])?;
            let whole: Vec<u64> = (0..8).map(arg).collect();
            let value = if wide || glyphs { text_out_glyphs(ctx, memory, &whole) } else { text_out_ansi(ctx, memory, &whole) };
            Some(ApiOutcome::new(value, 8))
        }
        "TextOutW" | "TextOutA" if args.len() >= 5 => {
            if !is_truetype(ctx, args[0]) {
                let units = read_u16s(memory, arg(3), args[4].min(8192));
                if !wide || !bitmap_goes_wide(&units, dc_reads_rtl(ctx, args[0], false, &units)) {
                    return None;
                }
                return Some(ApiOutcome::new(gdi::mixed::gdi_text_out(ctx, memory, args[0], args[1] as i32, args[2] as i32, 0, None, &units, None), 5));
            }
            dc_font(ctx, args[0])?;
            let ext = [arg(0), arg(1), arg(2), 0, 0, arg(3), arg(4), 0];
            let value = if wide { text_out_glyphs(ctx, memory, &ext) } else { text_out_ansi(ctx, memory, &ext) };
            Some(ApiOutcome::new(value, 5))
        }
        // (dc, text, length, &size)
        "GetTextExtentPoint32W" | "GetTextExtentPointW" | "GetTextExtentPoint32A" | "GetTextExtentPointA" if args.len() >= 4 => {
            let units = text_units(memory, arg(1), args[2], wide);
            // (SetTextCharacterExtra's extra as these measure it:
            // `extent_advances`, #1502.)
            let measured = if is_truetype(ctx, args[0]) { extent_advances(ctx, args[0], &units) } else { gdi_wide_advances(ctx, args[0], &units, wide) };
            let (advances, height) = measured.map(|(a, h)| (a, if units.is_empty() { 0 } else { h }))?;
            // (GetTextExtentPoint counts a raster font's tmOverhang once,
            // ...32 not: hfont1255.c round ita1476, #1476.)
            let overhang = if name.contains("32") || units.is_empty() { 0 } else { gdi::dc_overhang(ctx, args[0]) };
            let width: i32 = advances.iter().sum::<i32>() + overhang;
            let size = arg(3);
            let ok = size != 0 && memory.write_u32_at(size, width as u32).is_some() && memory.write_u32_at(size + 4, height as u32).is_some();
            Some(ApiOutcome::new(u32::from(ok), 4))
        }
        // (dc, text, length, max width, &fit, extents, &size)
        "GetTextExtentExPointW" | "GetTextExtentExPointA" if args.len() >= 7 => {
            let units = text_units(memory, arg(1), args[2], wide);
            let (advances, height) = gdi_wide_advances(ctx, args[0], &units, wide).map(|(a, h)| (a, if units.is_empty() { 0 } else { h }))?;
            let mut extents = Vec::with_capacity(advances.len());
            let mut width = 0;
            for a in &advances {
                width += a;
                extents.push(width);
            }
            // With lpnFit the extents are written for the characters
            // that fit alone (Windows, #829, run 50315332375: with
            // nMaxExtent 0 it fits none and leaves alpDx as it was).
            let mut written = extents.len();
            if arg(4) != 0 {
                let fit = extents.iter().take_while(|&&e| e <= args[3] as i32).count();
                let _ = memory.write_u32_at(arg(4), fit as u32);
                written = fit;
            }
            if arg(5) != 0 {
                let bytes: Vec<u8> = extents[..written].iter().flat_map(|e| e.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(arg(5), &bytes);
            }
            if arg(6) != 0 {
                let _ = memory.write_u32_at(arg(6), width as u32);
                let _ = memory.write_u32_at(arg(6) + 4, height as u32);
            }
            Some(ApiOutcome::new(1, 7))
        }
        // (dc, &textmetric): OUTLINETEXTMETRIC's otmTextMetrics.
        "GetTextMetricsW" | "GetTextMetricsA" if args.len() >= 2 => {
            let (font, _) = truetype_dc(ctx, args[0])?;
            let tm = font.text_metrics();
            let bytes = if wide { tm.bytes_w() } else { tm.bytes_a() };
            Some(ApiOutcome::new(u32::from(arg(1) != 0 && memory.write_bytes_at(arg(1), &bytes).is_some()), 2))
        }
        // (dc, first, last, widths): each character's advance as text by
        // character draws it.
        "GetCharWidthW" | "GetCharWidthA" | "GetCharWidth32W" | "GetCharWidth32A" if args.len() >= 4 => {
            if wide && !is_truetype(ctx, args[0]) {
                return bitmap_char_widths(ctx, memory, args);
            }
            let (font, attrs) = truetype_dc(ctx, args[0])?;
            let (first, last, va) = (args[1], args[2], arg(3));
            if last < first || va == 0 || last - first > 0xFFFF {
                return Some(ApiOutcome::new(0, 4));
            }
            let (linked, glyph_of) = char_range(ctx, &font, &attrs, first, last, wide);
            let out: Vec<u8> = glyph_of
                .iter()
                .flat_map(|&k| {
                    let g = linked.glyphs[k];
                    (if g.visible { linked.fonts[g.font].advance(g.glyph) } else { 0 }).to_le_bytes()
                })
                .collect();
            Some(ApiOutcome::new(u32::from(memory.write_bytes_at(va, &out).is_some()), 4))
        }
        // (dc, first, last, ABC*)
        "GetCharABCWidthsW" | "GetCharABCWidthsA" if args.len() >= 4 => {
            let (font, attrs) = truetype_dc(ctx, args[0])?;
            let (first, last, va) = (args[1], args[2], arg(3));
            if last < first || va == 0 || last - first > 0xFFFF {
                return Some(ApiOutcome::new(0, 4));
            }
            let (linked, glyph_of) = char_range(ctx, &font, &attrs, first, last, wide);
            let mut out = Vec::with_capacity(glyph_of.len() * 12);
            for &k in &glyph_of {
                let g = linked.glyphs[k];
                let (a, b, c) = linked.fonts[g.font].abc(g.glyph);
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
            Some(ApiOutcome::new(u32::from(memory.write_bytes_at(va, &out).is_some()), 4))
        }
        _ => None,
    }
}

/// GetCharWidthW and GetCharWidth32W (dc, first, last, widths) in a
/// bitmap face: a character the face has its byte's advance; in one of
/// Windows' raster fonts any other the default character's
/// (`gdi::mixed::DEFAULT_BYTE`), whether a line would link it or not
/// (Windows, raster1290.c and hfont1270.c, #1290: in MS Sans Serif's
/// cell of 16 Greek, Cyrillic, CJK, U+2605 and U+FFFD are all 4; U+2022
/// is its byte 0x95's); in a stand-in for a TrueType font (MS Shell Dlg)
/// the advance TextOutW draws it at, from the fonts linked to the face
/// (a byte the face draws as its default character too, `face_byte`).
fn bitmap_char_widths(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<ApiOutcome> {
    let face = {
        let shared = ctx.shared.borrow();
        let attrs = shared.gdi.dcs.get(&args[0])?.attrs.clone();
        shared.gdi.dc_raster(&attrs)
    };
    // (The widths' out whole, #2064.)
    let (first, last, va) = (args[1], args[2], crate::win32::x64::whole_arg(ctx, args, 3));
    if last < first || va == 0 || last - first > 0xFFFF {
        return Some(ApiOutcome::new(0, 4));
    }
    // (A stand-in's characters past the face laid out at once, unshaped:
    // each one's advance where it starts.)
    let mut linked = Vec::new();
    let mut units = Vec::new();
    if !face.font.raster() {
        for code in (first..=last).filter(|&c| gdi::mixed::face_byte(face.face, &face.font, c).is_none()) {
            linked.push((code, units.len()));
            match char::from_u32(code) {
                Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
                None => units.push(code as u16),
            }
        }
    }
    let advances = if units.is_empty() { Vec::new() } else { gdi::mixed::layout_on_dc_as(ctx, args[0], &units, false).map(|(m, _)| m.unit_advances()).unwrap_or_default() };
    let width = |code: u32| match gdi::mixed::face_byte(face.face, &face.font, code) {
        Some(byte) => face.advance(byte),
        None => match linked.binary_search_by_key(&code, |&(c, _)| c) {
            Ok(k) => advances.get(linked[k].1).copied().unwrap_or(0),
            Err(_) => face.default_advance(),
        },
    };
    let out: Vec<u8> = (first..=last).flat_map(|code| width(code).to_le_bytes()).collect();
    Some(ApiOutcome::new(u32::from(memory.write_bytes_at(va, &out).is_some()), 4))
}

/// USER's text functions in a font naming a TrueType family: DrawTextW
/// and DrawTextExW by character (not through the code page, so linked
/// fonts draw what the face lacks).
pub fn intercept_user(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    match name {
        // (dc, text, length, rect, format[, params])
        "DrawTextW" | "DrawTextExW" if args.len() >= 5 => {
            if crate::win32::emfdc::is_recording(ctx, args[0]) {
                return None;
            }
            // (The text and RECT whole: a 64-bit program's may be above
            // 4 GiB, #2063.)
            let (text, rect) = (crate::win32::x64::whole_arg(ctx, args, 1), crate::win32::x64::whole_arg(ctx, args, 3));
            let length = args[2] as i32;
            let units = if length < 0 {
                unicode::read_wstr_at(memory, text)
            } else {
                let bytes = memory.read_bytes_at(text, (length as u32).min(1 << 16) as usize * 2).unwrap_or_default();
                bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            };
            // A bitmap face draws its own text through the code page (but
            // a string DT_MODIFYSTRING writes back to is the caller's
            // UTF-16 one, #1496).
            let modifies = args[4] & gdi::ellipsis::DT_MODIFYSTRING != 0 && gdi::ellipsis::Ellipsis::of(args[4]).is_some();
            if !modifies && !is_truetype(ctx, args[0]) && !units.is_empty() && !bitmap_goes_wide(&units, dc_reads_rtl_draw_text(ctx, args[0], args[4], &units)) {
                return None;
            }
            let height = if text == 0 && length == 0 {
                0
            } else {
                let (height, modified) = gdi::draw_text_modify(ctx, memory, args[0], &units, rect, args[4]);
                for (place, cut) in modified {
                    let bytes: Vec<u8> = cut.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
                    memory.write_bytes_at(text.wrapping_add(2 * place as u64), &bytes);
                }
                height
            };
            Some(ApiOutcome::new(height as u32, if name == "DrawTextExW" { 6 } else { 5 }))
        }
        // TabbedTextOutW(dc, x, y, text, length, tab count, tabs, origin),
        // GetTabbedTextExtentW(dc, text, length, tab count, tabs): each
        // piece between tabs drawn and measured in the DC's TrueType font
        // and the fonts linked to it, or its bitmap face with TrueType for
        // what it lacks, not through the code page (#719). A TrueType
        // font's piece is DrawTextW's line, kerned and with the font's
        // ligatures, not TextOutW's (#866, LABELS guest, run 50367668728:
        // "AVATAR To office" in DejaVu Sans 16 inks 127 pixels and both
        // functions return 128, DT_CALCRECT's width, where TextOutW inks
        // 135 and GetTextExtentPoint32W gives 136).
        "TabbedTextOutW" | "GetTabbedTextExtentW" if args.len() >= if name == "TabbedTextOutW" { 8 } else { 5 } => {
            let out = name == "TabbedTextOutW";
            let hdc = args[0];
            // A metafile DC records its runs through the A function.
            if crate::win32::emfdc::is_recording(ctx, hdc) {
                return None;
            }
            // (The text and tab stops whole, #2064.)
            let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
            let (text_va, length, count, tabs_va) = if out { (arg(3), args[4], args[5], arg(6)) } else { (arg(1), args[2], args[3], arg(4)) };
            let units = read_u16s(memory, text_va, (length as i32).clamp(0, 8192) as u32);
            let tabs = crate::win32::user::tab_stops(memory, count, tabs_va);
            let at = out.then(|| (args[1] as i32, args[2] as i32));
            Some(ApiOutcome::new(if !out && text_va == 0 { 0 } else { tabbed_text(ctx, memory, hdc, &units, &tabs, at) }, if out { 8 } else { 5 }))
        }
        _ => None,
    }
}
