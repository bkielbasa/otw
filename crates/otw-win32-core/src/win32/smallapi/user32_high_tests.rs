//! USER32's small functions take a 64-bit program's pointers whole
//! (#2028): CharToOemBuff and OemToCharBuff read and wrote their texts at
//! the low halves, GetClipCursor took a RECT whose low half is 0 for NULL,
//! and LookupIconIdFromDirectory and GetWindowModuleFileName handed their
//! directory and buffer on cut. Every pointer is at 0x8_0000_0000 or above
//! (the first at its start, its low half 0); nothing lands in the low
//! 64 KiB.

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

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, "USER32.dll", name, args)
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn oem_conversions_read_and_write_their_texts_whole() {
    let (ctx, mut m) = x64();
    let (from, to) = (HEAP, HEAP + 0x100);
    m.write_bytes_at(from, b"Hello").unwrap();
    assert_eq!(user32(&ctx, &mut m, "CharToOemBuffA", &[from, to, 5]), 1);
    assert_eq!(m.read_bytes_at(to, 5).unwrap(), b"Hello");
    assert_eq!(user32(&ctx, &mut m, "OemToCharBuffA", &[from, to + 0x10, 5]), 1);
    assert_eq!(m.read_bytes_at(to + 0x10, 5).unwrap(), b"Hello");
    assert_eq!(user32(&ctx, &mut m, "OemToCharBuffW", &[from, to + 0x20, 5]), 1);
    let units: Vec<u8> = "Hello".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(m.read_bytes_at(to + 0x20, 10).unwrap(), units);
    let wide = HEAP + 0x200;
    m.write_bytes_at(wide, &units).unwrap();
    assert_eq!(user32(&ctx, &mut m, "CharToOemBuffW", &[wide, to + 0x40, 5]), 1);
    assert_eq!(m.read_bytes_at(to + 0x40, 5).unwrap(), b"Hello");
    low_half_untouched(&m);
}

#[test]
fn clip_cursor_icon_directories_and_module_names_are_whole() {
    let (ctx, mut m) = x64();
    // A RECT at the heap's start is no NULL: the virtual screen.
    let rect = HEAP;
    assert_eq!(user32(&ctx, &mut m, "GetClipCursor", &[rect]), 1);
    let right = m.read_u32_at(rect + 8).unwrap() as i32 - m.read_u32_at(rect).unwrap() as i32;
    assert_eq!(u64::from(right as u32), user32(&ctx, &mut m, "GetSystemMetrics", &[78]), "SM_CXVIRTUALSCREEN wide");
    // A GRPICONDIR of two entries (16 and 32 pixels, ids 3 and 7): the
    // display's 32 is id 7.
    let mut directory = vec![0, 0, 1, 0, 2, 0];
    for (side, id) in [(16u8, 3u16), (32, 7)] {
        directory.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0]);
        directory.extend_from_slice(&id.to_le_bytes());
    }
    let at = HEAP + 0x100;
    m.write_bytes_at(at, &directory).unwrap();
    assert_eq!(user32(&ctx, &mut m, "LookupIconIdFromDirectory", &[at, 1]), 7);
    // No window: the program's own file, as GetModuleFileNameW gives it.
    let (named, expected) = (HEAP + 0x1000, HEAP + 0x2000);
    let length = call(&ctx, &mut m, "KERNEL32.dll", "GetModuleFileNameW", &[0, expected, 260]);
    assert_eq!(user32(&ctx, &mut m, "GetWindowModuleFileNameW", &[0, named, 260]), length);
    let bytes = (length as usize + 1) * 2;
    assert_eq!(m.read_bytes_at(named, bytes), m.read_bytes_at(expected, bytes));
    low_half_untouched(&m);
}
