//! The calls with a 64-bit value by value (`split_args`: a POINT, a
//! LARGE_INTEGER, a ULONGLONG), which the subsystem takes as two 32-bit
//! halves, take a 64-bit program's pointers whole (#2094): their narrow
//! argument list is one longer than the program's, and `whole_arg` found
//! no match and cut every pointer of the call, before the split value and
//! after it. The whole arguments are now laid out as the narrow ones.
//!
//! Each pointer is at 0x8_0000_0000 and up (the first at the very start,
//! whose low half is 0: no NULL); nothing is written in the low 64 KiB.
//! OSVERSIONINFOEXW: dwOSVersionInfoSize at 0, dwMajorVersion at 4,
//! dwMinorVersion at 8 (DWORDs, the same in both widths); RECT: four
//! LONGs; SetFilePointerEx's new position: a LARGE_INTEGER, 8 bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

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

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn whole_arguments_are_laid_out_as_the_narrow_ones_around_a_split_value() {
    // PtInRect(rect, POINT): the narrow (rect, x, y).
    let laid = super::laid_out_as_narrow(vec![HEAP + 8, 0x0000_0007_0000_0003], &[1]);
    assert_eq!(laid, [HEAP + 8, 3, 7]);
    // Two split values (LockRegion's offset and count), and none.
    let laid = super::laid_out_as_narrow(vec![HEAP, 0x1_0000_0002, 0x3_0000_0004, 5], &[1, 2]);
    assert_eq!(laid, [HEAP, 2, 1, 4, 3, 5]);
    assert_eq!(super::laid_out_as_narrow(vec![HEAP, 1], &[]), [HEAP, 1]);
    // A call with every argument under 4 GiB keeps none.
    assert!(super::laid_out_as_narrow(Vec::new(), &[1]).is_empty());
}

/// PtInRect's rectangle before the POINT, VerifyVersionInfoW's,
/// VerifyVersionInfoA's and RtlVerifyVersionInfo's structure before the
/// condition mask: read whole (a structure at an address whose low half is
/// 0 was read at 0, and the call said "no").
#[test]
fn a_rectangle_or_version_structure_before_a_split_value_is_read_whole() {
    let (ctx, mut m) = x64();
    let rect = HEAP;
    for (i, value) in [0i32, 0, 10, 10].into_iter().enumerate() {
        m.write_u32_at(rect + 4 * i as u64, value as u32).unwrap();
    }
    let point = |x: u32, y: u32| u64::from(y) << 32 | u64::from(x);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "PtInRect", &[rect, point(5, 5)]), 1);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "PtInRect", &[rect, point(20, 5)]), 0);
    // VER_MAJORVERSION | VER_MINORVERSION, VER_GREATER_EQUAL for both.
    let info = HEAP + 0x1_0000;
    m.write_u32_at(info, 284).unwrap();
    m.write_u32_at(info + 4, 6).unwrap();
    let mask = 3 << 3 | 3;
    for name in ["VerifyVersionInfoW", "VerifyVersionInfoA"] {
        assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", name, &[info, 3, mask]), 1, "{name} 6.0");
    }
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlVerifyVersionInfo", &[info, 3, mask]), 0, "STATUS_SUCCESS");
    m.write_u32_at(info + 4, 99).unwrap();
    for name in ["VerifyVersionInfoW", "VerifyVersionInfoA"] {
        assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", name, &[info, 3, mask]), 0, "{name} 99.0");
    }
    // STATUS_REVISION_MISMATCH.
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlVerifyVersionInfo", &[info, 3, mask]) as u32, 0xC000_0059);
    low_half_untouched(&m);
}

/// SetFilePointerEx's new position, after the distance's two halves: 8
/// bytes at its whole address (one at the heap's start, low half 0, is
/// written: no NULL), none at NULL.
#[test]
fn set_file_pointer_ex_writes_the_new_position_whole() {
    let (ctx, mut m) = x64();
    let _root = crate::win32::crt::TestDir::drive("high2094").kept();
    let name = HEAP + 0x100;
    unicode::write_wide_at(&mut m, name, &"C:\\split.txt".encode_utf16().collect::<Vec<_>>(), true);
    let k32 = |ctx: &ApiContext, m: &mut High, f: &str, args: &[u64]| call(ctx, m, "KERNEL32.dll", f, args);
    let file = k32(&ctx, &mut m, "CreateFileW", &[name, 0xC000_0000, 0, 0, 2, 0x80, 0]);
    assert_ne!(file as u32, u32::MAX, "CreateFileW: error {}", ctx.shared.borrow().last_error);
    m.write_bytes_at(HEAP + 0x200, b"0123456789").unwrap();
    assert_eq!(k32(&ctx, &mut m, "WriteFile", &[file, HEAP + 0x200, 10, HEAP + 0x300, 0]), 1);
    let new_at = HEAP;
    m.write_u64_at(new_at, u64::MAX).unwrap();
    // FILE_BEGIN + 4.
    assert_eq!(k32(&ctx, &mut m, "SetFilePointerEx", &[file, 4, new_at, 0]), 1);
    assert_eq!(m.read_u64_at(new_at), Some(4));
    // FILE_END - 2: the distance's high half all ones.
    assert_eq!(k32(&ctx, &mut m, "SetFilePointerEx", &[file, (-2i64) as u64, new_at, 2]), 1);
    assert_eq!(m.read_u64_at(new_at), Some(8));
    // FILE_CURRENT + 1, no position asked for.
    assert_eq!(k32(&ctx, &mut m, "SetFilePointerEx", &[file, 1, 0, 1]), 1);
    assert_eq!(k32(&ctx, &mut m, "SetFilePointerEx", &[file, 0, new_at, 1]), 1);
    assert_eq!(m.read_u64_at(new_at), Some(9));
    assert_eq!(k32(&ctx, &mut m, "CloseHandle", &[file]), 1);
    low_half_untouched(&m);
}
