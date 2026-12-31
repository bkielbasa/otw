//! BUTTON's radio button and check box as Qt's windowsvista style asks
//! for and draws them (#1970, OBS Studio's wizard), against Windows'
//! answers (`testdata/radio1970-windows.txt`, radio1970.c, Server 2025).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::look::Class;
use super::*;
use crate::win32::nt6::testing::Sparse;

const BP_RADIOBUTTON: u32 = 2;
const BP_CHECKBOX: u32 = 3;

fn ux(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "UxTheme.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A 13x13 32-bit top-down DIB section selected into a memory DC, every
/// pixel `fill`: (dc, bits).
pub(super) fn section(ctx: &ApiContext, memory: &mut Sparse, fill: u32) -> (u32, u32) {
    let header: Vec<u8> = [40u32, 13, (-13i32) as u32]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes()))
        .chain([0u8; 24])
        .collect();
    memory.write_bytes(0x1000, &header).unwrap();
    let dc = gdi_call(ctx, memory, "CreateCompatibleDC", &[0]);
    let dib = gdi_call(ctx, memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
    gdi_call(ctx, memory, "SelectObject", &[dc, dib]);
    let bits = memory.read_u32(0x1100).unwrap();
    for i in 0..169 {
        memory.write_u32(bits + 4 * i, fill).unwrap();
    }
    (dc, bits)
}

/// The 169 pixels DrawThemeBackgroundEx(DTBG_CLIPRECT) of the part into
/// 13x13 leaves in a section filled with `fill` first.
fn drawn(ctx: &ApiContext, memory: &mut Sparse, part: u32, state: u32, fill: u32) -> Vec<u32> {
    let (dc, bits) = section(ctx, memory, fill);
    gdi::write_rect(memory, 0x300, Rect::new(0, 0, 13, 13));
    memory.write_u32(0x320, 24).unwrap();
    memory.write_u32(0x324, 1).unwrap();
    gdi::write_rect(memory, 0x328, Rect::new(0, 0, 13, 13));
    assert_eq!(ux(ctx, memory, "DrawThemeBackgroundEx", &[handle(Class::Button), dc, part, state, 0x300, 0x320]), S_OK);
    (0..169).map(|i| memory.read_u32(bits + 4 * i).unwrap()).collect()
}

pub(super) fn themed() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().uxtheme.themed = true;
    ctx
}

/// Windows' line `"{kind} part={part} state={state} …"`.
fn windows_line(kind: &str, part: u32, state: u32, rest: &str) -> &'static str {
    const WINDOWS: &str = include_str!("../testdata/radio1970-windows.txt");
    let head = format!("{kind} part={part} state={state} {rest}");
    WINDOWS.lines().find(|line| line.starts_with(&head)).unwrap_or_else(|| panic!("no Windows line {head}"))
}

/// `name=N` of a Windows line.
fn field(line: &str, name: &str) -> usize {
    line.split(' ').find_map(|f| f.strip_prefix(name)?.strip_prefix('=')?.parse().ok()).unwrap_or_else(|| panic!("{name} in {line}"))
}

#[test]
fn sizes_and_transparency_as_windows() {
    let ctx = themed();
    let mut m = Sparse::new(4);
    let theme = handle(Class::Button);
    for part in [BP_RADIOBUTTON, BP_CHECKBOX] {
        for state in 1..=8 {
            let size = windows_line("size", part, state, "");
            assert!(size.contains("true=0/13x13") && size.contains("draw100x40=0/13x13"), "{size}");
            for (kind, rect) in [(1, 0), (2, 0x300)] {
                gdi::write_rect(&mut m, 0x300, Rect::new(0, 0, 100, 40));
                assert_eq!(ux(&ctx, &mut m, "GetThemePartSize", &[theme, 0, part, state, rect, kind, 0x400]), S_OK);
                assert_eq!((m.read_u32(0x400).unwrap(), m.read_u32(0x404).unwrap()), (13, 13), "part {part} state {state} size {kind}");
            }
            assert_eq!(windows_line("transparent", part, state, ""), format!("transparent part={part} state={state} 1"));
            assert_eq!(ux(&ctx, &mut m, "IsThemeBackgroundPartiallyTransparent", &[theme, part, state]), 1);
        }
    }
}

/// Qt's windowsvista style draws a radio button or check box into its
/// backing store, or into a 32-bit buffer cleared to 0 whose alpha it
/// then reads as premultiplied (#1970, OBS Studio's wizard). Windows'
/// part comes opaque where it is: alpha 255 over the opaque section's
/// every pixel, and over the cleared one some pixels opaque, some left
/// clear, as the counts of radio1970 say. GDI's alpha 0 there was a part
/// Qt took for nothing to draw.
#[test]
fn parts_come_opaque_into_a_section_with_alpha() {
    let ctx = themed();
    let mut m = Sparse::new(4);
    for part in [BP_RADIOBUTTON, BP_CHECKBOX] {
        for state in 1..=8 {
            let opaque = windows_line("draw", part, state, "on=opaque");
            assert_eq!(field(opaque, "alpha255"), 169, "{opaque}");
            let pixels = drawn(&ctx, &mut m, part, state, 0xFFF0_F0F0);
            assert!(pixels.iter().all(|p| p >> 24 == 255), "part {part} state {state} over opaque: {pixels:08x?}");

            let clear = windows_line("draw", part, state, "on=clear");
            assert!(field(clear, "alpha255") > 0 && field(clear, "alpha0") > 0, "{clear}");
            let pixels = drawn(&ctx, &mut m, part, state, 0);
            let solid = pixels.iter().filter(|p| *p >> 24 == 255).count();
            let empty = pixels.iter().filter(|p| *p >> 24 == 0).count();
            // OTW draws no partial alpha: Windows' antialiased edge pixels
            // (alpha-other) come opaque or clear here, so the opaque count
            // lies between Windows' opaque count and opaque plus partial,
            // and OTW leaves at least as many pixels clear as Windows
            // (its round shapes are a little smaller at the edge).
            let (win_opaque, win_clear, win_partial) = (field(clear, "alpha255"), field(clear, "alpha0"), field(clear, "alpha-other"));
            assert_eq!(win_opaque + win_clear + win_partial, 169, "{clear}");
            assert!((win_opaque..=win_opaque + win_partial).contains(&solid), "part {part} state {state}: {solid} opaque, Windows {clear}");
            assert!(empty >= win_clear && solid + empty == 169, "part {part} state {state}: {solid} opaque, {empty} clear, Windows {clear}");
            // Premultiplied: no channel above its alpha (what was not
            // drawn stays 0).
            for p in &pixels {
                let a = p >> 24;
                assert!((p >> 16) & 0xFF <= a && (p >> 8) & 0xFF <= a && p & 0xFF <= a, "part {part} state {state}: {p:08x}");
            }
            // The corners of the round radio button are left.
            if part == BP_RADIOBUTTON {
                assert_eq!(pixels[0], 0, "state {state}");
            }
        }
    }
}

/// Only DrawThemeBackground's part: GDI drawing into the same section
/// still leaves alpha 0 (#264), and a later GDI call is not made opaque.
#[test]
fn gdi_after_the_part_keeps_alpha_zero() {
    let ctx = themed();
    let mut m = Sparse::new(4);
    let (dc, bits) = section(&ctx, &mut m, 0);
    gdi::write_rect(&mut m, 0x300, Rect::new(0, 0, 13, 13));
    assert_eq!(ux(&ctx, &mut m, "DrawThemeBackground", &[handle(Class::Button), dc, BP_RADIOBUTTON, 1, 0x300, 0]), S_OK);
    assert_eq!(m.read_u32(bits + 4 * (6 * 13 + 6)).unwrap() >> 24, 255);
    let pen = gdi_call(&ctx, &mut m, "GetStockObject", &[7]); // BLACK_PEN
    gdi_call(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi_call(&ctx, &mut m, "SetPixel", &[dc, 6, 6, 0x0000_00FF]);
    assert_eq!(m.read_u32(bits + 4 * (6 * 13 + 6)).unwrap(), 0x00FF_0000);
}
