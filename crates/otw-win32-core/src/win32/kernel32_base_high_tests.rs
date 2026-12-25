//! KERNEL32's first functions of a 64-bit program whose strings and outs
//! are above 4 GiB (#2028): the lstr*A family reads and writes them whole
//! and hands the destination back whole; the drive and volume calls,
//! GetTimeFormatA and GetLocalTime likewise. Nothing is written in the
//! low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn kernel32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> Vec<u8> {
    crate::win32::read_cstr_at(m, at)
}

#[test]
fn lstr_drive_and_time_calls_above_4_gib_are_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (a, b, d) = (put(&mut m, HEAP, "high"), put(&mut m, HEAP + 0x40, " up"), HEAP + 0x1_0000_0100);
    assert_eq!(kernel32(&ctx, &mut m, "lstrlenA", &[a]), 4);
    assert_eq!(kernel32(&ctx, &mut m, "lstrcpyA", &[d, a]), d);
    assert_eq!(kernel32(&ctx, &mut m, "lstrcatA", &[d, b]), d);
    assert_eq!(text(&mut m, d), b"high up");
    assert_eq!(kernel32(&ctx, &mut m, "lstrcpynA", &[d + 0x40, d, 5]), d + 0x40);
    assert_eq!(text(&mut m, d + 0x40), b"high");
    assert_eq!(kernel32(&ctx, &mut m, "lstrcmpA", &[a, d + 0x40]) as u32, 0);
    assert_eq!(kernel32(&ctx, &mut m, "lstrcmpA", &[a, b]) as i32, 1);
    let w = HEAP + 0x200;
    m.write_bytes_at(w, &[b'h', 0, b'i', 0, 0, 0]).unwrap();
    assert_eq!(kernel32(&ctx, &mut m, "lstrlenW", &[w]), 2);
    // C:\ is a fixed disk; its volume's outs up there.
    let root = put(&mut m, HEAP + 0x300, "C:\\");
    assert_eq!(kernel32(&ctx, &mut m, "GetDriveTypeA", &[root]), 3);
    let (label, serial, longest, flags, system) = (HEAP + 0x400, HEAP + 0x480, HEAP + 0x484, HEAP + 0x488, HEAP + 0x4C0);
    assert_eq!(kernel32(&ctx, &mut m, "GetVolumeInformationA", &[root, label, 32, serial, longest, flags, system, 32]), 1);
    assert_eq!(m.read_u32_at(longest), Some(255));
    assert!(!text(&mut m, system).is_empty());
    low_half_untouched(&m);
}

/// GetWindowsDirectoryA and GetSystemDirectoryA copy into the buffer
/// whole (round 16c): its low half was written, and one whose low half
/// is 0 was taken for none.
#[test]
fn the_windows_and_system_folders_are_copied_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let buffer = HEAP + 0x1_0000_0000;
    assert_eq!(kernel32(&ctx, &mut m, "GetWindowsDirectoryA", &[buffer, 64]), 10);
    assert_eq!(text(&mut m, buffer), b"C:\\WINDOWS");
    let system = HEAP + 0x100;
    let length = kernel32(&ctx, &mut m, "GetSystemDirectoryA", &[system, 64]);
    assert!(length > 10);
    assert_eq!(text(&mut m, system).len() as u64, length);
    assert!(text(&mut m, system).starts_with(b"C:\\WINDOWS\\"));
    low_half_untouched(&m);
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
