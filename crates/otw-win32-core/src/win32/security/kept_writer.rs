//! When the kept security descriptors' changes go to the drive (#3047).
//!
//! A change (`object_acl`'s `change`) is in the table in memory, and in
//! force for every process, when the function that made it returns; it
//! touches no disk, and holds the table's lock no longer than the change
//! takes. Its line for the journal (`kept_log`) waits.
//!
//! - A change to a DACL or a label is on the drive before the call that
//!   made it answers the program: as the call ends ([`settle`], asked by
//!   `ApiContext::call` after every call), with all the lines waiting
//!   written at once and flushed, and without the caller's process's lock
//!   (`kernel::lock::released`), so the process's other threads go on. The
//!   caller alone waits, for one short write.
//!
//!   It is not put off further, because it cannot be made safe: a program
//!   that makes a folder, shuts it to others and then writes something
//!   private into it relies on the second step being kept if the third
//!   is. Were the line written later than the call's return, a crash or a
//!   power cut after the private file reached the disk and before the line
//!   did would leave the folder open to everyone at the next start. So the
//!   order on the disk is the order of the program's calls: nothing the
//!   program does after the call returns can be on the disk without the
//!   change. Within a call that makes an object with a descriptor or
//!   renames one (#3067), the new entry's line is settled before the
//!   object is made or renamed, and a rename's old name forgotten after.
//! - A change to owners alone waits for the next write, as it did (a
//!   lost one leaves its file as files OTW knows no owner of are): one
//!   that settles, [`flush`] when a process exits, FlushFileBuffers, the
//!   kernel's lazy writer (four times a second), and turning the machine
//!   off or restarting it.
//!
//! One writer at a time takes all that waits ([`Kept::take`]), writes it
//! with no lock on the table ([`Job::run`]), and says how it went
//! ([`Kept::done`]); whoever waited for it finds nothing left to write.
//! After a kernel fault nothing is written (the stop path writes its
//! report with the disk driver alone, and `power` asks for no flush
//! then): the drive has the lines written before, each whole or not
//! counted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use super::kept_log::Kept;
use super::object_acl::{state, State};

thread_local! {
    /// Whether this thread changed a DACL or a label since it last
    /// settled: its call does not answer before that is on the drive.
    /// (The thread's own, so that a call that changed nothing asks
    /// nothing and waits for nobody's write.)
    static UNSETTLED: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}
/// Whether any change is not in a journal yet.
static WAITING: AtomicBool = AtomicBool::new(false);

/// The running thread changed a drive's table: whether a change to a
/// DACL or a label waits now, and whether any does (with the table's
/// lock).
pub(super) fn changed(urgent: bool, waiting: bool) {
    if urgent {
        UNSETTLED.with(|unsettled| unsettled.set(true));
    }
    if waiting {
        WAITING.store(true, Ordering::SeqCst);
    }
}

/// What the drives say now (with the table's lock).
fn note(state: &State) {
    WAITING.store(state.drives.iter().any(|drive| drive.kept.waiting()), Ordering::SeqCst);
}

/// A call a program made is ending: a DACL or a label it changed is
/// written to the drive first (with whatever else waits), without the
/// process's lock.
pub fn settle() {
    if UNSETTLED.with(|unsettled| unsettled.replace(false)) {
        crate::kernel::lock::released(|| write(true));
    }
}

/// A test simulated a crash: what this thread has not settled yet is
/// gone with its memory.
#[cfg(any(test, feature = "testing"))]
pub(super) fn forget_unsettled() {
    UNSETTLED.with(|unsettled| unsettled.set(false));
}

/// Write what waits for the running thread's drive C: to it (a process
/// exits, FlushFileBuffers, the lazy writer, the machine is turned off).
pub fn flush() {
    if WAITING.load(Ordering::Relaxed) {
        write(false);
    }
}

/// Write the changes waiting for the running thread's drive C:; `urgent`:
/// only if one of them is to a DACL or a label.
fn write(urgent: bool) {
    static WRITER: OnceLock<Mutex<()>> = OnceLock::new();
    let root = crate::win32::crt::drive_root();
    // One writer at a time: the lines go in the order of the changes.
    let _writer = WRITER.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let job = {
        let mut state = state();
        let job = state.drives.iter_mut().find(|drive| drive.root == root).filter(|drive| !urgent || drive.kept.urgent()).and_then(|drive| drive.kept.take());
        note(&state);
        job
    };
    let Some(job) = job else { return };
    // (The disk, with no lock on the table.)
    let result = super::kept::with_files(&root, |files| files.map(|files| job.run(files)));
    let mut state = state();
    if let Some(drive) = state.drives.iter_mut().find(|drive| drive.root == root) {
        match result {
            Some(result) => drive.kept.done(job, result),
            // No drive to write to (a test's, removed).
            None => Kept::give_up(&mut drive.kept),
        }
    }
    note(&state);
}
