//! Which parts of the subsystem an import's calls need not ask, found
//! as the calls are made and kept (#2888).
//!
//! A call of a program goes past each part of the subsystem that might
//! have its function, and most of them say by the function's name alone
//! that it is not theirs: some forty looks at the name, about 2.3 µs for
//! a plain function of a 64-bit program (`GetVersion`, `IsWindow`,
//! `SelectObject`), whose own code is a few nanoseconds. A program makes
//! millions of such calls.
//!
//! What a part says to a name is a property of the import, as the
//! import's argument count is (`arg_counts`): an import is a DLL's name
//! and a function's name (or ordinal) from the moment its thunk is
//! handed out, and never another one. So the "no" of a part that
//! answers by the DLL and the name alone is kept, a bit for each such
//! part (the subsystem numbers them: its stages), and the import's next
//! call does not ask that part again. Nothing else is kept: a part that
//! says yes is asked each time (it is the one that answers, or it looks
//! at the call's arguments next), and a part that looks at the
//! arguments or at the process's state has no stage and is asked on
//! every call, in its place among the others.
//!
//! The subsystem asks through [`Route::open`], which is the only way a
//! bit is set: by the very question the call would ask without a route,
//! where it would ask it. A call without a route (the subsystem's own
//! calls, a call whose import is not known) asks every part.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::Cell;
use core::sync::atomic::{AtomicU64, Ordering};

/// One call's view of what its import's earlier calls found: the stages
/// that said no, and those this call hears say it.
#[derive(Clone, Debug, Default)]
pub struct Route {
    /// Whether the call is an import's (its answers are kept).
    kept: bool,
    /// A bit for each stage that said no.
    no: Cell<u64>,
}

impl Route {
    /// How many stages a route has room for.
    pub const STAGES: u8 = 64;

    /// The route of an import whose stages in `no` said no before.
    pub fn kept(no: u64) -> Self {
        Route { kept: true, no: Cell::new(no) }
    }

    /// Whether `stage` may have the call: what `ask` says (by the DLL
    /// and the name alone), unless the stage said no to this import
    /// before. A call without a route asks.
    pub fn open(&self, stage: u8, ask: impl FnOnce() -> bool) -> bool {
        if !self.kept || stage >= Self::STAGES {
            return ask();
        }
        let bit = 1u64 << stage;
        if self.no.get() & bit != 0 {
            return false;
        }
        let yes = ask();
        if !yes {
            self.no.set(self.no.get() | bit);
        }
        yes
    }

    /// The stages that said no.
    pub fn no(&self) -> u64 {
        self.no.get()
    }
}

/// A process's imports' routes, by the import's index (its thunk's), any
/// thread's to read and to add to: no lock, a bit set twice is set.
#[derive(Default)]
pub struct Routes {
    no: std::sync::OnceLock<Box<[AtomicU64]>>,
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    /// The route of the import at `index` (of `slots`) for one call. An
    /// index past the imports has none: every stage is asked.
    pub fn of(&self, index: usize, slots: usize) -> Route {
        let no = self.no.get_or_init(|| (0..slots).map(|_| AtomicU64::new(0)).collect());
        match no.get(index) {
            Some(slot) => Route::kept(slot.load(Ordering::Relaxed)),
            None => Route::default(),
        }
    }

    /// What the call with `route` heard is kept for the import at
    /// `index`.
    pub fn keep(&self, index: usize, route: &Route) {
        let Some(slot) = self.no.get().and_then(|no| no.get(index)) else { return };
        if route.kept && route.no() & !slot.load(Ordering::Relaxed) != 0 {
            slot.fetch_or(route.no(), Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
#[path = "routes_tests.rs"]
mod tests;
