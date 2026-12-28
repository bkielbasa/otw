//! NTDLL's NtCreateNamedPipeFile (#2152): CreateNamedPipeW's pipe, made
//! from the native call's arguments, and the named pipe file system's
//! handle (`\Device\NamedPipe\`) Rust's std makes its pipes in: an unnamed
//! pipe relative to it, whose client end opens relative to the server's.
//!
//! What Windows does (`scripts/windows-oracle/fib2152.c ntpipe`, Server
//! 2025 and 2022, x64 and x86):
//!
//! - NtOpenFile of `\Device\NamedPipe\` (with or without its backslash)
//!   gives a handle, FILE_OPENED;
//! - NtCreateNamedPipeFile gives the server end, FILE_CREATED, or
//!   FILE_OPENED for another instance of a pipe that is there (FILE_OPEN,
//!   FILE_OPEN_IF); FILE_CREATE of one that is there, or another sharing
//!   (direction) than its first instance's: STATUS_ACCESS_DENIED;
//!   FILE_OPEN of one that is not: STATUS_OBJECT_NAME_NOT_FOUND;
//! - an instance past the count the pipe's first instance was made with:
//!   STATUS_INSTANCE_NOT_AVAILABLE, whatever disposition, sharing, type
//!   or count the call gives, the pipe CreateNamedPipe's or this call's
//!   (`ctrl2404.c ntpipe`, #2405; `testdata/ctrl2404-windows.txt`). A
//!   further instance has the pipe's type and count: its own type and
//!   count are not looked at (0 neither);
//! - STATUS_INVALID_PARAMETER: a message read mode of a byte pipe, a read
//!   or completion mode other than 0 and 1, no instances for a new pipe,
//!   another disposition, no sharing or FILE_SHARE_DELETE,
//!   FILE_DIRECTORY_FILE, no timeout; an instance count over 255 (-1
//!   among them) is 255 (unlimited);
//! - a name outside the pipe file system: STATUS_INVALID_DEVICE_REQUEST;
//!   neither a name nor a root: STATUS_OBJECT_PATH_SYNTAX_BAD;
//! - the I/O status block is written only on success.
//!
//! The direction is the sharing's: FILE_SHARE_WRITE lets clients write
//! (PIPE_ACCESS_INBOUND), FILE_SHARE_READ read (PIPE_ACCESS_OUTBOUND); a
//! handle without FILE_SYNCHRONOUS_IO_* does overlapped I/O.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicU32, Ordering};

use crate::win32::kobj::{self, Object};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_NAME_INVALID: u32 = 0xC000_0033;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_OBJECT_PATH_SYNTAX_BAD: u32 = 0xC000_003B;
const STATUS_INSUFFICIENT_RESOURCES: u32 = 0xC000_009A;
const STATUS_INSTANCE_NOT_AVAILABLE: u32 = 0xC000_00AB;

const FILE_OPEN: u32 = 1;
const FILE_CREATE: u32 = 2;
const FILE_OPEN_IF: u32 = 3;
const FILE_DIRECTORY_FILE: u32 = 0x1;
const FILE_SYNCHRONOUS_IO: u32 = 0x30;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;

const PIPE_ACCESS_INBOUND: u32 = 1;
const PIPE_ACCESS_OUTBOUND: u32 = 2;
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x8_0000;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const PIPE_UNLIMITED_INSTANCES: u32 = 255;

/// The named pipe file system's name.
pub const PIPE_FS: &str = "\\Device\\NamedPipe\\";

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "NtCreateNamedPipeFile" | "ZwCreateNamedPipeFile").then_some(14)
}

/// Whether a native name is the named pipe file system itself.
pub fn is_pipe_fs(native: &str) -> bool {
    native.trim_end_matches('\\').eq_ignore_ascii_case(PIPE_FS.trim_end_matches('\\'))
}

/// A new handle of the process's to the named pipe file system.
pub fn open_fs(ctx: &ApiContext) -> Option<u32> {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_kernel_handle()?;
    shared.nt6.pipe_fs.insert(handle);
    Some(handle)
}

/// The native name `name` relative to the handle `root` is: in the pipe
/// file system for its handle, or, empty, the pipe of which `root` is the
/// server end (`fib2152.c ntpipe rust-theirs`). None for another root.
pub fn rooted(ctx: &ApiContext, root: u32, name: &str) -> Option<String> {
    if ctx.shared.borrow().nt6.pipe_fs.contains(&root) {
        return Some(format!("{PIPE_FS}{name}"));
    }
    if !name.is_empty() {
        return None;
    }
    let me = ctx.shared.borrow().pid;
    let key = kobj::with(|k| match k.get(me, root) {
        Some(Object::PipeEnd { pipe, side: 0 }) => k.pipes.get(pipe).map(|p| p.name.clone()),
        _ => None,
    })?;
    Some(format!("{PIPE_FS}{}", key.strip_prefix("\\\\.\\pipe\\").unwrap_or(&key)))
}

/// The arguments that make a pipe, checked as Windows checks them.
#[derive(Debug, PartialEq)]
pub struct Request {
    pub open_mode: u32,
    pub pipe_mode: u32,
    pub instances: u32,
    pub out_size: u32,
    pub in_size: u32,
    pub timeout_ms: u32,
}

/// (share, disposition, options, type, read mode, completion mode,
/// instances, inbound quota, outbound quota, timeout in 100 ns units or
/// None) as CreateNamedPipeW's arguments, or the status Windows refuses
/// them with.
#[allow(clippy::too_many_arguments)]
pub fn request(share: u32, disposition: u32, options: u32, kind: u32, read_mode: u32, completion: u32, instances: u32, inbound: u32, outbound: u32, timeout: Option<i64>) -> Result<Request, u32> {
    let bad = kind & !3 != 0
        || read_mode > 1
        || (read_mode == 1 && kind & 1 == 0)
        || completion > 1
        || instances == 0
        || !matches!(disposition, FILE_OPEN | FILE_CREATE | FILE_OPEN_IF)
        || share == 0
        || share & !(FILE_SHARE_READ | FILE_SHARE_WRITE) != 0
        || options & FILE_DIRECTORY_FILE != 0;
    let Some(timeout) = timeout.filter(|_| !bad) else {
        return Err(STATUS_INVALID_PARAMETER);
    };
    let mut open_mode = 0;
    if share & FILE_SHARE_WRITE != 0 {
        open_mode |= PIPE_ACCESS_INBOUND;
    }
    if share & FILE_SHARE_READ != 0 {
        open_mode |= PIPE_ACCESS_OUTBOUND;
    }
    if disposition == FILE_CREATE {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    if options & FILE_SYNCHRONOUS_IO == 0 {
        open_mode |= FILE_FLAG_OVERLAPPED;
    }
    // PIPE_TYPE_MESSAGE, PIPE_READMODE_MESSAGE, PIPE_NOWAIT,
    // PIPE_REJECT_REMOTE_CLIENTS.
    let pipe_mode = (kind & 1) << 2 | read_mode << 1 | completion | (kind & 2) << 2;
    // A relative time (negative); an absolute one is not a default wait.
    let timeout_ms = if timeout < 0 { u32::try_from(timeout.unsigned_abs() / 10_000).unwrap_or(u32::MAX) } else { 0 };
    // (More than 255, -1 among them, is 255: unlimited.)
    let instances = instances.min(PIPE_UNLIMITED_INSTANCES);
    Ok(Request { open_mode, pipe_mode, instances, out_size: outbound, in_size: inbound, timeout_ms })
}

/// A name for an unnamed pipe of the process's: one no other pipe has.
fn unnamed(ctx: &ApiContext) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let pid = ctx.shared.borrow().pid;
    format!("\\\\.\\pipe\\otw-unnamed-{pid:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// NtCreateNamedPipeFile(&handle, access, attributes, &io status, share,
/// disposition, options, type, read mode, completion mode, instances,
/// inbound quota, outbound quota, &timeout): the status. Every pointer
/// whole.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let (handle_at, attributes, io) = (arg(0), arg(2), arg(3));
    let timeout = if arg(13) == 0 { None } else { memory.read_u64_at(arg(13)).map(|t| t as i64) };
    // (No instances is refused for a new pipe only: one that is there has
    // its count.)
    let countless = p(10) == 0;
    let wanted = match request(p(4), p(5), p(6), p(7), p(8), p(9), if countless { 1 } else { p(10) }, p(11), p(12), timeout) {
        Ok(wanted) => wanted,
        Err(status) => return status,
    };
    if attributes == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let ptr = u64::from(memory.ptr_size());
    let root = memory.read_ptr_at(attributes + ptr).unwrap_or(0) as u32;
    let name = crate::win32::ntfile::relative_name(memory, attributes);
    let native = match (root, name) {
        (0, None) => return STATUS_OBJECT_PATH_SYNTAX_BAD,
        (0, Some(name)) => name,
        (root, name) => match rooted(ctx, root, name.as_deref().unwrap_or("")) {
            Some(native) => native,
            None => return STATUS_INVALID_DEVICE_REQUEST,
        },
    };
    let path = if is_pipe_fs(&native) {
        unnamed(ctx)
    } else {
        match crate::win32::ntfile::win32_path(&native) {
            Some(path) if path.get(..9).is_some_and(|start| start.eq_ignore_ascii_case("\\\\.\\pipe\\")) && path.len() > 9 => path,
            _ => return STATUS_INVALID_DEVICE_REQUEST,
        }
    };
    let there = super::pipe_instance(&super::pipe_key(ctx, &path)).is_some();
    if countless && !there {
        return STATUS_INVALID_PARAMETER;
    }
    if p(5) == FILE_OPEN && !there {
        return STATUS_OBJECT_NAME_NOT_FOUND;
    }
    let made = make(ctx, memory, &path, &wanted, attributes);
    let handle = match made {
        Ok(handle) => handle,
        Err(error) => {
            return match error {
                5 => STATUS_ACCESS_DENIED,
                123 => STATUS_OBJECT_NAME_INVALID,
                87 => STATUS_INVALID_PARAMETER,
                // ERROR_PIPE_BUSY: the pipe has all its instances.
                231 => STATUS_INSTANCE_NOT_AVAILABLE,
                _ => STATUS_INSUFFICIENT_RESOURCES,
            }
        }
    };
    let _ = memory.write_ptr_at(handle_at, u64::from(handle));
    // FILE_OPENED for another instance, FILE_CREATED for a new pipe.
    crate::win32::ntfile::write_io_status(memory, io, 0, if there { 1 } else { 2 });
    0
}

/// CreateNamedPipeW's pipe: its handle, or the Win32 error. The name and
/// the SECURITY_ATTRIBUTES (OBJECT_ATTRIBUTES' descriptor and OBJ_INHERIT)
/// are OTW's, in the process's heap.
fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, wanted: &Request, attributes: u64) -> Result<u32, u32> {
    let resources = crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES;
    let ptr = memory.ptr_size();
    let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let text = ctx.shared.borrow_mut().heap.alloc(units.len() as u32).ok_or(resources)?;
    let _ = memory.write_bytes(text, &units);
    let descriptor = memory.read_ptr_at(attributes + 4 * u64::from(ptr)).unwrap_or(0);
    let attributes_at = if ptr == 8 { 0x18 } else { 0xC };
    let inherit = memory.read_u32_at(attributes + attributes_at).unwrap_or(0) & 2 != 0;
    let security = if descriptor == 0 && !inherit { None } else { ctx.shared.borrow_mut().heap.alloc(3 * ptr) };
    if let Some(at) = security {
        let _ = memory.write_u32(at, 3 * ptr);
        let _ = memory.write_ptr(at + ptr, descriptor);
        let _ = memory.write_u32(at + 2 * ptr, u32::from(inherit));
    }
    let args = [text, wanted.open_mode, wanted.pipe_mode, wanted.instances, wanted.out_size, wanted.in_size, wanted.timeout_ms, security.unwrap_or(0)];
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    let error = ctx.shared.borrow().last_error;
    let outcome = crate::win32::x64::as_call(ctx, &wide, || super::call(ctx, memory, "CreateNamedPipeW", &wide));
    let failed = ctx.shared.borrow().last_error;
    ctx.shared.borrow_mut().last_error = error;
    ctx.shared.borrow_mut().heap.free(text);
    if let Some(at) = security {
        ctx.shared.borrow_mut().heap.free(at);
    }
    match outcome.map(|o| o.value) {
        Some(handle) if handle != u32::MAX && handle != 0 => Ok(handle),
        _ => Err(failed),
    }
}

#[cfg(test)]
#[path = "ntpipe_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "ntpipe2405_tests.rs"]
mod ntpipe2405_tests;
