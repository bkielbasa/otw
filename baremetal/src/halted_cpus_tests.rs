use super::*;
use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Condvar, Mutex};

fn woken(halted: &HaltedCpus, me: usize, most: usize) -> Vec<usize> {
    let mut sent = Vec::new();
    assert_eq!(halted.wake(me, most, |cpu| sent.push(cpu)), sent.len());
    sent
}

fn marked(halted: &HaltedCpus) -> Vec<usize> {
    (0..MAX).filter(|&cpu| halted.contains(cpu)).collect()
}

#[test]
fn every_cpu_is_itself_and_no_other() {
    for cpu in 0..MAX {
        let halted = HaltedCpus::new();
        halted.mark(cpu);
        assert_eq!(marked(&halted), [cpu]);
        assert_eq!(woken(&halted, (cpu + 64) % MAX, 1), [cpu], "woken from the CPU 64 further on");
        assert_eq!(marked(&halted), [0; 0], "and its mark taken");
    }
}

#[test]
fn a_wake_goes_to_the_lowest_others_and_to_no_more_than_asked() {
    let halted = HaltedCpus::new();
    let mark = || [3, 63, 64, 130, 255].iter().for_each(|&cpu| halted.mark(cpu));
    mark();
    assert_eq!(woken(&halted, 64, 0), [0; 0]);
    assert_eq!(woken(&halted, 64, 2), [3, 63]);
    assert_eq!(woken(&halted, 64, 2), [130, 255], "not the caller, and not one woken already");
    assert_eq!(woken(&halted, 64, MAX), [0; 0]);
    assert_eq!(marked(&halted), [64]);
    mark();
    assert_eq!(woken(&halted, 200, MAX), [3, 63, 64, 130, 255]);
}

#[test]
fn all_256_are_woken() {
    let halted = HaltedCpus::new();
    (0..MAX).for_each(|cpu| halted.mark(cpu));
    assert_eq!(woken(&halted, 77, MAX), (0..MAX).filter(|&cpu| cpu != 77).collect::<Vec<_>>());
}

#[test]
fn a_cpu_is_marked_from_before_its_last_look_until_it_goes_on() {
    let halted = HaltedCpus::new();
    halted.mark(1);
    for found in [false, true] {
        let mut waited = None;
        let look = || {
            assert_eq!(marked(&halted), [1, 65]);
            found
        };
        halted.halt(65, look, |work| {
            assert_eq!(marked(&halted), [1, 65]);
            waited = Some(work);
        });
        assert_eq!((waited, marked(&halted)), (Some(found), vec![1]));
    }
}

#[test]
fn a_mark_taken_by_another_waker_is_not_counted() {
    let halted = HaltedCpus::new();
    (70..73).for_each(|cpu| halted.mark(cpu));
    let mut sent = Vec::new();
    // Between this wake's reading of the word and its second mark another
    // CPU's wake takes CPU 71.
    halted.wake(0, 2, |cpu| {
        if sent.is_empty() {
            assert_eq!(woken(&halted, 9, 1), [71]);
        }
        sent.push(cpu);
    });
    assert_eq!(sent, [70, 72], "two wakes, three CPUs");
}

#[test]
fn a_task_made_due_during_the_look_at_the_sleepers_is_looked_for_again() {
    let due = Due::new();
    due.take();
    assert!(!due.pending());
    due.mark();
    assert!(due.pending());
    due.take();
    due.mark();
    assert!(due.pending());
}

#[test]
fn one_timer_tick_alone_claims_a_task_made_due() {
    let due = Due::new();
    assert!(!due.claim(), "nothing was made due");
    due.mark();
    assert!(due.claim(), "the first CPU's tick: it looks at the sleepers");
    assert!(!due.claim(), "the ticks of the others go on with their programs");
    assert!(!due.pending());
    // One made due after the claim is another's to claim.
    due.mark();
    assert!(due.claim());
}

#[test]
fn a_busy_cpu_knows_whether_any_is_halted() {
    let halted = HaltedCpus::new();
    assert!(!halted.any());
    for cpu in [0, 63, 64, 255] {
        halted.mark(cpu);
        assert!(halted.any(), "CPU {cpu}");
        assert_eq!(woken(&halted, (cpu + 1) % MAX, 1), [cpu]);
        assert!(!halted.any(), "woken: its mark is off");
    }
}

/// Two CPUs with nothing to do and two that each make a task ready, one
/// under the queue's lock and one without a lock, in every order their
/// steps can take: at the end no task waits while a CPU is halted with no
/// interrupt on its way. (One order at a time is what the locks and
/// `SeqCst` leave; see the module.)
mod every_order {
    use super::*;

    const IDLERS: [usize; 2] = [0, 64];
    const WAKERS: [usize; 2] = [1, 65];

    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    enum Idler {
        /// Takes the mark of a task made due.
        Take,
        /// Looks at the sleepers, making the due ones ready.
        Sleepers,
        /// Takes a ready task.
        Next,
        Mark,
        LastLook,
        /// The queue was empty: nothing due either?
        LastLookDue,
        Halted,
        Unmark,
    }

    #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    struct Machine {
        /// Whether a CPU looks again between its mark and its halt.
        looks_again: bool,
        idlers: [Idler; 2],
        /// Interrupts sent to each and not taken: with interrupts on (all
        /// but the mark, the last look and the halt) one is taken at once,
        /// and does nothing.
        pending: [bool; 2],
        wakers: [u8; 2],
        words: [u64; MAX / 64],
        due: bool,
        ready: usize,
        /// The task made due without a lock, still among the sleepers.
        sleeper_due: bool,
        done: usize,
    }

    impl Machine {
        /// Run `step` on the real set, as this machine has it.
        fn on_set<R>(&mut self, step: impl FnOnce(&HaltedCpus) -> R) -> R {
            let set = HaltedCpus(self.words.map(AtomicU64::new));
            let result = step(&set);
            self.words = set.0.map(AtomicU64::into_inner);
            result
        }

        fn wake(&mut self, me: usize) {
            let sent = self.on_set(|set| woken(set, me, 1));
            for cpu in sent {
                self.pending[IDLERS.iter().position(|&i| i == cpu).expect("only idle CPUs are marked")] = true;
            }
        }

        fn idler(&self, i: usize) -> Option<Machine> {
            let mut m = self.clone();
            let cpu = IDLERS[i];
            m.idlers[i] = match self.idlers[i] {
                Idler::Take => {
                    m.due = false;
                    Idler::Sleepers
                }
                Idler::Sleepers => {
                    m.ready += usize::from(core::mem::take(&mut m.sleeper_due));
                    Idler::Next
                }
                Idler::Next if m.ready > 0 => {
                    m.ready -= 1;
                    m.done += 1;
                    Idler::Take
                }
                Idler::Next => Idler::Mark,
                Idler::Mark => {
                    m.on_set(|set| set.mark(cpu));
                    if m.looks_again { Idler::LastLook } else { Idler::Halted }
                }
                Idler::LastLook if m.ready > 0 => Idler::Unmark,
                Idler::LastLook => Idler::LastLookDue,
                Idler::LastLookDue if m.due => Idler::Unmark,
                Idler::LastLookDue => Idler::Halted,
                // (An interrupt sent since before the halt ends it.)
                Idler::Halted if !m.pending[i] => return None,
                Idler::Halted => {
                    m.pending[i] = false;
                    Idler::Unmark
                }
                Idler::Unmark => {
                    m.words[cpu / 64] &= !bit(cpu);
                    Idler::Take
                }
            };
            if matches!(self.idlers[i], Idler::Take | Idler::Sleepers | Idler::Next | Idler::Unmark) {
                m.pending[i] = false;
            }
            Some(m)
        }

        fn waker(&self, i: usize) -> Option<Machine> {
            let mut m = self.clone();
            match (i, self.wakers[i]) {
                (0, 0) => m.ready += 1,
                (1, 0) => m.sleeper_due = true,
                (1, 1) => m.due = true,
                (0, 1) | (1, 2) => m.wake(WAKERS[i]),
                _ => return None,
            }
            m.wakers[i] += 1;
            Some(m)
        }
    }

    /// Where the machine can come to rest: how often with both tasks done,
    /// and with one still waiting.
    fn ends(looks_again: bool) -> (usize, usize) {
        let start = Machine {
            looks_again,
            idlers: [Idler::Take; 2],
            pending: [false; 2],
            wakers: [0; 2],
            words: [0; MAX / 64],
            due: false,
            ready: 0,
            sleeper_due: false,
            done: 0,
        };
        let (mut seen, mut left) = (HashSet::from([start.clone()]), vec![start]);
        let (mut done, mut lost) = (0, 0);
        while let Some(machine) = left.pop() {
            let next: Vec<Machine> = (0..2).flat_map(|i| [machine.idler(i), machine.waker(i)]).flatten().collect();
            if next.is_empty() {
                *(if machine.done == 2 { &mut done } else { &mut lost }) += 1;
            }
            left.extend(next.into_iter().filter(|m| seen.insert(m.clone())));
        }
        (done, lost)
    }

    #[test]
    fn no_wake_is_lost() {
        let (done, lost) = ends(true);
        assert!(done > 0 && lost == 0, "{done} ends with the work done, {lost} without");
        // (That this finds a lost wake: without the last look there are.)
        assert!(ends(false).1 > 0);
    }
}

/// Threads as CPUs on both sides of the 64th, which halt until an
/// interrupt and have no timer tick: a lost wake would hang this.
#[test]
fn threads_that_halt_without_a_tick_do_all_the_work() {
    const CPUS: [usize; 6] = [0, 1, 63, 64, 128, 255];
    const WORK: usize = 3000;
    struct Machine {
        halted: HaltedCpus,
        ready: Mutex<usize>,
        done: AtomicUsize,
        interrupts: Vec<(Mutex<bool>, Condvar)>,
    }
    impl Machine {
        fn send(&self, cpu: usize) {
            let (pending, sent) = &self.interrupts[cpu];
            *pending.lock().unwrap() = true;
            sent.notify_one();
        }
    }
    let machine = Arc::new(Machine {
        halted: HaltedCpus::new(),
        ready: Mutex::new(0),
        done: AtomicUsize::new(0),
        interrupts: (0..MAX).map(|_| Default::default()).collect(),
    });
    let cpus = CPUS.map(|cpu| {
        let m = machine.clone();
        std::thread::spawn(move || {
            while m.done.load(Ordering::SeqCst) < WORK {
                let taken = {
                    let mut ready = m.ready.lock().unwrap();
                    let some = *ready > 0;
                    *ready -= usize::from(some);
                    some
                };
                if taken {
                    if m.done.fetch_add(1, Ordering::SeqCst) + 1 == WORK {
                        CPUS.iter().for_each(|&other| m.send(other));
                    }
                    continue;
                }
                let work = || *m.ready.lock().unwrap() > 0 || m.done.load(Ordering::SeqCst) == WORK;
                m.halted.halt(cpu, work, |work| {
                    if !work {
                        let (pending, sent) = &m.interrupts[cpu];
                        let mut pending = sent.wait_while(pending.lock().unwrap(), |pending| !*pending).unwrap();
                        *pending = false;
                    }
                });
            }
        })
    });
    // Two CPUs that are never halted make the work, one piece at a time.
    let makers = [2, 200].map(|cpu| {
        let m = machine.clone();
        std::thread::spawn(move || {
            for _ in 0..WORK / 2 {
                *m.ready.lock().unwrap() += 1;
                m.halted.wake(cpu, 1, |other| m.send(other));
            }
        })
    });
    for thread in makers.into_iter().chain(cpus) {
        thread.join().unwrap();
    }
    assert_eq!((machine.done.load(Ordering::SeqCst), marked(&machine.halted)), (WORK, vec![]));
}
