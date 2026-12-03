//! GDI+ (gdiplus.dll), the flat API: as much as WinForms and
//! System.Drawing need to start and draw simple windows. Fonts (made from
//! a family name or a LOGFONT, with their sizes and metrics), graphics on
//! a device context, solid brushes and pens; drawing goes through GDI.
//!
//! Objects are opaque handles here (programs never look inside a GpFont).
//! A family's metrics are those of the font standing for it (Calibri's
//! are Carlito's: `fonts::ALIASES`), Segoe UI's design units when there is
//! none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

/// GpStatus values.
const OK: u64 = 0;
const INVALID_PARAMETER: u64 = 2;
const NOT_IMPLEMENTED: u64 = 6;

/// GraphicsUnit: world (pixels for fonts), display, pixel, point, inch,
/// document, millimetre.
const UNIT_WORLD: u32 = 0;
const UNIT_POINT: u32 = 3;
const UNIT_INCH: u32 = 4;
const UNIT_DOCUMENT: u32 = 5;
const UNIT_MILLIMETER: u32 = 6;

/// Design units of the faces: em, ascent, descent (Segoe UI's).
const EM: u16 = 2048;
const ASCENT: u16 = 2210;
const DESCENT: u16 = 514;
const DPI: f32 = 96.0;

#[derive(Clone, Debug)]
enum Object {
    Family(String),
    Font { family: String, size: f32, style: u32, unit: u32 },
    Graphics { hdc: u32, hwnd: u32, page_unit: u32, page_scale: f32 },
    Brush(u32),
    Pen { color: u32, width: f32 },
    Collection,
}

#[derive(Debug, Default)]
pub struct State {
    objects: HashMap<u32, Object>,
    next: u32,
}

fn new(ctx: &ApiContext, object: Object) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.nt6.gdiplus;
    state.next += 1;
    let handle = 0x6E00_0000 + state.next * 0x10;
    state.objects.insert(handle, object);
    handle
}

fn get(ctx: &ApiContext, handle: u32) -> Option<Object> {
    ctx.shared.borrow().nt6.gdiplus.objects.get(&handle).cloned()
}

fn delete(ctx: &ApiContext, handle: u32) -> u64 {
    match ctx.shared.borrow_mut().nt6.gdiplus.objects.remove(&handle) {
        Some(_) => OK,
        None => INVALID_PARAMETER,
    }
}

pub fn is_gdiplus(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("gdiplus.dll") || dll.eq_ignore_ascii_case("gdiplus")
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GdiplusShutdown" | "GdipNewInstalledFontCollection" | "GdipGetGenericFontFamilySansSerif"
        | "GdipGetGenericFontFamilySerif" | "GdipGetGenericFontFamilyMonospace" | "GdipDeleteFont" | "GdipDeleteFontFamily"
        | "GdipDeleteGraphics" | "GdipDeleteBrush" | "GdipDeletePen" | "GdipFlush" => 1,
        "GdipCloneFont" | "GdipCloneFontFamily" | "GdipGetFontSize" | "GdipGetFontStyle" | "GdipGetFontUnit" | "GdipGetFamily"
        | "GdipCreateFromHDC" | "GdipCreateFromHWND" | "GdipGetDC" | "GdipReleaseDC" | "GdipGetDpiX" | "GdipGetDpiY"
        | "GdipGetPageUnit" | "GdipGetPageScale" | "GdipSetPageUnit" | "GdipSetPageScale" | "GdipCreateSolidFill"
        | "GdipGetSolidFillColor" | "GdipSetSolidFillColor" | "GdipCloneBrush" | "GdipGraphicsClear"
        | "GdipSetSmoothingMode" | "GdipGetSmoothingMode" | "GdipSetTextRenderingHint" | "GdipGetTextRenderingHint"
        | "GdipSetPixelOffsetMode" | "GdipGetPixelOffsetMode" | "GdipSetCompositingMode" | "GdipGetCompositingMode"
        | "GdipSetCompositingQuality" | "GdipGetCompositingQuality" | "GdipSetInterpolationMode" | "GdipGetInterpolationMode"
        | "GdipGetPenColor" | "GdipSetPenColor" | "GdipGetPenWidth" | "GdipSetPenWidth" | "GdipDeleteFontCollection"
        | "GdipGetFontCollectionFamilyCount" | "GdipCreateFromHWNDICM" | "GdipCreateFromHDC2" => 2,
        "GdiplusStartup" | "GdipCreateFontFromLogfontW" | "GdipCreateFontFromLogfontA" | "GdipGetLogFontW"
        | "GdipGetLogFontA" | "GdipGetFamilyName" | "GdipGetEmHeight" | "GdipGetCellAscent" | "GdipGetCellDescent"
        | "GdipGetLineSpacing" | "GdipIsStyleAvailable" | "GdipGetFontHeight" | "GdipGetFontHeightGivenDPI"
        | "GdipCreateFontFamilyFromName" | "GdipCreateFontFromDC" => 3,
        "GdipCreatePen1" | "GdipGetFontCollectionFamilyList" => 4,
        "GdipCreateFont" => 5,
        "GdipFillRectangle" | "GdipFillRectangleI" | "GdipDrawRectangle" | "GdipDrawRectangleI" | "GdipDrawLine"
        | "GdipDrawLineI" | "GdipSetClipRect" | "GdipSetClipRectI" => 6,
        _ => return None,
    })
}

/// A float argument: on ARM64 in `S0..S7` by floating-point ordinal; on x64
/// the first four in `XMM0..XMM3` by parameter position and the rest on the
/// stack.
fn float(memory: &mut dyn GuestMemory, a: &[u64], param_index: usize, fp_ordinal: usize) -> f32 {
    if memory.is_arm64() {
        if fp_ordinal < 8 {
            f32::from_bits(memory.xmm(fp_ordinal) as u32)
        } else {
            f32::from_bits(a[8 + (fp_ordinal - 8)] as u32)
        }
    } else if param_index < 4 {
        f32::from_bits(memory.xmm(param_index) as u32)
    } else {
        f32::from_bits(a[param_index] as u32)
    }
}

fn put_float(memory: &mut dyn GuestMemory, va: u32, value: f32) {
    let _ = memory.write_u32(va, value.to_bits());
}

/// A font's size in pixels.
fn pixels(size: f32, unit: u32) -> f32 {
    match unit {
        UNIT_POINT => size * DPI / 72.0,
        UNIT_INCH => size * DPI,
        UNIT_DOCUMENT => size * DPI / 300.0,
        UNIT_MILLIMETER => size * DPI / 25.4,
        _ => size,
    }
}

/// The font a LOGFONTW (or LOGFONTA) describes: family, size in pixels,
/// style.
fn from_logfont(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> (String, f32, u32) {
    let height = memory.read_u32(va).unwrap_or(0) as i32;
    let weight = memory.read_u32(va + 16).unwrap_or(400);
    let flags = memory.read_bytes(va + 20, 3).unwrap_or_else(|| vec![0; 3]);
    let face = if wide {
        let units: Vec<u16> = memory.read_bytes(va + 28, 64).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes: Vec<u8> = memory.read_bytes(va + 28, 32).unwrap_or_default().into_iter().take_while(|&b| b != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let face = if face.is_empty() { "Microsoft Sans Serif".into() } else { face };
    // A negative height is the em size; a positive one the cell's.
    let (em, ascent, descent) = design_units(&face);
    let size = match height {
        0 => 12.0,
        h if h < 0 => -h as f32,
        h => h as f32 * em as f32 / (ascent as f32 + descent as f32),
    };
    let style = u32::from(weight >= 600) | u32::from(flags[0] != 0) << 1 | u32::from(flags[1] != 0) << 2 | u32::from(flags[2] != 0) << 3;
    (face, size, style)
}

/// A family's design units, as GDI+ gives them: em, cell ascent and cell
/// descent (the OS/2 Windows metrics) of the font that stands for it
/// (Calibri: Carlito's), else Segoe UI's.
fn design_units(family: &str) -> (u16, u16, u16) {
    let db = crate::win32::fonts::db();
    db.family_index(family)
        .and_then(|f| db.best_match(f, 400, 5, 0))
        .map(|i| (db.faces[i].units_per_em, db.faces[i].win_ascent, db.faces[i].win_descent))
        .filter(|&(em, ascent, _)| em > 0 && ascent > 0)
        .unwrap_or((EM, ASCENT, DESCENT))
}

/// LOGFONTW (92 bytes) or LOGFONTA (60) of a font.
fn logfont(family: &str, size: f32, unit: u32, style: u32, wide: bool) -> Vec<u8> {
    let mut bytes = vec![0u8; if wide { 92 } else { 60 }];
    bytes[0..4].copy_from_slice(&(-(pixels(size, unit).round() as i32)).to_le_bytes());
    bytes[16..20].copy_from_slice(&(if style & 1 != 0 { 700u32 } else { 400 }).to_le_bytes());
    bytes[20] = u8::from(style & 2 != 0);
    bytes[21] = u8::from(style & 4 != 0);
    bytes[22] = u8::from(style & 8 != 0);
    bytes[23] = 1; // DEFAULT_CHARSET
    if wide {
        for (index, unit) in family.encode_utf16().take(31).enumerate() {
            bytes[28 + index * 2..30 + index * 2].copy_from_slice(&unit.to_le_bytes());
        }
    } else {
        for (index, byte) in family.bytes().take(31).enumerate() {
            bytes[28 + index] = byte;
        }
    }
    bytes
}

fn gdi(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap_or(0)
}

/// COLORREF of an ARGB colour.
fn colorref(argb: u32) -> u32 {
    (argb >> 16 & 0xFF) | (argb & 0xFF00) | (argb & 0xFF) << 16
}

/// Fill [x, y, x + w, y + h) of a graphics' DC with an ARGB colour (fully
/// transparent colours draw nothing).
fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: [i32; 4], argb: u32) {
    if argb >> 24 == 0 || hdc == 0 {
        return;
    }
    let scratch = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let bytes: Vec<u8> = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(scratch, &bytes);
    let brush = gdi(ctx, memory, "GDI32.dll", "CreateSolidBrush", &[colorref(argb)]);
    gdi(ctx, memory, "USER32.dll", "FillRect", &[hdc, scratch, brush]);
    gdi(ctx, memory, "GDI32.dll", "DeleteObject", &[brush]);
    ctx.shared.borrow_mut().heap.free(scratch);
}

fn line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, points: &[(i32, i32)], color: u32, width: f32) {
    if hdc == 0 || color >> 24 == 0 {
        return;
    }
    let pen = gdi(ctx, memory, "GDI32.dll", "CreatePen", &[0, width.round().max(1.0) as u32, colorref(color)]);
    let old = gdi(ctx, memory, "GDI32.dll", "SelectObject", &[hdc, pen]);
    gdi(ctx, memory, "GDI32.dll", "MoveToEx", &[hdc, points[0].0 as u32, points[0].1 as u32, 0]);
    for &(x, y) in &points[1..] {
        gdi(ctx, memory, "GDI32.dll", "LineTo", &[hdc, x as u32, y as u32]);
    }
    gdi(ctx, memory, "GDI32.dll", "SelectObject", &[hdc, old]);
    gdi(ctx, memory, "GDI32.dll", "DeleteObject", &[pen]);
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    a.resize(count.max(args.len()), 0);
    let p = |i: usize| a[i] as u32;
    let handle_out = |memory: &mut dyn GuestMemory, va: u32, handle: u32| {
        let _ = memory.write_ptr(va, handle as u64);
        OK
    };
    let status = match name {
        "GdiplusStartup" => {
            // (&token, input, output): output's hooks stay NULL (the
            // background thread runs).
            let _ = memory.write_ptr(p(0), 1);
            if p(2) != 0 {
                let _ = memory.write_ptr(p(2), 0);
                let _ = memory.write_ptr(p(2) + memory.ptr_size(), 0);
            }
            OK
        }
        "GdiplusShutdown" => OK,
        // ── Font families ──
        "GdipCreateFontFamilyFromName" => {
            // (name, collection, &family): every name is drawn with OTW's
            // own faces, so every name is there.
            let name = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, p(0)));
            if name.is_empty() {
                return Some(ApiOutcome::wide(INVALID_PARAMETER, count));
            }
            let family = new(ctx, Object::Family(name));
            handle_out(memory, p(2), family)
        }
        "GdipGetGenericFontFamilySansSerif" | "GdipGetGenericFontFamilySerif" | "GdipGetGenericFontFamilyMonospace" => {
            let name = match name {
                "GdipGetGenericFontFamilySerif" => "Times New Roman",
                "GdipGetGenericFontFamilyMonospace" => "Courier New",
                _ => "Microsoft Sans Serif",
            };
            let family = new(ctx, Object::Family(name.into()));
            handle_out(memory, p(0), family)
        }
        "GdipCloneFontFamily" => match get(ctx, p(0)) {
            Some(family @ Object::Family(_)) => {
                let clone = new(ctx, family);
                handle_out(memory, p(1), clone)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipDeleteFontFamily" | "GdipDeleteFont" | "GdipDeleteGraphics" | "GdipDeleteBrush" | "GdipDeletePen"
        | "GdipDeleteFontCollection" => {
            if let Some(Object::Graphics { hdc, hwnd, .. }) = get(ctx, p(0)) {
                if hwnd != 0 {
                    gdi(ctx, memory, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
                }
            }
            delete(ctx, p(0))
        }
        "GdipGetFamilyName" => match get(ctx, p(0)) {
            // (family, WCHAR[LF_FACESIZE], language)
            Some(Object::Family(name)) => {
                let units: Vec<u16> = name.encode_utf16().take(31).collect();
                crate::win32::unicode::write_wide(memory, p(1), &units, true);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipIsStyleAvailable" => {
            let _ = memory.write_u32(p(2), 1);
            OK
        }
        "GdipGetEmHeight" | "GdipGetCellAscent" | "GdipGetCellDescent" | "GdipGetLineSpacing" => {
            // (family, style, &UINT16)
            let family = match get(ctx, p(0)) {
                Some(Object::Family(family)) => family,
                _ => String::new(),
            };
            let (em, ascent, descent) = design_units(&family);
            let value = match name {
                "GdipGetEmHeight" => em,
                "GdipGetCellAscent" => ascent,
                "GdipGetCellDescent" => descent,
                _ => ascent.saturating_add(descent),
            };
            let _ = memory.write_bytes(p(2), &value.to_le_bytes());
            OK
        }
        "GdipNewInstalledFontCollection" => {
            let collection = new(ctx, Object::Collection);
            handle_out(memory, p(0), collection)
        }
        "GdipGetFontCollectionFamilyCount" => {
            let _ = memory.write_u32(p(1), 1);
            OK
        }
        "GdipGetFontCollectionFamilyList" => {
            // (collection, wanted, families, &found): the UI face.
            if p(1) >= 1 {
                let family = new(ctx, Object::Family("Segoe UI".into()));
                let _ = memory.write_ptr(p(2), family as u64);
            }
            let _ = memory.write_u32(p(3), p(1).min(1));
            OK
        }
        // ── Fonts ──
        "GdipCreateFont" => match get(ctx, p(0)) {
            // (family, em size, style, unit, &font)
            Some(Object::Family(family)) => {
                let size = float(memory, &a, 1, 0);
                if !(size > 0.0) {
                    return Some(ApiOutcome::wide(INVALID_PARAMETER, count));
                }
                let (style, unit, out) = if memory.is_arm64() { (p(1), p(2), p(3)) } else { (p(2), p(3), p(4)) };
                let font = new(ctx, Object::Font { family, size, style, unit });
                handle_out(memory, out, font)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipCreateFontFromLogfontW" | "GdipCreateFontFromLogfontA" => {
            // (hdc, LOGFONT, &font): in world units (pixels), as GDI+ makes it.
            let (family, size, style) = from_logfont(memory, p(1), name.ends_with('W'));
            let font = new(ctx, Object::Font { family, size, style, unit: UNIT_WORLD });
            handle_out(memory, p(2), font)
        }
        "GdipCreateFontFromDC" => {
            // (hdc, &font): the DC's font, read back as a LOGFONT.
            let font_handle = gdi(ctx, memory, "GDI32.dll", "GetCurrentObject", &[p(0), 6]);
            let scratch = ctx.shared.borrow_mut().heap.alloc(92).unwrap_or(0);
            gdi(ctx, memory, "GDI32.dll", "GetObjectW", &[font_handle, 92, scratch]);
            let (family, size, style) = from_logfont(memory, scratch, true);
            ctx.shared.borrow_mut().heap.free(scratch);
            let font = new(ctx, Object::Font { family, size, style, unit: UNIT_WORLD });
            handle_out(memory, p(1), font)
        }
        "GdipCloneFont" => match get(ctx, p(0)) {
            Some(font @ Object::Font { .. }) => {
                let clone = new(ctx, font);
                handle_out(memory, p(1), clone)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetFamily" => match get(ctx, p(0)) {
            Some(Object::Font { family, .. }) => {
                let family = new(ctx, Object::Family(family));
                handle_out(memory, p(1), family)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetFontSize" | "GdipGetFontStyle" | "GdipGetFontUnit" => match get(ctx, p(0)) {
            Some(Object::Font { size, style, unit, .. }) => {
                match name {
                    "GdipGetFontSize" => put_float(memory, p(1), size),
                    "GdipGetFontStyle" => {
                        let _ = memory.write_u32(p(1), style);
                    }
                    _ => {
                        let _ = memory.write_u32(p(1), unit);
                    }
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetFontHeight" | "GdipGetFontHeightGivenDPI" => match get(ctx, p(0)) {
            // (font, graphics or DPI, &height): the line spacing, in the
            // graphics' unit (pixels) or at that DPI.
            Some(Object::Font { family, size, unit, .. }) => {
                let dpi = if name == "GdipGetFontHeightGivenDPI" { float(memory, &a, 1, 0) } else { DPI };
                let out = if name == "GdipGetFontHeightGivenDPI" && memory.is_arm64() { p(1) } else { p(2) };
                let px = pixels(size, unit) * dpi / DPI;
                let (em, ascent, descent) = design_units(&family);
                put_float(memory, out, px * (ascent as f32 + descent as f32) / em as f32);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetLogFontW" | "GdipGetLogFontA" => match get(ctx, p(0)) {
            // (font, graphics, LOGFONT)
            Some(Object::Font { family, size, style, unit }) => {
                let bytes = logfont(&family, size, unit, style, name.ends_with('W'));
                let _ = memory.write_bytes(p(2), &bytes);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // ── Graphics ──
        "GdipCreateFromHDC" | "GdipCreateFromHDC2" => {
            let graphics = new(ctx, Object::Graphics { hdc: p(0), hwnd: 0, page_unit: 1, page_scale: 1.0 });
            let out = if name == "GdipCreateFromHDC2" { p(2) } else { p(1) };
            handle_out(memory, out, graphics)
        }
        "GdipCreateFromHWND" | "GdipCreateFromHWNDICM" => {
            let hdc = gdi(ctx, memory, "USER32.dll", "GetDC", &[p(0)]);
            let graphics = new(ctx, Object::Graphics { hdc, hwnd: p(0), page_unit: 1, page_scale: 1.0 });
            handle_out(memory, p(1), graphics)
        }
        "GdipGetDC" => match get(ctx, p(0)) {
            Some(Object::Graphics { hdc, .. }) => {
                let _ = memory.write_ptr(p(1), hdc as u64);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipReleaseDC" | "GdipFlush" => OK,
        "GdipGetDpiX" | "GdipGetDpiY" => {
            put_float(memory, p(1), DPI);
            OK
        }
        "GdipGetPageUnit" | "GdipGetPageScale" => match get(ctx, p(0)) {
            Some(Object::Graphics { page_unit, page_scale, .. }) => {
                if name == "GdipGetPageUnit" {
                    let _ = memory.write_u32(p(1), page_unit);
                } else {
                    put_float(memory, p(1), page_scale);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetPageUnit" | "GdipSetPageScale" => {
            let scale = if name == "GdipSetPageScale" { float(memory, &a, 1, 0) } else { 0.0 };
            let mut shared = ctx.shared.borrow_mut();
            match shared.nt6.gdiplus.objects.get_mut(&p(0)) {
                Some(Object::Graphics { page_unit, page_scale, .. }) => {
                    if name == "GdipSetPageUnit" {
                        *page_unit = p(1);
                    } else {
                        *page_scale = scale;
                    }
                    OK
                }
                _ => INVALID_PARAMETER,
            }
        }
        // Quality settings: drawing is GDI's either way.
        "GdipSetSmoothingMode" | "GdipSetTextRenderingHint" | "GdipSetPixelOffsetMode" | "GdipSetCompositingMode"
        | "GdipSetCompositingQuality" | "GdipSetInterpolationMode" | "GdipSetClipRect" | "GdipSetClipRectI" => OK,
        "GdipGetSmoothingMode" | "GdipGetTextRenderingHint" | "GdipGetPixelOffsetMode" | "GdipGetCompositingMode"
        | "GdipGetCompositingQuality" | "GdipGetInterpolationMode" => {
            let _ = memory.write_u32(p(1), 0);
            OK
        }
        "GdipGraphicsClear" => match get(ctx, p(0)) {
            Some(Object::Graphics { hdc, .. }) => {
                // The clip box is what there is to clear.
                let scratch = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
                gdi(ctx, memory, "GDI32.dll", "GetClipBox", &[hdc, scratch]);
                let r: Vec<i32> = (0..4).map(|i| memory.read_u32(scratch + i * 4).unwrap_or(0) as i32).collect();
                ctx.shared.borrow_mut().heap.free(scratch);
                fill(ctx, memory, hdc, [r[0], r[1], r[2] - r[0], r[3] - r[1]], p(1) | 0xFF00_0000);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // ── Brushes and pens ──
        "GdipCreateSolidFill" => {
            let brush = new(ctx, Object::Brush(p(0)));
            handle_out(memory, p(1), brush)
        }
        "GdipCloneBrush" => match get(ctx, p(0)) {
            Some(brush @ Object::Brush(_)) => {
                let clone = new(ctx, brush);
                handle_out(memory, p(1), clone)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipGetSolidFillColor" => match get(ctx, p(0)) {
            Some(Object::Brush(color)) => {
                let _ = memory.write_u32(p(1), color);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetSolidFillColor" => {
            if let Some(Object::Brush(color)) = ctx.shared.borrow_mut().nt6.gdiplus.objects.get_mut(&p(0)) {
                *color = p(1);
            }
            OK
        }
        "GdipCreatePen1" => {
            // (colour, width, unit, &pen)
            let width = float(memory, &a, 1, 0);
            let out = if memory.is_arm64() { p(2) } else { p(3) };
            let pen = new(ctx, Object::Pen { color: p(0), width });
            handle_out(memory, out, pen)
        }
        "GdipGetPenColor" | "GdipGetPenWidth" => match get(ctx, p(0)) {
            Some(Object::Pen { color, width }) => {
                if name == "GdipGetPenColor" {
                    let _ = memory.write_u32(p(1), color);
                } else {
                    put_float(memory, p(1), width);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        "GdipSetPenColor" | "GdipSetPenWidth" => {
            let width = if name == "GdipSetPenWidth" { float(memory, &a, 1, 0) } else { 0.0 };
            if let Some(Object::Pen { color, width: w }) = ctx.shared.borrow_mut().nt6.gdiplus.objects.get_mut(&p(0)) {
                if name == "GdipSetPenColor" {
                    *color = p(1);
                } else {
                    *w = width;
                }
            }
            OK
        }
        // ── Drawing ──
        "GdipFillRectangle" | "GdipFillRectangleI" | "GdipDrawRectangle" | "GdipDrawRectangleI" | "GdipDrawLine"
        | "GdipDrawLineI" => {
            // (graphics, brush or pen, x, y, width or x2, height or y2)
            let numbers: Vec<i32> = (2..6)
                .map(|i| if name.ends_with('I') { a[i] as u32 as i32 } else { float(memory, &a, i, i - 2).round() as i32 })
                .collect();
            let (Some(Object::Graphics { hdc, .. }), Some(tool)) = (get(ctx, p(0)), get(ctx, p(1))) else {
                return Some(ApiOutcome::wide(INVALID_PARAMETER, count));
            };
            let [x, y, c, d] = [numbers[0], numbers[1], numbers[2], numbers[3]];
            match (name, tool) {
                ("GdipFillRectangle" | "GdipFillRectangleI", Object::Brush(color)) => fill(ctx, memory, hdc, [x, y, c, d], color),
                ("GdipDrawRectangle" | "GdipDrawRectangleI", Object::Pen { color, width }) => {
                    line(ctx, memory, hdc, &[(x, y), (x + c, y), (x + c, y + d), (x, y + d), (x, y)], color, width)
                }
                ("GdipDrawLine" | "GdipDrawLineI", Object::Pen { color, width }) => line(ctx, memory, hdc, &[(x, y), (c, d)], color, width),
                _ => return Some(ApiOutcome::wide(INVALID_PARAMETER, count)),
            }
            OK
        }
        _ => NOT_IMPLEMENTED,
    };
    Some(ApiOutcome::wide(status, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::super::testing::{read_wide, wide, x64, Sparse};
    use super::*;

    fn status(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        call(ctx, m, name, args).unwrap().wide.unwrap()
    }

    #[test]
    fn winforms_makes_its_default_font_from_a_logfont() {
        // SystemFonts.MessageBoxFont: Font.FromLogFont, then its name,
        // size, unit and height; ToHfont reads the LOGFONT back.
        let (ctx, mut m) = x64();
        assert_eq!(status(&ctx, &mut m, "GdiplusStartup", &[0x100, 0x110, 0x120]), OK);
        assert_ne!(m.read_u64(0x100), Some(0), "a token");
        let mut lf = vec![0u8; 92];
        lf[0..4].copy_from_slice(&(-12i32).to_le_bytes());
        lf[16..20].copy_from_slice(&700u32.to_le_bytes());
        for (i, u) in "Segoe UI".encode_utf16().enumerate() {
            lf[28 + i * 2..30 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        let _ = m.write_bytes(0x200, &lf);
        assert_eq!(status(&ctx, &mut m, "GdipCreateFontFromLogfontW", &[0, 0x200, 0x300]), OK);
        let font = m.read_u64(0x300).unwrap();
        assert_eq!(status(&ctx, &mut m, "GdipGetFontSize", &[font, 0x310]), OK);
        assert_eq!(f32::from_bits(m.read_u32(0x310).unwrap()), 12.0);
        assert_eq!(status(&ctx, &mut m, "GdipGetFontUnit", &[font, 0x314]), OK);
        assert_eq!(m.read_u32(0x314), Some(UNIT_WORLD));
        assert_eq!(status(&ctx, &mut m, "GdipGetFontStyle", &[font, 0x318]), OK);
        assert_eq!(m.read_u32(0x318), Some(1), "bold");
        assert_eq!(status(&ctx, &mut m, "GdipGetFamily", &[font, 0x320]), OK);
        let family = m.read_u64(0x320).unwrap();
        assert_eq!(status(&ctx, &mut m, "GdipGetFamilyName", &[family, 0x400, 0]), OK);
        assert_eq!(read_wide(&mut m, 0x400), "Segoe UI");
        assert_eq!(status(&ctx, &mut m, "GdipGetFontHeight", &[font, 0, 0x330]), OK);
        let height = f32::from_bits(m.read_u32(0x330).unwrap());
        // The cell of Segoe UI's stand-in (Selawik's is Segoe UI's: 16 px).
        let (em, ascent, descent) = design_units("Segoe UI");
        assert!((height - 12.0 * (ascent as f32 + descent as f32) / em as f32).abs() < 0.01, "{height}");
        assert!((11.0..19.0).contains(&height), "{height}");
        assert_eq!(status(&ctx, &mut m, "GdipGetLogFontW", &[font, 0, 0x500]), OK);
        assert_eq!(m.read_u32(0x500), Some((-12i32) as u32));
        assert_eq!(m.read_bytes(0x500 + 28, 16).unwrap(), wide("Segoe UI")[..16]);
        assert_eq!(status(&ctx, &mut m, "GdipDeleteFont", &[font]), OK);
        assert_eq!(status(&ctx, &mut m, "GdipDeleteFont", &[font]), INVALID_PARAMETER, "gone");
    }

    #[test]
    fn a_family_has_the_metrics_of_the_font_standing_for_it() {
        // No font: Segoe UI's design units.
        assert_eq!(design_units("No Such Family"), (EM, ASCENT, DESCENT));
        // Calibri's are Carlito's (where the fonts folder has it): em 2048,
        // cell 1950 + 550, as Calibri's.
        let db = crate::win32::fonts::db();
        if db.family_index("Carlito").is_some() {
            assert_eq!(design_units("Calibri"), (2048, 1950, 550));
        }
        if db.family_index("Selawik").is_some() {
            assert_eq!(design_units("Segoe UI"), (EM, ASCENT, DESCENT), "Selawik's are Segoe UI's");
        }
    }

    #[test]
    fn a_font_from_a_family_keeps_its_size_and_unit() {
        let (ctx, mut m) = x64();
        let _ = m.write_bytes(0x100, &wide("Arial"));
        assert_eq!(status(&ctx, &mut m, "GdipCreateFontFamilyFromName", &[0x100, 0, 0x200]), OK);
        let family = m.read_u64(0x200).unwrap();
        let mut ems = [0u8; 2];
        for (name, at) in [("GdipGetEmHeight", 0x300), ("GdipGetCellAscent", 0x302), ("GdipGetLineSpacing", 0x304)] {
            assert_eq!(status(&ctx, &mut m, name, &[family, 0, at]), OK);
        }
        ems.copy_from_slice(&m.read_bytes(0x300, 2).unwrap());
        assert_eq!(u16::from_le_bytes(ems), EM);
        // The em size arrives in XMM1 (Sparse has no registers: 0, refused).
        assert_eq!(status(&ctx, &mut m, "GdipCreateFont", &[family, 0, 0, UNIT_POINT as u64, 0x400]), INVALID_PARAMETER);
        assert_eq!(pixels(9.0, UNIT_POINT), 12.0);
        assert_eq!(pixels(12.0, 2), 12.0);
        assert_eq!(colorref(0xFF11_2233), 0x0033_2211);
        assert!(call(&ctx, &mut m, "GdipDrawArc", &[]).is_none(), "not offered");
    }

    #[test]
    fn arm64_gdiplus_reads_s_registers_separately_from_integer_arguments() {
        struct Arm64Sparse {
            inner: Sparse,
            s: [f32; 8],
        }
        impl crate::win32::GuestMemory for Arm64Sparse {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.inner.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.inner.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.inner.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 { 8 }
            fn is_arm64(&self) -> bool { true }
            fn xmm(&mut self, index: usize) -> u64 {
                self.s.get(index).copied().unwrap_or(0.0).to_bits() as u64
            }
        }

        let (ctx, inner) = x64();
        let mut m = Arm64Sparse { inner, s: [14.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] };
        let _ = crate::win32::GuestMemory::write_bytes(&mut m, 0x100, &wide("Arial"));
        assert_eq!(call(&ctx, &mut m, "GdipCreateFontFamilyFromName", &[0x100, 0, 0x200]).unwrap().wide, Some(OK));
        let family = crate::win32::GuestMemory::read_u64(&mut m, 0x200).unwrap();

        // GdipCreateFont(family=X0, emSize=S0, style=X1, unit=X2, &font=X3)
        assert_eq!(
            call(&ctx, &mut m, "GdipCreateFont", &[family, 1, UNIT_POINT as u64, 0x400]).unwrap().wide,
            Some(OK)
        );
        let font = crate::win32::GuestMemory::read_u64(&mut m, 0x400).unwrap();
        assert_eq!(call(&ctx, &mut m, "GdipGetFontSize", &[font, 0x410]).unwrap().wide, Some(OK));
        assert_eq!(f32::from_bits(crate::win32::GuestMemory::read_u32(&mut m, 0x410).unwrap()), 14.0);
        assert_eq!(call(&ctx, &mut m, "GdipGetFontStyle", &[font, 0x414]).unwrap().wide, Some(OK));
        assert_eq!(crate::win32::GuestMemory::read_u32(&mut m, 0x414), Some(1));
    }
}
