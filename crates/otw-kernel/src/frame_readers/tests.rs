//! The rule of `frame_readers` (#2339): a copy's pieces, a step's slot
//! and interrupts, and a model of frames freed and given out again under
//! readers on other threads.

use core::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;

/// A CPU of the test's: how often it was pinned, whether it is now, and
/// what `unpin` was last told.
struct Host {
    index: usize,
    pinned: Cell<bool>,
    pins: Cell<usize>,
    restored: Cell<Option<bool>>,
    interrupts_on: bool,
}

impl Host {
    fn new(index: usize) -> Self {
        Host { index, pinned: Cell::new(false), pins: Cell::new(0), restored: Cell::new(None), interrupts_on: true }
    }
}

impl Cpu for Host {
    fn pin(&self) -> (usize, bool) {
        assert!(!self.pinned.get(), "a step inside a step");
        self.pinned.set(true);
        self.pins.set(self.pins.get() + 1);
        (self.index, self.interrupts_on)
    }

    fn unpin(&self, interrupts_were_on: bool) {
        assert!(self.pinned.get());
        self.pinned.set(false);
        self.restored.set(Some(interrupts_were_on));
    }
}

fn pieces(address: u64, len: usize) -> Vec<(usize, u64, usize)> {
    steps(address, len).map(|p| (p.done, p.address, p.len)).collect()
}

#[test]
fn a_copy_is_cut_at_every_page_so_a_step_is_a_page_at_most() {
    assert_eq!(pieces(0x1FFE, 5), [(0, 0x1FFE, 2), (2, 0x2000, 3)]);
    assert_eq!(pieces(0x1000, 0x3000), [(0, 0x1000, 0x1000), (0x1000, 0x2000, 0x1000), (0x2000, 0x3000, 0x1000)]);
    assert_eq!(pieces(0x7FFF, 1), [(0, 0x7FFF, 1)]);
    assert_eq!(pieces(0x1234, 0), []);
    // Whatever the range: the pieces follow each other, none is empty,
    // none crosses a page, and together they are the range.
    for (address, len) in [(0u64, 1usize), (0xFFF, 2), (0x1001, 0x1FFF), (0x12_3456, 0x5432), (0xFFFF_FFFF_F123, 0x2345)] {
        let mut expected = 0;
        for piece in steps(address, len) {
            assert_eq!(piece.done, expected);
            assert_eq!(piece.address, address + expected as u64);
            assert!(piece.len > 0 && piece.len <= STEP);
            assert_eq!(piece.address >> 12, (piece.address + piece.len as u64 - 1) >> 12, "within one page");
            expected += piece.len;
        }
        assert_eq!(expected, len);
    }
    // A range that would wrap ends at the top of the address space.
    assert_eq!(pieces(u64::MAX - 1, 10), [(0, u64::MAX - 1, 2)]);
}

#[test]
fn a_step_holds_a_slot_with_interrupts_off_and_gives_both_back() {
    let frames = Frames::new();
    let cpu = Host::new(3);
    assert!(!frames.readers().any());
    let answer = frames.step(&cpu, || {
        assert!(cpu.pinned.get(), "interrupts off for the whole step");
        assert!(frames.readers().any(), "its slot is taken");
        7
    });
    assert_eq!(answer, 7);
    assert!(!frames.readers().any(), "the slot is free again");
    assert!(!cpu.pinned.get());
    assert_eq!((cpu.pins.get(), cpu.restored.get()), (1, Some(true)));
    // Interrupts that were off stay off.
    let mut off = Host::new(0);
    off.interrupts_on = false;
    frames.step(&off, || ());
    assert_eq!(off.restored.get(), Some(false));
    // A step that unwinds leaves no slot behind (an unmap would wait for
    // it for good).
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frames.step(&cpu, || panic!("in a step"))));
    assert!(unwound.is_err());
    assert!(!frames.readers().any() && !cpu.pinned.get());
}

#[test]
fn an_unmap_waits_for_a_step_that_began_before_it_and_not_for_one_after() {
    let frames = Frames::new();
    let cpu = Host::new(0);
    // No reader: nothing to wait for.
    frames.retire();
    assert_eq!(frames.generation(), 1);
    frames.step(&cpu, || {
        // This step saw generation 1: an unmap that moves it to 2 has to
        // wait for it, one that moved it to 1 before does not.
        assert!(frames.readers().past(1));
        assert!(!frames.readers().past(2));
    });
    assert!(frames.readers().past(2), "the step over, nothing holds an unmap back");
    // Every slot can be held at once (one reader a CPU), from any hint.
    let readers = Readers::new();
    let taken: Vec<usize> = (0..READERS).map(|i| readers.enter(i * 7)).collect();
    let mut sorted = taken.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), READERS);
    assert!(!readers.past(1), "a slot just taken holds every unmap back");
    for index in taken {
        readers.leave(index);
    }
    assert!(readers.past(u64::MAX - 1));
}

/// A program's memory for `Frames::read` and `write`: pages of bytes,
/// some not there.
struct Pages {
    base: u64,
    pages: Vec<Option<Box<[u8; STEP]>>>,
    lookups: Cell<usize>,
    /// Lookups from this one on find nothing (the page went meanwhile).
    gone_from: Cell<usize>,
}

impl Pages {
    fn new(base: u64, count: usize) -> Self {
        let pages = (0..count).map(|i| Some(Box::new([i as u8 + 1; STEP]))).collect();
        Pages { base, pages, lookups: Cell::new(0), gone_from: Cell::new(usize::MAX) }
    }

    fn translate(&self, address: u64) -> Option<*const u8> {
        let lookup = self.lookups.get();
        self.lookups.set(lookup + 1);
        if lookup >= self.gone_from.get() {
            return None;
        }
        let page = self.pages.get(address.checked_sub(self.base)? as usize / STEP)?.as_ref()?;
        Some(unsafe { page.as_ptr().add(address as usize & (STEP - 1)) })
    }
}

#[test]
fn a_long_copy_is_one_step_and_one_lookup_a_page() {
    let frames = Frames::new();
    let cpu = Host::new(1);
    let mut pages = Pages::new(0x10_0000, 4);
    // Out: three pages' worth, starting in the middle of the first.
    let mut out = vec![0u8; 0x800 + STEP + 0x10];
    assert!(unsafe { frames.read(&cpu, 0x10_0800, &mut out, |at| pages.translate(at)) });
    assert!(out[..0x800].iter().all(|&b| b == 1));
    assert!(out[0x800..0x800 + STEP].iter().all(|&b| b == 2));
    assert!(out[0x800 + STEP..].iter().all(|&b| b == 3));
    assert_eq!((cpu.pins.get(), pages.lookups.get()), (3, 3), "a step, and a lookup, for each page");
    assert!(!frames.readers().any());
    // In: the same way.
    let bytes: Vec<u8> = (0..STEP + 2).map(|i| (i % 251) as u8).collect();
    let pointers: Vec<*mut u8> = pages.pages.iter_mut().map(|p| p.as_mut().unwrap().as_mut_ptr()).collect();
    let lookups = Cell::new(0);
    let wrote = unsafe {
        frames.write(&cpu, 0x10_1FFF, &bytes, |at| {
            lookups.set(lookups.get() + 1);
            Some(pointers[(at - 0x10_0000) as usize / STEP].add(at as usize & (STEP - 1)))
        })
    };
    assert!(wrote);
    assert_eq!(lookups.get(), 3);
    let page = |i: usize| pages.pages[i].as_ref().unwrap();
    assert_eq!(page(1)[STEP - 1], bytes[0]);
    assert_eq!(page(2)[..], bytes[1..STEP + 1]);
    assert_eq!(page(3)[0], bytes[STEP + 1]);
    assert_eq!(page(3)[1], 4, "nothing past the bytes");
    assert_eq!(page(1)[STEP - 2], 2, "nothing before them");
}

#[test]
fn a_page_that_is_not_there_ends_the_copy() {
    let frames = Frames::new();
    let cpu = Host::new(0);
    let mut pages = Pages::new(0x4000, 3);
    pages.pages[1] = None;
    let mut out = [0u8; 2 * STEP];
    assert!(!unsafe { frames.read(&cpu, 0x4000, &mut out, |at| pages.translate(at)) });
    assert!(out[..STEP].iter().all(|&b| b == 1) && out[STEP..].iter().all(|&b| b == 0));
    assert!(!frames.readers().any() && !cpu.pinned.get());
    // A page another thread unmapped after the copy began: each step
    // looks its page up again, so the copy ends there.
    let pages = Pages::new(0x4000, 3);
    pages.gone_from.set(2);
    let mut out = [0u8; 3 * STEP];
    assert!(!unsafe { frames.read(&cpu, 0x4000, &mut out, |at| pages.translate(at)) });
    assert_eq!(pages.lookups.get(), 3);
    assert!(out[STEP..2 * STEP].iter().all(|&b| b == 2) && out[2 * STEP..].iter().all(|&b| b == 0));
    let wrote = unsafe { frames.write(&cpu, 0x4000, &[9u8; 8], |_| None) };
    assert!(!wrote);
    // Nothing to copy: no step at all.
    let before = cpu.pins.get();
    assert!(unsafe { frames.read(&cpu, 0x4000, &mut [], |_| None) });
    assert_eq!(cpu.pins.get(), before);
}

// ── Frames freed and given out again under readers ──

/// An address space of the model's: each page's entry names a frame (its
/// index + 1; 0: not mapped), and each frame carries a stamp that moves
/// when the frame is freed (odd then) and when it is given out again
/// (even). A reader that sees the stamp of a frame it looked up move is
/// reading a frame that was freed under it.
struct Space {
    frames: Frames,
    entries: Vec<AtomicUsize>,
    stamps: Vec<AtomicU64>,
    free: Mutex<Vec<usize>>,
    /// The process's lock: one unmapper at a time.
    lock: Mutex<()>,
}

impl Space {
    /// `pages` pages, each mapped on a frame of its own, and as many
    /// frames free.
    fn new(pages: usize) -> Self {
        Space {
            frames: Frames::new(),
            entries: (0..pages).map(|i| AtomicUsize::new(i + 1)).collect(),
            stamps: (0..2 * pages).map(|i| AtomicU64::new(if i < pages { 0 } else { 1 })).collect(),
            free: Mutex::new((pages..2 * pages).collect()),
            lock: Mutex::new(()),
        }
    }

    /// The reader's lookup: the frame of `page` and its stamp.
    fn look_up(&self, page: usize) -> Option<(usize, u64)> {
        let frame = self.entries[page].load(Ordering::Acquire).checked_sub(1)?;
        Some((frame, self.stamps[frame].load(Ordering::SeqCst)))
    }

    /// Whether the frame found with `stamp` was freed since (or was
    /// free already).
    fn freed_under(&self, frame: usize, stamp: u64) -> bool {
        stamp & 1 == 1 || self.stamps[frame].load(Ordering::SeqCst) != stamp
    }

    /// `page` unmapped and its frame freed: after the readers that may
    /// hold it, by the rule, or at once without it.
    fn unmap(&self, page: usize, rule: bool, cleared: impl FnOnce()) {
        let Some(frame) = self.entries[page].swap(0, Ordering::SeqCst).checked_sub(1) else { return };
        cleared();
        if rule {
            self.frames.retire();
        }
        self.stamps[frame].fetch_add(1, Ordering::SeqCst);
        self.free.lock().unwrap().push(frame);
    }

    /// `page` mapped on a frame out of the free ones (the one freed
    /// longest ago), if it is not mapped.
    fn map(&self, page: usize) {
        if self.entries[page].load(Ordering::SeqCst) != 0 {
            return;
        }
        let frame = self.free.lock().unwrap().remove(0);
        self.stamps[frame].fetch_add(1, Ordering::SeqCst);
        self.entries[page].store(frame + 1, Ordering::SeqCst);
    }
}

/// Waits for `flag` without a clock, and not for good: a thread that
/// never comes fails the test instead of hanging it.
fn until(flag: &AtomicBool) {
    for _ in 0..20_000_000u64 {
        if flag.load(Ordering::SeqCst) {
            return;
        }
        std::thread::yield_now();
    }
    panic!("the other thread never came");
}

/// One reader that has looked a page up and is in the middle of its copy
/// when another thread unmaps the page and frees its frame: whether the
/// reader saw the frame freed under it, and whether the frame was freed
/// while the reader's step was still going.
fn freed_in_the_middle_of_a_copy(rule: bool) -> (bool, bool) {
    let space = Space::new(1);
    let (looked_up, cleared, freed) = (AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false));
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let copy = || {
                let (frame, stamp) = space.look_up(0).expect("mapped");
                looked_up.store(true, Ordering::SeqCst);
                // The unmapper has cleared the entry now, and frees the
                // frame as soon as it may.
                until(&cleared);
                if rule {
                    // It may not while this step goes on, however long:
                    // every chance to do it wrongly.
                    for _ in 0..2_000 {
                        std::thread::yield_now();
                    }
                } else {
                    until(&freed);
                }
                (space.freed_under(frame, stamp), freed.load(Ordering::SeqCst))
            };
            if rule {
                space.frames.step(&Host::new(0), copy)
            } else {
                copy()
            }
        });
        scope.spawn(|| {
            until(&looked_up);
            space.unmap(0, rule, || cleared.store(true, Ordering::SeqCst));
            freed.store(true, Ordering::SeqCst);
        });
        reader.join().unwrap()
    })
}

#[test]
fn without_the_rule_a_copy_runs_on_into_a_freed_frame() {
    // What #2339 is: the lookup, then the other thread's unmap and free,
    // then the rest of the copy.
    assert_eq!(freed_in_the_middle_of_a_copy(false), (true, true));
}

#[test]
fn with_the_rule_the_frame_is_freed_only_after_the_copy_s_step() {
    for _ in 0..20 {
        assert_eq!(freed_in_the_middle_of_a_copy(true), (false, false));
    }
}

#[test]
fn readers_on_other_threads_never_see_a_frame_freed_or_given_out_again() {
    const PAGES: usize = 8;
    const READERS_RUNNING: usize = 4;
    const UNMAPPERS: usize = 2;
    let space = Space::new(PAGES);
    let (violations, copies) = (AtomicU64::new(0), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for reader in 0..READERS_RUNNING {
            let (space, violations, copies) = (&space, &violations, &copies);
            scope.spawn(move || {
                let cpu = Host::new(reader);
                let mut seed = 0x9E37_79B9u32.wrapping_mul(reader as u32 + 1);
                for _ in 0..20_000 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let page = (seed >> 16) as usize % PAGES;
                    let bad = space.frames.step(&cpu, || {
                        let Some((frame, stamp)) = space.look_up(page) else { return false };
                        copies.fetch_add(1, Ordering::Relaxed);
                        // The copy: the frame used again and again.
                        (0..4).any(|_| {
                            core::hint::spin_loop();
                            space.freed_under(frame, stamp)
                        })
                    });
                    if bad {
                        violations.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        for unmapper in 0..UNMAPPERS {
            let space = &space;
            scope.spawn(move || {
                let mut seed = 0x85EB_CA6Bu32.wrapping_mul(unmapper as u32 + 1);
                for _ in 0..2_000 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let page = (seed >> 16) as usize % PAGES;
                    // With the process's lock, as every change of its
                    // page tables: the page's frame freed, and the page
                    // mapped again on the frame freed longest ago.
                    let _lock = space.lock.lock().unwrap();
                    space.unmap(page, true, || ());
                    space.map(page);
                }
            });
        }
    });
    assert_eq!(violations.load(Ordering::Relaxed), 0, "a reader used a frame that was freed");
    assert!(copies.load(Ordering::Relaxed) > 0);
    assert!(!space.frames.readers().any());
    // Every page is mapped again, on a frame that is in use, and every
    // other frame is free: none lost, none given out twice.
    let mapped: Vec<usize> = space.entries.iter().map(|e| e.load(Ordering::SeqCst) - 1).collect();
    let free = space.free.lock().unwrap().clone();
    let mut all: Vec<usize> = mapped.iter().chain(free.iter()).copied().collect();
    all.sort_unstable();
    assert_eq!(all, (0..2 * PAGES).collect::<Vec<_>>());
    assert!(mapped.iter().all(|&f| space.stamps[f].load(Ordering::SeqCst) & 1 == 0));
    assert!(free.iter().all(|&f| space.stamps[f].load(Ordering::SeqCst) & 1 == 1));
}
