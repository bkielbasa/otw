//! When a frame taken out of a process's page tables may be freed: the
//! one rule for every piece of kernel code that reaches a program's
//! memory by a frame's kernel address (#2339, #1356).
//!
//! The kernel reads and writes a program's memory through the kernel's
//! own map of the frame a page-table entry names. That address stays
//! good only while the frame is the page's: once another thread of the
//! process unmaps the page (a release, a decommit, a discard: #2284) the
//! frame goes back to the heap, and a copy still running on another CPU
//! would write into whatever the heap made of it. Flushing the other
//! CPUs' translation caches does not stop such a copy: it uses no
//! translation of the program's, and a flush interrupt taken in the
//! middle of it is answered before the copy goes on (the aarch64 kernel
//! sends none at all: its flush is a broadcast).
//!
//! # The rule
//!
//! A kernel address of a program's frame is found and used only
//!
//! * with the process's lock held, which every change of the process's
//!   page tables takes (the page fault's fill, the kernel's reads and
//!   writes for a system call, the compare-exchange, a view's pages read
//!   from its file, what another process asks of this one's memory), or
//! * inside a reader's step of the address space ([`Frames::step`]: the
//!   calls answered without the lock, reading a DIB section's pixels
//!   with the lock given up), or for as long as a run of the x86
//!   interpreter holds its reader slot ([`Readers`], `x86guest::Guest`).
//!
//! Whatever takes a frame out of the map clears the entries, flushes the
//! translation caches, and then calls [`Frames::retire`] before the
//! frame is freed or handed on: it moves the space's generation and
//! waits until every reader slot is idle or has seen the move. A reader
//! publishes a generation only after reading it, and looks its pages up
//! after that, so a slot at the new generation found the cleared entry,
//! and a slot below it is waited for. No frame is freed while a CPU may
//! still hold its address.
//!
//! The wait must end: a step is one page-table lookup and a copy of at
//! most [`STEP`] bytes, made with interrupts off ([`Cpu::pin`]), so it
//! is neither switched away from nor stopped in the middle (a thread of
//! a process given up stops at an interrupt). Longer copies are made of
//! steps ([`steps`], [`Frames::read`], [`Frames::write`]): each one
//! looks its page up again, so a page that went meanwhile ends the copy
//! instead of being written. Nothing inside a step may wait, take a
//! lock or change the page tables.

use core::sync::atomic::{fence, AtomicU64, Ordering};

#[cfg(test)]
mod tests;

/// How many readers may be in one process's memory at once (more wait
/// for a slot): one per CPU running it.
pub const READERS: usize = 32;

/// The most one step copies: a page, so the time a step keeps interrupts
/// off and an unmap waiting is that of copying 4 KiB.
pub const STEP: usize = 0x1000;

/// A slot no reader holds.
const IDLE: u64 = u64::MAX;
/// A slot taken by a reader that has not read the generation yet: below
/// any generation [`Readers::wait_past`] waits past (a moved one, at
/// least 1).
const ENTERING: u64 = 0;

/// How often an unmap found a reader in its way and waited for it
/// (every address space's, since the machine started): the times the
/// rule kept a frame from being freed under a copy.
static WAITED: AtomicU64 = AtomicU64::new(0);

/// [`WAITED`]'s count.
pub fn waited() -> u64 {
    WAITED.load(Ordering::Relaxed)
}

/// A reader's slot, on a cache line of its own.
#[repr(align(64))]
struct Slot(AtomicU64);

/// The readers of an address space, each with the generation whose
/// kernel addresses it may still use (#1356).
///
/// The invariant: a frame taken out of the map when the generation
/// moved to `g` is used by no reader once every slot is idle or at `g`
/// or above. A reader publishes a generation only after its page-table
/// walks see it (an acquire of the generation the unmapper moved after
/// clearing the entry) and only once it has let go of every kernel
/// address found before (a release store), so a slot at `g` holds no
/// address of a frame unmapped by `g`.
pub struct Readers {
    slots: [Slot; READERS],
}

impl Default for Readers {
    fn default() -> Self {
        Self::new()
    }
}

impl Readers {
    pub const fn new() -> Self {
        Readers { slots: [const { Slot(AtomicU64::new(IDLE)) }; READERS] }
    }

    /// A free slot, taken (looked for from `hint` on). The caller reads
    /// the generation after a `SeqCst` fence and stores it in the slot
    /// before it looks a page up.
    pub(crate) fn enter(&self, hint: usize) -> usize {
        loop {
            for i in 0..READERS {
                let index = (hint + i) % READERS;
                let slot = &self.slots[index].0;
                if slot.load(Ordering::Relaxed) == IDLE
                    && slot.compare_exchange(IDLE, ENTERING, Ordering::SeqCst, Ordering::Relaxed).is_ok()
                {
                    return index;
                }
            }
            core::hint::spin_loop();
        }
    }

    /// The slot `enter` gave.
    pub(crate) fn slot(&self, index: usize) -> &AtomicU64 {
        &self.slots[index].0
    }

    /// The slot `enter` gave is free again: after every access of its
    /// reader (a release).
    pub(crate) fn leave(&self, index: usize) {
        self.slots[index].0.store(IDLE, Ordering::Release);
    }

    /// Whether no reader may use a kernel address found before the
    /// generation became `generation`: every slot idle or at it.
    pub fn past(&self, generation: u64) -> bool {
        self.slots.iter().all(|slot| slot.0.load(Ordering::SeqCst) >= generation)
    }

    /// Waits until no reader may use a kernel address found before the
    /// generation became `generation` (as the caller moved it: at least
    /// 1, with `SeqCst`): every reader then has seen it, or ended.
    ///
    /// Bounded by one access (or the end) of each reader in this space:
    /// the caller must not be one of them.
    pub fn wait_past(&self, generation: u64) {
        debug_assert!(generation > ENTERING);
        // Either a reader taking a slot is seen here, or its first look
        // at the generation sees the caller's move (the reader's fence
        // after `enter` pairs with this one).
        fence(Ordering::SeqCst);
        let mut waited = false;
        for slot in &self.slots {
            while slot.0.load(Ordering::SeqCst) < generation {
                waited = true;
                core::hint::spin_loop();
            }
        }
        if waited {
            WAITED.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether a reader holds a slot (for tests and checks).
    pub fn any(&self) -> bool {
        self.slots.iter().any(|slot| slot.0.load(Ordering::SeqCst) != IDLE)
    }
}

/// The slot of a reader that never goes on (its thread stopped for good
/// in the middle of a run of the x86 interpreter, its `Guest` never
/// dropped) let go.
///
/// # Safety
/// `reader` is what `x86guest::Guest::reader` gave for that run, its
/// address space still alive, and the run never touches the guest's
/// memory again.
pub unsafe fn abandon_reader(reader: *const AtomicU64) {
    unsafe { &*reader }.store(IDLE, Ordering::Release);
}

/// What a reader's step needs of the machine it runs on.
pub trait Cpu {
    /// Interrupts off on this CPU, so that the step is neither switched
    /// away from nor stopped: the CPU's index (where a free slot is
    /// looked for first) and whether interrupts were on.
    fn pin(&self) -> (usize, bool);

    /// Interrupts as they were before `pin`.
    fn unpin(&self, interrupts_were_on: bool);
}

/// A piece of a copy that lies in one page: `len` bytes (at most
/// [`STEP`]) at `address`, `done` bytes into the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub done: usize,
    pub address: u64,
    pub len: usize,
}

/// The pieces of a copy of `len` bytes at `address`, each within one
/// page: what one step copies. None of them past the end of the address
/// space (a range that wraps ends where it would).
pub fn steps(address: u64, len: usize) -> impl Iterator<Item = Piece> {
    let mut done = 0;
    core::iter::from_fn(move || {
        if done >= len {
            return None;
        }
        let at = address.checked_add(done as u64)?;
        let piece = Piece { done, address: at, len: (len - done).min(STEP - (at as usize & (STEP - 1))) };
        done += piece.len;
        Some(piece)
    })
}

/// An address space's generation and readers: the rule of this module
/// for one process.
pub struct Frames {
    /// Moves when a page's map goes or changes (unmapped, its frame
    /// replaced, a right taken away).
    generation: AtomicU64,
    readers: Readers,
}

impl Default for Frames {
    fn default() -> Self {
        Self::new()
    }
}

/// A step's slot, idle again when the step ends (or unwinds).
struct Held<'a, C: Cpu> {
    slot: &'a AtomicU64,
    cpu: &'a C,
    interrupts_were_on: bool,
}

impl<C: Cpu> Drop for Held<'_, C> {
    fn drop(&mut self) {
        // After every access of the step (a release), and before an
        // interrupt can stop the thread with the slot held.
        self.slot.store(IDLE, Ordering::Release);
        self.cpu.unpin(self.interrupts_were_on);
    }
}

impl Frames {
    pub const fn new() -> Self {
        Frames { generation: AtomicU64::new(0), readers: Readers::new() }
    }

    /// The generation (an acquire: what was cleared before it moved is
    /// seen after this).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn readers(&self) -> &Readers {
        &self.readers
    }

    /// A page's map went or changed (after the entry's store, before its
    /// frame is freed or handed on): the generation moves, and once this
    /// returns no reader on another CPU uses the kernel address of a
    /// frame it found before. Never called from inside a step or a run
    /// of the interpreter.
    pub fn retire(&self) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.readers.wait_past(generation);
    }

    /// One step of a reader: `look_up_and_use` finds a frame's kernel
    /// address in the page tables and uses it, and no frame it found is
    /// freed before it returns. It must be short (a page's copy), and
    /// must not wait, take a lock or change the page tables: an unmap on
    /// another CPU waits for it, and interrupts are off.
    pub fn step<R>(&self, cpu: &impl Cpu, look_up_and_use: impl FnOnce() -> R) -> R {
        let (hint, interrupts_were_on) = cpu.pin();
        let slot = self.readers.slot(self.readers.enter(hint));
        let _held = Held { slot, cpu, interrupts_were_on };
        // The slot taken before the generation is read: an unmapper
        // either sees the slot or this sees its move (its fence in
        // `wait_past`), and with it the entries it cleared.
        fence(Ordering::SeqCst);
        slot.store(self.generation(), Ordering::Release);
        look_up_and_use()
    }

    /// Copy `buffer.len()` bytes at `address` out of the space, a step a
    /// page: false when `translate` finds a page of it not there (as it
    /// may be by then: another thread unmapped it), with the buffer
    /// partly filled.
    ///
    /// # Safety
    /// `translate(at)` gives the kernel's address of the byte at `at`,
    /// good to read up to the end of its page for as long as the page's
    /// frame is not freed, and frames are freed only after `retire`.
    pub unsafe fn read(&self, cpu: &impl Cpu, address: u64, buffer: &mut [u8], translate: impl Fn(u64) -> Option<*const u8>) -> bool {
        let mut copied = 0;
        for piece in steps(address, buffer.len()) {
            let to = buffer[piece.done..piece.done + piece.len].as_mut_ptr();
            let found = self.step(cpu, || {
                let from = translate(piece.address)?;
                // SAFETY: the caller's contract, within this step.
                unsafe { core::ptr::copy_nonoverlapping(from, to, piece.len) };
                Some(())
            });
            if found.is_none() {
                return false;
            }
            copied += piece.len;
        }
        copied == buffer.len()
    }

    /// Copy `bytes` into the space at `address`, a step a page: false
    /// when `translate` finds a page of it not there or not to be
    /// written (the bytes before it are written).
    ///
    /// # Safety
    /// As [`Frames::read`], the address good to write.
    pub unsafe fn write(&self, cpu: &impl Cpu, address: u64, bytes: &[u8], translate: impl Fn(u64) -> Option<*mut u8>) -> bool {
        let mut copied = 0;
        for piece in steps(address, bytes.len()) {
            let from = bytes[piece.done..piece.done + piece.len].as_ptr();
            let found = self.step(cpu, || {
                let to = translate(piece.address)?;
                // SAFETY: the caller's contract, within this step.
                unsafe { core::ptr::copy_nonoverlapping(from, to, piece.len) };
                Some(())
            });
            if found.is_none() {
                return false;
            }
            copied += piece.len;
        }
        copied == bytes.len()
    }
}
