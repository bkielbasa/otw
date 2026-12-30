//! The scheduler's decisions run together on a model of the machine
//! (#3008): CPUs that all run program code, their timer ticks, the ready
//! queue and the sleepers, with no hardware and no clock (time is a number
//! the test counts up). What `sched` does around `ready_queue` and
//! `sleep_due` is done here in the same order: a tick asks whether to
//! give way; a CPU that does looks at the sleepers, takes the next ready
//! task and queues the one it ran as turned out.
//!
//! The model also runs the rules as they were (a tick looked at the queue
//! alone; one queue in the order of arrival), which shows the fault.

use crate::ready_queue::{Rank, ReadyQueue};
use crate::sleep_due::{tick_gives_way, Earliest};
use alloc::vec::Vec;

/// The desktop's task. Tasks below 100 sleep and wake; from 100 on they
/// are busy threads that never wait.
const DESKTOP: u32 = 0;
const BUSY: u32 = 100;
/// A tick's length, microseconds.
const TICK: u64 = 1_000;

#[derive(Clone, Copy, PartialEq)]
enum Rules {
    /// Before #3008.
    Old,
    New,
}

struct Machine {
    rules: Rules,
    /// The task each CPU runs, in program code.
    running: Vec<u32>,
    queue: ReadyQueue<u32>,
    /// The sleepers and when each is due (0: woken by an event).
    sleepers: Vec<(u32, u64)>,
    earliest: Earliest,
    /// An interrupt handler made a sleeper due (`halted_cpus::Due`).
    made_due: core::cell::Cell<bool>,
    /// Every task switched to, in order, with the time.
    ran: Vec<(u32, u64)>,
    /// Ticks at which a CPU left its program.
    left: usize,
}

impl Machine {
    /// `cpus` CPUs and `busy` busy threads: one on each CPU, the rest
    /// queued.
    fn new(rules: Rules, cpus: u32, busy: u32) -> Self {
        let mut queue = ReadyQueue::new();
        for task in BUSY + cpus..BUSY + busy {
            queue.push(task, Rank::Turn);
        }
        Machine {
            rules,
            running: (BUSY..BUSY + cpus).collect(),
            queue,
            sleepers: Vec::new(),
            earliest: Earliest::new(),
            made_due: core::cell::Cell::new(false),
            ran: Vec::new(),
            left: 0,
        }
    }

    /// `task` sleeps until `due` (`finish_switch`).
    fn sleep(&mut self, task: u32, due: u64) {
        self.sleepers.push((task, due));
        self.earliest.add(due);
    }

    /// An interrupt handler wakes the sleeping `task` (`Waker::wake`).
    fn wake_from_interrupt(&mut self, task: u32) {
        self.sleepers.iter_mut().find(|(t, _)| *t == task).unwrap().1 = 0;
        self.made_due.set(true);
    }

    /// The sleepers due at `now` become ready (`wake_sleepers`).
    fn look(&mut self, now: u64) {
        self.made_due.set(false);
        let (due, asleep): (Vec<_>, Vec<_>) = self.sleepers.iter().copied().partition(|&(_, at)| at <= now);
        self.sleepers = asleep;
        for (task, _) in due {
            let rank = match (self.rules, task) {
                (Rules::Old, _) => Rank::Turn,
                (Rules::New, DESKTOP) => Rank::First,
                (Rules::New, _) => Rank::Woken,
            };
            self.queue.push(task, rank);
        }
        self.earliest.set(self.sleepers.iter().map(|(_, at)| *at).min());
    }

    /// CPU `cpu`'s timer tick at `now`, in its program's code; whether it
    /// left it (`tick_gives_way`, then `yield_now`).
    fn tick(&mut self, cpu: usize, now: u64) -> bool {
        let queued = self.queue.len() > 0;
        let gives_way = match self.rules {
            Rules::Old => queued,
            Rules::New => tick_gives_way(queued, false, || self.made_due.replace(false), &self.earliest, now),
        };
        if gives_way {
            self.left += 1;
            self.look(now);
            if let Some(next) = self.queue.take(|_| true) {
                let turned_out = core::mem::replace(&mut self.running[cpu], next);
                self.queue.push(turned_out, Rank::Turn);
                self.ran.push((next, now));
            }
        }
        gives_way
    }

    /// Every CPU's tick, `rounds` times from `from` on, a tick apart.
    fn run(&mut self, from: u64, rounds: u64) {
        for round in 0..rounds {
            for cpu in 0..self.running.len() {
                self.tick(cpu, from + round * TICK);
            }
        }
    }

    /// When `task` first ran.
    fn first_ran(&self, task: u32) -> Option<u64> {
        self.ran.iter().find(|(t, _)| *t == task).map(|(_, at)| *at)
    }
}

#[test]
fn as_it_was_a_sleeper_slept_on_while_every_cpu_ran_program_code() {
    let mut machine = Machine::new(Rules::Old, 8, 8);
    machine.sleep(DESKTOP, 1_500);
    // Ten seconds of ticks on eight CPUs.
    machine.run(0, 10_000);
    assert_eq!(machine.first_ran(DESKTOP), None, "nobody looked at the sleepers");
    assert_eq!(machine.left, 0, "and no tick left its program: the queue was empty");
    assert_eq!(machine.sleepers, [(DESKTOP, 1_500)]);
}

#[test]
fn a_sleeper_due_runs_at_the_first_tick_after() {
    let mut machine = Machine::new(Rules::New, 8, 8);
    machine.sleep(DESKTOP, 1_500);
    // Ticks at 0, 1000 and 2000.
    machine.run(0, 3);
    assert_eq!(machine.ran[0], (DESKTOP, 2_000), "the first tick after its time");
    assert_eq!(machine.running[0], DESKTOP, "on the CPU whose tick found it due");
    assert!(machine.sleepers.is_empty());
    assert_eq!(machine.earliest.get(), None);
}

#[test]
fn one_cpu_alone_leaves_its_program_for_one_sleeper() {
    // The ticks of all eight CPUs come at the same instant, before the
    // first of them has looked at the sleepers.
    let machine = {
        let mut machine = Machine::new(Rules::New, 8, 8);
        machine.sleep(5, 1_000);
        machine
    };
    let leave: Vec<bool> = (0..8).map(|_| tick_gives_way(false, false, || false, &machine.earliest, 1_000)).collect();
    assert_eq!(leave, [true, false, false, false, false, false, false, false]);
    // That one looks, and the sleeper runs there.
    let mut machine = Machine::new(Rules::New, 8, 8);
    machine.sleep(5, 1_000);
    assert!(machine.tick(3, 1_000));
    assert_eq!(machine.running[3], 5);
    assert_eq!(machine.earliest.get(), None);
}

#[test]
fn an_interrupts_wake_is_seen_at_the_next_tick_by_one_cpu() {
    let mut machine = Machine::new(Rules::New, 8, 8);
    // The desktop sleeps a millisecond at most; the mouse's interrupt
    // comes before that.
    machine.sleep(DESKTOP, 5_000);
    machine.run(0, 2);
    assert_eq!(machine.left, 0);
    machine.wake_from_interrupt(DESKTOP);
    assert!(machine.tick(6, 2_000));
    assert_eq!(machine.running[6], DESKTOP);
    assert!(!machine.made_due.get());
    // As it was, nobody looked.
    let mut machine = Machine::new(Rules::Old, 8, 8);
    machine.sleep(DESKTOP, 5_000);
    machine.wake_from_interrupt(DESKTOP);
    machine.run(0, 4);
    assert_eq!(machine.first_ran(DESKTOP), None);
}

#[test]
fn the_desktop_does_not_wait_behind_the_queue_of_busy_threads() {
    // 64 busy threads on 8 CPUs: 56 queued. The desktop's sleep ends.
    let rounds_until_it_runs = |rules| {
        let mut machine = Machine::new(rules, 8, 64);
        machine.sleep(DESKTOP, 500);
        machine.run(1_000, 20);
        (machine.first_ran(DESKTOP).unwrap() - 1_000) / TICK + 1
    };
    assert_eq!(rounds_until_it_runs(Rules::Old), 8, "behind the 56: eight ticks");
    assert_eq!(rounds_until_it_runs(Rules::New), 1, "at the first tick");
}

#[test]
fn sleepers_due_together_all_run_soon_and_the_busy_threads_keep_their_share() {
    let mut machine = Machine::new(Rules::New, 8, 16);
    // Twenty threads whose waits end at the same time, and the desktop.
    for task in 1..=20 {
        machine.sleep(task, 1_000);
    }
    machine.sleep(DESKTOP, 1_000);
    machine.run(1_000, 4);
    assert_eq!(machine.ran[0], (DESKTOP, 1_000), "the desktop first");
    let woken_by = |machine: &Machine, end: u64| (1..=20).filter(|&task| machine.first_ran(task).is_some_and(|at| at <= end)).count();
    assert!(woken_by(&machine, 1_000) >= 5, "the first round of ticks runs them on most CPUs");
    assert_eq!(woken_by(&machine, 4_000), 20, "all within four ticks");
    // In those rounds the busy threads were not shut out: one switch in
    // five at the least went to one.
    let busy = machine.ran.iter().filter(|(task, _)| *task >= BUSY).count();
    assert!(busy * 5 >= machine.ran.len() - 1, "{busy} of {}", machine.ran.len());
    // With the old order they ran in the order of the queue, the desktop
    // among the last.
    let mut machine = Machine::new(Rules::Old, 8, 16);
    for task in 1..=20 {
        machine.sleep(task, 1_000);
    }
    machine.sleep(DESKTOP, 1_000);
    machine.run(1_000, 4);
    assert_eq!(machine.first_ran(DESKTOP), Some(4_000));
}

#[test]
fn a_sleeper_that_joins_after_a_look_is_seen() {
    let mut machine = Machine::new(Rules::New, 2, 2);
    machine.sleep(1, 1_000);
    machine.run(1_000, 1);
    assert_eq!(machine.first_ran(1), Some(1_000));
    // The thread it turned out is queued; it sleeps again, for less than
    // a tick.
    machine.sleep(2, 1_200);
    machine.sleep(3, 9_000);
    machine.run(2_000, 1);
    assert_eq!(machine.first_ran(2), Some(2_000));
    assert_eq!(machine.earliest.get(), Some(9_000));
    machine.run(3_000, 5);
    assert_eq!(machine.first_ran(3), None, "not before its time");
    machine.run(9_000, 1);
    assert_eq!(machine.first_ran(3), Some(9_000));
}
