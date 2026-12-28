//! Barriers against what Windows printed for `kern2260 bar`, and threads
//! that take turns on one CPU (#2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, error_after};
use super::call;
use crate::win32::{ApiContext, GuestMemory};

const K32: &str = "KERNEL32.dll";
const GATE: u32 = 0x1000;

#[test]
fn a_barrier_for_one_is_never_waited_at() {
    for (ctx, mut m) in both() {
        // "bar init 1: 1 error 48879", "bar init 0: 0 error 87", ...
        for (count, spin, wanted) in [(1, -1, (1, 0xBEEF)), (0, -1, (0, 87)), (-1, -1, (0, 87)), (0x7FFF_FFFF, -1, (1, 0xBEEF)), (1, 0, (1, 0xBEEF)), (1, 2000, (1, 0xBEEF)), (1, -2, (0, 87))] {
            let answer = error_after(&ctx, || api(&ctx, &mut m, K32, "InitializeSynchronizationBarrier", &[GATE, count as u32, spin as u32]));
            assert_eq!(answer, wanted, "{count} {spin}");
        }
        assert_eq!(api(&ctx, &mut m, K32, "InitializeSynchronizationBarrier", &[GATE, 1, u32::MAX]), 1);
        for flags in [0, 1, 2, 4, 7] {
            assert_eq!(error_after(&ctx, || api(&ctx, &mut m, K32, "EnterSynchronizationBarrier", &[GATE, flags])), (1, 0xBEEF), "{flags}");
        }
        assert_eq!(error_after(&ctx, || api(&ctx, &mut m, K32, "DeleteSynchronizationBarrier", &[GATE])), (1, 0xBEEF));
        assert_eq!(api(&ctx, &mut m, "ntdll.dll", "RtlInitBarrier", &[GATE, 1, 0]), 0);
        assert_eq!(api(&ctx, &mut m, "ntdll.dll", "RtlBarrier", &[GATE, 0]), 1);
        assert_eq!(api(&ctx, &mut m, "ntdll.dll", "RtlDeleteBarrier", &[GATE]), 0);
    }
}

/// The process's memory as its thread `id` has it: a wait takes the
/// thread off the CPU.
struct Thread {
    bytes: Vec<u8>,
    id: u32,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.id
    }
    fn waiting_threads(&self) -> Vec<u32> {
        vec![1]
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
}

/// Thread `id` enters: whether it is off the CPU, or what it got.
fn enter(ctx: &ApiContext, m: &mut Thread, id: u32) -> Option<u32> {
    m.id = id;
    ctx.shared.borrow_mut().sync.waits.remove(&id);
    let value = call(ctx, m, "EnterSynchronizationBarrier", &[0x40, 0]).unwrap();
    (!ctx.shared.borrow().sync.waits_for_thread(id)).then_some(value)
}

#[test]
fn the_threads_of_a_round_wait_for_the_last_which_alone_gets_true() {
    let ctx = ApiContext::default();
    let mut m = Thread { bytes: vec![0xCC; 0x100], id: 1 };
    assert_eq!(call(&ctx, &mut m, "InitializeSynchronizationBarrier", &[0x40, 3, u32::MAX]), Some(1));
    for round in 0..3 {
        assert_eq!(enter(&ctx, &mut m, 2), None, "round {round}: alone it waits");
        assert_eq!(enter(&ctx, &mut m, 2), None, "its call made again counts it once");
        assert_eq!(enter(&ctx, &mut m, 3), None);
        assert_eq!(enter(&ctx, &mut m, 4), Some(1), "the last");
        assert_eq!(enter(&ctx, &mut m, 2), Some(0));
        // Thread 3 wakes only when the next round has begun.
        if round == 1 {
            assert_eq!(enter(&ctx, &mut m, 4), None);
            assert_eq!(enter(&ctx, &mut m, 3), Some(0));
            assert_eq!(enter(&ctx, &mut m, 2), None);
            assert_eq!(enter(&ctx, &mut m, 3), Some(1));
            assert_eq!(enter(&ctx, &mut m, 4), Some(0));
            assert_eq!(enter(&ctx, &mut m, 2), Some(0));
        } else {
            assert_eq!(enter(&ctx, &mut m, 3), Some(0));
        }
    }
    // Made anew before a thread of the last round woke up.
    assert_eq!(enter(&ctx, &mut m, 2), None);
    call(&ctx, &mut m, "InitializeSynchronizationBarrier", &[0x40, 3, u32::MAX]);
    assert_eq!(enter(&ctx, &mut m, 2), Some(0));
}
