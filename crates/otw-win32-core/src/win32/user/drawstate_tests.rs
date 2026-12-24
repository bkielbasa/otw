//! DrawStateW and DrawStateA of a text, as Windows draws it (#2003, probe
//! state2003: Lazarus's TBitBtn draws its caption with it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::painting::{draw_state_text_flags, DSS_DISABLED, DSS_HIDEPREFIX, DSS_PREFIXONLY, DST_PREFIXTEXT, DST_TEXT};
use super::*;
use crate::win32::nt6::testing::Sparse;

const W: u32 = 60;
const H: u32 = 24;
// (Above the heap, which the canvases' pixels come from.)
const TEXT: u32 = 0x00F0_0000;
const ANSI: u32 = 0x00F0_0100;
const RECT: u32 = 0x00F0_0200;
const BMI: u32 = 0x00F0_0300;
const BITS: u32 = 0x00F0_0400;
/// The canvas's grey (no system colour: a disabled text's white shows).
const FILL: u32 = 0x00C8_C8C8;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "USER32.dll", name, args)
}

/// A memory DC of a 32-bit DIB of W x H, grey, text blue, background red.
fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let header: Vec<u8> = [40u32, W, (-(H as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1, 0, 32, 0]).chain([0; 24]).collect();
    memory.write_bytes(BMI, &header).unwrap();
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, BMI, 0, BITS, 0, 0]);
    gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
    let brush = gdi(ctx, memory, "CreateSolidBrush", &[FILL]);
    let old = gdi(ctx, memory, "SelectObject", &[dc, brush]);
    gdi(ctx, memory, "PatBlt", &[dc, 0, 0, W, H, 0x00F0_0021]);
    gdi(ctx, memory, "SelectObject", &[dc, old]);
    gdi(ctx, memory, "SetTextColor", &[dc, 0x00FF_0000]);
    gdi(ctx, memory, "SetBkColor", &[dc, 0x0000_00FF]);
    dc
}

fn pixels(ctx: &ApiContext, memory: &mut Sparse, dc: u32) -> Vec<u32> {
    (0..W * H).map(|i| gdi(ctx, memory, "GetPixel", &[dc, i % W, i / W])).collect()
}

fn put_text(memory: &mut Sparse, text: &str) {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(TEXT, &units).unwrap();
    memory.write_bytes(ANSI, &[text.as_bytes(), &[0]].concat()).unwrap();
}

/// DrawStateW of TEXT on a new canvas in `mode`: its value, the pixels,
/// and the DC's text colour, background colour and mode afterwards.
fn state(ctx: &ApiContext, memory: &mut Sparse, mode: u32, wdata: u32, cx: u32, cy: u32, flags: u32) -> (u32, Vec<u32>, [u32; 3]) {
    let dc = canvas(ctx, memory);
    gdi(ctx, memory, "SetBkMode", &[dc, mode]);
    let value = user(ctx, memory, "DrawStateW", &[dc, 0, 0, TEXT, wdata, 4, 6, cx, cy, flags]);
    let after = [gdi(ctx, memory, "GetTextColor", &[dc]), gdi(ctx, memory, "GetBkColor", &[dc]), gdi(ctx, memory, "GetBkMode", &[dc])];
    (value, pixels(ctx, memory, dc), after)
}

/// DrawTextW of TEXT at (4, 6) with DT_NOCLIP on a new canvas in `mode`.
fn draw_text(ctx: &ApiContext, memory: &mut Sparse, mode: u32, length: u32, flags: u32) -> Vec<u32> {
    let dc = canvas(ctx, memory);
    gdi(ctx, memory, "SetBkMode", &[dc, mode]);
    memory.write_bytes(RECT, &[4i32, 6, 4, 6].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    user(ctx, memory, "DrawTextW", &[dc, TEXT, length, RECT, flags | 0x100]);
    pixels(ctx, memory, dc)
}

/// Windows: DST_PREFIXTEXT is DrawTextW with DT_NOCLIP (on one line);
/// DST_TEXT adds DT_NOPREFIX; DSS_HIDEPREFIX and DSS_PREFIXONLY are
/// DT_HIDEPREFIX and DT_PREFIXONLY.
#[test]
fn draw_states_text_flags_are_draw_texts() {
    assert_eq!(draw_state_text_flags(DST_PREFIXTEXT), 0x120);
    assert_eq!(draw_state_text_flags(DST_TEXT), 0x920);
    assert_eq!(draw_state_text_flags(DST_PREFIXTEXT | DSS_HIDEPREFIX), 0x10_0120);
    assert_eq!(draw_state_text_flags(DST_PREFIXTEXT | DSS_PREFIXONLY | DSS_DISABLED), 0x20_0120);
}

/// Windows (state2003): a normal text is DrawTextW's picture at the
/// point, in the DC's colours and background mode, whatever cx and cy
/// (no clipping); wData is the length, 0 up to the NUL; the DC's colours
/// and mode stay; TRUE. With 4- and 8-byte pointers.
#[test]
fn a_normal_text_is_draw_texts_picture_at_the_point() {
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr);
        put_text(&mut memory, "&Ok");
        for mode in [1u32, 2] {
            let (value, drawn, after) = state(&ctx, &mut memory, mode, 0, 0, 0, DST_PREFIXTEXT);
            assert_eq!(value, 1);
            assert_eq!(after, [0x00FF_0000, 0x0000_00FF, mode], "the DC's colours and mode stay");
            assert!(drawn.iter().any(|&c| c != FILL), "nothing drawn ({ptr}, mode {mode})");
            assert!(drawn == draw_text(&ctx, &mut memory, mode, u32::MAX, 0x20), "not DrawTextW's ({ptr}, mode {mode})");
            assert!(state(&ctx, &mut memory, mode, 3, 0, 0, DST_PREFIXTEXT).1 == drawn, "wData 3");
            assert!(state(&ctx, &mut memory, mode, 0, 8, 6, DST_PREFIXTEXT).1 == drawn, "cx and cy do not clip");
            let two = state(&ctx, &mut memory, mode, 2, 0, 0, DST_PREFIXTEXT).1;
            assert!(two == draw_text(&ctx, &mut memory, mode, 2, 0x20), "wData 2");
            assert!(two != drawn);
            let plain = state(&ctx, &mut memory, mode, 0, 0, 0, DST_TEXT).1;
            assert!(plain == draw_text(&ctx, &mut memory, mode, u32::MAX, 0x820), "DST_TEXT shows the '&'");
            let hidden = state(&ctx, &mut memory, mode, 0, 0, 0, DST_PREFIXTEXT | DSS_HIDEPREFIX).1;
            assert!(hidden == draw_text(&ctx, &mut memory, mode, u32::MAX, 0x10_0020), "DSS_HIDEPREFIX");
        }
    }
}

/// Windows (state2003): wData -1 and an empty text draw nothing and are
/// TRUE; an icon, a bitmap or an output procedure is not drawn (FALSE).
#[test]
fn no_text_draws_nothing_and_is_true() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    put_text(&mut memory, "&Ok");
    let (value, drawn, _) = state(&ctx, &mut memory, 1, u32::MAX, 0, 0, DST_PREFIXTEXT);
    assert_eq!(value, 1);
    assert!(drawn.iter().all(|&c| c == FILL));
    put_text(&mut memory, "");
    let (value, drawn, _) = state(&ctx, &mut memory, 2, 0, 0, 0, DST_PREFIXTEXT);
    assert_eq!(value, 1);
    assert!(drawn.iter().all(|&c| c == FILL));
    assert_eq!(state(&ctx, &mut memory, 1, 0, 0, 0, 3).0, 0, "DST_ICON");
}

/// Windows (state2003): a disabled text is embossed: COLOR_3DSHADOW
/// where the text is, COLOR_3DHILIGHT one pixel right and down where the
/// shadow is not; nothing else, in either background mode; the DC's
/// colours and mode stay. 32- and 64-bit.
#[test]
fn a_disabled_text_is_embossed_in_the_3d_colours() {
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr);
        put_text(&mut memory, "&Ok");
        let hilight = user(&ctx, &mut memory, "GetSysColor", &[20]);
        let shadow = user(&ctx, &mut memory, "GetSysColor", &[16]);
        let (value, drawn, after) = state(&ctx, &mut memory, 1, 0, 0, 0, DST_PREFIXTEXT | DSS_DISABLED);
        assert_eq!(value, 1);
        assert_eq!(after, [0x00FF_0000, 0x0000_00FF, 1]);
        assert!(drawn.iter().all(|&c| c == FILL || c == hilight || c == shadow), "{ptr}: other colours");
        let at = |c: u32| -> Vec<(u32, u32)> { (0..W * H).filter(|&i| drawn[i as usize] == c).map(|i| (i % W, i / W)).collect() };
        let (light, dark) = (at(hilight), at(shadow));
        assert!(!dark.is_empty() && !light.is_empty());
        for &(x, y) in &dark {
            let below = ((x + 1) as usize) + ((y + 1) * W) as usize;
            assert!(drawn[below] == hilight || drawn[below] == shadow, "{ptr}: no highlight under ({x}, {y})");
        }
        assert!(light.iter().all(|&(x, y)| x > 0 && y > 0 && drawn[((x - 1) + (y - 1) * W) as usize] == shadow), "{ptr}: a highlight of nothing");
        let opaque = state(&ctx, &mut memory, 2, 0, 0, 0, DST_PREFIXTEXT | DSS_DISABLED).1;
        assert!(opaque == drawn, "{ptr}: no background in OPAQUE mode");
    }
}

/// DrawStateA draws the text in the code page as DrawStateW.
#[test]
fn draw_state_a_is_draw_state_w() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    put_text(&mut memory, "&Ok");
    let wide = state(&ctx, &mut memory, 1, 0, 0, 0, DST_PREFIXTEXT).1;
    let dc = canvas(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetBkMode", &[dc, 1]);
    assert_eq!(user(&ctx, &mut memory, "DrawStateA", &[dc, 0, 0, ANSI, 0, 4, 6, 0, 0, DST_PREFIXTEXT]), 1);
    assert!(pixels(&ctx, &mut memory, dc) == wide);
}
