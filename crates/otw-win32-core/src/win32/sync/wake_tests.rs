//! Tests of waits made again after a wake-up, condition variables and slim locks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::native::{SRW_EXCLUSIVE, SRW_READER, SRW_WAITERS};
use super::run_tests::{Flat, Threads, waiting_on_address};

#[test]
fn a_thread_off_the_cpu_waiting_for_a_program_goes_on_when_it_ends() {
    // A worker waits (MsgWaitForMultipleObjects, say) for a program
    // its process started, which runs alongside: when that ends, the
    // thread is ready though nothing in this process changed.
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let process = create(&ctx, None, Object::Process { pid, exit: None, thread: None });
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    let spec = Wait { handles: vec![process], ..Wait::default() };
    assert!(matches!(wait(&ctx, &mut threads, spec, INFINITE), Outcome::Suspended));
    threads.memory.1 = 1;
    assert!(!run_ready_threads(&ctx, &mut threads), "not while it runs");
    crate::win32::kobj::end(pid, 0);
    assert!(run_ready_threads(&ctx, &mut threads));
    assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
}

#[test]
fn a_thread_waiting_on_an_address_is_counted_while_it_waits() {
    // WakeByAddress* without the lock looks at these counts (#102): a
    // waiter is counted while it waits, also off the CPU, and not once
    // its wait is over.
    let ctx = ApiContext::default();
    let waiters = ctx.shared.borrow().sync.address_waiters.clone();
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    // The value is not what the thread expects: no wait.
    assert!(wait_on_address(&ctx, &mut threads, 0x40u64, vec![1, 0, 0, 0], INFINITE));
    assert!(!waiters.any(0x40));
    // It is: the thread (a worker) comes off the CPU, still waiting.
    assert!(wait_on_address(&ctx, &mut threads, 0x40u64, vec![0, 0, 0, 0], INFINITE));
    assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
    assert!(waiters.any(0x40));
    assert!(!waiters.any(0x80));
}

#[test]
fn looking_for_ended_programs_looks_at_programs_only() {
    // Firefox keeps thousands of events open; each wait looked through
    // all of them for started programs that had ended (#102). Only the
    // processes are looked at, and each until it has ended or is
    // closed.
    let ctx = ApiContext::default();
    for _ in 0..1000 {
        create(&ctx, None, Object::Event { manual: false, signaled: false });
    }
    let (a, b) = (crate::win32::kobj::with(|k| k.new_pid(0, false)), crate::win32::kobj::with(|k| k.new_pid(0, false)));
    let first = create(&ctx, None, Object::Process { pid: a, exit: None, thread: None });
    let second = create(&ctx, None, Object::Process { pid: b, exit: None, thread: None });
    assert_eq!(ctx.shared.borrow().sync.processes, [first, second]);
    refresh_processes(&ctx);
    assert_eq!(ctx.shared.borrow().sync.processes.len(), 2, "both still run");
    crate::win32::kobj::end(a, 7);
    refresh_processes(&ctx);
    assert!(matches!(ctx.shared.borrow().sync.objects.get(&first), Some(Object::Process { exit: Some(7), .. })));
    assert_eq!(ctx.shared.borrow().sync.processes, [second]);
    // Closed: forgotten.
    assert!(close(&ctx, second));
    refresh_processes(&ctx);
    assert!(ctx.shared.borrow().sync.processes.is_empty());
}

#[test]
fn the_wake_up_that_put_a_thread_back_ends_the_wait_made_again() {
    // Thread 2 sleeps on 0x60 and comes off the CPU; a wake-all puts it
    // back, and the call it makes again must see that wake-up (counted
    // from the first call's wait), not sleep on.
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx: &ctx,
        waiting: vec![2],
        run: |ctx, threads| match nap(ctx, threads, 0x60u64, INFINITE) {
            Nap::OffCpu => ThreadRun::Waiting,
            _ => {
                threads.write_u32(0x80, 1).unwrap();
                ThreadRun::Exited(0)
            }
        },
    };
    assert_eq!(nap(&ctx, &mut threads, 0x60u64, INFINITE), Nap::OffCpu);
    threads.memory.1 = 1;
    wake(&ctx, 0x60u64, true);
    assert!(run_ready_threads(&ctx, &mut threads));
    assert_eq!(threads.read_u32(0x80), Some(1), "woken");
}

#[test]
fn sleep_condition_variable_srw_made_again_gives_the_lock_up_once() {
    use crate::win32::native::SRW_EXCLUSIVE;
    let ctx = ApiContext::default();
    let (cv, lock) = (0x60, 0x40);
    // Thread 2 holds the lock and sleeps on the condition variable.
    let mut memory = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
    memory.write_u32(lock, SRW_EXCLUSIVE).unwrap();
    let sleep = |memory: &mut Threads<'_>| crate::win32::modern::dispatch(&ctx, memory, "SleepConditionVariableSRW", &[cv, lock, INFINITE, 0]).unwrap().value;
    sleep(&mut memory);
    assert!(ctx.shared.borrow().sync.waits_for_thread(2), "off the CPU, sleeping");
    assert_eq!(memory.read_u32(lock), Some(0), "the lock is given up, and not taken back off the CPU");
    // Thread 1 takes the lock and wakes it.
    memory.write_u32(lock, SRW_EXCLUSIVE).unwrap();
    wake(&ctx, cv, true);
    // Made again: woken, it waits for the lock thread 1 holds (and
    // does not give that up as its own).
    sleep(&mut memory);
    assert_eq!(memory.read_u32(lock).map(|w| w & SRW_EXCLUSIVE), Some(SRW_EXCLUSIVE), "thread 1 still holds it");
    assert_eq!(ctx.shared.borrow().sync.waits.get(&2).map(|w| w.srw), Some(u64::from(lock)), "waits for the lock");
    // Thread 1 gives it back, and thread 2 is put back on the CPU: made
    // again, the call takes the lock and returns.
    memory.write_u32(lock, 0).unwrap();
    let wait = ctx.shared.borrow_mut().sync.waits.remove(&2).unwrap();
    ctx.shared.borrow_mut().sync.resumed.insert(2, wait);
    assert_eq!(sleep(&mut memory), 1, "woken");
    assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE));
    assert!(!ctx.shared.borrow().sync.waits_for_thread(2));
    assert!(ctx.shared.borrow().sync.before_wait.is_empty());
}

#[test]
fn sleep_condition_variable_cs_off_the_cpu_does_not_hold_the_section() {
    use crate::win32::native::{CS_OWNER, CS_RECURSION};
    let ctx = ApiContext::default();
    let (cv, section) = (0x60, 0x20);
    let mut memory = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
    memory.write_u32(section + CS_OWNER, 2).unwrap();
    memory.write_u32(section + CS_RECURSION, 1).unwrap();
    let sleep = |memory: &mut Threads<'_>| crate::win32::modern::dispatch(&ctx, memory, "SleepConditionVariableCS", &[cv, section, INFINITE]).unwrap().value;
    sleep(&mut memory);
    assert!(ctx.shared.borrow().sync.waits_for_thread(2));
    assert_eq!(memory.read_u32(section + CS_OWNER), Some(0), "given up");
    // Thread 1 enters, wakes it; made again, it waits for the section.
    memory.write_u32(section + CS_OWNER, 1).unwrap();
    wake(&ctx, cv, true);
    sleep(&mut memory);
    assert_eq!(ctx.shared.borrow().sync.waits.get(&2).map(|w| w.section), Some(u64::from(section)));
    assert_eq!(memory.read_u32(section + CS_OWNER), Some(1));
    memory.write_u32(section + CS_OWNER, 0).unwrap();
    assert_eq!(sleep(&mut memory), 1);
    assert_eq!(memory.read_u32(section + CS_OWNER), Some(2));
}

#[test]
fn a_thread_woken_off_the_cpu_is_not_preempted_before_its_call_made_again() {
    // #409: VLC's thread sleeps on a condition variable, off the CPU;
    // another wakes all its sleepers. Put back on the CPU, the thread
    // makes SleepConditionVariableCS again, and that call (as every
    // call of a 64-bit program) first asks whether its time slice is
    // up. Preempted there, it lost the wait it went on from, and made
    // the call again later counting wake-ups from the one that had
    // woken it: it slept for good (VLC never showed a picture).
    use crate::win32::native::{CS_OWNER, CS_RECURSION};
    let ctx = ApiContext::default();
    let (cv, section) = (0x60, 0x20);
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx: &ctx,
        waiting: vec![2],
        // A call of thread 2, as the 64-bit dispatcher makes it: off
        // the CPU at its start when its slice is up (made again later),
        // else SleepConditionVariableCS, its result at 0x80.
        run: |ctx, threads| {
            if preempt(ctx, threads) {
                return ThreadRun::Waiting;
            }
            let woken = crate::win32::modern::dispatch(ctx, threads, "SleepConditionVariableCS", &[0x60, 0x20, INFINITE]).unwrap().value;
            threads.write_u32(0x80, 0x100 | woken).unwrap();
            ThreadRun::Waiting
        },
    };
    threads.write_u32(section + CS_OWNER, 2).unwrap();
    threads.write_u32(section + CS_RECURSION, 1).unwrap();
    crate::win32::modern::dispatch(&ctx, &mut threads, "SleepConditionVariableCS", &[cv, section, INFINITE]).unwrap();
    assert!(ctx.shared.borrow().sync.waits_for_thread(2), "off the CPU, sleeping");
    // Thread 1 wakes it, and has had the CPU for longer than a slice.
    threads.memory.1 = 1;
    wake(&ctx, cv, true);
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(run_ready_threads(&ctx, &mut threads));
    assert_eq!(threads.read_u32(0x80), Some(0x101), "the call made again saw the wake-up");
    assert_eq!(threads.read_u32(section + CS_OWNER), Some(2), "and took the section back");
    assert!(!ctx.shared.borrow().sync.waits_for_thread(2));
    assert!(ctx.shared.borrow().sync.remaking.is_empty());
    // Its next call is preempted as usual once its slice is up.
    threads.memory.1 = 2;
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(preempt(&ctx, &mut threads));
}

#[test]
fn a_wait_made_again_keeps_its_deadline() {
    let ctx = ApiContext::default();
    // Woken, thread 2 finds the word back at 2 and waits again.
    let mut threads = waiting_on_address(&ctx, |ctx, threads| {
        threads.write_u32(0x40, 2).unwrap();
        wait_on_address(ctx, threads, 0x40u64, vec![2, 0, 0, 0], 60_000);
        ThreadRun::Waiting
    });
    let deadline = ctx.shared.borrow().sync.waits[&2].deadline;
    assert!(deadline.is_some());
    threads.write_u32(0x40, 3).unwrap();
    assert!(run_ready_threads(&ctx, &mut threads));
    assert_eq!(ctx.shared.borrow().sync.waits[&2].deadline, deadline);
    assert!(!ctx.shared.borrow().sync.resumed.contains_key(&2));
}

#[test]
fn slim_locks_share_their_word_with_the_program() {
    let ctx = ApiContext::default();
    let mut memory = Flat(vec![0; 0x100], 1, 0);
    let lock = 0x40;
    assert!(srw_acquire(&ctx, &mut memory, lock, false));
    assert!(srw_try(&mut memory, lock, false));
    assert_eq!(memory.read_u32(lock), Some(2 * SRW_READER));
    assert!(!srw_try(&mut memory, lock, true));
    srw_release(&ctx, &mut memory, lock, false);
    srw_release(&ctx, &mut memory, lock, false);
    assert_eq!(memory.read_u32(lock), Some(0));
    // Taken in the program: not free here.
    memory.write_u32(lock, SRW_EXCLUSIVE).unwrap();
    assert!(!srw_try(&mut memory, lock, false));
    // A waiter sets the waiters bit, the last one clears it; the bit
    // does not hold the lock.
    srw_waiting(&ctx, &mut memory, lock, true);
    srw_waiting(&ctx, &mut memory, lock, true);
    assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE | SRW_WAITERS));
    srw_release(&ctx, &mut memory, lock, true);
    assert_eq!(memory.read_u32(lock), Some(SRW_WAITERS));
    assert!(srw_try(&mut memory, lock, true));
    assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE | SRW_WAITERS));
    srw_waiting(&ctx, &mut memory, lock, false);
    assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE | SRW_WAITERS));
    srw_waiting(&ctx, &mut memory, lock, false);
    assert_eq!(memory.read_u32(lock), Some(SRW_EXCLUSIVE));
}
