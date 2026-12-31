//! The `printf_p` family's numbered parameters (`%2$s`): Audacity 4
//! formats with `__stdio_common_vsprintf_p` as it starts (#1851's chain).
//! In a 64-bit process every parameter is one 8-byte slot of the
//! `va_list`; in a 32-bit one a double or a 64-bit integer takes two
//! 4-byte slots, so where a parameter is depends on the sizes of those
//! before it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const FMT: u32 = 0x1000;
const VA: u32 = 0x2000;
const OUT: u32 = 0x3000;

fn text(memory: &mut Sparse, fmt: &str, positional: bool) -> String {
    let units: Vec<u16> = fmt.encode_utf16().collect();
    let out = format_from(memory, &units, VA, false, false, locale::Ctype::C, b'.', &mut false, positional).unwrap();
    String::from_utf16_lossy(&out)
}

/// The parameters "abc", 7 and 1.5, each in its slot of a 64-bit
/// `va_list`.
fn wide_list() -> Sparse {
    let mut m = Sparse::new(8);
    m.write_bytes(0x4000, b"abc\0").unwrap();
    m.write_u64(VA, 0x4000).unwrap();
    m.write_u64(VA + 8, 7).unwrap();
    m.write_u64(VA + 16, 1.5f64.to_bits()).unwrap();
    m
}

#[test]
fn numbered_parameters_are_taken_where_their_numbers_say_64() {
    let mut m = wide_list();
    assert_eq!(text(&mut m, "%3$.1f %1$s %2$d %1$s", true), "1.5 abc 7 abc");
    // A width and a precision numbered too.
    assert_eq!(text(&mut m, "[%1$*2$s]", true), "[    abc]");
    assert_eq!(text(&mut m, "[%3$.*2$f]", true), "[1.5000000]");
    assert_eq!(text(&mut m, "100%% %2$d", true), "100% 7");
    // A format with no numbers is taken in order.
    assert_eq!(text(&mut m, "%s %d", true), "abc 7");
}

#[test]
fn numbered_parameters_are_taken_where_their_numbers_say_32() {
    // 7, 1.5 (two slots), "abc", -3 as a long long (two slots).
    let mut m = Sparse::new(4);
    m.write_bytes(0x4000, b"abc\0").unwrap();
    let half = 1.5f64.to_bits();
    let slots = [7u32, half as u32, (half >> 32) as u32, 0x4000, (-3i64) as u32, u32::MAX];
    for (i, slot) in slots.iter().enumerate() {
        m.write_u32(VA + 4 * i as u32, *slot).unwrap();
    }
    assert_eq!(text(&mut m, "%4$lld %3$s %2$.2f %1$d", true), "-3 abc 1.50 7");
}

#[test]
fn the_plain_family_reads_no_numbers() {
    let mut m = wide_list();
    assert_eq!(text(&mut m, "%s %d", false), "abc 7");
    assert_eq!(text(&mut m, "%2$d", false), "$d");
}

#[test]
fn vsprintf_p_writes_the_text_as_vsprintf_does() {
    let ctx = ApiContext::default();
    let mut m = crate::win32::ucrt::tests::Sparse::default();
    m.write_bytes(FMT, b"%2$s-%1$d\0").unwrap();
    m.write_bytes(0x4000, b"x\0").unwrap();
    m.write_bytes(VA, &5u64.to_le_bytes()).unwrap();
    m.write_bytes(VA + 8, &0x4000u64.to_le_bytes()).unwrap();
    let n = crate::win32::ucrt::call(&ctx, &mut m, "__stdio_common_vsprintf_p", &[0, u64::from(OUT), 64, u64::from(FMT), 0, u64::from(VA)]).unwrap();
    assert_eq!(n.wide.or(Some(u64::from(n.value))), Some(3));
    assert_eq!(crate::win32::read_cstr(&mut m, OUT), b"x-5");
    // The length it needs, with no buffer.
    let n = crate::win32::ucrt::call(&ctx, &mut m, "__stdio_common_vsprintf_p", &[0, 0, 0, u64::from(FMT), 0, u64::from(VA)]).unwrap();
    assert_eq!(n.wide.or(Some(u64::from(n.value))), Some(3));
    assert_eq!(crate::win32::ucrt::arg_count("__stdio_common_vswprintf_p"), Some(6));
}
