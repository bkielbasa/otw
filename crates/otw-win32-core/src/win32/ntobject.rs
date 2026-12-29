//! NTDLL's named kernel objects (#1894): object directories, events,
//! mutants, semaphores and sections made and opened by OBJECT_ATTRIBUTES,
//! over KERNEL32's (and `ipc`'s, for what other processes share), as the
//! Cygwin and MSYS2 runtime (msys-2.0.dll, Git for Windows' bash) makes
//! every named object: in a directory of its own,
//! `\BaseNamedObjects\msys-2.0S5-<key>`, through NtCreateDirectoryObject's
//! handle as the RootDirectory.
//!
//! A native name is a KERNEL32 name ([`win32_name`]): one in
//! `\BaseNamedObjects` is `Global\`'s, one in the session's
//! `\Sessions\<n>\BaseNamedObjects` has no prefix, and one in any other
//! directory is named by its whole native path, which no Win32 name
//! (none starts with a backslash) meets.
//!
//! The calls' arguments and structures are those of the Windows Driver
//! Kit's documentation (ZwCreateEvent, ZwCreateDirectoryObject,
//! ZwCreateSection, OBJECT_ATTRIBUTES); RtlGetNtVersionNumbers is
//! undocumented: (&major, &minor, &build), the build's top four bits
//! 0xF on a release build of Windows (Cygwin masks them off).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ntnative::{free, kernel, object, wide_text};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
/// OBJ_OPENIF's success when the object was there.
pub const STATUS_OBJECT_NAME_EXISTS: u32 = 0x4000_0000;
const STATUS_UNSUCCESSFUL: u32 = 0xC000_0001;
const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_NO_MEMORY: u32 = 0xC000_0017;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
const STATUS_OBJECT_PATH_SYNTAX_BAD: u32 = 0xC000_003B;
const STATUS_MUTANT_NOT_OWNED: u32 = 0xC000_0046;
const STATUS_SEMAPHORE_LIMIT_EXCEEDED: u32 = 0xC000_0047;

/// OBJECT_ATTRIBUTES' Attributes.
const OBJ_INHERIT: u32 = 0x2;
const OBJ_OPENIF: u32 = 0x80;
/// NtCreateSection's SEC_IMAGE: an executable's section, not served here.
const SEC_IMAGE: u32 = 0x0100_0000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlGetNtVersionNumbers" => 3,
        "NtCreateDirectoryObject" | "NtOpenDirectoryObject" => 3,
        "NtCreateEvent" | "NtCreateSemaphore" => 5,
        "NtCreateMutant" => 4,
        "NtOpenEvent" | "NtOpenMutant" | "NtOpenSemaphore" | "NtOpenSymbolicLinkObject" | "NtQuerySymbolicLinkObject" => 3,
        "NtCreateSymbolicLinkObject" => 4,
        "NtSetEvent" | "NtResetEvent" | "NtPulseEvent" | "NtReleaseMutant" => 2,
        "NtClearEvent" | "NtAllocateLocallyUniqueId" | "NtQuerySystemTime" => 1,
        "NtReleaseSemaphore" => 3,
        "NtCreateSection" => 7,
        _ => return None,
    })
}

/// The KERNEL32 name of the native object name `native` (see the module
/// documentation).
pub fn win32_name(native: &str) -> String {
    let lower = native.to_ascii_lowercase();
    const GLOBAL: &str = "\\basenamedobjects\\";
    if let Some(rest) = lower.strip_prefix(GLOBAL) {
        if !rest.contains('\\') {
            return format!("Global\\{}", &native[GLOBAL.len()..]);
        }
        return native.to_string();
    }
    if let Some(rest) = lower.strip_prefix("\\sessions\\") {
        if let Some((session, tail)) = rest.split_once('\\') {
            if session.bytes().all(|b| b.is_ascii_digit()) && !session.is_empty() {
                if let Some(name) = tail.strip_prefix("basenamedobjects\\") {
                    if !name.contains('\\') {
                        return native[native.len() - name.len()..].to_string();
                    }
                }
            }
        }
    }
    native.to_string()
}

/// OBJECT_ATTRIBUTES' Attributes and SecurityDescriptor. Every address of
/// the program's here is whole: the MSYS2 runtime's structures are above
/// 4 GiB (#1919).
fn attributes_of(memory: &mut dyn GuestMemory, attributes: u64) -> (u32, u64) {
    if attributes == 0 {
        return (0, 0);
    }
    let ptr = u64::from(memory.ptr_size());
    let flags = memory.read_u32_at(attributes + 3 * ptr).unwrap_or(0);
    let descriptor = memory.read_ptr_at(attributes + 4 * ptr).unwrap_or(0);
    (flags, descriptor)
}

/// The object's KERNEL32 name: Ok(None) for none, Err(status) for a root
/// that is no object directory of the process's.
fn object_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, attributes: u64) -> Result<Option<String>, u32> {
    let (root, name) = object(memory, attributes);
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if root == 0 {
        if !name.starts_with('\\') {
            return Err(STATUS_OBJECT_PATH_SYNTAX_BAD);
        }
        return Ok(Some(win32_name(&name)));
    }
    let directory = crate::win32::ntnames::directory_of(ctx, root).ok_or(STATUS_INVALID_HANDLE)?;
    Ok(Some(win32_name(&format!("{directory}\\{name}"))))
}

/// A SECURITY_ATTRIBUTES (in the process's width) of `inherit` and
/// `descriptor`, in the process's heap; 0 when neither is asked for.
fn security_attributes(ctx: &ApiContext, memory: &mut dyn GuestMemory, inherit: bool, descriptor: u64) -> u32 {
    if !inherit && descriptor == 0 {
        return 0;
    }
    let ptr = memory.ptr_size();
    let at = ctx.shared.borrow_mut().heap.alloc(3 * ptr).unwrap_or(0);
    if at == 0 {
        return 0;
    }
    let _ = memory.write_u32(at, 3 * ptr);
    let _ = memory.write_ptr(at + ptr, descriptor);
    let _ = memory.write_u32(at + 2 * ptr, u32::from(inherit));
    at
}

/// The status of KERNEL32's error `error` for a call naming an object.
pub fn status_of(error: u32) -> u32 {
    match error {
        2 => STATUS_OBJECT_NAME_NOT_FOUND,
        3 => STATUS_OBJECT_PATH_NOT_FOUND,
        5 => STATUS_ACCESS_DENIED,
        6 => STATUS_OBJECT_TYPE_MISMATCH,
        8 | 14 => STATUS_NO_MEMORY,
        87 => STATUS_INVALID_PARAMETER,
        183 => STATUS_OBJECT_NAME_COLLISION,
        _ => STATUS_UNSUCCESSFUL,
    }
}

/// The status of KERNEL32's error for a call on a handle.
fn handle_status(error: u32) -> u32 {
    match error {
        5 => STATUS_ACCESS_DENIED,
        6 => STATUS_INVALID_HANDLE,
        288 => STATUS_MUTANT_NOT_OWNED,
        298 => STATUS_SEMAPHORE_LIMIT_EXCEEDED,
        87 => STATUS_INVALID_PARAMETER,
        _ => STATUS_UNSUCCESSFUL,
    }
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// Make or open an object with the KERNEL32 function `function`, the
/// security attributes and the name in front of its own `args`: the
/// handle written to `out`, and the status (OBJ_OPENIF's
/// STATUS_OBJECT_NAME_EXISTS; without it an object there already is a
/// collision). `name_last`: the name is the last argument (CreateEvent,
/// CreateMutex, CreateSemaphore, CreateFileMapping), else the third
/// (Open*: access, inherit, name).
pub(crate) fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, function: &str, out: u64, attributes: u64, args: &[u32], creates: bool) -> u32 {
    let key = match object_key(ctx, memory, attributes) {
        Ok(key) => key,
        Err(status) => return status,
    };
    if !creates && key.is_none() {
        return STATUS_INVALID_PARAMETER;
    }
    let (flags, descriptor) = attributes_of(memory, attributes);
    let text = key.as_deref().map_or(0, |key| wide_text(ctx, memory, key));
    let (handle, error) = if creates {
        let security = security_attributes(ctx, memory, flags & OBJ_INHERIT != 0, descriptor);
        let mut call = vec![security];
        call.extend_from_slice(args);
        call.push(text);
        ctx.shared.borrow_mut().last_error = 0;
        // (The waitable timers are `nt`'s, which a 64-bit program's
        // KERNEL32 calls reach before `kernel`'s: without this every
        // named NtCreateTimer of one failed, #2210.)
        let handle = if function == "CreateWaitableTimerW" {
            let wide: Vec<u64> = call.iter().map(|&a| u64::from(a)).collect();
            crate::win32::nt::call(ctx, memory, function, &wide).map_or(0, |o| o.value)
        } else {
            kernel(ctx, memory, function, &call)
        };
        let error = last_error(ctx);
        if security != 0 {
            free(ctx, security);
        }
        (handle, error)
    } else {
        let handle = kernel(ctx, memory, function, &[args[0], u32::from(flags & OBJ_INHERIT != 0), text]);
        (handle, last_error(ctx))
    };
    if text != 0 {
        free(ctx, text);
    }
    if handle == 0 {
        // (Below a directory that went the path is not found, #2369.)
        return crate::win32::ntnames::missing(key.as_deref(), status_of(error));
    }
    let existed = creates && key.is_some() && error == 183;
    if existed && flags & OBJ_OPENIF == 0 {
        kernel(ctx, memory, "CloseHandle", &[handle]);
        return STATUS_OBJECT_NAME_COLLISION;
    }
    let _ = memory.write_ptr_at(out, u64::from(handle));
    if existed {
        STATUS_OBJECT_NAME_EXISTS
    } else {
        STATUS_SUCCESS
    }
}

const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;

/// OBJ_PERMANENT: the object stays without a handle, for a process with
/// the privilege to make one so.
const OBJ_PERMANENT: u32 = 0x10;
const STATUS_PRIVILEGE_NOT_HELD: u32 = 0xC000_0061;

/// The symbolic links processes made, by their KERNEL32-style names in
/// lower case: there while a handle to them is open (`ntnames`, #2334).
use crate::win32::ntnames::link_target;

/// The devices of OTW's `\Device` directory (those its files and pipes
/// are opened through).
const DEVICES: &[&str] = &["null", "namedpipe", "condrv", "mailslot", "mup"];

/// NtOpenSymbolicLinkObject's status for a name in `\Device`, None for
/// any other name (`msys1894.c link`, Server 2025 and 2022, 64- and
/// 32-bit alike, whatever access was asked): `\Device` itself, a device
/// and a name under a device (`\Device\Null\x`) are no link,
/// STATUS_OBJECT_TYPE_MISMATCH; a device there is not
/// STATUS_OBJECT_NAME_NOT_FOUND, and a name under one
/// STATUS_OBJECT_PATH_NOT_FOUND.
pub(crate) fn device_object_status(path: &str) -> Option<u32> {
    let lower = path.to_ascii_lowercase();
    if lower == "\\device" {
        return Some(STATUS_OBJECT_TYPE_MISMATCH);
    }
    let rest = lower.strip_prefix("\\device\\")?;
    let (device, below) = match rest.split_once('\\') {
        Some((device, below)) => (device, Some(below)),
        None => (rest, None),
    };
    let volume = device.strip_prefix("harddiskvolume").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    Some(match (DEVICES.contains(&device) || volume, below) {
        (true, _) => STATUS_OBJECT_TYPE_MISMATCH,
        (false, None) => STATUS_OBJECT_NAME_NOT_FOUND,
        (false, Some(_)) => STATUS_OBJECT_PATH_NOT_FOUND,
    })
}

/// A link's name from OBJECT_ATTRIBUTES, in lower case (object names
/// compare without case).
fn link_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, attributes: u64) -> Option<String> {
    object_key(ctx, memory, attributes).ok().flatten().map(|key| key.to_ascii_lowercase())
}

/// A handle standing for the link `key` (an unnamed event never
/// signalled, as a directory's), written to `out`: the link is there
/// while it is open, made to `target` when it was not; a child inherits
/// it when the `attributes` say OBJ_INHERIT.
fn give_link(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, attributes: u64, key: String, target: Option<&str>) -> u32 {
    let Some(handle) = crate::win32::ntnames::stand_in(ctx, memory, attributes) else {
        return STATUS_NO_MEMORY;
    };
    crate::win32::ntnames::hold_link(ctx, &key, target, handle);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    STATUS_SUCCESS
}

/// An event's state before a call changes it (1 signalled, 0 not), also
/// one processes share (#2536).
fn previous(ctx: &ApiContext, handle: u32) -> u32 {
    // (One another process gave this one, not used before.)
    crate::win32::sync::adopt(ctx, handle);
    crate::win32::sync::event_state(&ctx.shared.borrow().sync, handle).map_or(0, |(_, signaled)| u32::from(signaled))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name).or_else(|| (name == "NtOpenSection").then_some(3))?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    match name {
        // (&major, &minor, &build): the real version, as RtlGetVersion's.
        "RtlGetNtVersionNumbers" => {
            let version = crate::win32::unicode::os_version(ctx);
            for (at, value) in [(arg(0), version.major), (arg(1), version.minor), (arg(2), 0xF000_0000 | version.build)] {
                if at != 0 {
                    let _ = memory.write_u32_at(at, value);
                }
            }
            Some(ApiOutcome::wide(0, count))
        }
        // (&handle, access, attributes): a handle that names the
        // directory; what is made through it is named in it (`ntnames`).
        "NtCreateDirectoryObject" => done(crate::win32::ntnames::create_directory(ctx, memory, arg(0), p(1), arg(2))), // guard: values (the access)
        "NtOpenDirectoryObject" => done(crate::win32::ntnames::open_directory(ctx, memory, arg(0), p(1), arg(2))), // guard: values (the access)
        // (&handle, access, attributes, type: 0 notification (manual
        // reset), 1 synchronization, initially signalled).
        "NtCreateEvent" => done(make(ctx, memory, "CreateEventW", arg(0), arg(2), &[u32::from(p(3) == 0), u32::from(p(4) & 0xFF != 0)], true)),
        // (&handle, access, attributes, initially owned).
        "NtCreateMutant" => done(make(ctx, memory, "CreateMutexW", arg(0), arg(2), &[u32::from(p(3) & 0xFF != 0)], true)),
        // (&handle, access, attributes, initial count, maximum).
        "NtCreateSemaphore" => {
            if (p(4) as i32) <= 0 || (p(3) as i32) < 0 || p(3) > p(4) {
                return done(STATUS_INVALID_PARAMETER);
            }
            done(make(ctx, memory, "CreateSemaphoreW", arg(0), arg(2), &[p(3), p(4)], true)) // guard: values (the counts)
        }
        // (&handle, access, attributes, &maximum size or NULL, page
        // protection, SEC_ flags, file or NULL): CreateFileMapping's
        // section; an executable's (SEC_IMAGE) is not served here.
        "NtCreateSection" => {
            if p(5) & SEC_IMAGE != 0 {
                return done(STATUS_NOT_IMPLEMENTED);
            }
            let size = if arg(3) != 0 { memory.read_u64_at(arg(3)).unwrap_or(0) } else { 0 };
            let file = if p(6) == 0 { u32::MAX } else { p(6) };
            // (CreateFileMapping's arguments after its security
            // attributes and before its name; the file goes first.)
            let key = match object_key(ctx, memory, arg(2)) {
                Ok(key) => key,
                Err(status) => return done(status),
            };
            let (flags, descriptor) = attributes_of(memory, arg(2));
            let security = security_attributes(ctx, memory, flags & OBJ_INHERIT != 0, descriptor);
            let text = key.as_deref().map_or(0, |key| wide_text(ctx, memory, key));
            ctx.shared.borrow_mut().last_error = 0;
            let handle = kernel(ctx, memory, "CreateFileMappingW", &[file, security, p(4) | p(5), (size >> 32) as u32, size as u32, text]);
            let error = last_error(ctx);
            for at in [security, text] {
                if at != 0 {
                    free(ctx, at);
                }
            }
            if handle == 0 {
                return done(status_of(error));
            }
            let existed = key.is_some() && error == 183;
            if existed && flags & OBJ_OPENIF == 0 {
                kernel(ctx, memory, "CloseHandle", &[handle]);
                return done(STATUS_OBJECT_NAME_COLLISION);
            }
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            done(if existed { STATUS_OBJECT_NAME_EXISTS } else { STATUS_SUCCESS })
        }
        // (&handle, access, attributes): the access a value.
        "NtOpenEvent" => done(make(ctx, memory, "OpenEventW", arg(0), arg(2), &[p(1)], false)), // guard: values
        "NtOpenMutant" => done(make(ctx, memory, "OpenMutexW", arg(0), arg(2), &[p(1)], false)), // guard: values
        "NtOpenSemaphore" => done(make(ctx, memory, "OpenSemaphoreW", arg(0), arg(2), &[p(1)], false)), // guard: values
        "NtOpenSection" => done(make(ctx, memory, "OpenFileMappingW", arg(0), arg(2), &[p(1)], false)), // guard: values
        // (event, &previous state or NULL).
        "NtSetEvent" | "NtResetEvent" | "NtPulseEvent" | "NtClearEvent" => {
            let before = previous(ctx, p(0));
            let function = match name {
                "NtSetEvent" => "SetEvent",
                "NtPulseEvent" => "PulseEvent",
                _ => "ResetEvent",
            };
            if kernel(ctx, memory, function, &[p(0)]) == 0 {
                return done(handle_status(last_error(ctx)));
            }
            if name != "NtClearEvent" && arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), before);
            }
            done(STATUS_SUCCESS)
        }
        // (mutant, &previous count or NULL; `obj2369.c`: left alone when
        // the release fails.)
        "NtReleaseMutant" => {
            // (What NtQueryMutant told as its count before, to the
            // program's whole address when it is released: #2370.)
            let before = crate::win32::sync::mutex_state(ctx, p(0)).map(|mutex| crate::win32::ntmutant::current_count(mutex.count));
            if kernel(ctx, memory, "ReleaseMutex", &[p(0)]) == 0 {
                return done(handle_status(last_error(ctx)));
            }
            if let Some(before) = before.filter(|_| arg(1) != 0) {
                let _ = memory.write_u32_at(arg(1), before as u32);
            }
            done(STATUS_SUCCESS)
        }
        // (semaphore, count, &previous count or NULL).
        "NtReleaseSemaphore" => {
            // (The previous count through a slot of OTW's, then to the
            // program's whole address.)
            let previous = if arg(2) != 0 { ctx.shared.borrow_mut().heap.alloc(4).unwrap_or(0) } else { 0 };
            let released = kernel(ctx, memory, "ReleaseSemaphore", &[p(0), p(1), previous]) != 0; // guard: values (a handle, a count, OTW's slot)
            if previous != 0 {
                let count = memory.read_u32(previous).unwrap_or(0);
                if released {
                    let _ = memory.write_u32_at(arg(2), count);
                }
                free(ctx, previous);
            }
            if !released {
                return done(handle_status(last_error(ctx)));
            }
            done(STATUS_SUCCESS)
        }
        // (&handle, access, attributes): OTW has no symbolic link
        // objects to open. `\SystemRoot` is one on Windows; asked for no
        // access it is STATUS_ACCESS_DENIED, which is how Cygwin learns
        // the object manager compares names without case (any case of
        // `\SystemRoot` is found: OBJ_CASE_INSENSITIVE is the default).
        // A link a process made (NtCreateSymbolicLinkObject) opens.
        "NtOpenSymbolicLinkObject" if link_key(ctx, memory, arg(2)).is_some_and(|key| link_target(&key).is_some()) => {
            let key = link_key(ctx, memory, arg(2)).unwrap_or_default();
            done(give_link(ctx, memory, arg(0), arg(2), key, None))
        }
        // (&handle, access, attributes, &target): the link, named as any
        // object is and seen by every process (the MSYS2 runtime names
        // each of its processes so: `winpid.<id>` to its own pid, read
        // back by NtQuerySymbolicLinkObject). Made twice: a collision,
        // with OBJ_OPENIF the one that is there; it is gone with its
        // last handle, and one to stay needs a privilege (#2334).
        "NtCreateSymbolicLinkObject" => {
            let key = match object_key(ctx, memory, arg(2)) {
                Ok(key) => key.map(|key| key.to_ascii_lowercase()).unwrap_or_default(),
                Err(status) => return done(status),
            };
            let (flags, _) = attributes_of(memory, arg(2));
            if flags & OBJ_PERMANENT != 0 {
                return done(STATUS_PRIVILEGE_NOT_HELD);
            }
            let target = crate::win32::ntnative::unicode_string_at(memory, arg(3));
            if !key.is_empty() && link_target(&key).is_some() && flags & OBJ_OPENIF == 0 {
                return done(STATUS_OBJECT_NAME_COLLISION);
            }
            done(give_link(ctx, memory, arg(0), arg(2), key, Some(&target)))
        }
        // (handle, &target UNICODE_STRING (MaximumLength, Buffer in),
        // &returned bytes or NULL): the link's target.
        "NtQuerySymbolicLinkObject" => {
            let Some(key) = crate::win32::ntnames::link_of(ctx, p(0)) else {
                return done(STATUS_INVALID_HANDLE);
            };
            let target: Vec<u8> = link_target(&key).unwrap_or_default().encode_utf16().flat_map(u16::to_le_bytes).collect();
            let ptr = u64::from(memory.ptr_size());
            let maximum = memory.read_bytes_at(arg(1) + 2, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), target.len() as u32);
            }
            if usize::from(maximum) < target.len() {
                return done(STATUS_BUFFER_TOO_SMALL);
            }
            let buffer = memory.read_ptr_at(arg(1) + ptr).unwrap_or(0);
            let _ = memory.write_bytes_at(buffer, &target);
            let _ = memory.write_bytes_at(arg(1), &(target.len() as u16).to_le_bytes());
            done(STATUS_SUCCESS)
        }
        "NtOpenSymbolicLinkObject" => {
            let (root, path) = object(memory, arg(2));
            let system_root = root == 0 && path.as_deref().is_some_and(|path| path.eq_ignore_ascii_case("\\SystemRoot"));
            // A device object is no link (the MSYS2 runtime learns so that
            // a device such as /dev/null's `\Device\Null` exists, #1894).
            if let (0, Some(status)) = (root, path.as_deref().and_then(device_object_status)) {
                return done(status);
            }
            done(if !system_root {
                STATUS_OBJECT_NAME_NOT_FOUND
            } else if p(1) == 0 {
                STATUS_ACCESS_DENIED
            } else {
                STATUS_NOT_IMPLEMENTED
            })
        }
        // (&time): the system time, a FILETIME (GetSystemTimeAsFileTime's).
        // Cygwin's spinlock on its shared memory times its wait with it:
        // without it the wait never ends.
        "NtQuerySystemTime" => {
            if memory.write_u64_at(arg(0), crate::win32::clock::now_filetime()).is_none() {
                return done(0xC000_0005); // STATUS_ACCESS_VIOLATION
            }
            done(STATUS_SUCCESS)
        }
        // (&luid): AllocateLocallyUniqueId's.
        "NtAllocateLocallyUniqueId" => {
            if crate::win32::nt::call(ctx, memory, "AllocateLocallyUniqueId", &[arg(0)]).map_or(0, |o| o.value) == 0 {
                return done(STATUS_INVALID_PARAMETER);
            }
            done(STATUS_SUCCESS)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "ntobject_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ntobject_device_tests.rs"]
mod device_tests;
