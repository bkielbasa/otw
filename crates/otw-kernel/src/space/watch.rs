//! Watched memory (MEM_WRITE_WATCH, #2571) on the emulator's CPUs.
//!
//! The TLB fill hook (`AddressSpace::install_dep`) is asked for a page the
//! first time a CPU reads, writes or runs it, and says what the CPU may do
//! there without asking again. A watched page not written yet is given
//! without the right to write, so the CPU asks again at its first write:
//! the page is written then ([`WriteWatch::store`]) and later writes run
//! at full speed. A reset takes the marks away and then every CPU's TLB
//! entries, waiting for the CPUs that run (`barrier`). A write another
//! thread makes between the two is as one made just before the reset:
//! the page was reported, or the caller asked not to know of it.
//!
//! OTW's own writes (`uc.mem_write`, host atomics) go past the TLB: the
//! callers note them ([`AddressSpace::note_write`]). A process with no
//! watched memory pays one load of a flag for each of either.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use unicorn_engine::{MemType, Unicorn};

use super::{AddressSpace, Change, Cursor};
use crate::write_watch::WriteWatch;

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;

/// The process's watched memory. Its lock is held for the table alone,
/// never while an engine or the record is touched: the TLB fill hook,
/// which may run inside either, takes it.
#[derive(Default)]
pub(super) struct Watched {
    any: AtomicBool,
    table: Mutex<WriteWatch>,
}

impl Watched {
    /// The table, where there is watched memory.
    fn table(&self) -> Option<MutexGuard<'_, WriteWatch>> {
        self.any.load(Ordering::SeqCst).then(|| self.lock())
    }

    fn lock(&self) -> MutexGuard<'_, WriteWatch> {
        self.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Asked by a CPU's TLB fill hook for an access of the program's to
    /// the page at `address`: whether its writes there may go on unseen.
    pub(super) fn lets_write(&self, address: u64, access: MemType) -> bool {
        let Some(mut table) = self.table() else { return true };
        match access {
            MemType::WRITE => {
                // (One the program may not make faults by its region's
                // rights, and a change of those drops this answer:
                // `set_access`.)
                table.store(address);
                return true;
            }
            MemType::READ => table.load(address),
            // (Unicorn looks at pages near the code on its own account.)
            _ => {}
        }
        table.free(address)
    }

    /// The program may write [start, start + size), or not (`set_access`).
    pub(super) fn refuse(&self, start: u64, size: u64, refused: bool) {
        if let Some(mut table) = self.table() {
            table.refuse(start, size, refused);
        }
    }
}

impl AddressSpace {
    /// Watch the writes of the reservation [start, start + size). False
    /// where the CPUs have no TLB fill hook to see them with (a program
    /// started with DEP off), or some of it is watched already.
    pub fn watch_writes(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64) -> bool {
        if !self.dep_hooked() {
            return false;
        }
        {
            let mut table = self.watched.lock();
            if !table.watch(start, size) {
                return false;
            }
            self.watched.any.store(true, Ordering::SeqCst);
        }
        // What was at these addresses before may have been written.
        self.see_writes_again(uc, cursor);
        true
    }

    /// The reservation at `start` is watched no longer.
    pub fn end_watch(&self, start: u64) {
        let Some(mut table) = self.watched.table() else { return };
        table.forget(start);
        self.watched.any.store(!table.is_empty(), Ordering::SeqCst);
    }

    /// Memory of a reservation above 4 GiB is mapped at `alias` too.
    pub fn watch_alias(&self, alias: u64, size: u64, of: u64) {
        if let Some(mut table) = self.watched.table() {
            table.alias(alias, size, of);
        }
    }

    pub fn end_watch_alias(&self, alias: u64) {
        if let Some(mut table) = self.watched.table() {
            table.unalias(alias);
        }
    }

    /// OTW wrote [start, start + size) for the program, past the TLB.
    pub fn note_write(&self, start: u64, size: usize) {
        if let Some(mut table) = self.watched.table() {
            table.note(start, size as u64);
        }
    }

    /// The first `most` pages written in [start, start + size); with
    /// `reset` not written any more.
    pub fn written_pages(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64, most: usize, reset: bool) -> Vec<u64> {
        let Some(mut table) = self.watched.table() else { return Vec::new() };
        let found = table.pages(start, size, most, reset);
        drop(table);
        if reset && !found.is_empty() {
            self.see_writes_again(uc, cursor);
        }
        found
    }

    /// The contents of the pages [start, start + size) were given up
    /// (`discard`).
    pub fn lose_written(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64) {
        let Some(mut table) = self.watched.table() else { return };
        if !table.overlaps(start, size) {
            return;
        }
        table.lose(start, size);
        drop(table);
        self.see_writes_again(uc, cursor);
    }

    /// The protection of [start, start + size) was changed.
    pub fn keep_written(&self, start: u64, size: u64) {
        if let Some(mut table) = self.watched.table() {
            table.keep(start, size);
        }
    }

    /// Every CPU asks again before it writes: this one and those that run
    /// now, the others before they run on.
    fn see_writes_again(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor) {
        self.sync(uc, cursor);
        self.lock().push(cursor.0, Change::Execute);
        let _ = uc.ctl_flush_tlb();
        self.barrier(cursor.0);
    }
}
