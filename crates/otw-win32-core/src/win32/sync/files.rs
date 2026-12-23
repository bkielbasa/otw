//! A leaf's handle a wait takes as its file object's event (a socket,
//! #1552): on Windows WaitForSingleObject of a file handle waits on the
//! file object's own event, which the I/O manager unsets as an I/O of the
//! object starts and sets as one ends whose OVERLAPPED has no event. The
//! leaf keeps the state ([`set_file_signalled`]); the waits read it here
//! for every handle of the object (a socket's copies share it), and its
//! handles' waiters are woken as it is set. A wait on a leaf's handle
//! learns from the leaf which object it is (`Dll::file_object`), the
//! first time, so a handle never waited on costs nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The file objects of leaves' handles that waits looked at.
#[derive(Debug, Default)]
pub struct FileObjects {
    /// A handle and the object it names (the leaf's value for it).
    handles: HashMap<u32, u32>,
    /// Each object's event: set or not (one whose I/O changed it, or one
    /// a wait looked at).
    signalled: HashMap<u32, bool>,
}

impl FileObjects {
    /// Whether `handle`'s object is signalled; `None`: no such handle.
    pub(super) fn signalled_of(&self, handle: u32) -> Option<bool> {
        let object = self.handles.get(&handle)?;
        Some(self.signalled.get(object).copied().unwrap_or(true))
    }
}

/// `object`'s event is set (`on`) or unset; a set one's waiters are woken.
pub fn set_file_signalled(ctx: &ApiContext, object: u32, on: bool) {
    let waiters: Vec<u32> = {
        let mut shared = ctx.shared.borrow_mut();
        let files = &mut shared.sync.files;
        files.signalled.insert(object, on);
        if !on {
            return;
        }
        files.handles.iter().filter(|&(_, &o)| o == object).map(|(&h, _)| h).collect()
    };
    for handle in waiters {
        wake_handle(ctx, handle);
    }
}

/// Whether `object`'s event is set, `None` when no I/O or wait has given
/// it a state yet.
pub fn file_signalled(ctx: &ApiContext, object: u32) -> Option<bool> {
    ctx.shared.borrow().sync.files.signalled.get(&object).copied()
}

/// `handle` is closed: a wait no longer takes it as its object's.
pub fn forget_file_handle(ctx: &ApiContext, handle: u32) {
    ctx.shared.borrow_mut().sync.files.handles.remove(&handle);
}

/// `object` is gone (its last handle closed): its state and handles.
pub fn forget_file_object(ctx: &ApiContext, object: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let files = &mut shared.sync.files;
    files.signalled.remove(&object);
    files.handles.retain(|_, o| *o != object);
}

/// A wait starts on `handles`: each one a leaf's that waits as a file
/// object and is not known here yet is noted with its object (whose event
/// is, until its I/O says otherwise, as the leaf says).
pub(super) fn note_waited(ctx: &ApiContext, handles: &[u32]) {
    for &handle in handles {
        let unknown = {
            let shared = ctx.shared.borrow();
            shared.stand_ins.contains_key(&handle) && !shared.sync.files.handles.contains_key(&handle)
        };
        if !unknown {
            continue;
        }
        if let Some((object, signalled)) = crate::win32::dlls::registry::file_object(ctx, handle) {
            let mut shared = ctx.shared.borrow_mut();
            let files = &mut shared.sync.files;
            files.handles.insert(handle, object);
            files.signalled.entry(object).or_insert(signalled);
        }
    }
}
