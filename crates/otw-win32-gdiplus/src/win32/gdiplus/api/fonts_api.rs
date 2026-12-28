//! Fonts: families, collections, metrics and LOGFONT conversions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Fonts ────────────────────────────────────────────────────────────────

/// Design units of the faces: em, ascent, descent (Segoe UI's).
pub const EM: u16 = 2048;
pub const ASCENT: u16 = 2210;
pub const DESCENT: u16 = 514;

/// A family's design units as GDI+ gives them: em, cell ascent, cell
/// descent (the OS/2 Windows metrics) and line spacing of the font that
/// stands for it (Calibri: Carlito's), else Segoe UI's.
pub fn design_units(family: &str) -> (u16, u16, u16, u16) {
    let db = fonts::db();
    db.family_index(family)
        .and_then(|f| db.best_match(f, 400, 5, 0))
        .filter(|&i| db.faces[i].units_per_em > 0 && db.faces[i].win_ascent > 0)
        .map(|i| {
            let face = &db.faces[i];
            let spacing = text::design_metrics(&db.face_data(i)).3 as u16;
            let cell = face.win_ascent.saturating_add(face.win_descent);
            (face.units_per_em, face.win_ascent, face.win_descent, spacing.max(cell))
        })
        .unwrap_or((EM, ASCENT, DESCENT, ASCENT + DESCENT))
}

/// A font's size in pixels.
pub(super) fn pixels(size: f32, unit: u32) -> f32 {
    size * unit_pixels(unit)
}

/// The font a LOGFONTW (or LOGFONTA) describes: family, size in pixels,
/// style.
fn from_logfont(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> (String, f32, u32) {
    let height = read_dword(memory, va).unwrap_or(0) as i32;
    let weight = read_dword(memory, va + 16).unwrap_or(400);
    let flags = memory.read_bytes_at(va + 20, 3).unwrap_or_else(|| vec![0; 3]);
    let face = if wide {
        let units: Vec<u16> = memory.read_bytes_at(va + 28, 64).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes: Vec<u8> = memory.read_bytes_at(va + 28, 32).unwrap_or_default().into_iter().take_while(|&b| b != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    // A name FontSubstitutes maps to another is that font, as GDI+ finds
    // it: DEFAULT_GUI_FONT's "MS Shell Dlg" is Microsoft Sans Serif (the
    // .NET Framework's SystemFonts.DefaultFont).
    let face = if face.is_empty() { "Microsoft Sans Serif".into() } else { fonts::substitute(&face).to_string() };
    // A negative height is the em size; a positive one the cell's.
    let (em, ascent, descent, _) = design_units(&face);
    let size = match height {
        0 => 12.0,
        h if h < 0 => -h as f32,
        h => h as f32 * em as f32 / (ascent as f32 + descent as f32),
    };
    let style = u32::from(weight >= 600) | u32::from(flags[0] != 0) << 1 | u32::from(flags[1] != 0) << 2 | u32::from(flags[2] != 0) << 3;
    (face, size, style)
}

/// LOGFONTW (92 bytes) or LOGFONTA (60) of a font.
fn logfont(font: &FontObj, wide: bool) -> Vec<u8> {
    let mut bytes = vec![0u8; if wide { 92 } else { 60 }];
    bytes[0..4].copy_from_slice(&(-(pixels(font.size, font.unit).round() as i32)).to_le_bytes());
    bytes[16..20].copy_from_slice(&(if font.style & 1 != 0 { 700u32 } else { 400 }).to_le_bytes());
    bytes[20] = u8::from(font.style & 2 != 0);
    bytes[21] = u8::from(font.style & 4 != 0);
    bytes[22] = u8::from(font.style & 8 != 0);
    bytes[23] = 1; // DEFAULT_CHARSET
    if wide {
        for (index, unit) in font.family.encode_utf16().take(31).enumerate() {
            bytes[28 + index * 2..30 + index * 2].copy_from_slice(&unit.to_le_bytes());
        }
    } else {
        for (index, byte) in font.family.bytes().take(31).enumerate() {
            bytes[28 + index] = byte;
        }
    }
    bytes
}

/// The families of the installed fonts.
fn installed_families() -> Vec<String> {
    let db = fonts::db();
    // (A removed font's family has no faces and no name: #2445.)
    let mut names: Vec<String> = db.families.iter().filter(|f| !f.faces.is_empty()).map(|f| f.name.clone()).collect();
    if names.is_empty() {
        names.push("Segoe UI".into());
    }
    names
}

pub(super) fn fonts_api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.h(0);
    let new_family = |memory: &mut dyn GuestMemory, out: u64, family: String| {
        let handle = add(ctx, Object::Family(family));
        write_handle(memory, out, handle)
    };
    Some(match name {
        // (name, collection, &family): every name is drawn with OTW's own
        // faces, so every name is there.
        "GdipCreateFontFamilyFromName" => {
            let family = String::from_utf16_lossy(&read_wide(memory, a.p(0)));
            if family.is_empty() {
                return Some(INVALID_PARAMETER);
            }
            new_family(memory, a.p(2), family)
        }
        "GdipGetGenericFontFamilySansSerif" => new_family(memory, a.p(0), "Microsoft Sans Serif".into()),
        "GdipGetGenericFontFamilySerif" => new_family(memory, a.p(0), "Times New Roman".into()),
        "GdipGetGenericFontFamilyMonospace" => new_family(memory, a.p(0), "Courier New".into()),
        "GdipCloneFontFamily" => match get(ctx, h) {
            Some(Object::Family(f)) => new_family(memory, a.p(1), f),
            _ => INVALID_PARAMETER,
        },
        "GdipDeleteFontFamily" | "GdipDeleteFont" | "GdipDeleteFontCollection" | "GdipDeletePrivateFontCollection" => {
            // A private collection is deleted through a pointer to it
            // (the collection whole too, `own`, #2028).
            let h = if name == "GdipDeletePrivateFontCollection" { own(read_pointer(memory, a.p(0))) } else { h };
            status(remove(ctx, h).is_some())
        }
        "GdipGetFamilyName" => match get(ctx, h) {
            // (family, WCHAR[LF_FACESIZE], language)
            Some(Object::Family(family)) => {
                let units: Vec<u16> = family.encode_utf16().take(31).collect();
                write_text(memory, a.p(1), &units);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipIsStyleAvailable" => put_bool(memory, a.p(2), true),
        "GdipGetEmHeight" | "GdipGetCellAscent" | "GdipGetCellDescent" | "GdipGetLineSpacing" => {
            // (family, style, &UINT16)
            let family = match get(ctx, h) {
                Some(Object::Family(f)) => f,
                _ => String::new(),
            };
            let (em, ascent, descent, spacing) = design_units(&family);
            let value = match name {
                "GdipGetEmHeight" => em,
                "GdipGetCellAscent" => ascent,
                "GdipGetCellDescent" => descent,
                _ => spacing,
            };
            let _ = memory.write_bytes_at(a.p(2), &value.to_le_bytes());
            OK
        }
        "GdipNewInstalledFontCollection" | "GdipNewPrivateFontCollection" => {
            let handle = add(ctx, Object::Collection);
            write_handle(memory, a.p(0), handle)
        }
        "GdipGetFontCollectionFamilyCount" => {
            write_u32(memory, a.p(1), installed_families().len() as u32);
            OK
        }
        "GdipGetFontCollectionFamilyList" => {
            // (collection, wanted, families, &found)
            let families = installed_families();
            let count = (a.u(1) as usize).min(families.len());
            let size = u64::from(memory.ptr_size());
            for (i, family) in families.into_iter().take(count).enumerate() {
                let handle = add(ctx, Object::Family(family));
                write_pointer(memory, a.p(2) + i as u64 * size, u64::from(handle));
            }
            write_u32(memory, a.p(3), count as u32);
            OK
        }
        // (collection, file name): the file's fonts for the program.
        "GdipPrivateAddFontFile" => {
            // The path whole (#1710).
            let added = crate::win32::x64::with_whole(ctx, &[a.p(1), 0x10, 0], || gdi(ctx, memory, "GDI32.dll", "AddFontResourceExW", &[a.u(1), 0x10, 0]));
            if added == 0 {
                FILE_NOT_FOUND
            } else {
                OK
            }
        }
        // (collection, memory, length)
        "GdipPrivateAddMemoryFont" => {
            let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(4) else { return Some(OUT_OF_MEMORY) };
            // The memory whole (#1710).
            let whole = [a.p(1), u64::from(a.u(2)), 0, u64::from(scratch)];
            let handle = crate::win32::x64::with_whole(ctx, &whole, || gdi(ctx, memory, "GDI32.dll", "AddFontMemResourceEx", &[a.u(1), a.u(2), 0, scratch]));
            ctx.shared.borrow_mut().heap.free(scratch);
            if handle == 0 {
                GENERIC_ERROR
            } else {
                OK
            }
        }
        // (family, em size, style, unit, &font)
        "GdipCreateFont" => match get(ctx, h) {
            Some(Object::Family(family)) => {
                let size = a.f(1);
                if !(size > 0.0) || a.u(3) == UNIT_DISPLAY {
                    return Some(INVALID_PARAMETER);
                }
                let handle = add(ctx, Object::Font(FontObj { family, size, style: a.u(2), unit: a.u(3) }));
                write_handle(memory, a.p(4), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipCreateFontFromLogfontW" | "GdipCreateFontFromLogfontA" => {
            // (hdc, LOGFONT, &font): in world units (pixels), as GDI+ makes it.
            let (family, size, style) = from_logfont(memory, a.p(1), name.ends_with('W'));
            let handle = add(ctx, Object::Font(FontObj { family, size, style, unit: UNIT_WORLD }));
            write_handle(memory, a.p(2), handle)
        }
        "GdipCreateFontFromDC" => {
            // (hdc, &font): the DC's font, read back as a LOGFONT.
            let font_handle = gdi(ctx, memory, "GDI32.dll", "GetCurrentObject", &[a.u(0), 6]);
            let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(92) else { return Some(OUT_OF_MEMORY) };
            gdi(ctx, memory, "GDI32.dll", "GetObjectW", &[font_handle, 92, scratch]);
            let (family, size, style) = from_logfont(memory, u64::from(scratch), true);
            ctx.shared.borrow_mut().heap.free(scratch);
            let handle = add(ctx, Object::Font(FontObj { family, size, style, unit: UNIT_WORLD }));
            write_handle(memory, a.p(1), handle)
        }
        "GdipCloneFont" => match get(ctx, h) {
            Some(font @ Object::Font(_)) => {
                let handle = add(ctx, font);
                write_handle(memory, a.p(1), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetFamily" => match get(ctx, h) {
            Some(Object::Font(f)) => new_family(memory, a.p(1), f.family),
            _ => INVALID_PARAMETER,
        },
        "GdipGetFontSize" | "GdipGetFontStyle" | "GdipGetFontUnit" => match get(ctx, h) {
            Some(Object::Font(f)) => {
                match name {
                    "GdipGetFontSize" => write_f32(memory, a.p(1), f.size),
                    "GdipGetFontStyle" => write_u32(memory, a.p(1), f.style),
                    _ => write_u32(memory, a.p(1), f.unit),
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (font, graphics, &height) or (font, dpi, &height): the line
        // spacing, in the graphics' unit or at that DPI.
        "GdipGetFontHeight" | "GdipGetFontHeightGivenDPI" => match get(ctx, h) {
            Some(Object::Font(f)) => {
                let (em, _, _, spacing) = design_units(&f.family);
                let height = if name == "GdipGetFontHeightGivenDPI" {
                    pixels(f.size, f.unit) * a.f(1) / DPI * spacing as f32 / em as f32
                } else {
                    let page = graphics_of(ctx, a.h(1)).map_or(1.0, |g| g.page_factor());
                    em_world(&f, page) * spacing as f32 / em as f32
                };
                write_f32(memory, a.p(2), height);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetLogFontW" | "GdipGetLogFontA" => match get(ctx, h) {
            // (font, graphics, LOGFONT)
            Some(Object::Font(f)) => {
                let bytes = logfont(&f, name.ends_with('W'));
                let _ = memory.write_bytes_at(a.p(2), &bytes);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        _ => return None,
    })
}
