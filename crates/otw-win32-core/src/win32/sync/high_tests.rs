//! A 64-bit program's locks above 4 GiB are set up at their whole
//! addresses: VS Code (Chromium) initialises its critical sections, slim
//! locks, condition variables and one-time initialisations in its heap
//! above 4 GiB, and each one written at the low half left the program's
//! own uninitialised and cleared other memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn locks_above_4_gib_are_initialised_at_their_whole_addresses() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP, &[0xAA; 0x200]);
    // InitializeCriticalSectionEx(section, spin count, flags) and the
    // older forms: a CRITICAL_SECTION of 40 bytes, LockCount -1.
    assert_eq!(call(&ctx, &mut m, "InitializeCriticalSectionEx", &[HEAP, 4000, 0]), 1);
    call(&ctx, &mut m, "InitializeCriticalSection", &[HEAP + 0x40]);
    for section in [HEAP, HEAP + 0x40] {
        let bytes = m.read_bytes_at(section, 40).unwrap();
        assert_eq!(&bytes[..4], &[0; 4], "{section:#x}");
        assert_eq!(&bytes[4..8], &[0xFF; 4], "LockCount at {section:#x}");
        assert!(bytes[8..].iter().all(|&b| b == 0), "{section:#x}");
        assert_eq!(m.read_bytes_at(section + 40, 1).unwrap(), [0xAA], "nothing past it");
    }
    // InitializeSRWLock, InitializeConditionVariable, InitOnceInitialize:
    // a pointer-sized 0; InitializeSListHead: 16 bytes of 0.
    for (name, at) in [("InitializeSRWLock", HEAP + 0x80), ("InitializeConditionVariable", HEAP + 0x90), ("InitOnceInitialize", HEAP + 0xA0)] {
        call(&ctx, &mut m, name, &[at]);
        assert_eq!((m.read_u64_at(at), m.read_bytes_at(at + 8, 1).unwrap()), (Some(0), vec![0xAA]), "{name}");
    }
    call(&ctx, &mut m, "InitializeSListHead", &[HEAP + 0xC0]);
    assert_eq!(m.read_bytes_at(HEAP + 0xC0, 17).unwrap(), [&[0u8; 16][..], &[0xAA]].concat());
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
