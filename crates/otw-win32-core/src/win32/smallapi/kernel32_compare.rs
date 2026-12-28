//! CompareObjectHandles (KERNELBASE's) and NtCompareObjects under it:
//! whether two handles are of one object (#2260).
//!
//! As Windows did in `kern2260.c` (section `cmp`): a duplicate, a name
//! opened again and a pseudo handle are of the same object as the handle
//! they came from; a file opened twice is two. Another object is
//! ERROR_NOT_SAME_OBJECT (STATUS_NOT_SAME_OBJECT), a value that is no
//! handle, on either side, ERROR_INVALID_HANDLE.
//!
//! OTW's objects are in many tables. For kinds whose table does not say
//! which handles share an object (registry keys, snapshots, consoles) two
//! different handles are ERROR_NOT_SUPPORTED: neither answer is known.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::set_error;
use crate::win32::{keyed, kobj, mapped_file, no_handle, sync, ApiContext, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_NOT_SAME_OBJECT: u32 = 1656;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
const STATUS_NOT_SAME_OBJECT: u32 = 0xC000_01AC;

/// The object a handle is of, by what tells it from every other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Process(u32),
    Thread(u32),
    /// `kobj`'s, whichever process made it.
    Shared(u64),
    /// This process's own with one handle, by the handle.
    Own(u32),
    /// An open host file, by its address.
    File(usize),
    /// A file's mapping, by its section's address.
    Section(usize),
    KeyedEvent(u32),
    /// A handle whose table does not tell.
    Unknown(u32),
}

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "CompareObjectHandles" | "NtCompareObjects" | "ZwCompareObjects").then_some(2)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let answer = compare(ctx, memory, args[0], args[1]);
    if name != "CompareObjectHandles" {
        return Some(match answer {
            Ok(()) => 0,
            Err(ERROR_NOT_SAME_OBJECT) => STATUS_NOT_SAME_OBJECT,
            Err(ERROR_INVALID_HANDLE) => STATUS_INVALID_HANDLE,
            Err(_) => STATUS_NOT_SUPPORTED,
        });
    }
    Some(match answer {
        Ok(()) => 1,
        Err(error) => {
            set_error(ctx, error);
            0
        }
    })
}

fn compare(ctx: &ApiContext, memory: &dyn GuestMemory, first: u32, second: u32) -> Result<(), u32> {
    match (object(ctx, memory, first)?, object(ctx, memory, second)?) {
        (a, b) if a == b => Ok(()),
        (Object::Unknown(_), Object::Unknown(_)) => Err(ERROR_NOT_SUPPORTED),
        _ => Err(ERROR_NOT_SAME_OBJECT),
    }
}

fn object(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> Result<Object, u32> {
    let handle = no_handle::untag(ctx, handle);
    if handle == u32::MAX {
        return Ok(Object::Process(ctx.shared.borrow().pid));
    }
    if no_handle::is_no_handle(ctx, handle) {
        return Err(ERROR_INVALID_HANDLE);
    }
    if let Some(thread) = sync::thread_id_of(ctx, memory, handle) {
        return Ok(Object::Thread(thread));
    }
    if let Some(process) = sync::process_id(ctx, handle) {
        return Ok(Object::Process(process));
    }
    let pid = ctx.shared.borrow().pid;
    if let Some(id) = kobj::with(|k| k.object_id(pid, handle)) {
        return Ok(Object::Shared(id));
    }
    if let Some(section) = mapped_file::file_of(ctx, handle) {
        return Ok(Object::Section(std::rc::Rc::as_ptr(&section) as *const u8 as usize));
    }
    if let Some(event) = keyed::event_of(ctx, handle) {
        return Ok(Object::KeyedEvent(event));
    }
    let shared = ctx.shared.borrow();
    if let Some(file) = shared.files.get(&handle) {
        return Ok(Object::File(std::sync::Arc::as_ptr(&file.shared()) as *const u8 as usize));
    }
    // (A duplicate of one of these is shared, or the same handle.)
    if shared.sync.has(handle) || shared.file_mappings.contains_key(&handle) {
        return Ok(Object::Own(handle));
    }
    Ok(Object::Unknown(handle))
}

#[cfg(test)]
#[path = "kernel32_compare_tests.rs"]
mod tests;
