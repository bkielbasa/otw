//! The desktop is told of input a program makes and of a low-level hook's
//! answer it waits for (#2272), so that neither waits for its next timer
//! tick. Counted on the test's own thread (the hook is one for all).

use core::cell::Cell;

use super::*;
use crate::win32::nt6::testing::Sparse;

::std::thread_local! {
    static TOLD: Cell<u32> = const { Cell::new(0) };
}

fn told() {
    TOLD.with(|told| told.set(told.get() + 1));
}

fn count(what: impl FnOnce()) -> u32 {
    TOLD.with(|told| told.set(0));
    what();
    TOLD.with(Cell::get)
}

#[test]
fn input_made_by_a_program_tells_the_desktop_once_a_call() {
    set_on_input(told);
    assert_eq!(count(|| inject([])), 1);
}

#[test]
fn a_hooks_answer_tells_the_desktop_only_when_the_desktop_asked() {
    set_on_input(told);
    let _desktop = TestDesktop::new();
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (pid, other) = (crate::win32::tid::next_id(), crate::win32::tid::next_id());
    ctx.shared.borrow_mut().pid = pid;
    let thread = memory.current_thread();
    register(pid,thread, 0x100, WH_MOUSE_LL, 1000);
    let event = RawInput::Move { x: 1, y: 2 };
    // (asker 0: the desktop; else another process, which has its own wake.)
    for (asker, times) in [(0, 1), (other, 0)] {
        let mut asking = ask(&event, Info::default(), asker, 5).expect("hooked");
        assert_eq!(poll(&mut asking, 5), Verdict::Pending);
        assert_eq!(count(|| assert!(serve(&ctx, &mut memory))), times, "asked by {asker}");
        assert_eq!(poll(&mut asking, 6), Verdict::Pass);
    }
    assert_eq!(count(|| assert!(!serve(&ctx, &mut memory))), 0, "nothing asked");
}
