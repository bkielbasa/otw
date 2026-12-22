//! A wait on the current process's or thread's pseudo handle (-1, -2): both
//! are running, so it is not signalled and times out, as on Windows (#1363).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::run_tests::{Flat, Threads};
use super::*;

const PROCESS: u32 = 0xFFFF_FFFF;
const THREAD: u32 = 0xFFFF_FFFE;
const SLEEP: std::time::Duration = std::time::Duration::from_millis(40);

fn call(ctx: &ApiContext, memory: &mut Flat, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, memory, name, args).unwrap().value as u32
}

/// A handle array at 0x100 and the memory around it.
fn memory(handles: &[u32]) -> Flat {
    let mut m = Flat(vec![0; 0x1000], 2, 0);
    for (i, h) in handles.iter().enumerate() {
        m.write_bytes(0x100 + i as u32 * 8, &u64::from(*h).to_le_bytes()).unwrap();
    }
    m
}

#[test]
fn a_zero_timeout_wait_on_a_pseudo_handle_times_out() {
    let ctx = ApiContext::default();
    let mut m = memory(&[]);
    for handle in [PROCESS, THREAD] {
        assert_eq!(call(&ctx, &mut m, "WaitForSingleObject", &[handle, 0]), WAIT_TIMEOUT);
        assert_eq!(call(&ctx, &mut m, "WaitForSingleObjectEx", &[handle, 0, 0]), WAIT_TIMEOUT);
    }
}

#[test]
fn a_finite_wait_on_a_pseudo_handle_lasts_its_time_and_times_out() {
    let ctx = ApiContext::default();
    let mut m = memory(&[]);
    for handle in [PROCESS, THREAD] {
        let start = std::time::Instant::now();
        assert_eq!(call(&ctx, &mut m, "WaitForSingleObject", &[handle, 40]), WAIT_TIMEOUT);
        assert!(start.elapsed() >= SLEEP - std::time::Duration::from_millis(5), "{:?}", start.elapsed());
    }
}

#[test]
fn an_infinite_wait_on_a_pseudo_handle_blocks_the_thread() {
    for handle in [PROCESS, THREAD] {
        for (all, other) in [(false, None), (false, Some(0)), (true, Some(0))] {
            let ctx = ApiContext::default();
            // (An event nothing sets, for the multiple waits.)
            let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
            let handles = if other.is_some() { vec![event, handle] } else { vec![handle] };
            let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
            let spec = Wait { handles, all, ..Wait::default() };
            assert!(matches!(wait(&ctx, &mut threads, spec, INFINITE), Outcome::Suspended), "{handle:#x} {all}");
            assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
        }
    }
}

#[test]
fn a_wait_for_any_with_a_pseudo_handle_among_others_ends_on_the_others() {
    let ctx = ApiContext::default();
    let set = create(&ctx, None, Object::Event { manual: true, signaled: true });
    let unset = create(&ctx, None, Object::Event { manual: true, signaled: false });
    let mut m = memory(&[PROCESS, unset, set, THREAD]);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[4, 0x100, 0, 0]), 2);
    let mut m = memory(&[THREAD, PROCESS, unset]);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[3, 0x100, 0, 0]), WAIT_TIMEOUT);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjectsEx", &[3, 0x100, 0, 0, 0]), WAIT_TIMEOUT);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[3, 0x100, 0, 30]), WAIT_TIMEOUT);
}

#[test]
fn a_wait_for_all_with_a_pseudo_handle_never_succeeds() {
    let ctx = ApiContext::default();
    let set = create(&ctx, None, Object::Event { manual: true, signaled: true });
    let mut m = memory(&[set, PROCESS]);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[2, 0x100, 1, 0]), WAIT_TIMEOUT);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjectsEx", &[2, 0x100, 1, 20, 0]), WAIT_TIMEOUT);
    let mut m = memory(&[THREAD, set]);
    assert_eq!(call(&ctx, &mut m, "WaitForMultipleObjects", &[2, 0x100, 1, 0]), WAIT_TIMEOUT);
}

#[test]
fn msg_wait_for_multiple_objects_on_a_pseudo_handle_times_out() {
    let ctx = ApiContext::default();
    let set = create(&ctx, None, Object::Event { manual: true, signaled: true });
    let mut m = memory(&[PROCESS, THREAD]);
    // (count, handles, wait all, timeout, wake mask)
    assert_eq!(call(&ctx, &mut m, "MsgWaitForMultipleObjects", &[2, 0x100, 0, 0, 0]), WAIT_TIMEOUT);
    // MsgWaitForMultipleObjectsEx: (count, handles, timeout, wake mask, flags).
    assert_eq!(call(&ctx, &mut m, "MsgWaitForMultipleObjectsEx", &[2, 0x100, 0, 0, 0]), WAIT_TIMEOUT);
    assert_eq!(call(&ctx, &mut m, "MsgWaitForMultipleObjectsEx", &[2, 0x100, 0, 0, 1]), WAIT_TIMEOUT);
    let mut m = memory(&[PROCESS, set]);
    assert_eq!(call(&ctx, &mut m, "MsgWaitForMultipleObjects", &[2, 0x100, 0, 0, 0]), 1);
    assert_eq!(call(&ctx, &mut m, "MsgWaitForMultipleObjects", &[2, 0x100, 1, 0, 0]), WAIT_TIMEOUT);
}

#[test]
fn nt_wait_for_single_object_on_a_pseudo_handle_times_out() {
    let ctx = ApiContext::default();
    let mut m = memory(&[]);
    // A relative timeout of 0 and of 20 ms (100 ns units, negative).
    m.write_bytes(0x200, &0i64.to_le_bytes()).unwrap();
    m.write_bytes(0x208, &(-200_000i64).to_le_bytes()).unwrap();
    for handle in [PROCESS, THREAD] {
        for at in [0x200u64, 0x208] {
            let r = crate::win32::ntnative::call(&ctx, &mut m, "NtWaitForSingleObject", &[u64::from(handle), 0, at]);
            assert_eq!(r.map(|o| o.value), Some(WAIT_TIMEOUT), "{handle:#x} {at:#x}");
        }
    }
}

#[test]
fn signal_object_and_wait_on_a_pseudo_handle_signals_then_times_out() {
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
    let mut m = memory(&[]);
    for handle in [PROCESS, THREAD] {
        let (event, handle) = (u64::from(event), u64::from(handle));
        let result = crate::win32::ntfile::call(&ctx, &mut m, "SignalObjectAndWait", &[event, handle, 0, 0]);
        assert_eq!(result.map(|o| o.value), Some(WAIT_TIMEOUT));
        assert_eq!(call(&ctx, &mut m, "WaitForSingleObject", &[event as u32, 0]), 0, "the event was set");
        crate::win32::sync::reset_event(&mut ctx.shared.borrow_mut().sync, event as u32);
        // Nt: (to signal, to wait for, alertable, &timeout).
        m.write_bytes(0x200, &0i64.to_le_bytes()).unwrap();
        let result = crate::win32::ntfile::call(&ctx, &mut m, "NtSignalAndWaitForSingleObject", &[event, handle, 0, 0x200]);
        assert_eq!(result.map(|o| o.value), Some(WAIT_TIMEOUT));
        crate::win32::sync::reset_event(&mut ctx.shared.borrow_mut().sync, event as u32);
    }
}
