//! A 64-bit program's attribute list and remote allocations above 4 GiB
//! (#2028): InitializeProcThreadAttributeList zeroed the list and wrote
//! the size's out at their low halves, UpdateProcThreadAttribute kept its
//! entries there, and VirtualAllocEx asked this process's VirtualAlloc for
//! the address's low half (and the size's). Every pointer is at
//! 0x8_0000_0000 or above; nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn an_attribute_list_above_4_gib_is_sized_zeroed_and_filled_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let size = HEAP + 0x800;
    m.write_u64_at(size, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "InitializeProcThreadAttributeList", &[0, 1, 0, size]), 0);
    assert_eq!(m.read_u64_at(size), Some(72), "the size, 8 bytes at the whole address");
    let list = HEAP;
    m.write_bytes_at(list, &[0xAA; 72]).unwrap();
    assert_eq!(call(&ctx, &mut m, "InitializeProcThreadAttributeList", &[list, 1, 0, size]), 1);
    assert_eq!(m.read_bytes_at(list, 72).unwrap(), vec![0; 72], "zeroed whole");
    // PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, a handle's address, 8 bytes.
    assert_eq!(call(&ctx, &mut m, "UpdateProcThreadAttribute", &[list, 0, 0x2_0000, HEAP + 0x900, 8, 0, 0]), 1);
    assert_eq!(m.read_u32_at(list), Some(0x4C57_544F));
    assert_eq!(m.read_u32_at(list + 4), Some(1));
    assert_eq!(m.read_u64_at(list + 8), Some(0x2_0000));
    assert_eq!(m.read_u64_at(list + 16), Some(HEAP + 0x900));
    assert_eq!(m.read_u64_at(list + 24), Some(8));
    low_half_untouched(&m);
}

#[test]
fn virtual_alloc_ex_commits_in_a_reservation_above_4_gib() {
    use super::va_tests::{call, x64, CAGE};
    let (ctx, mut m) = x64();
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[CAGE, 0x10_0000, 0x2000, 1]), CAGE);
    // (process, address, size, MEM_COMMIT, PAGE_READWRITE)
    let current = u64::MAX;
    assert_eq!(call(&ctx, &mut m, "VirtualAllocEx", &[current, CAGE + 0x1_0000, 0x1_0000, 0x1000, 4]), CAGE + 0x1_0000);
    // A reservation of 4 GiB at no address: above 4 GiB, its size whole.
    let big = call(&ctx, &mut m, "VirtualAllocEx", &[current, 0, 0x1_0000_0000, 0x2000, 1]);
    assert!(big > u64::from(u32::MAX), "reserved above 4 GiB: {big:#x}");
}
