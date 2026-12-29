//! How many arguments each of a process's imports takes, asked of the
//! subsystem once and kept (#2860).
//!
//! Every call of a program reaches the subsystem through its import's
//! thunk, and before the call is made its arguments are read: as many
//! as the function takes. The subsystem finds that number by the
//! function's name, asking each of its parts in turn whether the
//! function is its own, as it does again for the call itself: about
//! 1.6 µs for a KERNEL32, USER32 or GDI32 function of a 64-bit program,
//! as much as two thirds of what the call itself then takes on its way
//! (2.3 µs for `GetVersion`). HeidiSQL 12.23 makes 1.46 million calls
//! before its session manager is up.
//!
//! The number is a property of the import, not of the call: an import
//! is a DLL's name and a function's name (or ordinal), bound when the
//! program is loaded, and the subsystem's answer for the pair reads
//! nothing of the process's state. A thunk handed out later
//! (`GetProcAddress`, a DLL loaded while the program runs) names its
//! function from the moment it is handed out and never another one
//! (`kernel32::modules::import_thunk` only adds to its list). So what
//! is kept is right for as long as the process runs. "Not known" (a
//! function OTW lacks, a thunk not handed out yet) is never kept: it
//! is asked again each time, as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicU16, Ordering};

/// A process's imports' argument counts, by the import's index (its
/// thunk's), any thread's to read.
#[derive(Default)]
pub struct ArgCounts {
    /// The count and one; 0: not asked yet, or not known when asked.
    counts: std::sync::OnceLock<Box<[AtomicU16]>>,
}

impl ArgCounts {
    pub fn new() -> Self {
        Self::default()
    }

    /// The count of the import at `index` (of `slots`): the one kept,
    /// or what `ask` says (the subsystem, with the process's lock), kept
    /// if it is a count. An index past the imports is asked every time.
    pub fn of(&self, index: usize, slots: usize, ask: impl FnOnce() -> Option<usize>) -> Option<usize> {
        let counts = self.counts.get_or_init(|| (0..slots).map(|_| AtomicU16::new(0)).collect());
        let Some(slot) = counts.get(index) else { return ask() };
        match slot.load(Ordering::Relaxed) {
            0 => {
                let count = ask()?;
                // (A count too big to keep is asked again next time.)
                if let Some(kept) = u16::try_from(count).ok().and_then(|count| count.checked_add(1)) {
                    slot.store(kept, Ordering::Relaxed);
                }
                Some(count)
            }
            kept => Some(usize::from(kept) - 1),
        }
    }
}

#[cfg(test)]
#[path = "arg_counts_tests.rs"]
mod tests;
