//! USER32's text calls take a 64-bit program's strings, RECTs and
//! structures above 4 GiB whole (#2063): DrawText's RECT, MSGBOXPARAMS.
//! Nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn rect(m: &mut High, at: u64) -> [i32; 4] {
    let bytes = m.read_bytes_at(at, 16).unwrap();
    [0, 4, 8, 12].map(|i| i32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// DrawTextA and DrawTextW measure into a RECT above 4 GiB (DT_CALCRECT:
/// its right and bottom written there); the RECT was read and written at
/// its low half.
#[test]
fn draw_text_measures_into_a_rect_above_4_gib() {
    const DT_CALCRECT: u64 = 0x400;
    const DT_SINGLELINE: u64 = 0x20;
    let (ctx, mut m) = x64();
    let hdc = user32(&ctx, &mut m, "GetDC", &[0]);
    assert_ne!(hdc, 0);
    let text = put(&mut m, HEAP + 0x100, b"Hello\0");
    let at = HEAP + 0x200;
    m.write_bytes_at(at, &[0; 16]).unwrap();
    let height = user32(&ctx, &mut m, "DrawTextA", &[hdc, text, u64::MAX, at, DT_CALCRECT | DT_SINGLELINE]);
    assert!(height > 0);
    let measured = rect(&mut m, at);
    assert_eq!((measured[0], measured[1], measured[3]), (0, 0, height as i32));
    assert!(measured[2] > 0, "{measured:?}");
    let wide = put(&mut m, HEAP + 0x300, &[b'H', 0, b'e', 0, b'l', 0, b'l', 0, b'o', 0, 0, 0]);
    let other = HEAP + 0x400;
    m.write_bytes_at(other, &[0; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "DrawTextW", &[hdc, wide, u64::MAX, other, DT_CALCRECT | DT_SINGLELINE]), height);
    assert_eq!(rect(&mut m, other), measured);
    low_half_untouched(&m);
}

/// MessageBoxIndirectA and W read their MSGBOXPARAMS (x64: hwndOwner 8,
/// lpszText 24, lpszCaption 32, dwStyle 40) and its strings above 4 GiB;
/// a box no one can answer gives its first button (MB_YESNO: IDYES).
#[test]
fn message_box_indirect_reads_its_params_and_strings_above_4_gib() {
    let (ctx, mut m) = x64();
    let params = |m: &mut High, at: u64, text: u64, caption: u64, style: u32| {
        m.write_bytes_at(at, &[0; 80]).unwrap();
        m.write_u32_at(at, 80).unwrap();
        m.write_u64_at(at + 24, text).unwrap();
        m.write_u64_at(at + 32, caption).unwrap();
        m.write_u32_at(at + 40, style).unwrap();
        at
    };
    let text = put(&mut m, HEAP + 0x100, b"Text up there\0");
    let caption = put(&mut m, HEAP + 0x200, b"Caption\0");
    let at = params(&mut m, HEAP + 0x300, text, caption, 0x84);
    let read = crate::win32::misc::message_box_params(&mut m, at, false);
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(read, (0, units("Text up there"), units("Caption"), 0x04), "MB_USERICON off");
    assert_eq!(user32(&ctx, &mut m, "MessageBoxIndirectA", &[at]), 6);
    let wide = put(&mut m, HEAP + 0x400, &[b'W', 0, 0x7C, 0x01, 0, 0]);
    let at = params(&mut m, HEAP + 0x500, wide, 0, 0x01);
    assert_eq!(crate::win32::misc::message_box_params(&mut m, at, true), (0, vec![u16::from(b'W'), 0x017C], Vec::new(), 0x01));
    assert_eq!(user32(&ctx, &mut m, "MessageBoxIndirectW", &[at]), 1);
    low_half_untouched(&m);
}
