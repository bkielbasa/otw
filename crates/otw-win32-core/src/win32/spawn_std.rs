//! The standard handles a child gets of its parent's (`std1209.c`,
//! #1209, #1224).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{kobj, ApiContext};

/// A standard handle value that means the console (none of its own).
fn is_console(handle: u32) -> bool {
    handle == 0 || (-12..=-10).contains(&(handle as i32))
}

/// The child's handle for standard handle `handle` of its parent
/// (`std1209.c`, #1209), not NULL; 0 (the console) for the console's.
/// Not `duplicate`d: the same value, which is the child's handle only
/// when it inherited it (a file is then the one open file with one share
/// mode: `share1198.c`, #1198), else no handle (ERROR_INVALID_HANDLE). `duplicate`: a handle of the child's
/// own to the same pipe or file, inheritable when the parent's is.
pub(super) fn std_handle_for(parent: &ApiContext, parent_pid: u32, pid: u32, handle: u32, duplicate: bool) -> u32 {
    if is_console(handle) || crate::win32::dlls::registry::console().is_console(parent, handle) {
        return 0;
    }
    if !duplicate {
        return handle;
    }
    // NUL: another number (`prepare` gives it the device).
    if crate::win32::crt::is_null_handle(parent, handle) {
        return parent.shared.borrow_mut().alloc_kernel_handle().unwrap_or(0);
    }
    let inheritable = parent.shared.borrow().own_inheritable.contains(&handle);
    if let Some(own) = kobj::with(|k| {
        let own = k.duplicate(parent_pid, handle, pid, None)?;
        k.set_inheritable(pid, own, k.inheritable(parent_pid).contains(&handle));
        Some(own)
    }) {
        return own;
    }
    // A leaf's object of the parent's (a socket, #1551): a handle of the
    // child's to it, which its leaf takes in, inheritable when the
    // parent's is.
    if let Some((kind, object)) = crate::win32::dlls::registry::share(parent, handle) {
        let inheritable = crate::win32::dlls::registry::inheritable(parent).contains(&handle);
        return kobj::with(|k| {
            let own = k.create(pid, kobj::Object::Leaf { kind, object })?;
            k.set_inheritable(pid, own, inheritable);
            Some(own)
        })
        .unwrap_or(0);
    }
    // A file of the parent's own: the child gets the same open file.
    let file = {
        let shared = parent.shared.borrow();
        shared.files.get(&handle).map(|f| (f.shared(), shared.file_paths.get(&handle).cloned().unwrap_or_default()))
    };
    match file {
        // (No value left in the child, #1479: no handle.)
        Some((file, path)) => kobj::with(|k| {
            let own = k.create(pid, kobj::Object::File { file, path })?;
            k.set_inheritable(pid, own, inheritable);
            Some(own)
        })
        .unwrap_or(0),
        None => handle,
    }
}
