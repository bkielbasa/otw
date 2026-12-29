//! A thread that comes off the CPU each time its call waits and makes the
//! call again when it runs next, on clocks that move only as the test says:
//! for the tests of a wait's time limit (`limit`), of every module.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::clock;
use crate::win32::nt6::testing::Sparse;

/// The thread that makes the calls.
pub(crate) const THREAD: u32 = 2;

/// The longest a test's thread stays off the CPU at a time, and the most
/// times it makes one call: past either, the call never ends.
const LONGEST_MS: u32 = 100_000;
const MOST_CALLS: u32 = 20_000;

/// A process's memory as [`THREAD`] has it, which can always come off the
/// CPU.
pub(crate) struct Worker {
    memory: Sparse,
    off: bool,
    thread: u32,
}

impl Worker {
    pub(crate) fn new(ptr_size: u32) -> Self {
        Self::of(ptr_size, THREAD)
    }

    /// The same as thread `thread` (one of the system's own ids, for a test
    /// that ends it: other tests have a [`THREAD`] too, #354).
    pub(crate) fn of(ptr_size: u32, thread: u32) -> Self {
        Self { memory: Sparse::new(ptr_size), off: false, thread }
    }

    /// Whether the thread came off the CPU in the call it made last.
    pub(crate) fn is_off(&self) -> bool {
        self.off
    }
}

impl GuestMemory for Worker {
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
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn suspend_thread(&mut self) -> bool {
        assert!(!self.off, "the call went on, and waited again, after its thread had come off the CPU");
        self.off = true;
        true
    }
}

/// The test's clocks, the uptime and the time of day, move only by
/// [`pass`] from now on.
pub(crate) fn hold_clocks() {
    clock::hold_uptime();
    clock::stop();
}

/// `ms` milliseconds pass on both clocks.
pub(crate) fn pass(ms: u64) {
    clock::pass(ms);
    clock::set_now_us(clock::now_us() + ms as i64 * 1000);
}

/// The worker's thread, off the CPU, gets it back once it can go on, as
/// `run_ready_threads` gives it: time passes until then.
pub(crate) fn back_on_the_cpu(ctx: &ApiContext, worker: &mut Worker) {
    let thread = worker.thread;
    let mut waited = 0;
    loop {
        let now = ctx.shared.borrow().ticks();
        if schedule::ready(ctx, worker, thread, now) {
            break;
        }
        assert!(waited < LONGEST_MS, "nothing puts the thread back on the CPU");
        waited += 1;
        pass(1);
    }
    let mut shared = ctx.shared.borrow_mut();
    if let Some(wait) = shared.sync.waits.remove(&thread) {
        shared.sync.resumed.insert(thread, wait);
    }
    worker.off = false;
}

/// `call`, made again each time its thread comes off the CPU in it, until
/// it ends: its answer and the milliseconds it took.
pub(crate) fn until_it_ends(ctx: &ApiContext, worker: &mut Worker, call: &mut dyn FnMut(&mut Worker) -> u64) -> (u64, u64) {
    let began = clock::uptime_ms();
    for _ in 0..MOST_CALLS {
        let answer = call(worker);
        let took = clock::uptime_ms() - began;
        if !worker.off {
            return (answer, took);
        }
        assert!(took < u64::from(LONGEST_MS), "the call has not ended after {took} ms");
        back_on_the_cpu(ctx, worker);
    }
    panic!("the call has not ended after it was made {MOST_CALLS} times");
}

/// `call`, whose time limit is `ms`, answers `answer` once that time is
/// out: not before, nor over a few milliseconds later (each step of a wait
/// ends at a whole one); and so again, a call of its own with the whole
/// time.
pub(crate) fn takes_its_time(ctx: &ApiContext, worker: &mut Worker, what: &str, ms: u64, answer: u64, call: &mut dyn FnMut(&mut Worker) -> u64) {
    for round in ["the first call", "the next one"] {
        let (got, took) = until_it_ends(ctx, worker, call);
        assert_eq!(got, answer, "{what}, {round}, after {took} ms");
        assert!((ms..=ms + 2).contains(&took), "{what}, {round}: {took} ms of {ms}");
    }
}
