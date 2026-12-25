//! A blocking pipe call's note counts its looks (#2017): a test tells a
//! call that waits for good (it looked again after all the test did, and
//! waits on) from one woken but not yet run, without a clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

struct Thread {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

#[test]
fn a_blocked_call_counts_each_look_until_it_is_over() {
    let pid = kobj::with(|k| k.new_pid(0, false));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = pid;
    let m = Thread { memory: Sparse::new(8), thread: crate::win32::tid::next_id() };
    // (No pipe end behind the handle: the call holds no end.)
    let handle = 0x7_1234;
    assert_eq!(looks(pid, m.thread), (0, false), "in no call yet");
    block(&ctx, &m, handle);
    assert_eq!(looks(pid, m.thread), (1, true));
    block(&ctx, &m, handle);
    assert_eq!(looks(pid, m.thread), (2, true), "it looked again and waits on");
    assert!(!cancelled(&ctx, &m));
    assert!(cancel(&ctx, None, Some(m.thread)), "CancelSynchronousIo finds it");
    assert_eq!(looks(pid, m.thread), (2, false), "cancelled, it waits for good no more");
    assert!(cancelled(&ctx, &m));
    assert_eq!(looks(pid, m.thread), (0, false), "over");
    block(&ctx, &m, handle);
    unblock(&ctx, &m);
    assert_eq!(looks(pid, m.thread), (0, false), "over");
}
