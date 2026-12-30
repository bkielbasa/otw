use super::*;
use alloc::vec::Vec;

fn any(_: &u32) -> bool {
    true
}

fn drain(queue: &mut ReadyQueue<u32>) -> Vec<u32> {
    core::iter::from_fn(|| queue.take(any)).collect()
}

#[test]
fn tasks_of_one_rank_run_in_the_order_they_came() {
    for rank in [Rank::First, Rank::Woken, Rank::Turn] {
        let mut queue = ReadyQueue::new();
        assert_eq!(queue.take(any), None);
        for task in [3, 1, 2] {
            queue.push(task, rank);
        }
        assert_eq!(queue.len(), 3);
        assert_eq!(drain(&mut queue), [3, 1, 2], "{rank:?}");
        assert_eq!(queue.len(), 0);
    }
}

#[test]
fn a_woken_task_goes_ahead_of_every_task_turned_out_at_a_tick() {
    let mut queue = ReadyQueue::new();
    for busy in 100..164 {
        queue.push(busy, Rank::Turn);
    }
    queue.push(7, Rank::Woken);
    assert_eq!(queue.take(any), Some(7), "not behind the 64 busy threads");
    assert_eq!(queue.take(any), Some(100));
}

#[test]
fn the_desktop_goes_ahead_of_the_woken_ones() {
    let mut queue = ReadyQueue::new();
    queue.push(100, Rank::Turn);
    for woken in 1..=20 {
        queue.push(woken, Rank::Woken);
    }
    queue.push(0, Rank::First);
    assert_eq!(queue.take(any), Some(0));
    assert_eq!(queue.take(any), Some(1));
}

#[test]
fn a_task_turned_out_gets_one_turn_in_five_while_tasks_keep_waking() {
    let mut queue = ReadyQueue::new();
    for busy in [100, 101, 102] {
        queue.push(busy, Rank::Turn);
    }
    let mut ran = Vec::new();
    // Threads that wake each other without end: one more is woken each
    // time one is taken.
    let mut next = 0;
    queue.push(next, Rank::Woken);
    for _ in 0..15 {
        let task = queue.take(any).unwrap();
        ran.push(task);
        if task < 100 {
            next += 1;
            queue.push(next, Rank::Woken);
        } else {
            queue.push(task, Rank::Turn);
        }
    }
    assert_eq!(ran, [0, 1, 2, 3, 100, 4, 5, 6, 7, 101, 8, 9, 10, 11, 102]);
    assert_eq!(PASSES, 4);
}

#[test]
fn woken_tasks_taken_with_no_turned_out_one_waiting_are_not_counted() {
    let mut queue = ReadyQueue::new();
    for woken in 0..10 {
        queue.push(woken, Rank::Woken);
    }
    assert_eq!(drain(&mut queue), (0..10).collect::<Vec<_>>());
    // A busy thread comes, and four more woken ones: those still go first.
    queue.push(100, Rank::Turn);
    for woken in 10..14 {
        queue.push(woken, Rank::Woken);
    }
    assert_eq!(drain(&mut queue), [10, 11, 12, 13, 100]);
}

#[test]
fn the_desktop_is_not_counted_against_the_woken_ones() {
    let mut queue = ReadyQueue::new();
    queue.push(100, Rank::Turn);
    let mut ran = Vec::new();
    for round in 0..4 {
        queue.push(0, Rank::First);
        queue.push(10 + round, Rank::Woken);
        ran.push(queue.take(any).unwrap());
        ran.push(queue.take(any).unwrap());
    }
    assert_eq!(ran, [0, 10, 0, 11, 0, 12, 0, 13]);
    queue.push(0, Rank::First);
    queue.push(14, Rank::Woken);
    assert_eq!(drain(&mut queue), [0, 100, 14], "the busy thread's turn came after four woken ones");
}

/// (Was `thread_masks::take_first`'s, #2588.)
#[test]
fn a_cpu_takes_the_first_task_it_may_run_and_leaves_the_order() {
    // Thread 8 runs on CPU 0 alone, thread 12 on CPU 1 alone.
    let may_run = |cpu: usize| move |&thread: &u32| !(thread == 8 && cpu != 0 || thread == 12 && cpu != 1);
    for rank in [Rank::First, Rank::Woken, Rank::Turn] {
        let mut queue = ReadyQueue::new();
        for task in [8, 12, 0, 16] {
            queue.push(task, rank);
        }
        let taken: Vec<_> = (0..4).map(|_| queue.take(may_run(1))).collect();
        assert_eq!(taken, [Some(12), Some(0), Some(16), None], "8 waits for CPU 0 ({rank:?})");
        assert_eq!(queue.iter().copied().collect::<Vec<_>>(), [8]);
        assert_eq!(queue.take(may_run(0)), Some(8));
    }
}

#[test]
fn a_task_this_cpu_may_not_run_does_not_hold_up_the_others() {
    let on_cpu_1 = |&thread: &u32| thread != 8;
    // The desktop of another CPU's alone (never so, but the rule holds),
    // a woken thread and a busy one kept to CPU 0.
    let mut queue = ReadyQueue::new();
    queue.push(8, Rank::Woken);
    queue.push(100, Rank::Turn);
    assert_eq!(queue.take(on_cpu_1), Some(100), "the woken one is CPU 0's: the busy one runs here");
    assert_eq!(queue.take(on_cpu_1), None);
    assert_eq!(queue.len(), 1);
    // A turned-out task this CPU may not run is not one it passes over.
    let mut queue = ReadyQueue::new();
    queue.push(8, Rank::Turn);
    for woken in 0..6 {
        queue.push(woken, Rank::Woken);
    }
    let taken: Vec<_> = (0..6).map(|_| queue.take(on_cpu_1).unwrap()).collect();
    assert_eq!(taken, [0, 1, 2, 3, 4, 5]);
    assert_eq!(queue.take(any), Some(8));
}

#[test]
fn every_queued_task_is_listed() {
    let mut queue = ReadyQueue::new();
    queue.push(100, Rank::Turn);
    queue.push(1, Rank::Woken);
    queue.push(0, Rank::First);
    let mut all: Vec<u32> = queue.iter().copied().collect();
    all.sort_unstable();
    assert_eq!(all, [0, 1, 100]);
    assert_eq!(queue.len(), 3);
}
