//! GrayString's lpData and DrawState's text of a 64-bit program, above
//! 4 GiB, taken whole (#2180): they were read at their low halves, so
//! the text drew nothing. Nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;
const W: u64 = 80;
const H: u64 = 24;
const DST_TEXT: u64 = 1;
const DST_PREFIXTEXT: u64 = 2;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, "USER32.dll", name, args)
}

fn gdi32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, "GDI32.dll", name, args)
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
}

/// A memory DC of a white W x H bitmap compatible with the screen.
fn canvas(ctx: &ApiContext, m: &mut High) -> u64 {
    let screen = user32(ctx, m, "GetDC", &[0]);
    let dc = gdi32(ctx, m, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi32(ctx, m, "CreateCompatibleBitmap", &[screen, W, H]);
    assert_ne!(gdi32(ctx, m, "SelectObject", &[dc, bitmap]), 0);
    gdi32(ctx, m, "PatBlt", &[dc, 0, 0, W, H, 0x00FF_0062]); // WHITENESS
    dc
}

/// The pixels of `dc` that are no longer white.
fn drawn(ctx: &ApiContext, m: &mut High, dc: u64) -> usize {
    (0..W * H).filter(|i| gdi32(ctx, m, "GetPixel", &[dc, i % W, i / W]) & 0xFF_FFFF != 0xFF_FFFF).count()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// GrayStringA and GrayStringW without an output procedure: lpData the
/// text above 4 GiB, its size measured from it (cx, cy 0) and drawn; up
/// to its NUL (nCount 0) and counted. Read at its low half it was empty,
/// so nothing was measured and the call was FALSE.
#[test]
fn gray_string_reads_its_text_above_4_gib() {
    let (ctx, mut m) = x64();
    let text = put(&mut m, HEAP + 0x100, b"Grey\0");
    for count in [0, 4] {
        let dc = canvas(&ctx, &mut m);
        assert_ne!(user32(&ctx, &mut m, "GrayStringA", &[dc, 0, 0, text, count, 2, 2, 0, 0]), 0, "A, count {count}");
        assert!(drawn(&ctx, &mut m, dc) > 0, "A, count {count}");
    }
    let text = put(&mut m, HEAP + 0x200, &wide("Grey"));
    let dc = canvas(&ctx, &mut m);
    assert_ne!(user32(&ctx, &mut m, "GrayStringW", &[dc, 0, 0, text, 0, 2, 2, 0, 0]), 0, "W");
    assert!(drawn(&ctx, &mut m, dc) > 0, "W");
    low_half_untouched(&m);
}

/// DrawStateA and DrawStateW of a text (DST_TEXT, DST_PREFIXTEXT): lData
/// the text above 4 GiB, up to its NUL (wData 0) and counted, drawn.
#[test]
fn draw_state_reads_its_text_above_4_gib() {
    let (ctx, mut m) = x64();
    let ansi = put(&mut m, HEAP + 0x100, b"&State\0");
    let units = put(&mut m, HEAP + 0x200, &wide("&State"));
    for (name, text) in [("DrawStateA", ansi), ("DrawStateW", units)] {
        for (length, kind) in [(0, DST_TEXT), (6, DST_PREFIXTEXT)] {
            let dc = canvas(&ctx, &mut m);
            assert_eq!(user32(&ctx, &mut m, name, &[dc, 0, 0, text, length, 2, 2, 0, 0, kind]), 1, "{name} {length}");
            assert!(drawn(&ctx, &mut m, dc) > 0, "{name} {length}");
        }
    }
    low_half_untouched(&m);
}
