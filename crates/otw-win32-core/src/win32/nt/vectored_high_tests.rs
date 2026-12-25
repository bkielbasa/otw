//! A vectored handler's handle is a small number of OTW's: a 64-bit
//! program's value above 4 GiB whose low half is one of them is no
//! handle, and removes no handler (#2247, round 21 of #2028: the handle
//! was compared cut, so the handler at the low half went).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext};

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn a_handle_above_4_gib_removes_no_vectored_handler() {
    for (dll, add, remove) in [
        ("KERNEL32.dll", "AddVectoredExceptionHandler", "RemoveVectoredExceptionHandler"),
        ("KERNEL32.dll", "AddVectoredContinueHandler", "RemoveVectoredContinueHandler"),
        ("ntdll.dll", "RtlAddVectoredExceptionHandler", "RtlRemoveVectoredExceptionHandler"),
        ("ntdll.dll", "RtlAddVectoredContinueHandler", "RtlRemoveVectoredContinueHandler"),
    ] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        // (A handler above 4 GiB, as a 64-bit image's is.)
        let handle = call(&ctx, &mut m, dll, add, &[1, 0x7FF6_0000_1000]);
        assert!(handle != 0 && handle < 1 << 32, "{add}: {handle:x}");
        let handlers = |ctx: &ApiContext| {
            let shared = ctx.shared.borrow();
            (shared.nt.vectored.len(), shared.nt.continue_handlers.len())
        };
        let before = handlers(&ctx);
        assert_eq!(before.0 + before.1, 1, "{add}");
        assert_eq!(call(&ctx, &mut m, dll, remove, &[(1 << 32) | handle]), 0, "{remove}: no handle of OTW's");
        assert_eq!(call(&ctx, &mut m, dll, remove, &[0x8_0000_0000 | handle]), 0, "{remove}");
        assert_eq!(handlers(&ctx), before, "{remove}: the handler at the low half stays");
        assert_eq!(call(&ctx, &mut m, dll, remove, &[handle]), 1, "{remove}: its own handle removes it");
        assert_eq!(handlers(&ctx), (0, 0), "{remove}");
        assert_eq!(call(&ctx, &mut m, dll, remove, &[handle]), 0, "{remove}: removed once");
    }
}
