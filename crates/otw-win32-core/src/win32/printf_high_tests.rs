//! wsprintfA and wvsprintfA with a 64-bit program's arguments (#2063):
//! every argument an 8-byte slot, a string's pointer whole (one at
//! 0x8_0000_0000, whose low half is 0, too), a number from its slot's low
//! 4 bytes. Nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

#[test]
fn wsprintf_takes_a_64_bit_programs_slots_and_strings_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let format = put(&mut m, HEAP + 0x200, b"%s|%d|%u|%x|%c|%s|%ls|%d\0");
    let low_half_zero = put(&mut m, 0x9_0000_0000, b"zero low\0");
    let abc = put(&mut m, HEAP + 0x300, b"abc\0");
    let wide = put(&mut m, HEAP + 0x340, &[b'w', 0, b'i', 0, 0, 0]);
    // (A slot's high half is not the number's: -5 sign-extended, 7 and
    // 0xBEEF with other bits above.)
    let values = [low_half_zero, (-5i64) as u64, 0xFFFF_FFFF_0000_0007, 0x1_0000_BEEF, u64::from(b'q'), abc, wide, 777];
    let expected = "zero low|-5|7|beef|q|abc|wi|777";
    let out = HEAP + 0x100;
    // (As many slots as the call reads: the buffer, the format, 16.)
    let mut args = vec![out, format];
    args.extend_from_slice(&values);
    args.resize(18, 0);
    assert_eq!(user32(&ctx, &mut m, "wsprintfA", &args), expected.len() as u64);
    assert_eq!(crate::win32::read_cstr_at(&mut m, out), expected.as_bytes());
    // wvsprintfA: the va_list's slots up there, 8 bytes each.
    let list = HEAP + 0x400;
    for (index, &value) in values.iter().enumerate() {
        m.write_u64_at(list + 8 * index as u64, value).unwrap();
    }
    let out = HEAP + 0x500;
    assert_eq!(user32(&ctx, &mut m, "wvsprintfA", &[out, format, list]), expected.len() as u64);
    assert_eq!(crate::win32::read_cstr_at(&mut m, out), expected.as_bytes());
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// wsprintfW and wvsprintfW the same, their text UTF-16 (%s wide, %S
/// narrow).
#[test]
fn wsprintfw_takes_a_64_bit_programs_slots_and_strings_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let units = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let format = put(&mut m, HEAP + 0x200, &units("%s|%d|%S|%x"));
    let wide = put(&mut m, 0x9_0000_0000, &units("Żółw"));
    let narrow = put(&mut m, HEAP + 0x300, b"abc\0");
    let values = [wide, (-5i64) as u64, narrow, 0x1_0000_BEEF];
    let expected = units("Żółw|-5|abc|beef");
    let out = HEAP + 0x100;
    let mut args = vec![out, format];
    args.extend_from_slice(&values);
    // (As many slots as the call reads: the buffer, the format, 16.)
    args.resize(18, 0);
    assert_eq!(user32(&ctx, &mut m, "wsprintfW", &args), (expected.len() / 2 - 1) as u64);
    assert_eq!(m.read_bytes_at(out, expected.len()), Some(expected.clone()));
    let list = HEAP + 0x400;
    for (index, &value) in values.iter().enumerate() {
        m.write_u64_at(list + 8 * index as u64, value).unwrap();
    }
    let out = HEAP + 0x500;
    assert_eq!(user32(&ctx, &mut m, "wvsprintfW", &[out, format, list]), (expected.len() / 2 - 1) as u64);
    assert_eq!(m.read_bytes_at(out, expected.len()), Some(expected));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A 32-bit process's slots are 4 bytes, a double's two of them, as
/// before.
#[test]
fn a_32_bit_programs_va_list_has_4_byte_slots() {
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let list = 0x2_0000u32;
    for (index, value) in [5u32, 0x41, 9].into_iter().enumerate() {
        memory.write_u32(list + 4 * index as u32, value).unwrap();
    }
    let text = super::format_printf_slots(&mut memory, b"%d %c %d", &[], Some(u64::from(list)), false, false);
    assert_eq!(text, b"5 A 9");
    let bits = 2.5f64.to_bits();
    let slots = [bits & 0xFFFF_FFFF, bits >> 32, 3];
    assert_eq!(super::format_printf_slots(&mut memory, b"%.1f %d", &slots, None, false, false), b"2.5 3");
    let mut x64 = crate::win32::nt6::testing::Sparse::new(8);
    assert_eq!(super::format_printf_slots(&mut x64, b"%.1f %d", &[bits, 3], None, false, true), b"2.5 3");
}
