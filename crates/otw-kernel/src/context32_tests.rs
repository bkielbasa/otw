//! The floating-point state an exception's CONTEXT carries (#2618).

use super::*;
use crate::abi32::{CODE_SELECTOR, DATA_SELECTOR};
use crate::context64;

/// A thread's registers with x87 state, as the runners give them.
fn thread(mxcsr: u32) -> FullRegisters {
    let mut full = FullRegisters { mxcsr, ..FullRegisters::default() };
    let image = x87_of(&full);
    full.set_x87_image(&image);
    full
}

#[test]
fn a_thread_with_every_sse_exception_unmasked_goes_on_so_after_an_exception() {
    // `_controlfp(0, _MCW_EM)` leaves MXCSR 0; an access violation a
    // handler mends must not mask them all again.
    for mxcsr in [0, 0x1F80, 0x1900] {
        let before = thread(mxcsr);

        let bytes = encode_exception(&before, CODE_SELECTOR, DATA_SELECTOR);
        assert_eq!(bytes[EXTENDED + 24..EXTENDED + 28], mxcsr.to_le_bytes(), "x86's context");
        // (The handlers ran with another.)
        let mut after = thread(0x1F80);
        apply_fp_to_full(&mut after, &bytes, CONTEXT_EXCEPTION);
        assert_eq!(after.mxcsr, mxcsr, "x86");

        let bytes = context64::encode_exception(&before);
        assert_eq!(bytes[0x34..0x38], mxcsr.to_le_bytes(), "x64's context");
        assert_eq!(context64::decode(&bytes).mxcsr, mxcsr, "x64");
    }
}

#[test]
fn a_context_without_floating_point_state_has_a_fresh_threads_mxcsr() {
    assert_eq!(mxcsr_of(&FullRegisters::default()), 0x1F80);
    assert_eq!(context64::decode(&[0; context64::CONTEXT_SIZE as usize]).mxcsr, 0x1F80);
}
