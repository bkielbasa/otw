//! A call's whole arguments are its thread's while the thread has given
//! the process's lock up in the middle of it (#2874): another thread's
//! call sets the process's to its own meanwhile, and the first thread
//! read its pointers above 4 GiB at their low halves when it went on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::scope;
use crate::win32::{slow, ApiContext};

const HEAP: u64 = 0x1984_0000_0000;

/// The program's call with these whole and narrow arguments, until the
/// scope goes.
fn call<'a>(ctx: &'a ApiContext, whole: &[u64], narrow: &[u32]) -> impl Drop + 'a {
    let call = scope::program_call(ctx);
    scope::program_args(ctx, whole.to_vec(), narrow);
    call
}

#[test]
fn a_calls_whole_arguments_come_back_with_the_lock() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let (_hold, _file) = slow::testing::enter(&ctx, "CreateProcessW");
    let narrow = [0u32, 0x400, 0x1000];
    let _call = call(&ctx, &[0, HEAP + 0x400, HEAP + 0x1000], &narrow);
    // A wait, a sleep, a callback: another thread's call meanwhile, which
    // is still in it (it waits in its turn) when this one goes on.
    crate::kernel::lock::unlocked(|| scope::another_threads_call(&ctx, &[0x7_0000_0000, 2]));
    assert_eq!(super::whole_arg(&ctx, &narrow, 2), HEAP + 0x1000);
    assert_eq!(super::whole_args(&ctx, &narrow), [0, HEAP + 0x400, HEAP + 0x1000]);
    // Slow work without the lock (`blocking`): the same.
    let other = ctx.clone();
    slow::meanwhile(move || scope::another_threads_call(&other, &[0x7_0000_0000, 2, 0x9_0000_1000]));
    assert!(!slow::blocking(&ctx, crate::kernel::lock::holding), "without the lock");
    assert_eq!(super::whole_arg(&ctx, &narrow, 2), HEAP + 0x1000);
    // A part of the call's list passed on (`&args[1..]`, as
    // CreateProcessAsUser passes CreateProcess's) is still a part of it.
    super::own_call(&ctx, &narrow[1..], || assert_eq!(super::whole_arg(&ctx, &narrow[1..], 1), HEAP + 0x1000));
}

#[test]
fn a_call_with_none_gets_none_of_another_threads() {
    // Every argument fits (and every 32-bit program's does): nothing is
    // kept, and what another thread's call left is not taken for this
    // one's where the low halves agree.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let (_hold, _file) = slow::testing::enter(&ctx, "WaitForSingleObject");
    let narrow = [0x44u32, 0x1000];
    let _call = call(&ctx, &[], &narrow);
    assert_eq!(scope::keep(&ctx.shared.borrow()), 0);
    crate::kernel::lock::unlocked(|| scope::another_threads_call(&ctx, &[0x7_0000_0044, 0x9_0000_1000]));
    assert_eq!(super::whole_args(&ctx, &narrow), [0x44, 0x1000]);
}

#[test]
fn what_is_kept_is_taken_back_once_and_never_grows_without_end() {
    let ctx = ApiContext::default();
    let narrow = [0x1000u32];
    let _call = call(&ctx, &[HEAP + 0x1000], &narrow);
    let ticket = scope::keep(&ctx.shared.borrow());
    assert_ne!(ticket, 0);
    scope::another_threads_call(&ctx, &[0x7_0000_1000]);
    scope::take_back(&mut ctx.shared.borrow_mut(), ticket);
    assert_eq!(super::whole_arg(&ctx, &narrow, 0), HEAP + 0x1000);
    // Taken back already: what is there stays.
    scope::another_threads_call(&ctx, &[0x7_0000_1000]);
    scope::take_back(&mut ctx.shared.borrow_mut(), ticket);
    assert_eq!(ctx.shared.borrow().wide_data.args, [0x7_0000_1000]);
    // Threads ended while they waited never take theirs back: the oldest
    // go.
    let first = scope::keep(&ctx.shared.borrow());
    for _ in 0..3000 {
        scope::keep(&ctx.shared.borrow());
    }
    assert_eq!(ctx.shared.borrow().wide_data.kept.borrow().len(), 1024);
    scope::another_threads_call(&ctx, &[0x5_0000_0000]);
    scope::take_back(&mut ctx.shared.borrow_mut(), first);
    assert_eq!(ctx.shared.borrow().wide_data.args, [0x5_0000_0000], "forgotten");
}
