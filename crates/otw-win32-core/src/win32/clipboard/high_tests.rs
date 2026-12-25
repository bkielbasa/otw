//! The clipboard's format calls take a 64-bit program's pointers whole
//! (#2028): GetUpdatedClipboardFormats wrote its array and count,
//! GetPriorityClipboardFormat read its list, and GetClipboardFormatName
//! wrote the name, all at the low halves. Every pointer is at
//! 0x8_0000_0000 or above (the first at its start, its low half 0);
//! nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

/// `name` called as a 64-bit program calls it: the narrow arguments, the
/// whole ones in flight.
fn user32(ctx: &ApiContext, m: &mut High, name: &str, whole: &[u64]) -> u32 {
    let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    let count = arg_count(name).unwrap_or_else(|| panic!("{name}"));
    crate::win32::x64::as_call(ctx, whole, || dispatch(ctx, m, name, &narrow, count)).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn format_lists_and_names_are_read_and_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let id = id_of(&ctx, &ClipFormat::Named("html format".into()));
    let name = HEAP;
    assert_eq!(user32(&ctx, &mut m, "GetClipboardFormatNameW", &[u64::from(id), name, 64]), 11);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, name)), "html format");
    assert_eq!(user32(&ctx, &mut m, "GetClipboardFormatNameA", &[u64::from(id), name + 0x100, 64]), 11);
    assert_eq!(read_cstr_at_whole(&mut m, name + 0x100), b"html format");
    set_text(&ctx, &mut m, 0, b"x");
    let (array, count) = (HEAP + 0x200, HEAP + 0x300);
    assert_eq!(user32(&ctx, &mut m, "GetUpdatedClipboardFormats", &[array, 2, count]), 0);
    assert_eq!(m.read_u32_at(count), Some(4));
    assert_eq!(user32(&ctx, &mut m, "GetUpdatedClipboardFormats", &[array, 8, count]), 1);
    assert_eq!(m.read_u32_at(array), Some(1), "CF_TEXT first");
    // The program's list: a format there is not, then CF_UNICODETEXT.
    let list = HEAP + 0x1_0000_0000;
    m.write_bytes_at(list, &[0xC123u32, 13].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetPriorityClipboardFormat", &[list, 2]), 13);
    low_half_untouched(&m);
}

/// DragQueryFileW and A (SHELL32's) write the name into a buffer whose low
/// half is 0 whole.
#[test]
fn dropped_names_are_written_whole() {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let drop = super::test_support::global(&ctx, &mut m, &dropfiles(&["C:\\a.txt", "C:\\b"], (0, 0), true));
    let call = |m: &mut High, name: &str, args: &[u64]| {
        let outcome = SystemCalls::call(&ctx, m, "SHELL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    };
    assert_eq!(call(&mut m, "DragQueryFileW", &[u64::from(drop), 0, HEAP, 64]), 8);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, HEAP)), "C:\\a.txt");
    assert_eq!(call(&mut m, "DragQueryFileA", &[u64::from(drop), 1, HEAP + 0x100, 64]), 4);
    assert_eq!(read_cstr_at_whole(&mut m, HEAP + 0x100), b"C:\\b");
    low_half_untouched(&m);
}

fn read_cstr_at_whole(m: &mut High, at: u64) -> Vec<u8> {
    crate::win32::read_cstr_at(m, at)
}
