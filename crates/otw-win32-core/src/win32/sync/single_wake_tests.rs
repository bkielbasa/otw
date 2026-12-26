//! A single wake of a condition or an address wakes one waiter, which
//! passes on the single wakes it leaves (#2318). This thread is the
//! waiter: a sleep of no time tells whether a wake came for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::kobj::{self, KEY_WAKE};

fn woken_now() -> bool {
    kobj::park(std::time::Duration::ZERO)
}

#[test]
fn a_waiter_passes_on_the_single_wakes_it_leaves() {
    let ctx = ApiContext::default();
    let pid = 0x2318_0010;
    ctx.shared.borrow_mut().pid = pid;
    let address = 0x2318_0040u64;
    let keys = [KEY_WAKE | address];
    let _waiting = kobj::interest(pid, &keys);
    assert!(!woken_now());

    // Nothing to take: nobody is woken for it.
    pass_on(&ctx, address);
    assert!(!woken_now());

    // Two single wakes (WakeByAddressSingle twice) may both have woken
    // one thread: it takes one, and wakes a waiter for the other.
    wake(&ctx, address, false);
    assert!(woken_now());
    wake(&ctx, address, false);
    assert!(woken_now());
    let wait = Wait { wake_key: address, ..Wait::default() };
    assert!(woken(&mut ctx.shared.borrow_mut().sync, &wait));
    pass_on(&ctx, address);
    assert!(woken_now(), "the wake left is another waiter's");
    assert!(woken(&mut ctx.shared.borrow_mut().sync, &wait));
    pass_on(&ctx, address);
    assert!(!woken_now(), "none left");

    // Another address's wakes are not this one's.
    wake(&ctx, address + 8, false);
    pass_on(&ctx, address);
    assert!(!woken_now());

    // A wake of all takes the single ones with it.
    wake(&ctx, address, false);
    assert!(woken_now());
    wake(&ctx, address, true);
    assert!(woken_now());
    pass_on(&ctx, address);
    assert!(!woken_now());
}

#[test]
fn a_wait_on_an_address_that_ends_passes_on_what_it_leaves() {
    // The wait of this thread ends at once (the value is not the one it
    // expects) while two single wakes are there: both are another
    // waiter's, which is woken as the wait ends.
    let ctx = ApiContext::default();
    let pid = 0x2318_0011;
    ctx.shared.borrow_mut().pid = pid;
    let address = 0x40u64;
    let mut memory = super::run_tests::Flat(vec![0; 0x100], 1, 0);
    let keys = [KEY_WAKE | address];
    let _other = kobj::interest(pid, &keys);
    wake(&ctx, address, false);
    wake(&ctx, address, false);
    assert!(woken_now());
    assert!(wait_on_address(&ctx, &mut memory, address, vec![1, 0, 0, 0], INFINITE));
    assert!(woken_now(), "woken for the wakes the ended wait left");
}
