//! CreateNamedPipe (#2382). As measured on Windows
//! (`scripts/windows-oracle/pipe2382.c inst`, Server 2025 and 2022, x64
//! and x86 alike; `testdata/pipe2382-windows.txt`):
//!
//! - No name, or an empty one: ERROR_PATH_NOT_FOUND (3). A name outside
//!   `\\.\pipe\`, or that folder alone: ERROR_INVALID_NAME (123).
//! - No instances, more than 255 (PIPE_UNLIMITED_INSTANCES), or neither
//!   PIPE_ACCESS_INBOUND nor PIPE_ACCESS_OUTBOUND: ERROR_INVALID_PARAMETER
//!   (87), whether or not the pipe is there.
//! - A pipe that is there has the instance count, the type and the access
//!   its first instance was made with. Another instance once it has that
//!   many: ERROR_PIPE_BUSY (231), whatever count, access or flag the call
//!   gives. Another with another access, or with
//!   FILE_FLAG_FIRST_PIPE_INSTANCE: ERROR_ACCESS_DENIED (5). Else it is
//!   made, with the last error ERROR_ALREADY_EXISTS (183): its type and
//!   count are the pipe's (GetNamedPipeInfo), its buffer sizes, read mode,
//!   wait mode and overlapped flag its own.
//! - An instance whose server end closed no longer counts, its client
//!   open or not.
//!
//! A program that asks for one instance too many, or with the wrong
//! access, to see it refused, and so never closes the handle, left a
//! listening instance behind here: the next client of the name connected
//! to that one, and the server's ConnectNamedPipe of its own instance
//! waited for ever.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_INVALID_NAME: u32 = 123;
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x8_0000;
/// PIPE_ACCESS_INBOUND | PIPE_ACCESS_OUTBOUND.
const PIPE_ACCESS: u32 = 3;

/// The access each pipe (an instance) was made with, by its id.
static ACCESS: std::sync::Mutex<std::collections::BTreeMap<u64, u32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn accesses() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u64, u32>> {
    ACCESS.lock().unwrap_or_else(|p| p.into_inner())
}

/// The access pipe `pipe` was made with (PIPE_ACCESS_INBOUND,
/// PIPE_ACCESS_OUTBOUND or both); None: not by CreateNamedPipe.
pub(super) fn access_of(pipe: u64) -> Option<u32> {
    accesses().get(&pipe).copied()
}

/// What the pipe named `name` (its key) is, if an instance of it is
/// there: its first instance, how many there are, how many there may be,
/// whether it is a message pipe, and its access.
struct There {
    first: u64,
    count: u32,
    max: u32,
    message: bool,
    reject_remote: bool,
    access: Option<u32>,
}

fn there(name: &str) -> Option<There> {
    let first = pipe_instance(name)?;
    let name = name.to_ascii_lowercase();
    let (count, max, message, reject_remote) = kobj::with(|k| {
        let count = k.pipes.values().filter(|p| p.name == name && !p.closed[0]).count() as u32;
        k.pipes.get(&first).map(|p| (count, p.max_instances, p.message, p.reject_remote))
    })?;
    Some(There { first, count, max, message, reject_remote, access: accesses().get(&first).copied() })
}

/// The error of the name at `va`, when it is no pipe's.
fn name_error(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> u32 {
    if va == 0 || name_in(memory, va, wide).is_empty() { ERROR_PATH_NOT_FOUND } else { ERROR_INVALID_NAME }
}

/// CreateNamedPipeA and CreateNamedPipeW (name, open mode, pipe mode,
/// instances, out size, in size, timeout, attributes); None for another
/// call.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if !matches!(name, "CreateNamedPipeW" | "CreateNamedPipeA") {
        return None;
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(INVALID_HANDLE_VALUE, 8))
    };
    let me = pid(ctx);
    let wide = name.ends_with('W');
    let Some(given) = pipe_name_in(memory, arg(0), wide).filter(|n| n.len() > "\\\\.\\pipe\\".len()) else {
        return fail(name_error(memory, arg(0), wide));
    };
    let pipe_name = pipe_key(ctx, &given);
    let shown = pipe_info::shown_name(&name_in(memory, arg(0), wide));
    let (open_mode, pipe_mode, instances) = (p(1), p(2), p(3));
    if instances == 0 || instances > PIPE_UNLIMITED_INSTANCES || open_mode & PIPE_ACCESS == 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    // Message read mode of a byte pipe (`pipe1518.c byte-create-msgmode`).
    if pipe_mode & message::PIPE_READMODE_MESSAGE != 0 && pipe_mode & message::PIPE_TYPE_MESSAGE == 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let existing = there(&pipe_name);
    // Another instance of a pipe that is there asks its security for
    // FILE_CREATE_PIPE_INSTANCE; a new name, the pipe file system's (#442).
    let refused = match &existing {
        Some(pipe) if pipe.max != PIPE_UNLIMITED_INSTANCES && pipe.count >= pipe.max => Some(ERROR_PIPE_BUSY),
        Some(_) if open_mode & FILE_FLAG_FIRST_PIPE_INSTANCE != 0 => Some(ERROR_ACCESS_DENIED),
        Some(pipe) if pipe.access.is_some_and(|access| access != open_mode & PIPE_ACCESS) => Some(ERROR_ACCESS_DENIED),
        Some(pipe) => (!may_use_pipe(ctx, pipe.first, object_acl::FILE_CREATE_PIPE_INSTANCE)).then_some(ERROR_ACCESS_DENIED),
        // An AppContainer makes new pipes only in its own directory (#447:
        // elsewhere ERROR_ACCESS_DENIED, a capability or not).
        None => {
            let allowed = match package(ctx) {
                Some(package) => pipe_name.starts_with(&kobj::pipe_directory(&package)),
                None => object_acl::may_create_pipe(&crate::win32::security::handles::effective(ctx)),
            };
            (!allowed).then_some(ERROR_ACCESS_DENIED)
        }
    };
    if let Some(code) = refused {
        return fail(code);
    }
    let made = kobj::with(|k| {
        let pipe = k.new_pipe(&pipe_name);
        if let Some(made) = k.pipes.get_mut(&pipe) {
            // The pipe's type and instance count are its first instance's.
            made.message = existing.as_ref().map_or(pipe_mode & message::PIPE_TYPE_MESSAGE != 0, |pipe| pipe.message);
            made.reject_remote = existing.as_ref().map_or(pipe_mode & message::PIPE_REJECT_REMOTE_CLIENTS != 0, |pipe| pipe.reject_remote);
            made.mode[0] = pipe_mode & (message::PIPE_READMODE_MESSAGE | message::PIPE_NOWAIT);
            if !made.message {
                made.mode[0] &= !message::PIPE_READMODE_MESSAGE;
            }
            made.sizes = [p(4), p(5)];
            made.max_instances = existing.as_ref().map_or(instances, |pipe| pipe.max);
            made.timeout = p(6);
            made.shown = shown.clone();
            made.pids[0] = me;
        }
        let Some(end) = k.create(me, Object::PipeEnd { pipe, side: 0 }) else {
            // (No value left, #1479.)
            k.pipes.remove(&pipe);
            return None;
        };
        // Without FILE_FLAG_OVERLAPPED in its open mode (#1251).
        if open_mode & FILE_FLAG_OVERLAPPED == 0 {
            k.set_synchronous(me, end);
        }
        k.set_file_access(me, end, Some(rights::of_server(open_mode)));
        let mut accesses = accesses();
        accesses.retain(|id, _| k.pipes.contains_key(id));
        accesses.insert(pipe, open_mode & PIPE_ACCESS);
        Some((end, pipe))
    });
    let Some((handle, pipe)) = made else {
        return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES);
    };
    // (The attributes whole: a 64-bit program's may be above 4 GiB, #2103.)
    if inherits(memory, arg(7)) {
        kobj::with(|k| k.set_inheritable(me, handle, true));
    }
    let object = object_acl::Object::Kernel(pipe);
    match &existing {
        // Every instance has the pipe's security.
        Some(other) => {
            let other = object_acl::Object::Kernel(other.first);
            if let Some(dacl) = object_acl::dacl(&other) {
                let _ = object_acl::set(object.clone(), dacl.as_deref(), false);
            }
            if let Some(label) = object_acl::label(&other) {
                object_acl::set_label(object, label);
            }
        }
        None => {
            let token = crate::win32::security::handles::effective(ctx);
            let _ = object_acl::set(object.clone(), Some(&object_acl::named_pipe_dacl(&token)), false);
            if let Some(label) = object_acl::creator_label(&token) {
                object_acl::set_label(object.clone(), label);
            }
            crate::win32::security::api::secure_new_object(ctx, memory, object, arg(7));
        }
    }
    if trace(ctx) {
        eprintln!("[ipc {me}] CreateNamedPipe {pipe_name} = {handle:#x}");
    }
    // (A WaitNamedPipe of the name looks again, #1577.)
    kobj::notify();
    set_error(ctx, if existing.is_some() { ERROR_ALREADY_EXISTS } else { 0 });
    Some(ApiOutcome::wide(handle as u64, 8))
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;
