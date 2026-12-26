//! CreateRemoteThread(Ex)'s flags are a DWORD (#2380): a 64-bit program's
//! argument has whatever was in its stack slot in its upper half (as
//! CreateThread's had, #2307), which is no part of the flags.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{last_error, x64, Calls};

/// What a 32-bit argument's upper half may hold: anything (#2307's was
/// 0x5348).
const STALE: u64 = 0x5348_0000_0000;
const START: u64 = 0x40_1000;
const OWN: u64 = u32::MAX as u64;

#[test]
fn flags_with_something_in_their_upper_half_are_their_low_half() {
    for ex in [false, true] {
        let (ctx, sparse) = x64();
        let mut m = Calls::new(sparse);
        // (process, attributes, stack, start, parameter, flags[, list], &id)
        let args = |parameter: u64, flags: u64| {
            let mut args = vec![OWN, 0, 0, START, parameter, flags];
            args.extend_from_slice(if ex { &[0, 0] } else { &[0] });
            args
        };
        let parameter = || ctx.shared.borrow().sync.starts.values().next().map(|start| start.1);
        for flags in [0, CREATE_SUSPENDED, STACK_SIZE_PARAM_IS_A_RESERVATION] {
            ctx.shared.borrow_mut().sync.starts.clear();
            ctx.shared.borrow_mut().last_error = 0;
            let handle = create(&ctx, &mut m, &args(0, STALE | u64::from(flags)), ex);
            assert_ne!(handle, 0, "ex {ex} flags {flags:#x}: error {}", last_error(&ctx));
            // No parameter beside flags whose low half is 0 too: none.
            assert_eq!(parameter(), Some(0), "ex {ex} flags {flags:#x}");
        }
        // A parameter above 4 GiB with the flags' low half: itself.
        ctx.shared.borrow_mut().sync.starts.clear();
        assert_ne!(create(&ctx, &mut m, &args(0x1_0000_0004, STALE | 4), ex), 0);
        assert_eq!(parameter(), Some(0x1_0000_0004));
        // A flag of the low half that Windows refuses is still refused.
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(create(&ctx, &mut m, &args(0, STALE | 0x8000_0000), ex), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
    }
}
