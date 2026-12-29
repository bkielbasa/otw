//! UxTheme's calls of a 64-bit program whose class lists, rectangles,
//! options, texts and outs are above 4 GiB (#2085): read and written at
//! their whole addresses, the same as at a low address, and nothing
//! written in the low 64 KiB. DrawThemeBackgroundEx and OpenThemeDataEx
//! by their ordinals (47, 61) too, OpenThemeDataForDpi, the typed
//! properties OTW's style has none of, BeginBufferedAnimation and
//! DrawThemeParentBackgroundEx's clip rectangle.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::look::Class;
use super::{handle, tmt, DISPLAY_NAME, E_INVALIDARG, E_PROP_ID_UNSUPPORTED, S_OK, THEME_FILE};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::gfx::Rect;
use crate::win32::{gdi, nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// The same calls' places at a low address (above the low 64 KiB).
const LOW: u64 = 0x2_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &ImportName, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, name, &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name:?} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn ux(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    call(ctx, m, "UxTheme.dll", &ImportName::ByName(name.into()), args) as u32
}

fn low_half_untouched(m: &High) {
    low_half_untouched_by(m, "the calls");
}

fn low_half_untouched_by(m: &High, what: &str) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "{what} wrote at the low halves: {written:x?}");
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn bytes(m: &mut High, at: u64, size: usize) -> Vec<u8> {
    m.read_bytes_at(at, size).unwrap()
}

/// OpenThemeData(Ex) (by name and by ordinal 61) of a class list above
/// 4 GiB, and the queries' rectangles, sizes, margins, values, fonts and
/// names: what each writes at a high address is what it writes at a low
/// one.
#[test]
fn theme_queries_of_a_64_bit_program_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let list = put(&mut m, HEAP + 0x10, "BUTTON");
    let button = handle(Class::Button);
    assert_eq!(ux(&ctx, &mut m, "OpenThemeData", &[0, list]), button);
    assert_eq!(ux(&ctx, &mut m, "OpenThemeDataEx", &[0, list, 0]), button);
    assert_eq!(call(&ctx, &mut m, "UxTheme.dll", &ImportName::Ordinal(61), &[0, list, 0]) as u32, button);
    assert_eq!(ux(&ctx, &mut m, "OpenThemeDataForDpi", &[0, list, 144]), button);
    low_half_untouched_by(&m, "OpenThemeData");
    let text_style = handle(Class::TextStyle);
    // Each query at `base`: (its answer, the bytes it wrote).
    let queries = |m: &mut High, base: u64| -> Vec<(u32, Vec<u8>)> {
        let (rect, out) = (base + 0x100, base + 0x200);
        let mut got = Vec::new();
        let mut query = |m: &mut High, name: &str, args: &[u64], size: usize| {
            m.write_bytes_at(out, &vec![0xEE; size]).unwrap();
            let hr = ux(&ctx, m, name, args);
            low_half_untouched_by(m, name);
            got.push((hr, bytes(m, out, size)));
        };
        gdi::write_rect_at(m, rect, Rect::new(10, 20, 110, 60)).unwrap();
        query(m, "GetThemePartSize", &[u64::from(button), 0, 1, 1, rect, 2, out], 8);
        query(m, "GetThemeBackgroundContentRect", &[u64::from(button), 0, 1, 1, rect, out], 16);
        query(m, "GetThemeBackgroundExtent", &[u64::from(button), 0, 1, 1, rect, out], 16);
        // (Its POINT (50, 30) by value: one 64-bit argument.)
        query(m, "HitTestThemeBackground", &[u64::from(button), 0, 1, 1, 0, rect, 0, (30 << 32) | 50, out], 2);
        query(m, "GetThemeMargins", &[u64::from(button), 0, 1, 1, u64::from(tmt::CONTENTMARGINS), rect, out], 16);
        query(m, "GetThemeColor", &[u64::from(button), 1, 1, u64::from(tmt::TEXTCOLOR), out], 4);
        query(m, "GetThemeInt", &[u64::from(button), 1, 1, u64::from(tmt::BORDERSIZE), out], 4);
        query(m, "GetThemeMetric", &[u64::from(button), 0, 1, 1, u64::from(tmt::BORDERSIZE), out], 4);
        query(m, "GetThemeEnumValue", &[u64::from(button), 1, 1, u64::from(tmt::BGTYPE), out], 4);
        query(m, "GetThemeBool", &[u64::from(button), 1, 1, u64::from(tmt::TRANSPARENT), out], 4);
        query(m, "GetThemePropertyOrigin", &[u64::from(button), 1, 1, u64::from(tmt::BGTYPE), out], 4);
        query(m, "GetThemeFont", &[u64::from(text_style), 0, 1, 1, u64::from(tmt::FONT), out], 92);
        query(m, "GetThemeSysFont", &[u64::from(button), u64::from(tmt::MSGBOXFONT), out], 92);
        query(m, "GetThemeSysInt", &[u64::from(button), 1301, out], 4);
        query(m, "GetThemeSysString", &[u64::from(button), 1401, out, 64], 2);
        query(m, "GetThemeTransitionDuration", &[u64::from(button), 1, 1, 2, 6000, out], 4);
        // The typed properties OTW's style has none of: nothing written.
        query(m, "GetThemeRect", &[u64::from(button), 1, 1, 3601, out], 16);
        query(m, "GetThemeIntList", &[u64::from(button), 1, 1, 6000, out], 16);
        query(m, "GetThemeString", &[u64::from(button), 1, 1, 201, out, 32], 16);
        query(m, "GetThemeFilename", &[u64::from(button), 1, 1, 3001, out, 32], 16);
        query(m, "GetThemeStream", &[u64::from(button), 1, 1, 213, out, out + 8, 0], 16);
        query(m, "GetThemeBitmap", &[u64::from(button), 1, 1, 2, 0, out], 16);
        got
    };
    let high = queries(&mut m, HEAP);
    assert_eq!(high, queries(&mut m, LOW));
    let answered = |i: usize| high[i].0 == S_OK && high[i].1.iter().any(|&b| b != 0xEE);
    // The part size, both rectangles, the margins and both fonts answered
    // (a test of nothing otherwise).
    for i in [0, 1, 2, 4, 11, 12] {
        assert!(answered(i), "query {i}: {:x?}", high[i]);
    }
    assert_ne!(high[11].0, E_PROP_ID_UNSUPPORTED);
    assert_eq!(high[3], (S_OK, vec![1, 0]), "HTCLIENT: the point is inside");
    for (i, hr) in [(16, E_PROP_ID_UNSUPPORTED), (17, E_PROP_ID_UNSUPPORTED), (18, E_PROP_ID_UNSUPPORTED), (19, E_PROP_ID_UNSUPPORTED), (20, E_PROP_ID_UNSUPPORTED), (21, E_INVALIDARG)] {
        assert_eq!(high[i], (hr, vec![0xEE; 16]), "typed property {i}");
    }
    // GetCurrentThemeName's three buffers, GetThemeDocumentationProperty's
    // name and buffer.
    let (file, color, size) = (HEAP + 0x1000, HEAP + 0x2000, HEAP + 0x3000);
    assert_eq!(ux(&ctx, &mut m, "GetCurrentThemeName", &[file, 260, color, 64, size, 64]), S_OK);
    assert_eq!((text(&mut m, file), text(&mut m, color), text(&mut m, size)), (THEME_FILE.into(), "NormalColor".into(), "NormalSize".into()));
    let (property, out) = (put(&mut m, HEAP + 0x4000, "DisplayName"), HEAP + 0x5000);
    assert_eq!(ux(&ctx, &mut m, "GetThemeDocumentationProperty", &[file, property, out, 64]), S_OK);
    assert_eq!(text(&mut m, out), DISPLAY_NAME);
    // GetThemeColor above 4 GiB: parts with a fill or border write there,
    // and light parts without a text colour, fill or border leave the high
    // COLORREF untouched (#2768).
    let edit = u64::from(handle(Class::Edit));
    for (theme, part, state, prop) in [(edit, 1, 1, tmt::FILLCOLOR), (edit, 1, 3, tmt::BORDERCOLOR)] {
        m.write_bytes_at(out, &[0xEE; 4]).unwrap();
        assert_eq!(ux(&ctx, &mut m, "GetThemeColor", &[theme, part, state, u64::from(prop), out]), S_OK);
        assert_ne!(bytes(&mut m, out, 4), vec![0xEE; 4]);
    }
    for (theme, part, state, prop) in [(u64::from(button), 3, 1, tmt::TEXTCOLOR), (u64::from(button), 1, 1, tmt::FILLCOLOR), (u64::from(button), 1, 2, tmt::BORDERCOLOR), (edit, 1, 1, tmt::TEXTCOLOR)] {
        m.write_bytes_at(out, &[0xEE; 4]).unwrap();
        assert_eq!(ux(&ctx, &mut m, "GetThemeColor", &[theme, part, state, u64::from(prop), out]), E_PROP_ID_UNSUPPORTED);
        assert_eq!(bytes(&mut m, out, 4), vec![0xEE; 4]);
    }
    low_half_untouched(&m);
}

/// The drawing calls' rectangles, DTBGOPTS and DTTOPTS (by name and
/// DrawThemeBackgroundEx by ordinal 47), a text's extent and the
/// buffered painting's rectangle, bits and outs above 4 GiB.
#[test]
fn theme_drawing_of_a_64_bit_program_above_4_gib_is_whole() {
    let (ctx, mut m) = x64();
    let gdi_call = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), args);
    let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
    let bitmap = gdi_call(&mut m, "CreateCompatibleBitmap", &[dc, 200, 100]);
    gdi_call(&mut m, "SelectObject", &[dc, bitmap]);
    let button = u64::from(handle(Class::Button));
    let (rect, options, words) = (HEAP + 0x100, HEAP + 0x200, put(&mut m, HEAP + 0x300, "Hello"));
    gdi::write_rect_at(&mut m, rect, Rect::new(0, 0, 75, 23)).unwrap();
    // DTBGOPTS (24 bytes in both layouts): DTBG_CLIPRECT and its rectangle.
    m.write_u32_at(options, 24).unwrap();
    m.write_u32_at(options + 4, 1).unwrap();
    gdi::write_rect_at(&mut m, options + 8, Rect::new(0, 0, 40, 23)).unwrap();
    assert_eq!(ux(&ctx, &mut m, "DrawThemeBackground", &[button, dc, 1, 1, rect, rect]), S_OK);
    assert_eq!(ux(&ctx, &mut m, "DrawThemeBackgroundEx", &[button, dc, 1, 1, rect, options]), S_OK);
    assert_eq!(call(&ctx, &mut m, "UxTheme.dll", &ImportName::Ordinal(47), &[button, dc, 1, 1, rect, options]) as u32, S_OK);
    // DTTOPTS (72 bytes in the 64-bit layout: pfnDrawTextCallback at 56,
    // lParam at 64; 64 in the 32-bit one), no flags.
    let text_options = HEAP + 0x400;
    m.write_bytes_at(text_options, &[0; 72]).unwrap();
    m.write_u32_at(text_options, 72).unwrap();
    assert_eq!(ux(&ctx, &mut m, "DrawThemeText", &[button, dc, 1, 1, words, u64::MAX, 0x25, 0, rect]), S_OK);
    assert_eq!(ux(&ctx, &mut m, "DrawThemeTextEx", &[button, dc, 1, 1, words, u64::MAX, 0x25, rect, text_options]), S_OK);
    // GetThemeTextExtent: the same extent as DrawTextW's DT_CALCRECT of
    // the text at a low address.
    let extent = HEAP + 0x500;
    assert_eq!(ux(&ctx, &mut m, "GetThemeTextExtent", &[button, dc, 1, 1, words, u64::MAX, 0x20, rect, extent]), S_OK);
    let low_words = put(&mut m, LOW + 0x300, "Hello");
    let low_extent = LOW + 0x500;
    gdi::write_rect_at(&mut m, LOW + 0x100, Rect::new(0, 0, 75, 23)).unwrap();
    assert_eq!(ux(&ctx, &mut m, "GetThemeTextExtent", &[button, dc, 1, 1, low_words, u64::MAX, 0x20, LOW + 0x100, low_extent]), S_OK);
    let got = gdi::read_rect_at(&mut m, extent).unwrap();
    assert_eq!(Some(got), gdi::read_rect_at(&mut m, low_extent));
    assert!(got.width() > 0 && got.height() > 0, "{got:?}");
    // GetThemeTextMetrics' TEXTMETRICW.
    let metrics = HEAP + 0x600;
    m.write_bytes_at(metrics, &[0xEE; 60]).unwrap();
    assert_eq!(ux(&ctx, &mut m, "GetThemeTextMetrics", &[button, dc, 1, 1, metrics]), S_OK);
    assert_ne!(m.read_u32_at(metrics), Some(0xEEEE_EEEE));
    // BeginBufferedPaint (BPBF_TOPDOWNDIB) of a rectangle above 4 GiB:
    // its DC, the rectangle back, the bits and the row, the alpha set.
    let (area, dc_out, target, bits, row) = (HEAP + 0x700, HEAP + 0x800, HEAP + 0x900, HEAP + 0xA00, HEAP + 0xA08);
    gdi::write_rect_at(&mut m, area, Rect::new(10, 20, 110, 70)).unwrap();
    let paint = ux(&ctx, &mut m, "BeginBufferedPaint", &[dc, area, 2, 0, dc_out]);
    assert_ne!(paint, 0);
    assert_ne!(m.read_u64_at(dc_out), Some(0));
    assert_eq!(ux(&ctx, &mut m, "GetBufferedPaintTargetRect", &[u64::from(paint), target]), S_OK);
    assert_eq!(gdi::read_rect_at(&mut m, target), Some(Rect::new(10, 20, 110, 70)));
    assert_eq!(ux(&ctx, &mut m, "GetBufferedPaintBits", &[u64::from(paint), bits, row]), S_OK);
    let (pixels, row) = (m.read_u64_at(bits).unwrap(), m.read_u32_at(row).unwrap());
    assert!(pixels != 0 && row == 100, "bits {pixels:#x} row {row}");
    assert_eq!(ux(&ctx, &mut m, "BufferedPaintClear", &[u64::from(paint), area]), S_OK);
    assert_eq!(ux(&ctx, &mut m, "BufferedPaintSetAlpha", &[u64::from(paint), area, 255]), S_OK);
    assert_eq!(m.read_u32_at(pixels).map(|p| p >> 24), Some(255));
    assert_eq!(ux(&ctx, &mut m, "EndBufferedPaint", &[u64::from(paint), 0]), S_OK);
    // BeginBufferedAnimation (hwnd, dc, &rect, format, &params,
    // &animation params, &from, &to): none begun, nothing written.
    let (from, to) = (HEAP + 0xB00, HEAP + 0xB08);
    m.write_bytes_at(from, &[0xEE; 16]).unwrap();
    assert_eq!(ux(&ctx, &mut m, "BeginBufferedAnimation", &[0, dc, area, 2, HEAP + 0xC00, HEAP + 0xD00, from, to]), 0);
    assert_eq!(bytes(&mut m, from, 16), vec![0xEE; 16]);
    low_half_untouched(&m);
}

/// DrawThemeParentBackgroundEx(child, dc, flags, &rect) of a rectangle
/// above 4 GiB: the parent's picture clipped to it, the same as with the
/// rectangle at a low address, and not the whole picture none gives.
#[test]
fn a_parent_background_above_4_gib_is_clipped_to_its_whole_rectangle() {
    // The built-in button's procedure and class, and a button window
    // (0x20, 80 by 40) to be the parent.
    const BUTTON_PROC: u32 = 0x7000_0200;
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(BUTTON_PROC, "OTW_ButtonProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ButtonProc".to_string(), BUTTON_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.uxtheme.themed = true;
        shared.gui.classes.push(crate::win32::GuestClass { name: "Button".into(), wndproc: BUTTON_PROC, ..Default::default() });
        let parent = crate::win32::GuestWindow { hwnd: 0x20, class: "Button".into(), wndproc: BUTTON_PROC, visible: true, width: 80, height: 40, ..Default::default() };
        shared.gui.windows.push(parent);
    }
    let mut m = High::new();
    let user = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "USER32.dll", &ImportName::ByName(name.into()), args);
    let gdi_call = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), args);
    let class = put(&mut m, HEAP + 0x10, "Button");
    // A child button over the parent's top-left corner: the parent's
    // edge is under the child's top row and left column.
    let child = user(&mut m, "CreateWindowExW", &[0, class, 0, 0x5000_0000, 0, 0, 40, 20, 0x20, 1, 0, 0]);
    assert_ne!(child, 0, "error {}", ctx.shared.borrow().last_error);
    let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
    let bitmap = gdi_call(&mut m, "CreateCompatibleBitmap", &[dc, 40, 20]);
    gdi_call(&mut m, "SelectObject", &[dc, bitmap]);
    const WHITE: u32 = 0x00FF_FFFF;
    let picture = |m: &mut High, rect: u64| -> Vec<u32> {
        gdi_call(m, "PatBlt", &[dc, 0, 0, 40, 20, 0x00FF_0062]); // WHITENESS
        assert_eq!(ux(&ctx, m, "DrawThemeParentBackgroundEx", &[child, dc, 0, rect]), S_OK);
        let mut pixels = Vec::new();
        for y in 0..20 {
            for x in 0..40 {
                pixels.push(gdi_call(m, "GetPixel", &[dc, x, y]) as u32);
            }
        }
        pixels
    };
    // The child's left quarter.
    let (high_rect, low_rect) = (HEAP + 0x100, LOW + 0x100);
    gdi::write_rect_at(&mut m, high_rect, Rect::new(0, 0, 10, 20)).unwrap();
    gdi::write_rect_at(&mut m, low_rect, Rect::new(0, 0, 10, 20)).unwrap();
    let high = picture(&mut m, high_rect);
    low_half_untouched(&m);
    assert_eq!(high, picture(&mut m, low_rect));
    let whole = picture(&mut m, 0);
    assert_ne!(high, whole, "the parent painted nothing to clip");
    for (i, &pixel) in high.iter().enumerate() {
        let x = i % 40;
        if x >= 10 {
            assert_eq!(pixel, WHITE, "({x}, {}) outside the rectangle", i / 40);
        } else {
            assert_eq!(pixel, whole[i], "({x}, {}) inside the rectangle", i / 40);
        }
    }
}

/// CreateActCtxW of a 64-bit ACTCTX above 4 GiB naming the module's
/// manifest resource: its resource name and module read whole at 32 and
/// 48; a comctl32 6 manifest themes the program.
#[test]
fn an_activation_context_above_4_gib_themes_a_64_bit_program() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let v6 = "<assembly><dependency><dependentAssembly><assemblyIdentity name=\"Microsoft.Windows.Common-Controls\" version=\"6.0.0.0\"/></dependentAssembly></dependency></assembly>";
    super::tests::module_with_manifest(&mut m, 0x40_0000, 101, v6);
    let actctx = HEAP + 0x100;
    m.write_bytes_at(actctx, &[0; 56]).unwrap();
    m.write_u32_at(actctx, 56).unwrap();
    m.write_u32_at(actctx + 4, 0x88).unwrap(); // HMODULE_VALID | RESOURCE_NAME_VALID
    m.write_u64_at(actctx + 32, 101).unwrap();
    m.write_u64_at(actctx + 48, 0x40_0000).unwrap();
    assert!(!super::themed(&ctx));
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("CreateActCtxW".into()), &[actctx]) as u32, crate::win32::sxs::FIRST_HANDLE);
    assert!(super::themed(&ctx));
    low_half_untouched(&m);
}
