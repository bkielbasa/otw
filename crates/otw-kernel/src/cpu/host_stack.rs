//! Engine levels, host stacks of their own for nested runs, and time slices.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What Unicorn keeps per host stack (`otw_strand` in the vendored
/// `uc.c`, #489): the levels of `uc_emu_start` in progress on it.
pub(crate) struct EngineLevels(*mut std::ffi::c_void);

unsafe extern "C" {
    fn otw_strand_new() -> *mut std::ffi::c_void;
    fn otw_strand_free(strand: *mut std::ffi::c_void);
    fn otw_strand_switch(uc: *mut std::ffi::c_void, from: *mut std::ffi::c_void, to: *const std::ffi::c_void);
}

impl EngineLevels {
    pub(crate) fn new() -> Option<Self> {
        // SAFETY: allocates; freed in `drop`.
        let levels = unsafe { otw_strand_new() };
        (!levels.is_null()).then_some(Self(levels))
    }

    /// The engine's levels go to `from` (the stack that ran) and those of
    /// `to` (the stack about to run) take their place.
    pub(crate) fn switch<D>(uc: &Unicorn<'_, D>, from: &Self, to: &Self) {
        // SAFETY: the engine is open; both blocks are `otw_strand_new`'s.
        unsafe { otw_strand_switch(uc.get_handle() as *mut std::ffi::c_void, from.0, to.0) };
    }
}

impl Drop for EngineLevels {
    fn drop(&mut self) {
        // SAFETY: `otw_strand_new`'s, freed once.
        unsafe { otw_strand_free(self.0) };
    }
}

/// What the thread on a host stack and the thread that gives it the CPU
/// tell each other.
#[derive(Default)]
pub(crate) struct StrandLink {
    /// Where the thread's code goes on (its top level).
    pub(crate) begin: std::cell::Cell<u64>,
    /// How the thread's top-level run ended.
    pub(crate) result: std::cell::Cell<Option<Result<(), uc_error>>>,
    /// The thread parked in the middle of a call.
    pub(crate) in_place: std::cell::Cell<bool>,
    /// The thread is not to run again: its stack ends.
    pub(crate) die: std::cell::Cell<bool>,
}

/// A guest thread's host stack (#489, `strand`) and what goes with the
/// calls in progress on it while the thread is off the CPU.
pub(crate) struct HostStack {
    pub(crate) strand: super::strand::Strand,
    pub(crate) link: Rc<StrandLink>,
    /// Unicorn's levels.
    pub(crate) levels: EngineLevels,
    /// The call it serves (for a panic's report, `contain`).
    pub(super) serving: super::contain::host::KeptServing,
    /// The call states its calls saved on giving the lock up.
    kept: super::lock::Kept,
}

impl HostStack {
    /// A stack on which `body` runs when the thread first gets the CPU.
    ///
    /// # Safety
    /// As [`super::strand::Strand::new`]: what `body` borrows lives until
    /// the stack is done.
    pub(crate) unsafe fn new(link: Rc<StrandLink>, body: Box<dyn FnOnce(super::strand::Handle)>) -> Option<Box<Self>> {
        let levels = EngineLevels::new()?;
        // SAFETY: the caller's.
        let strand = unsafe { super::strand::Strand::new(super::strand::STACK_SIZE, body) }?;
        Some(Box::new(Self { strand, link, levels, serving: Default::default(), kept: Default::default() }))
    }

    /// Give the thread on this stack the CPU until it parks or its stack
    /// ends: the engine's levels, the call served and the kept call
    /// states change hands with the stack, both ways. `mine` holds the resumer's levels meanwhile.
    pub(crate) fn run<D>(&mut self, uc: &Unicorn<'_, D>, mine: &EngineLevels, slice: u32) {
        EngineLevels::switch(uc, mine, &self.levels);
        // Each turn is a time slice of its own (#1107).
        start_slice(uc, slice);
        let serving = super::contain::host::exchange_serving(std::mem::take(&mut self.serving));
        let mark = super::lock::kept_mark();
        super::lock::put_kept(std::mem::take(&mut self.kept));
        self.strand.resume();
        self.kept = super::lock::take_kept(mark);
        self.serving = super::contain::host::exchange_serving(serving);
        EngineLevels::switch(uc, &self.levels, mine);
        start_slice(uc, slice);
    }

    /// End a stack whose thread is at its top level (it waits there to be
    /// told where to go on) or has never run: nothing of the thread's is
    /// on it. Whether it ended.
    pub(crate) fn end(&mut self) -> bool {
        if self.strand.done() {
            return true;
        }
        self.link.die.set(true);
        self.strand.resume()
    }
}

/// How long a thread runs its own code before the others have a turn
/// (#1107), in guest instructions: four million, or OTW_SLICE_INSNS (0:
/// no slices; a thread that makes no calls then keeps the CPU, as
/// before). Counted in instructions, not time: the same program changes
/// threads at the same places every run. Threads that make calls change
/// places there after `OTW_SLICE_MS` as well.
pub(crate) fn insn_slice() -> u32 {
    static SLICE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SLICE.get_or_init(|| std::env::var("OTW_SLICE_INSNS").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(4_000_000))
}

/// Start a time slice of `instructions` on the engine (#1107): the
/// thread it is about to run has a whole one. 0: none.
pub(crate) fn start_slice<D>(uc: &Unicorn<'_, D>, instructions: u32) {
    unsafe extern "C" {
        fn otw_slice_set(uc: *mut std::ffi::c_void, instructions: u32);
    }
    // SAFETY: an open engine.
    unsafe { otw_slice_set(uc.get_handle() as *mut std::ffi::c_void, instructions) };
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ThreadSignal {
    Suspend,
    Exit(u32),
}
