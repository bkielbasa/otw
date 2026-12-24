//! A 64-bit program's one-time initialisations above 4 GiB are begun,
//! completed and run at their whole addresses (#1963): Chromium and Qt 6
//! keep INIT_ONCEs in their heaps and statics, and the context outs on
//! stacks, above 4 GiB. Cut, the state was read and written at the low
//! half: every caller found the initialisation not started.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const FUNCTION: u64 = 0x7FF6_0000_2000;
const PARAMETER: u64 = 0xA_0000_0000;
/// Contexts above 4 GiB (their low two bits clear, as a context's are).
const CONTEXT: u64 = 0xC_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn setup() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP, &[0; 0x40]);
    let _ = m.write_bytes_at(HEAP + 0x40, &[0xAA; 0x40]);
    (ctx, m)
}

fn written_low(m: &High) -> Vec<u32> {
    (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect()
}

#[test]
fn begin_and_complete_above_4_gib_use_the_whole_addresses() {
    let (ctx, mut m) = setup();
    let (once, pending, out) = (HEAP, HEAP + 0x40, HEAP + 0x50);
    // InitOnceBeginInitialize(once, flags, &pending, &context): the caller
    // initialises.
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InitOnceBeginInitialize", &[once, 0, pending, out]), 1);
    assert_eq!(m.read_u32_at(pending), Some(1));
    assert_eq!(m.read_bytes_at(pending + 4, 1).unwrap(), [0xAA], "a BOOL");
    assert_eq!(m.read_u64_at(once).map(|value| value & 3), Some(1), "under way");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InitOnceComplete", &[once, 0, CONTEXT]), 1);
    assert_eq!(m.read_u64_at(once), Some(CONTEXT | 2), "done, its context whole");
    // INIT_ONCE_CHECK_ONLY: done, the context handed out whole.
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "InitOnceBeginInitialize", &[once, 1, pending, out]), 1);
    assert_eq!((m.read_u32_at(pending), m.read_u64_at(out)), (Some(0), Some(CONTEXT)));
    // ntdll's: RtlRunOnceBeginInitialize(once, flags, &context).
    let once = HEAP + 0x10;
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlRunOnceBeginInitialize", &[once, 0, out]), 0x103, "STATUS_PENDING");
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlRunOnceComplete", &[once, 0, CONTEXT + 4]), 0);
    assert_eq!(m.read_u64_at(once), Some((CONTEXT + 4) | 2));
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlRunOnceBeginInitialize", &[once, 1, out]), 0);
    assert_eq!(m.read_u64_at(out), Some(CONTEXT + 4));
    assert!(written_low(&m).is_empty(), "written at the low halves: {:x?}", written_low(&m));
}

#[test]
fn execute_once_above_4_gib_calls_the_function_once_with_its_arguments_whole() {
    for (dll, name, success) in [("KERNEL32.dll", "InitOnceExecuteOnce", 1), ("ntdll.dll", "RtlRunOnceExecuteOnce", 0)] {
        let (ctx, mut m) = setup();
        let (once, out) = (HEAP + 0x20, HEAP + 0x60);
        // The function returns TRUE, having put its context at the out.
        m.low.result = 1;
        m.write_u64_at(out, CONTEXT + 8).unwrap();
        assert_eq!(call(&ctx, &mut m, dll, name, &[once, FUNCTION, PARAMETER, out]), success, "{name}");
        assert_eq!(m.take_calls(), [(FUNCTION, vec![once, PARAMETER, out])], "{name}");
        assert_eq!(m.read_u64_at(once), Some((CONTEXT + 8) | 2), "{name}");
        // Done: not called again, the context handed out.
        m.write_u64_at(out, 0).unwrap();
        assert_eq!(call(&ctx, &mut m, dll, name, &[once, FUNCTION, PARAMETER, out]), success, "{name}");
        assert!(m.take_calls().is_empty(), "{name}");
        assert_eq!(m.read_u64_at(out), Some(CONTEXT + 8), "{name}");
        assert!(written_low(&m).is_empty(), "{name} wrote at the low halves: {:x?}", written_low(&m));
    }
}
