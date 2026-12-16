//! Interrupting the other processors and waiting until each has answered:
//! what a TLB shootdown and a cross-processor memory barrier
//! (`FlushProcessWriteBuffers`, #468) need.
//!
//! Each processor counts the interrupts of this kind it has handled. The
//! one that asks reads every other's count first, then sends, then waits
//! until each count has moved past what it read: that processor has run
//! the handler (flushed its translations, drained its store buffer) after
//! the asker's changes. Several processors may ask at once; each waits for
//! its own answers. (A count shared by all, added to by the askers and
//! taken from by the handlers, did not tell whose answers had come: one
//! asker that saw it reach zero and reset it let another go on before the
//! processors had answered it, with their old translations still cached.)
//!
//! Pure logic over atomics (no interrupts here): the kernel's `paging`
//! sends the interrupts; tests/baremetal_cpu_acks.rs runs the unit tests
//! on the host.

use core::sync::atomic::{fence, AtomicU64, Ordering};

/// The most processors counted (as many as the kernel runs).
pub const MAX: usize = 256;

pub struct Acks {
    handled: [AtomicU64; MAX],
}

impl Acks {
    pub const fn new() -> Self {
        Self { handled: [const { AtomicU64::new(0) }; MAX] }
    }

    /// Processor `cpu` has handled one interrupt (from its handler, after
    /// it did what the interrupt asks).
    pub fn handled(&self, cpu: usize) {
        if let Some(count) = self.handled.get(cpu) {
            // A locked add: it also drains this processor's store buffer.
            count.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Interrupt each of the `count` processors but `me` (`send(index)`)
    /// and wait until each has handled one interrupt since this call
    /// started, or until `give_up()` says to stop waiting (a processor with
    /// interrupts off for long: it is in the kernel, and handles the
    /// interrupt before it runs program code again). Whether every one
    /// answered.
    pub fn interrupt_others(&self, me: usize, count: usize, mut send: impl FnMut(usize), mut give_up: impl FnMut() -> bool) -> bool {
        let count = count.min(MAX);
        // What this processor wrote before is visible before any other
        // can see the interrupt.
        fence(Ordering::SeqCst);
        let mut before = [0u64; MAX];
        for (index, seen) in before.iter_mut().enumerate().take(count) {
            if index != me {
                *seen = self.handled[index].load(Ordering::SeqCst);
            }
        }
        for index in (0..count).filter(|&i| i != me) {
            send(index);
        }
        loop {
            if (0..count).filter(|&i| i != me).all(|i| self.handled[i].load(Ordering::SeqCst) > before[i]) {
                return true;
            }
            if give_up() {
                return false;
            }
            core::hint::spin_loop();
        }
    }
}

impl Default for Acks {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[test]
    fn waits_for_every_other_processor() {
        let acks = Acks::new();
        let mut sent = Vec::new();
        // Nobody answers: it gives up after a few looks.
        let mut looks = 0;
        let answered = acks.interrupt_others(
            1,
            4,
            |i| sent.push(i),
            || {
                looks += 1;
                looks > 3
            },
        );
        assert!(!answered);
        assert_eq!(sent, [0, 2, 3], "every processor but the one asking");
    }

    #[test]
    fn done_when_each_has_handled_one_since_the_call() {
        let acks = Acks::new();
        // Old answers (before the call) do not count.
        acks.handled(0);
        acks.handled(2);
        let mut looks = 0;
        let answered = acks.interrupt_others(
            1,
            3,
            |_| {},
            || {
                looks += 1;
                looks > 2
            },
        );
        assert!(!answered, "answers from before the call are not answers to it");
        // Each handles the interrupt it is sent: done.
        let answered = acks.interrupt_others(1, 3, |i| acks.handled(i), || panic!("waited although all answered"));
        assert!(answered);
    }

    #[test]
    fn one_processor_needs_no_answers() {
        let acks = Acks::new();
        assert!(acks.interrupt_others(0, 1, |_| panic!("nothing to send"), || panic!("nothing to wait for")));
    }

    /// Two processors ask at once; one other answers the first only when
    /// the second's request is out. With a count shared by both, the first
    /// to see it at zero reset it and the second went on unanswered.
    #[test]
    fn two_asking_at_once_each_wait_for_their_own_answers() {
        let acks = Arc::new(Acks::new());
        // Processor 0 asks; processor 2 answers only when told.
        let release = Arc::new(AtomicBool::new(false));
        let first = {
            let (acks, release) = (acks.clone(), release.clone());
            std::thread::spawn(move || {
                acks.interrupt_others(
                    0,
                    3,
                    |i| {
                        if i == 1 {
                            acks.handled(1);
                        }
                    },
                    || {
                        if release.load(Ordering::SeqCst) {
                            acks.handled(2);
                        }
                        false
                    },
                )
            })
        };
        // Processor 1 asks meanwhile: processor 0 answers at once, 2 does
        // not until released.
        let mut looks = 0;
        let second = acks.interrupt_others(
            1,
            3,
            |i| {
                if i == 0 {
                    acks.handled(0);
                }
            },
            || {
                looks += 1;
                looks > 1000
            },
        );
        assert!(!second, "processor 2 has not answered yet: still waiting");
        release.store(true, Ordering::SeqCst);
        assert!(first.join().unwrap());
    }

    #[test]
    fn real_threads_answering_end_the_wait() {
        let acks = Arc::new(Acks::new());
        let stop = Arc::new(AtomicBool::new(false));
        let pending: Arc<[AtomicU64; 4]> = Arc::new([const { AtomicU64::new(0) }; 4]);
        // Processors 1..4: handle what they were sent.
        let handlers: Vec<_> = (1..4)
            .map(|cpu| {
                let (acks, stop, pending) = (acks.clone(), stop.clone(), pending.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        if pending[cpu].swap(0, Ordering::SeqCst) != 0 {
                            acks.handled(cpu);
                        }
                        std::hint::spin_loop();
                    }
                })
            })
            .collect();
        for _ in 0..1000 {
            assert!(acks.interrupt_others(0, 4, |i| pending[i].store(1, Ordering::SeqCst), || false));
        }
        stop.store(true, Ordering::SeqCst);
        for handler in handlers {
            handler.join().unwrap();
        }
    }
}
