//! Tests of the Interlocked calls and the clocks processes share.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::common_tests::Small;

/// Memory a program's other thread changes on another CPU: its
/// `lock inc` lands between the subsystem's read and its
/// compare-exchange (once), as it can since a 32-bit process's threads
/// have tasks of their own (#373).
struct OtherCpu {
    memory: crate::win32::nt6::testing::Sparse,
    /// What the other thread adds, before the next compare-exchange.
    adds: Option<u32>,
    exchanges: u32,
}

impl GuestMemory for OtherCpu {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        self.exchanges += 1;
        if let Some(add) = self.adds.take() {
            let value = self.memory.read_u32(va)?;
            self.memory.write_u32(va, value.wrapping_add(add))?;
        }
        let found = self.memory.read_u32(va)?;
        if found != current {
            return Some(Err(found));
        }
        self.memory.write_u32(va, new)?;
        Some(Ok(found))
    }
}

fn other_cpu(value: u32, adds: u32) -> OtherCpu {
    let mut memory = OtherCpu { memory: crate::win32::nt6::testing::Sparse::new(4), adds: Some(adds), exchanges: 0 };
    memory.write_u32(0x100, value).unwrap();
    memory
}

#[test]
fn interlocked_calls_keep_what_another_cpu_changed_meanwhile() {
    // #373: a 32-bit program's threads run on several CPUs at once; its
    // kernel32!InterlockedIncrement (a call, where 64-bit code has an
    // instruction) read the counter and wrote it back, losing the
    // increment another thread's `lock inc` made between the two.
    let ctx = ApiContext::default();
    let mut memory = other_cpu(5, 1);
    assert_eq!(dispatch(&ctx, &mut memory, "InterlockedIncrement", &[0x100]).unwrap().value, 7);
    assert_eq!(memory.read_u32(0x100), Some(7));
    assert_eq!(memory.exchanges, 2, "looked again after the other CPU's change");

    let mut memory = other_cpu(5, 1);
    assert_eq!(dispatch(&ctx, &mut memory, "InterlockedDecrement", &[0x100]).unwrap().value, 5);
    assert_eq!(memory.read_u32(0x100), Some(5));

    // InterlockedExchange gives the value it replaced: the other
    // CPU's, not the one read before.
    let mut memory = other_cpu(5, 1);
    let outcome = dispatch(&ctx, &mut memory, "InterlockedExchange", &[0x100, 40]).unwrap();
    assert_eq!((outcome.value, outcome.arg_count), (6, 2));
    assert_eq!(memory.read_u32(0x100), Some(40));

    let mut memory = other_cpu(5, 3);
    let outcome = crate::win32::xp::dispatch(&ctx, &mut memory, "InterlockedExchangeAdd", &[0x100, 10]).unwrap();
    assert_eq!(outcome.value, 8);
    assert_eq!(memory.read_u32(0x100), Some(18));
}

#[test]
fn interlocked_compare_exchange_replaces_only_the_value_it_expects() {
    // (destination, exchange, comparand) -> the value found; 32-bit
    // programs import it from KERNEL32 (#373).
    let ctx = ApiContext::default();
    assert_eq!(arg_count("InterlockedCompareExchange"), Some(3));
    let mut memory = other_cpu(5, 0);
    assert_eq!(dispatch(&ctx, &mut memory, "InterlockedCompareExchange", &[0x100, 9, 5]).unwrap().value, 5);
    assert_eq!(memory.read_u32(0x100), Some(9));
    // Another CPU made it 10 first: left as it is.
    let mut memory = other_cpu(9, 1);
    assert_eq!(dispatch(&ctx, &mut memory, "InterlockedCompareExchange", &[0x100, 1, 9]).unwrap().value, 10);
    assert_eq!(memory.read_u32(0x100), Some(10));
}

#[test]
fn processes_started_apart_read_the_same_clocks() {
    // Firefox stamps an input event or a vertical blank with
    // QueryPerformanceCounter in its parent process and reads the
    // stamp in a content process started later: on Windows both count
    // from the machine's start. Counted from each process's start, the
    // parent's stamps were tens of seconds in the content process's
    // future (#79).
    let parent = ApiContext::default();
    let mut memory = Small(Default::default());
    let tick = |ctx: &ApiContext, memory: &mut Small| dispatch(ctx, memory, "GetTickCount", &[]).unwrap().value;
    let counter = |ctx: &ApiContext, memory: &mut Small| {
        crate::win32::xp::dispatch(ctx, memory, "QueryPerformanceCounter", &[0x200]).unwrap();
        u64::from_le_bytes(memory.read_bytes(0x200, 8).unwrap().try_into().unwrap())
    };
    // The parent has been running a while when the child starts.
    let (parent_tick, parent_counter) = (tick(&parent, &mut memory), counter(&parent, &mut memory));
    std::thread::sleep(std::time::Duration::from_millis(60));
    let child = ApiContext::default();
    let (child_tick, child_counter) = (tick(&child, &mut memory), counter(&child, &mut memory));
    assert!(child_tick >= parent_tick + 50, "the child's GetTickCount went on from the parent's: {parent_tick} then {child_tick}");
    assert!(child_counter >= parent_counter + 50_000, "and its performance counter: {parent_counter} then {child_counter}");
    // Read at the same moment, the two processes agree.
    let (a, b) = (tick(&parent, &mut memory), tick(&child, &mut memory));
    assert!(b.abs_diff(a) <= 2, "{a} and {b}");
    let (a, b) = (counter(&parent, &mut memory), counter(&child, &mut memory));
    assert!(b >= a && b - a < 20_000, "{a} and {b}");
}
