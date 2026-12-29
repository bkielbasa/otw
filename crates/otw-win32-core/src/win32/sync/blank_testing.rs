//! A thread that comes off the CPU in a call waiting for the vertical
//! blank, for the tests of each such call.

use super::*;

/// Thread 2 of a process with pointers of `.0` bytes, one that comes off
/// the CPU to wait. (Its memory holds nothing.)
pub struct OffCpu(pub u32);
impl GuestMemory for OffCpu {
    fn read_bytes(&mut self, _: u32, _: usize) -> Option<Vec<u8>> {
        None
    }
    fn write_bytes(&mut self, _: u32, _: &[u8]) -> Option<()> {
        None
    }
    fn write_u32(&mut self, _: u32, _: u32) -> Option<()> {
        None
    }
    fn ptr_size(&self) -> u32 {
        self.0
    }
    fn current_thread(&self) -> u32 {
        2
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
}

/// `call` waits for the blank and takes the thread off the CPU; made
/// again, it goes on with the same wait, whatever the time to the next
/// blank is by then, and ends when its own blank is there.
pub fn goes_on_with_its_blank(ctx: &ApiContext, ptr_size: u32, call: &mut dyn FnMut(&mut OffCpu)) {
    // (Longer than any blank is away: a wait reckoned anew is told apart.)
    const LONG: u32 = 3_600_000;
    let mut memory = OffCpu(ptr_size);
    let thread = memory.current_thread();
    call(&mut memory);
    let ms = ctx.shared.borrow().sync.wait_timeout_of(thread).expect("off the CPU");
    assert!((1..=16).contains(&ms), "{ms} ms to the next blank");
    limits::change(ctx, thread, CALL, &[], LONG);
    let deadline = Some(u64::MAX);
    ctx.shared.borrow_mut().sync.waits.insert(thread, Wait { timeout: LONG, deadline, ..Wait::default() });
    call(&mut memory);
    let kept = ctx.shared.borrow().sync.waits.get(&thread).map(|w| (w.timeout, w.deadline));
    assert_eq!(kept, Some((LONG, deadline)), "the same wait, its time limit the first call's");
    ctx.shared.borrow_mut().sync.waits.get_mut(&thread).expect("it waits").deadline = Some(0);
    call(&mut memory);
    assert!(!ctx.shared.borrow().sync.waits.contains_key(&thread), "its blank ends the wait");
    assert!(!ctx.shared.borrow().sync.limits.contains_key(&thread), "nothing kept for the next call");
}
