//! KERNEL32's kept values answer into a 64-bit program's buffers and outs
//! whole (#2028): GetDllDirectory wrote the directory at the buffer's low
//! half (one whose low half is 0 was none), and GetProcessPriorityBoost
//! and GetThreadPriorityBoost their BOOL at the out's. Every pointer is
//! at 0x8_0000_0000 or above; nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn the_dll_directory_and_priority_boosts_are_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // (The directory set from above the low 64 KiB.)
    let path = 0x2_0000;
    unicode::write_wide_at(&mut m, path, &"C:\\Plugins".encode_utf16().collect::<Vec<_>>(), true);
    assert_eq!(call(&ctx, &mut m, "SetDllDirectoryW", &[path]), 1);
    let buffer = HEAP;
    assert_eq!(call(&ctx, &mut m, "GetDllDirectoryW", &[64, buffer]), 10);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, buffer)), "C:\\Plugins");
    // Too small: the size needed, the buffer emptied whole.
    assert_eq!(call(&ctx, &mut m, "GetDllDirectoryW", &[4, buffer]), 11);
    assert_eq!(m.read_u16_at(buffer), Some(0));
    let ansi = HEAP + 0x100;
    assert_eq!(call(&ctx, &mut m, "GetDllDirectoryA", &[64, ansi]), 9);
    assert_eq!(crate::win32::read_cstr_at(&mut m, ansi), b"C:\\Plugins");
    let out = HEAP + 0x200;
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "SetProcessPriorityBoost", &[u64::MAX, 1]), 1);
    assert_eq!(call(&ctx, &mut m, "GetProcessPriorityBoost", &[u64::MAX, out]), 1);
    assert_eq!(m.read_u64_at(out), Some(0xFFFF_FFFF_0000_0001), "a BOOL, 4 bytes");
    let thread = u64::MAX - 1;
    m.write_u64_at(out + 8, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "GetThreadPriorityBoost", &[thread, out + 8]), 1);
    assert_eq!(m.read_u32_at(out + 8), Some(1), "the process's, the thread having none of its own");
    low_half_untouched(&m);
}
