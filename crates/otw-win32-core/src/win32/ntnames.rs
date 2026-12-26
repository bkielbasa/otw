//! The object directories and symbolic links processes make, and
//! NtOpenDirectoryObject (#2334). The MSYS2 runtime keeps its shared
//! objects in a directory of its own and names each process by a link
//! there; OTW had no NtOpenDirectoryObject, left an empty directory out
//! of its parent's listing, and kept every link for ever.
//!
//! As measured on Windows (`scripts/windows-oracle/ntdir2334.c`, Server
//! 2025 and 2022, x64 and x86 alike; kept as
//! `testdata/ntdir2334-windows.txt`):
//!
//! - A directory and a link are there while a handle to them is open, in
//!   any process (a duplicate counts), and gone with the last one: by
//!   name STATUS_OBJECT_NAME_NOT_FOUND then, and not listed. A directory
//!   with nothing in it is listed in its parent.
//! - NtCreateDirectoryObject of one that is there:
//!   STATUS_OBJECT_NAME_COLLISION, with OBJ_OPENIF
//!   STATUS_OBJECT_NAME_EXISTS and its handle; below a directory that is
//!   not there STATUS_OBJECT_PATH_NOT_FOUND; a name not from the root
//!   and no root STATUS_OBJECT_PATH_SYNTAX_BAD; no name: one made.
//! - NtCreateSymbolicLinkObject of one that is there: the collision, with
//!   OBJ_OPENIF its handle and STATUS_SUCCESS; OBJ_PERMANENT
//!   STATUS_PRIVILEGE_NOT_HELD.
//! - NtOpenDirectoryObject: names compare without case, with
//!   OBJ_CASE_INSENSITIVE or not. No attributes
//!   STATUS_INVALID_PARAMETER; no root and no name, an empty name or one
//!   not from the root, and a root with a name from the root
//!   STATUS_OBJECT_PATH_SYNTAX_BAD; a root and no name, and a name ending
//!   in a backslash STATUS_OBJECT_NAME_INVALID; a root and an empty name:
//!   the root again; a root that is no handle STATUS_INVALID_HANDLE, one
//!   that is no directory STATUS_OBJECT_TYPE_MISMATCH. A name that is not
//!   there STATUS_OBJECT_NAME_NOT_FOUND, below one that is not there
//!   STATUS_OBJECT_PATH_NOT_FOUND, an object that is no directory and a
//!   name below one STATUS_OBJECT_TYPE_MISMATCH.
//! - Its access: the rights are 0xF000F; GENERIC_READ and GENERIC_EXECUTE
//!   0x20003, GENERIC_WRITE 0x2000C, GENERIC_ALL and MAXIMUM_ALLOWED
//!   every right (`\BaseNamedObjects`: 0x6000F of MAXIMUM_ALLOWED); none
//!   asked or a bit outside them (SYNCHRONIZE too) STATUS_ACCESS_DENIED.
//! - The system's directories open: [`SYSTEM`].
//!
//! Not followed: an object in a directory whose last handle closed can
//! still be opened by its path here (Windows: the path is not found), and
//! a handle a child inherited or another process was given holds nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ntnative::{kernel, object};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, Rc};

const STATUS_SUCCESS: u32 = 0;
const STATUS_OBJECT_NAME_EXISTS: u32 = 0x4000_0000;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_NO_MEMORY: u32 = 0xC000_0017;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_OBJECT_NAME_INVALID: u32 = 0xC000_0033;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
const STATUS_OBJECT_PATH_SYNTAX_BAD: u32 = 0xC000_003B;
const OBJ_OPENIF: u32 = 0x80;
const DIRECTORY_ALL_ACCESS: u32 = 0x000F_000F;

/// The directories Windows has from its start (in lower case), with the
/// session's.
const SYSTEM: &[&str] = &[
    "\\",
    "\\basenamedobjects",
    "\\basenamedobjects\\restricted",
    "\\sessions",
    "\\sessions\\bnolinks",
    "\\device",
    "\\??",
    "\\global??",
    "\\dosdevices",
    "\\knowndlls",
    "\\windows",
    "\\rpc control",
    "\\objecttypes",
    "\\driver",
];

/// A handle to a directory or a link: (process, handle, granted access).
type Holder = (usize, u32, u32);

/// A directory (by its native path in lower case) or a link (by its
/// KERNEL32-style name in lower case, as `ntobject` keys them) that
/// processes made.
struct Named {
    key: String,
    /// The path as it was made.
    name: String,
    /// A link's target; None: a directory.
    target: Option<String>,
    holders: Vec<Holder>,
}

static NAMES: std::sync::Mutex<Vec<Named>> = std::sync::Mutex::new(Vec::new());

fn names() -> std::sync::MutexGuard<'static, Vec<Named>> {
    NAMES.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a process's handles are kept by: the process itself (its state's
/// address; a process id is not one process's alone in the unit tests).
fn owner(ctx: &ApiContext) -> usize {
    Rc::as_ptr(&ctx.shared) as *const () as usize
}

/// A process ended: what only its handles held is gone.
pub fn process_ended(ctx: &ApiContext) {
    let owner = owner(ctx);
    let mut names = names();
    for named in names.iter_mut() {
        named.holders.retain(|holder| holder.0 != owner);
    }
    names.retain(|named| !named.holders.is_empty());
}

/// The links' names (what NtQueryDirectoryObject lists, #2210).
pub fn links() -> Vec<String> {
    names().iter().filter(|named| named.target.is_some()).map(|named| named.key.clone()).collect()
}

/// The target of the link `key`, None when there is none.
pub fn link_target(key: &str) -> Option<String> {
    names().iter().find(|named| named.key == key).and_then(|named| named.target.clone())
}

/// The process's `handle` holds the link `key`, made now to `target`
/// when it is not there. (One with no name is found by nothing.)
pub fn hold_link(ctx: &ApiContext, key: &str, target: Option<&str>, handle: u32) {
    ctx.shared.borrow_mut().nt.links.insert(handle, key.to_string());
    if key.is_empty() {
        return;
    }
    let pid = owner(ctx);
    let mut names = names();
    match names.iter_mut().find(|named| named.target.is_some() && named.key == key) {
        Some(named) => named.holders.push((pid, handle, 0)),
        None => names.push(Named { key: key.to_string(), name: key.to_string(), target: Some(target.unwrap_or_default().to_string()), holders: vec![(pid, handle, 0)] }),
    }
}

/// The path the directory `path` was made by, None when no process made
/// one.
fn made(path: &str) -> Option<String> {
    let key = path.to_ascii_lowercase();
    names().iter().find(|named| named.target.is_none() && named.key == key).map(|named| named.name.clone())
}

/// The process's `handle` holds the directory `path` with `granted`.
fn hold_directory(ctx: &ApiContext, path: &str, handle: u32, granted: u32) {
    let pid = owner(ctx);
    ctx.shared.borrow_mut().nt.directories.insert(handle, path.to_string());
    if SYSTEM.contains(&path.to_ascii_lowercase().as_str()) || session_directory(path) {
        // (The system's are there with no handle; the access is kept.)
        names().push(Named { key: String::new(), name: String::new(), target: None, holders: vec![(pid, handle, granted)] });
        return;
    }
    let key = path.to_ascii_lowercase();
    let mut names = names();
    match names.iter_mut().find(|named| named.target.is_none() && named.key == key) {
        Some(named) => named.holders.push((pid, handle, granted)),
        None => names.push(Named { key, name: path.to_string(), target: None, holders: vec![(pid, handle, granted)] }),
    }
}

/// The access of the process's directory handle `handle` (what
/// NtQueryObject tells); None for any other handle.
pub fn granted(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let pid = owner(ctx);
    names().iter().filter(|named| named.target.is_none()).flat_map(|named| named.holders.iter()).find(|holder| holder.0 == pid && holder.1 == handle).map(|holder| holder.2)
}

/// The process closed `handle`.
pub fn closed(ctx: &ApiContext, handle: u32) {
    {
        let mut shared = ctx.shared.borrow_mut();
        let directory = shared.nt.directories.remove(&handle).is_some();
        let link = shared.nt.links.remove(&handle).is_some();
        if !directory && !link {
            return;
        }
    }
    let pid = owner(ctx);
    let mut names = names();
    for named in names.iter_mut() {
        named.holders.retain(|holder| !(holder.0 == pid && holder.1 == handle));
    }
    names.retain(|named| !named.holders.is_empty());
}

/// The process's handle `copy` is a duplicate of its `source`.
fn duplicated(ctx: &ApiContext, source: u32, copy: u32) {
    let pid = owner(ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        let directory = shared.nt.directories.get(&source).cloned();
        let link = shared.nt.links.get(&source).cloned();
        match (directory, link) {
            (None, None) => return,
            (directory, link) => {
                if let Some(path) = directory {
                    shared.nt.directories.insert(copy, path);
                }
                if let Some(key) = link {
                    shared.nt.links.insert(copy, key);
                }
            }
        }
    }
    let mut names = names();
    for named in names.iter_mut() {
        if let Some(&(_, _, granted)) = named.holders.iter().find(|holder| holder.0 == pid && holder.1 == source) {
            named.holders.push((pid, copy, granted));
        }
    }
}

/// The program's call `name` returned `outcome`: a closed handle holds
/// nothing more, a duplicate holds what its source does.
pub fn after_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64], outcome: &ApiOutcome) {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    match name {
        "CloseHandle" if outcome.value != 0 => closed(ctx, arg(0) as u32),
        "NtClose" if outcome.value == 0 => closed(ctx, arg(0) as u32),
        "DuplicateHandle" if outcome.value != 0 => {
            let own = |process: u64| process as u32 == u32::MAX;
            if !own(arg(0)) {
                return;
            }
            if own(arg(2)) && arg(3) != 0 {
                if let Some(copy) = memory.read_ptr_at(arg(3)) {
                    duplicated(ctx, arg(1) as u32, copy as u32);
                }
            }
            // (DUPLICATE_CLOSE_SOURCE.)
            if arg(6) & 1 != 0 {
                closed(ctx, arg(1) as u32);
            }
        }
        _ => {}
    }
}

/// Whether `path` is `\Sessions\N` or `\Sessions\N\BaseNamedObjects` of
/// the session or of session 0.
fn session_directory(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("\\sessions\\") else { return false };
    let (session, below) = rest.split_once('\\').map_or((rest, None), |(session, below)| (session, Some(below)));
    let ours = session == "0" || session.parse::<u32>().ok() == Some(crate::win32::kobj::SESSION);
    ours && matches!(below, None | Some("basenamedobjects"))
}

/// What is at a native path.
#[derive(Debug, PartialEq)]
enum At {
    /// A directory, by the path it was made by.
    Directory(String),
    /// An object that is no directory, or a name below one.
    Other,
    /// Nothing, in a directory that is there.
    Missing,
    /// Nothing, below a name that is not there.
    NoPath,
}

fn at(path: &str) -> At {
    let lower = path.to_ascii_lowercase();
    if SYSTEM.contains(&lower.as_str()) || session_directory(path) {
        return At::Directory(path.to_string());
    }
    if let Some(name) = made(path) {
        return At::Directory(name);
    }
    // A device (`ntobject`, #1894), a drive's letter, `\SystemRoot`.
    match crate::win32::ntobject::device_object_status(path) {
        Some(STATUS_OBJECT_TYPE_MISMATCH) => return At::Other,
        Some(STATUS_OBJECT_NAME_NOT_FOUND) => return At::Missing,
        Some(_) => return At::NoPath,
        None => {}
    }
    if lower == "\\systemroot" || ["\\??\\c:", "\\global??\\c:", "\\dosdevices\\c:"].contains(&lower.as_str()) {
        return At::Other;
    }
    let key = crate::win32::ntobject::win32_name(path);
    if link_target(&key.to_ascii_lowercase()).is_some() || crate::win32::kobj::with(|k| k.named_id(&key)).is_some() {
        return At::Other;
    }
    let parent = &path[..path.rfind('\\').unwrap_or(0)];
    if parent.is_empty() {
        return At::Missing;
    }
    match at(parent) {
        At::Directory(_) => At::Missing,
        At::Other => At::Other,
        At::Missing | At::NoPath => At::NoPath,
    }
}

/// What asking a directory at `path` for `desired` grants.
fn access(path: &str, desired: u32) -> Option<u32> {
    const GENERIC: u32 = 0xF000_0000;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    let plain = desired & !(GENERIC | MAXIMUM_ALLOWED);
    if plain & !DIRECTORY_ALL_ACCESS != 0 {
        return None;
    }
    let mut granted = plain;
    // (Read, write, execute, all.)
    for (bit, rights) in [(0x8000_0000, 0x0002_0003), (0x4000_0000, 0x0002_000C), (0x2000_0000, 0x0002_0003), (0x1000_0000, DIRECTORY_ALL_ACCESS)] {
        if desired & bit != 0 {
            granted |= rights;
        }
    }
    if desired & MAXIMUM_ALLOWED != 0 {
        granted |= if path.eq_ignore_ascii_case("\\BaseNamedObjects") { 0x0006_000F } else { DIRECTORY_ALL_ACCESS };
    }
    (granted != 0).then_some(granted)
}

/// A handle standing for a directory or a link (an unnamed event never
/// signalled: closed and duplicated as any handle).
pub fn stand_in(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    Some(kernel(ctx, memory, "CreateEventW", &[0, 1, 0, 0])).filter(|&handle| handle != 0)
}

/// The path OBJECT_ATTRIBUTES name, or the status of what they name
/// wrongly; Ok(None): no name and no root.
fn path_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, attributes: u64) -> Result<Option<String>, u32> {
    let (root, name) = object(memory, attributes);
    if root == 0 {
        return match name {
            None => Ok(None),
            Some(name) if name.starts_with('\\') => Ok(Some(name)),
            Some(_) => Err(STATUS_OBJECT_PATH_SYNTAX_BAD),
        };
    }
    let Some(parent) = ctx.shared.borrow().nt.directories.get(&root).cloned() else {
        return Err(if crate::win32::no_handle::is_no_handle(ctx, root) { STATUS_INVALID_HANDLE } else { STATUS_OBJECT_TYPE_MISMATCH });
    };
    match name {
        None => Err(STATUS_OBJECT_NAME_INVALID),
        Some(name) if name.is_empty() => Ok(Some(parent)),
        Some(name) if name.starts_with('\\') => Err(STATUS_OBJECT_PATH_SYNTAX_BAD),
        Some(name) => Ok(Some(format!("{parent}\\{name}"))),
    }
}

/// NtOpenDirectoryObject(&handle, access, attributes).
pub fn open_directory(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, desired: u32, attributes: u64) -> u32 {
    if attributes == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let path = match path_of(ctx, memory, attributes) {
        Ok(Some(path)) => path,
        Ok(None) => return STATUS_OBJECT_PATH_SYNTAX_BAD,
        Err(status) => return status,
    };
    if path.len() > 1 && path.ends_with('\\') {
        return STATUS_OBJECT_NAME_INVALID;
    }
    let path = match at(&path) {
        At::Directory(path) => path,
        At::Other => return STATUS_OBJECT_TYPE_MISMATCH,
        At::Missing => return STATUS_OBJECT_NAME_NOT_FOUND,
        At::NoPath => return STATUS_OBJECT_PATH_NOT_FOUND,
    };
    let Some(granted) = access(&path, desired) else {
        return STATUS_ACCESS_DENIED;
    };
    let Some(handle) = stand_in(ctx, memory) else {
        return STATUS_NO_MEMORY;
    };
    hold_directory(ctx, &path, handle, granted);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    STATUS_SUCCESS
}

/// NtCreateDirectoryObject(&handle, access, attributes): a handle that
/// names the directory; what is made through it is named in it.
pub fn create_directory(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, desired: u32, attributes: u64) -> u32 {
    let path = match path_of(ctx, memory, attributes) {
        Ok(path) => path,
        Err(status) => return status,
    };
    let flags = if attributes == 0 { 0 } else { memory.read_u32_at(attributes + 3 * u64::from(memory.ptr_size())).unwrap_or(0) };
    let found = path.as_deref().map(at);
    let (path, status) = match (path, found) {
        (Some(_), Some(At::Directory(path))) if flags & OBJ_OPENIF != 0 => (path, STATUS_OBJECT_NAME_EXISTS),
        (Some(_), Some(At::Directory(_) | At::Other)) => return STATUS_OBJECT_NAME_COLLISION,
        (Some(_), Some(At::NoPath)) => return STATUS_OBJECT_PATH_NOT_FOUND,
        (Some(path), _) => (path, STATUS_SUCCESS),
        // One with no name: nothing is found by it.
        (None, _) => (String::new(), STATUS_SUCCESS),
    };
    let Some(handle) = stand_in(ctx, memory) else {
        return STATUS_NO_MEMORY;
    };
    // (What a maker is granted was not measured: what it asked, every
    // right when that is none of a directory's.)
    let granted = access(&path, desired).unwrap_or(DIRECTORY_ALL_ACCESS);
    if path.is_empty() {
        let pid = owner(ctx);
        let own = format!("\\\u{1}unnamed\\{pid}-{handle}");
        hold_directory(ctx, &own, handle, granted);
    } else {
        hold_directory(ctx, &path, handle, granted);
    }
    let _ = memory.write_ptr_at(out, u64::from(handle));
    status
}

/// The directories processes made right in `path`, added to its listing
/// `entries` (name, type; sorted): one with nothing in it is listed too.
pub fn list_directories(path: &str, entries: &mut Vec<(String, &'static str)>) {
    let prefix = format!("{}\\", path.to_ascii_lowercase());
    for named in names().iter().filter(|named| named.target.is_none()) {
        let Some(inner) = named.key.strip_prefix(&prefix).filter(|inner| !inner.is_empty() && !inner.contains('\\')) else {
            continue;
        };
        if !entries.iter().any(|(name, _)| name.eq_ignore_ascii_case(inner)) {
            entries.push((named.name[named.name.len() - inner.len()..].to_string(), "Directory"));
        }
    }
    entries.sort();
}

#[cfg(all(test, feature = "std"))]
#[path = "ntnames_tests.rs"]
mod tests;
