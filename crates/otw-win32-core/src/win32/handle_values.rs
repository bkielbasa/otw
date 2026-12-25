//! The values of a process's kernel handles (#1466).
//!
//! A handle CloseHandle closes (an event, a file, a mapping, a find, a
//! socket...) is a multiple of 4 (#1451) below `kobj::FIRST_HANDLE`, where
//! the handles of objects shared between processes begin. A process that
//! runs for days opens and closes millions of handles: a counter that only
//! grew reached that range after about 2.6 million, and its next handle
//! was some shared object's. Windows hands closed values out again (its
//! handle table keeps a free list), and so does OTW now: a value goes back
//! once nothing of OTW's names it any more ([`closed`]), and comes out
//! again after [`QUARANTINE`] other values have gone back (first in, first
//! out), so that whatever still holds a closed value for a moment (a
//! request of another process's, a program's late call) meets a closed
//! handle, not a new object. Fresh values are taken while fewer than that
//! wait; all of them in use is ERROR_NO_SYSTEM_RESOURCES, never a value
//! another object has.
//!
//! A value goes back only when every table that could name it has let it
//! go, the object's and those of what goes with it (its access, its
//! inheritance, a mapping's views, a file's port, a wait under way): one
//! close path that forgets a table keeps its value out of use for good,
//! which is safe; the closed mark (`sync`'s, #1429) is the only thing
//! cleared as the value comes out again.
//!
//! The handles of objects shared between processes (`kobj`) are numbered
//! the same way (#1479), each process from `kobj::FIRST_HANDLE` up to
//! `kobj::END_HANDLE` in a set of its own kept in `kobj` (another process
//! may make a handle in it: DuplicateHandle, inheritance). Their values go
//! back as their process lets them go ([`closed`]), and a value handed out
//! again loses its closed mark at the process's next call
//! ([`forget_reissued`]). What keeps a value past a close (a wait's
//! object, a network watch's event, #1480) pins it ([`pin`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashSet, VecDeque};

use crate::win32::{kobj, ApiContext, SharedState};

/// The value below the first one handed out (0x204).
pub const BASE: u32 = 0x200;

/// How many values go back before the first of them is handed out again.
pub const QUARANTINE: usize = 4096;

/// All values in use (STATUS_INSUFFICIENT_RESOURCES as Win32 has it).
pub const ERROR_NO_SYSTEM_RESOURCES: u32 = 1450;

/// A process's kernel handle values: the highest one handed out and the
/// ones that went back.
#[derive(Debug)]
pub struct KernelHandles {
    /// Values are above this one.
    base: u32,
    /// The highest value handed out (`base`: none yet).
    next: u32,
    /// Values are below this one.
    limit: u32,
    /// Values that went back, oldest first.
    free: VecDeque<u32>,
    /// The same, to look up.
    queued: HashSet<u32>,
}

impl Default for KernelHandles {
    fn default() -> Self {
        Self::range(BASE, kobj::FIRST_HANDLE)
    }
}

impl KernelHandles {
    /// Values above `base` and below `limit`.
    pub fn range(base: u32, limit: u32) -> Self {
        Self { base, next: base, limit, free: VecDeque::new(), queued: HashSet::new() }
    }

    /// A process's values for its handles to objects shared with other
    /// processes (`kobj`, #1479): from `kobj::FIRST_HANDLE` up to
    /// `kobj::END_HANDLE`.
    pub fn shared() -> Self {
        Self::range(kobj::FIRST_HANDLE, kobj::END_HANDLE)
    }

    /// The highest value handed out (`base`: none).
    pub fn frontier(&self) -> u32 {
        self.next
    }

    /// Fresh values only from above `value`: a child's inherited handles
    /// have its parent's values, up to the parent's frontier.
    pub fn reserve_through(&mut self, value: u32) {
        self.next = self.next.max(value & !3).min(self.limit.saturating_sub(4) & !3);
    }

    /// The next value to try: the oldest that went back once enough have
    /// (or once no fresh one is left), else a fresh one. None when all are
    /// in use.
    pub(crate) fn candidate(&mut self) -> Option<u32> {
        self.next_value().map(|(value, _)| value)
    }

    /// The same, with whether it is one that went back (and so may still
    /// have a closed mark somewhere).
    pub(crate) fn next_value(&mut self) -> Option<(u32, bool)> {
        let fresh_left = self.next + 4 < self.limit;
        if self.free.len() > QUARANTINE || !fresh_left {
            if let Some(value) = self.free.pop_front() {
                self.queued.remove(&value);
                return Some((value, true));
            }
        }
        if fresh_left {
            self.next += 4;
            return Some((self.next, false));
        }
        None
    }

    /// `value` goes back: whether it did (a value never handed out, or
    /// back already, does not).
    pub(crate) fn give_back(&mut self, value: u32) -> bool {
        if value <= self.base || value > self.next || value & 3 != 0 || !self.queued.insert(value) {
            return false;
        }
        self.free.push_back(value);
        true
    }

    /// Whether `value` went back and waits to be handed out again.
    pub fn is_back(&self, value: u32) -> bool {
        self.queued.contains(&value)
    }

    /// How many values wait to be handed out again.
    pub fn back(&self) -> usize {
        self.free.len()
    }

    /// Values below `limit` only (a test's small table).
    #[cfg(any(test, feature = "testing"))]
    pub fn set_limit(&mut self, limit: u32) {
        self.limit = limit;
    }
}

/// Values kept out of use while something of OTW's holds them past a
/// close (#1466, #1480): a leaf's socket, the object of a registered or
/// thread-pool wait, the event a network watch sets. Counted: each holder
/// lets go of its own.
#[derive(Debug, Default)]
pub struct Pins(std::collections::HashMap<u32, u32>);

impl Pins {
    /// One more holder of `value`.
    pub fn insert(&mut self, value: u32) {
        *self.0.entry(value).or_insert(0) += 1;
    }

    /// One holder of `value` let it go: whether none holds it now.
    pub fn remove(&mut self, value: &u32) -> bool {
        match self.0.get_mut(value) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            Some(_) => {
                self.0.remove(value);
                true
            }
            None => false,
        }
    }

    pub fn contains(&self, value: &u32) -> bool {
        self.0.contains_key(value)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Keep `value` out of use while a holder of OTW's keeps it past a close
/// (see [`Pins`]); 0 is none.
pub fn pin(ctx: &ApiContext, value: u32) {
    if value != 0 {
        ctx.shared.borrow_mut().pinned.insert(value);
    }
}

/// A holder let `value` go ([`pin`]): if the program closed it meanwhile
/// and nothing else names it, it goes back.
pub fn unpin(ctx: &ApiContext, value: u32) {
    if value != 0 && ctx.shared.borrow_mut().pinned.remove(&value) {
        closed(ctx, value);
    }
}

/// Whether a table of the process's own state names `value`: an object
/// behind it, or what goes with one (its access, inheritance, a file's
/// mapping or view of it, a wait under way on it). See the module.
pub(crate) fn names(shared: &SharedState, value: u32) -> bool {
    let sync = &shared.sync;
    if sync.names(value)
        || shared.files.contains_key(&value)
        || shared.file_paths.contains_key(&value)
        || shared.file_access.contains_key(&value)
        || shared.kept_times.contains_key(&value)
        || shared.finds.contains_key(&value)
        || shared.own_inheritable.contains(&value)
        || shared.file_mappings.contains_key(&value)
        || shared.file_mapping_protect.contains_key(&value)
        || shared.image_mappings.contains(&value)
        || shared.section_bytes.contains_key(&value)
        || shared.section_copies.contains_key(&value)
        || shared.stand_ins.contains_key(&value)
        || shared.pinned.contains(&value)
        || shared.procs.snapshots.contains_key(&value)
        || crate::win32::keyed::is_event(&shared.keyed, value)
        || shared.nt6.pipe_fs.contains(&value)
        || crate::win32::nt6::powerreq::is_request(shared, value)
        || shared.std_handles.contains(&value)
        // (A completion port: its queue stays after its handle closes
        // while something posts to it or waits on it, #1490.)
        || shared.nt.ports.contains_key(&value)
    {
        return true;
    }
    shared.file_mappings.values().any(|&(file, _)| file == value)
        || shared.mapped_views.values().any(|&(mapping, _, _)| mapping == value)
        || shared.mapped_files.names(value)
        || crate::win32::kernel32::names_handle(shared, value)
        || crate::win32::netfs::names(shared, value)
}

/// The program, or OTW for it, closed `value` (CloseHandle, FindClose,
/// closesocket, DUPLICATE_CLOSE_SOURCE, the last wait on a closed handle
/// ending): it goes back to be handed out again if nothing names it any
/// more (see the module). Called after the close, with no lock held and
/// the process's state not borrowed; for a value that is no kernel
/// handle's, still open, or back already, nothing happens.
pub fn closed(ctx: &ApiContext, value: u32) {
    if value & 3 != 0 || value <= BASE || value >= kobj::END_HANDLE {
        return;
    }
    if value >= kobj::FIRST_HANDLE {
        return shared_closed(ctx, value);
    }
    let pid = {
        let shared = ctx.shared.borrow();
        let values = &shared.kernel_handles;
        if value > values.frontier() || values.is_back(value) || names(&shared, value) {
            return;
        }
        shared.pid
    };
    // What other processes and the machine's tables have of it: an object
    // shared at its value, one revoked there, a handle another process
    // may duplicate out, a KTM transaction.
    if kobj::with(|k| k.names(pid, value)) || kobj::exported::has(pid, value) || crate::win32::registry::is_transaction(pid, value) {
        return;
    }
    ctx.shared.borrow_mut().kernel_handles.give_back(value);
}

/// [`closed`] for a value of `kobj`'s (#1479): it goes back to the
/// process's values there once neither its own state (a wait under way, a
/// pin, a file or mapping taken in from it) nor `kobj` (its handle, revoked
/// or not) nor another table of the machine's names it. Its closed mark
/// stays through the quarantine; the process forgets it once the value is
/// handed out again (`kobj::take_reissued`).
fn shared_closed(ctx: &ApiContext, value: u32) {
    let pid = {
        let shared = ctx.shared.borrow();
        if names(&shared, value) {
            return;
        }
        shared.pid
    };
    if kobj::exported::has(pid, value) || crate::win32::registry::is_transaction(pid, value) {
        return;
    }
    kobj::with(|k| k.give_back(pid, value));
}

/// Forget the closed marks of this process's values `kobj` handed out
/// again since its last call (#1479): a new handle's, closed no more.
/// Called before a call looks at its handles.
pub fn forget_reissued(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    let values = kobj::take_reissued(pid);
    if values.is_empty() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    for value in values {
        shared.sync.forget_closed(value);
    }
}

impl SharedState {
    /// A handle value for a kernel object (an event, a mutex, a thread, a
    /// file...): a multiple of 4, as Windows' are. Programs use the low
    /// two bits: an OVERLAPPED's hEvent with bit 0 set asks for no
    /// completion-port packet, and Qt's QLocalServer gave
    /// ConnectNamedPipe its event 0x20d, read as 0x20c with the bit set,
    /// so the event was never signalled and a second NotepadNext's
    /// connection was never seen (#35). A value closed comes out again
    /// (see [`handle_values`](self)); None, with ERROR_NO_SYSTEM_RESOURCES
    /// as the last error, when every one is in use.
    pub fn alloc_kernel_handle(&mut self) -> Option<u32> {
        loop {
            let Some(value) = self.kernel_handles.candidate() else {
                self.last_error = ERROR_NO_SYSTEM_RESOURCES;
                return None;
            };
            // (One that went back named again since, or an inherited
            // handle's above the frontier: never handed out over it.)
            if names(self, value) {
                continue;
            }
            // Closed no more: a new handle's.
            self.sync.forget_closed(value);
            return Some(value);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn values_go_back_once_and_come_out_oldest_first_after_the_quarantine() {
        let mut values = KernelHandles::default();
        let first: Vec<u32> = (0..QUARANTINE + 2).map(|_| values.candidate().unwrap()).collect();
        assert_eq!(first[0], 0x204);
        assert!(first.windows(2).all(|w| w[1] == w[0] + 4));
        for &value in &first {
            assert!(values.give_back(value));
            assert!(!values.give_back(value), "{value:#x} back twice");
        }
        // Not handed out, or no multiple of 4: never back.
        assert!(!values.give_back(values.frontier() + 4));
        assert!(!values.give_back(0x205));
        assert!(!values.give_back(BASE));
        // More than the quarantine wait: the oldest comes out, then the next.
        assert_eq!(values.candidate(), Some(first[0]));
        assert_eq!(values.candidate(), Some(first[1]));
        // As many as the quarantine wait: fresh ones again.
        assert_eq!(values.back(), QUARANTINE);
        assert_eq!(values.candidate(), Some(first[QUARANTINE + 1] + 4));
    }

    #[test]
    fn with_no_fresh_value_left_one_back_comes_out_at_once_and_none_is_none() {
        let mut values = KernelHandles::default();
        values.set_limit(BASE + 4 * 3);
        let all: Vec<u32> = std::iter::from_fn(|| values.candidate()).collect();
        assert_eq!(all, [0x204, 0x208]);
        assert_eq!(values.candidate(), None);
        assert!(values.give_back(0x208));
        assert_eq!(values.candidate(), Some(0x208));
        assert_eq!(values.candidate(), None);
    }

    #[test]
    fn a_child_takes_fresh_values_above_its_parents() {
        let mut values = KernelHandles::default();
        values.reserve_through(0x1002);
        assert_eq!(values.candidate(), Some(0x1004));
        values.reserve_through(0x400);
        assert_eq!(values.candidate(), Some(0x1008));
    }
}
