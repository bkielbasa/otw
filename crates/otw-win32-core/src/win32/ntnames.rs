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
//! Across processes and in directories that went (#2369,
//! `scripts/windows-oracle/obj2369.c`, kept as
//! `testdata/obj2369-dirs-windows.txt`):
//!
//! - A handle a child inherited (OBJ_INHERIT, or SetHandleInformation
//!   afterwards) and one DuplicateHandle put into another process, or
//!   that process took for itself, hold the name as any handle does,
//!   with the source's access; the name goes when that process closes
//!   the handle or ends. DUPLICATE_CLOSE_SOURCE from another process
//!   closes the source's (its own NtClose then: STATUS_INVALID_HANDLE).
//! - What is in a directory whose last handle closed is no more found by
//!   its path: an object STATUS_OBJECT_PATH_NOT_FOUND, and a directory
//!   made anew by the name holds none of it. A directory in it that has
//!   a handle still works through that handle (what is in it is opened,
//!   made and listed), though no path leads to it.
//!
//! So the registry is one for all processes: each name with the handles
//! that hold it ([`Holder`]), a handle another process was given held for
//! that process by its id until it first asks ([`knows`]). A directory
//! that went has what was below it named below a name of its own that no
//! path meets ([`let_go`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ntnative::{kernel, object};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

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
const OBJ_INHERIT: u32 = 0x2;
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

/// What a process's handles are kept by: a number of its state's own,
/// never given out twice (`nt::State::owner`). The state's address was
/// given to a later process once the state was freed, and a process given
/// up in the middle of a call (#349) left its holders for that one to
/// read as its own inherited handles (#2760).
#[derive(Debug)]
pub struct Owner(u64);

impl Default for Owner {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// A handle to a directory or a link.
struct Holder {
    /// The process it is a handle of ([`owner`]); 0: one of process
    /// `pid` that it inherited or was given and has not asked about yet.
    owner: u64,
    pid: u32,
    handle: u32,
    /// The access it has (a directory's).
    granted: u32,
}

/// A directory (by its native path in lower case) or a link (by its
/// KERNEL32-style name in lower case, as `ntobject` keys them) that
/// processes made.
struct Named {
    /// Empty: one of the system's, there with no handle.
    key: String,
    /// The path as it was made.
    name: String,
    /// A link's target; None: a directory.
    target: Option<String>,
    holders: Vec<Holder>,
}

static NAMES: std::sync::Mutex<Vec<Named>> = std::sync::Mutex::new(Vec::new());
/// The holders no process has asked about yet (`owner` 0): none, and a
/// handle a process does not know is none of these.
static GIVEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Numbers the names of what was below directories that went.
static GONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn names() -> std::sync::MutexGuard<'static, Vec<Named>> {
    NAMES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The process's [`Owner`].
fn owner(ctx: &ApiContext) -> u64 {
    ctx.shared.borrow().nt.owner.0
}

/// A directory that went, to be let go of once the registry's lock is
/// ([`let_go`]): its key and the name what was below it has from now on.
type Went = (String, String);

/// The holders `gone` names hold nothing more: the names none holds now
/// go, and what is below a directory among them is named apart.
fn release(names: &mut Vec<Named>, gone: impl Fn(&Holder) -> bool) -> Vec<Went> {
    use std::sync::atomic::Ordering::Relaxed;
    for named in names.iter_mut() {
        let given = named.holders.iter().filter(|holder| gone(holder) && holder.owner == 0).count();
        GIVEN.fetch_sub(given, Relaxed);
        named.holders.retain(|holder| !gone(holder));
    }
    let mut went = Vec::new();
    names.retain(|named| {
        if named.holders.is_empty() && named.target.is_none() && !named.key.is_empty() {
            went.push((named.key.clone(), format!("\\\u{1}gone\\{}", GONE.fetch_add(1, Relaxed))));
        }
        !named.holders.is_empty()
    });
    for (key, apart) in &went {
        let below = format!("{key}\\");
        for named in names.iter_mut().filter(|named| named.key.starts_with(&below)) {
            named.name = format!("{apart}{}", &named.name[key.len()..]);
            named.key = format!("{apart}{}", &named.key[key.len()..]);
        }
    }
    went
}

/// The objects below the directories that went are found by their paths
/// no more.
fn let_go(went: Vec<Went>) {
    if !went.is_empty() {
        crate::win32::kobj::with(|k| went.iter().for_each(|(key, apart)| k.move_names(key, apart)));
    }
}

/// A process ended: what only its handles held is gone.
pub fn process_ended(ctx: &ApiContext) {
    let (owner, pid) = (owner(ctx), ctx.shared.borrow().pid);
    let went = release(&mut names(), |holder| holder.owner == owner || (holder.owner == 0 && holder.pid == pid));
    let_go(went);
}

/// The process `pid` ended and its state may be no one's to look at
/// (`spawn::ended_pid`; one given up, #349): what only its handles held
/// is gone.
pub fn pid_ended(pid: u32) {
    let went = release(&mut names(), |holder| holder.pid == pid);
    let_go(went);
}

/// The links' names (what NtQueryDirectoryObject lists, #2210).
pub fn links() -> Vec<String> {
    names().iter().filter(|named| named.target.is_some()).map(|named| named.key.clone()).collect()
}

/// The target of the link `key`, None when there is none.
pub fn link_target(key: &str) -> Option<String> {
    names().iter().find(|named| named.key == key).and_then(|named| named.target.clone())
}

/// Whether `handle` is a directory's or a link's of this process. One it
/// inherited or was given by another process is its own from now on.
fn knows(ctx: &ApiContext, handle: u32) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    {
        let shared = ctx.shared.borrow();
        if shared.nt.directories.contains_key(&handle) || shared.nt.links.contains_key(&handle) {
            return true;
        }
    }
    if GIVEN.load(Relaxed) == 0 {
        return false;
    }
    let (owner, pid) = (owner(ctx), ctx.shared.borrow().pid);
    let mut found = None;
    for named in names().iter_mut() {
        if let Some(holder) = named.holders.iter_mut().find(|holder| holder.owner == 0 && holder.pid == pid && holder.handle == handle) {
            holder.owner = owner;
            GIVEN.fetch_sub(1, Relaxed);
            found = Some((named.target.is_some(), named.name.clone()));
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    match found {
        Some((true, name)) => shared.nt.links.insert(handle, name),
        Some((false, name)) => shared.nt.directories.insert(handle, name),
        None => return false,
    };
    true
}

/// What the process's `handle` holds: a directory's path as it is named
/// now (`link` false) or a link's key.
fn held(ctx: &ApiContext, handle: u32, link: bool) -> Option<String> {
    if !knows(ctx, handle) {
        return None;
    }
    let owner = owner(ctx);
    names().iter().filter(|named| named.target.is_some() == link).find(|named| named.holders.iter().any(|holder| holder.owner == owner && holder.handle == handle)).map(|named| named.name.clone())
}

/// The native path of the directory the process's `handle` is to; None
/// for any other handle.
pub fn directory_of(ctx: &ApiContext, handle: u32) -> Option<String> {
    held(ctx, handle, false)
}

/// The key of the link the process's `handle` is to; None for any other
/// handle.
pub fn link_of(ctx: &ApiContext, handle: u32) -> Option<String> {
    held(ctx, handle, true)
}

/// The process's `handle` is a new one: what is kept as held by it was
/// held by a handle of this value that went unseen (not by CloseHandle,
/// NtClose or DuplicateHandle).
fn new_handle(ctx: &ApiContext, handle: u32) {
    let owner = owner(ctx);
    let went = release(&mut names(), |holder| holder.owner == owner && holder.handle == handle);
    let_go(went);
}

/// The process's `handle` holds the link `key`, made now to `target`
/// when it is not there. (One with no name is found by nothing: it is
/// kept by a name of its own.)
pub fn hold_link(ctx: &ApiContext, key: &str, target: Option<&str>, handle: u32) {
    new_handle(ctx, handle);
    let (owner, pid) = (owner(ctx), ctx.shared.borrow().pid);
    let key = if key.is_empty() { format!("\\\u{1}unnamed\\{owner}-{handle}.link") } else { key.to_string() };
    ctx.shared.borrow_mut().nt.links.insert(handle, key.clone());
    let holder = Holder { owner, pid, handle, granted: 0 };
    let mut names = names();
    match names.iter_mut().find(|named| named.target.is_some() && named.key == key) {
        Some(named) => named.holders.push(holder),
        None => names.push(Named { name: key.clone(), key, target: Some(target.unwrap_or_default().to_string()), holders: vec![holder] }),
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
    new_handle(ctx, handle);
    let holder = Holder { owner: owner(ctx), pid: ctx.shared.borrow().pid, handle, granted };
    ctx.shared.borrow_mut().nt.directories.insert(handle, path.to_string());
    if SYSTEM.contains(&path.to_ascii_lowercase().as_str()) || session_directory(path) {
        // (The system's are there with no handle; the access is kept.)
        names().push(Named { key: String::new(), name: path.to_string(), target: None, holders: vec![holder] });
        return;
    }
    let key = path.to_ascii_lowercase();
    let mut names = names();
    match names.iter_mut().find(|named| named.target.is_none() && named.key == key) {
        Some(named) => named.holders.push(holder),
        None => names.push(Named { key, name: path.to_string(), target: None, holders: vec![holder] }),
    }
}

/// The access of the process's directory handle `handle` (what
/// NtQueryObject tells); None for any other handle.
pub fn granted(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if !knows(ctx, handle) {
        return None;
    }
    let owner = owner(ctx);
    names().iter().filter(|named| named.target.is_none()).flat_map(|named| named.holders.iter()).find(|holder| holder.owner == owner && holder.handle == handle).map(|holder| holder.granted)
}

/// The process closed `handle`.
pub fn closed(ctx: &ApiContext, handle: u32) {
    if !knows(ctx, handle) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.nt.directories.remove(&handle);
        shared.nt.links.remove(&handle);
    }
    let owner = owner(ctx);
    let went = release(&mut names(), |holder| holder.owner == owner && holder.handle == handle);
    let_go(went);
}

/// A process of a DuplicateHandle call: this one, or another by its id.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    Me,
    Process(u32),
}

/// The process the handle `process` of a DuplicateHandle call names.
fn process_of(ctx: &ApiContext, process: u64) -> Option<Of> {
    if process as u32 == u32::MAX {
        return Some(Of::Me);
    }
    let pid = crate::win32::sync::process_id(ctx, process as u32)?;
    Some(if pid == ctx.shared.borrow().pid { Of::Me } else { Of::Process(pid) })
}

/// `to`'s handle `copy` is a duplicate of `from`'s `source`: it holds
/// what that holds, with its access.
fn duplicated(ctx: &ApiContext, from: Of, source: u32, to: Of, copy: u32) {
    if from == Of::Me && !knows(ctx, source) {
        return;
    }
    let (owner, pid) = (owner(ctx), ctx.shared.borrow().pid);
    let is_source = |holder: &Holder| {
        holder.handle == source
            && match from {
                Of::Me => holder.owner == owner,
                Of::Process(pid) => holder.pid == pid,
            }
    };
    if to == Of::Me {
        new_handle(ctx, copy);
    }
    let mut mine = None;
    for named in names().iter_mut() {
        let Some(granted) = named.holders.iter().find(|holder| is_source(holder)).map(|holder| holder.granted) else {
            continue;
        };
        match to {
            Of::Me => {
                named.holders.push(Holder { owner, pid, handle: copy, granted });
                mine = Some((named.target.is_some(), named.name.clone()));
            }
            Of::Process(pid) => {
                named.holders.push(Holder { owner: 0, pid, handle: copy, granted });
                GIVEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    match mine {
        Some((true, name)) => shared.nt.links.insert(copy, name),
        Some((false, name)) => shared.nt.directories.insert(copy, name),
        None => None,
    };
}

/// The child `pid` this process starts inherits its `handles` at their
/// values: those to directories and links hold them for it too.
pub fn inherited(ctx: &ApiContext, pid: u32, handles: &[u32]) {
    for &handle in handles {
        duplicated(ctx, Of::Me, handle, Of::Process(pid), handle);
    }
}

/// The program's call `name` returned `outcome`: a closed handle holds
/// nothing more, a duplicate holds what its source does, in whichever
/// process it is.
pub fn after_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64], outcome: &ApiOutcome) {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    match name {
        "CloseHandle" if outcome.value != 0 => closed(ctx, arg(0) as u32),
        "NtClose" if outcome.value == 0 => closed(ctx, arg(0) as u32),
        "DuplicateHandle" if outcome.value != 0 => {
            let Some(from) = process_of(ctx, arg(0)) else {
                return;
            };
            if let (Some(to), true) = (process_of(ctx, arg(2)), arg(3) != 0) {
                if let Some(copy) = memory.read_ptr_at(arg(3)) {
                    duplicated(ctx, from, arg(1) as u32, to, copy as u32);
                }
            }
            // (DUPLICATE_CLOSE_SOURCE.)
            if arg(6) & 1 != 0 {
                match from {
                    Of::Me => closed(ctx, arg(1) as u32),
                    Of::Process(pid) => {
                        let source = arg(1) as u32;
                        let is_source = |holder: &Holder| holder.pid == pid && holder.handle == source;
                        if !names().iter().any(|named| named.holders.iter().any(is_source)) {
                            return;
                        }
                        let went = release(&mut names(), is_source);
                        let_go(went);
                        // (Also when the copy goes nowhere, which `ipc`
                        // leaves alone: that process's own close of it
                        // fails from now on.)
                        crate::win32::kobj::with(|k| k.revoke(pid, source));
                    }
                }
            }
        }
        _ => {}
    }
}

/// The status of opening the object `key` (`ntobject`'s) that is not
/// there, `status`: below a directory that went, or below a name that is
/// none in a directory a process made, the path is not found.
pub fn missing(key: Option<&str>, status: u32) -> u32 {
    let Some(parent) = key.filter(|key| status == STATUS_OBJECT_NAME_NOT_FOUND && key.starts_with('\\')).and_then(|key| key.rfind('\\').map(|at| &key[..at])) else {
        return status;
    };
    let mut above = parent;
    let made_above = loop {
        if made(above).is_some() {
            break true;
        }
        match above.rfind('\\') {
            Some(at) if at > 0 => above = &above[..at],
            _ => break false,
        }
    };
    if made_above && matches!(at(parent), At::Missing | At::NoPath) { STATUS_OBJECT_PATH_NOT_FOUND } else { status }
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
/// signalled: closed and duplicated as any handle), one every process may
/// be given; with OBJ_INHERIT among the OBJECT_ATTRIBUTES' flags a child
/// inherits it.
pub fn stand_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, attributes: u64) -> Option<u32> {
    let handle = Some(kernel(ctx, memory, "CreateEventW", &[0, 1, 0, 0])).filter(|&handle| handle != 0)?;
    crate::win32::sync::share(ctx, handle);
    if flags_of(memory, attributes) & OBJ_INHERIT != 0 {
        kernel(ctx, memory, "SetHandleInformation", &[handle, 1, 1]);
    }
    Some(handle)
}

/// OBJECT_ATTRIBUTES' Attributes.
fn flags_of(memory: &mut dyn GuestMemory, attributes: u64) -> u32 {
    if attributes == 0 {
        return 0;
    }
    memory.read_u32_at(attributes + 3 * u64::from(memory.ptr_size())).unwrap_or(0)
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
    let Some(parent) = directory_of(ctx, root) else {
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
    let Some(handle) = stand_in(ctx, memory, attributes) else {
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
    let flags = flags_of(memory, attributes);
    let found = path.as_deref().map(at);
    let (path, status) = match (path, found) {
        (Some(_), Some(At::Directory(path))) if flags & OBJ_OPENIF != 0 => (path, STATUS_OBJECT_NAME_EXISTS),
        (Some(_), Some(At::Directory(_) | At::Other)) => return STATUS_OBJECT_NAME_COLLISION,
        (Some(_), Some(At::NoPath)) => return STATUS_OBJECT_PATH_NOT_FOUND,
        (Some(path), _) => (path, STATUS_SUCCESS),
        // One with no name: nothing is found by it.
        (None, _) => (String::new(), STATUS_SUCCESS),
    };
    let Some(handle) = stand_in(ctx, memory, attributes) else {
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
