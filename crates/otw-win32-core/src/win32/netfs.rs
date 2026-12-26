//! Network paths in the file functions (#479): `\\server\share\...` and
//! a drive letter mapped to a share (WNetAddConnection2, `net use`,
//! `pushd \\server\share`) go to the redirector, OTW's SMB client (in
//! `otw-win32-net`, registered through `dlls::registry`), not to a drive.
//!
//! The functions that name a path (GetFileAttributes, FindFirstFile,
//! DeleteFile, CreateDirectory, MoveFile, GetDriveType, ...) ask the
//! redirector directly. A file opened with CreateFile is read whole into
//! a file of OTW's own (in `C:\WINDOWS\Temp\OTW-net`), which its handle
//! reads and writes as any other; when a handle that may write closes,
//! what it holds goes back to the share if it changed. That is how the
//! bare-metal kernel keeps every file (read whole when opened, written
//! back whole), so the handle functions need nothing of their own.
//!
//! What a process does is in its user's name: the logged-on user's
//! credentials ([`Caller`]) are what an implicit connection logs on
//! with, as Windows' are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

/// ERROR_* codes the redirector and the WNet functions give.
pub mod errors {
    pub const FILE_NOT_FOUND: u32 = 2;
    pub const PATH_NOT_FOUND: u32 = 3;
    pub const ACCESS_DENIED: u32 = 5;
    pub const NOT_SUPPORTED: u32 = 50;
    pub const BAD_NETPATH: u32 = 53;
    pub const UNEXP_NET_ERR: u32 = 59;
    pub const BAD_NET_NAME: u32 = 67;
    pub const FILE_EXISTS: u32 = 80;
    pub const ALREADY_ASSIGNED: u32 = 85;
    pub const INVALID_PASSWORD: u32 = 86;
    pub const INVALID_PARAMETER: u32 = 87;
    pub const MORE_DATA: u32 = 234;
    pub const ALREADY_EXISTS: u32 = 183;
    pub const BAD_DEVICE: u32 = 1200;
    pub const SESSION_CREDENTIAL_CONFLICT: u32 = 1219;
    pub const LOGON_FAILURE: u32 = 1326;
    pub const NOT_CONNECTED: u32 = 2250;
    pub const OPEN_FILES: u32 = 2401;
}

/// The logged-on user's credentials, for a connection made without
/// any named (the NT hash of the password the user logged on with).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub domain: String,
    pub nt_hash: [u8; 16],
}

/// Who asks: the process's user's credentials, if OTW has them, and
/// the computer's name (NTLM's workstation and domain for its own
/// accounts).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caller {
    pub credentials: Option<Credentials>,
    pub computer: String,
}

impl Caller {
    /// The caller a process's call is made for: its user's credentials
    /// when that user is the one logged on (the session OTW knows the
    /// password of).
    pub fn of(ctx: &ApiContext) -> Caller {
        let computer = crate::win32::netcfg::computer_name();
        let name = ctx.shared.borrow().token.user.name.clone();
        let credentials = crate::win32::security::store::session().filter(|session| session.user.name.eq_ignore_ascii_case(&name)).and_then(|_| {
            let nt_hash = crate::win32::security::store::logon_secret()?;
            Some(Credentials { user: name, domain: computer.clone(), nt_hash })
        });
        Caller { credentials, computer }
    }
}

/// A file or folder on a share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Its 8.3 name, if the server has one other than its name.
    pub short: String,
    pub attributes: u32,
    pub size: u64,
    /// FILETIMEs.
    pub created: u64,
    pub accessed: u64,
    pub written: u64,
}

pub const ATTRIBUTE_DIRECTORY: u32 = 0x10;

impl Entry {
    pub fn directory(&self) -> bool {
        self.attributes & ATTRIBUTE_DIRECTORY != 0
    }
}

/// A share's volume.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub label: String,
    pub serial: u32,
    pub file_system: String,
    pub flags: u32,
    pub max_component: u32,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub sectors_per_cluster: u32,
    pub bytes_per_sector: u32,
}

/// The network redirector: connections to shares, drive letters mapped
/// to them, and what the file functions do on them. Errors are Win32
/// error codes. Paths are UNC paths: `\\server\share` and what is below
/// it, `\`-separated, without a closing `\` (but for a share's root,
/// given as `\\server\share`).
pub trait Redirector: Sync {
    /// Connect to `remote` (`\\server\share`), mapping it to `local` (a
    /// drive letter) if given, with `user` and `password` if given, else
    /// the caller's (WNetAddConnection2).
    fn add_connection(&self, caller: &Caller, local: Option<char>, remote: &str, user: Option<&str>, password: Option<&str>) -> Result<(), u32>;
    /// Remove a connection: a drive letter's (`Z:`) or a deviceless one
    /// (`\\server\share`) (WNetCancelConnection2).
    fn cancel_connection(&self, name: &str, force: bool) -> Result<(), u32>;
    /// The share a drive letter is mapped to.
    fn connection_of(&self, letter: char) -> Option<String>;
    /// Every connection made: its drive letter, if any, and its share.
    fn connections(&self) -> Vec<(Option<char>, String)>;
    fn info(&self, caller: &Caller, path: &str) -> Result<Entry, u32>;
    /// The entries of a folder, `.` and `..` among them as the server
    /// lists them.
    fn list(&self, caller: &Caller, path: &str) -> Result<Vec<Entry>, u32>;
    fn read(&self, caller: &Caller, path: &str) -> Result<Vec<u8>, u32>;
    /// Write a file whole, making it if it is not there.
    fn write(&self, caller: &Caller, path: &str, data: &[u8]) -> Result<(), u32>;
    fn create_dir(&self, caller: &Caller, path: &str) -> Result<(), u32>;
    fn remove(&self, caller: &Caller, path: &str, directory: bool) -> Result<(), u32>;
    fn rename(&self, caller: &Caller, from: &str, to: &str, replace: bool) -> Result<(), u32>;
    fn set_attributes(&self, caller: &Caller, path: &str, attributes: u32) -> Result<(), u32>;
    fn volume(&self, caller: &Caller, path: &str) -> Result<Volume, u32>;
}

#[cfg(test)]
std::thread_local! {
    /// The core's own tests' redirector (the core registers no leaf).
    static TEST_REDIRECTOR: core::cell::Cell<Option<&'static dyn Redirector>> = const { core::cell::Cell::new(None) };
}

/// Use `redirector` on this thread (the core's tests).
#[cfg(test)]
pub fn use_for_tests(redirector: Option<&'static dyn Redirector>) {
    TEST_REDIRECTOR.with(|r| r.set(redirector));
}

/// The redirector, when one is registered.
pub fn redirector() -> Option<&'static dyn Redirector> {
    #[cfg(test)]
    if let Some(r) = TEST_REDIRECTOR.with(core::cell::Cell::get) {
        return Some(r);
    }
    crate::win32::dlls::registry::redirector()
}

/// A UNC path's `\\server\share` and the rest (`a\b`, or empty), its
/// `.` and `..` taken out; None for a path that is not one, or a device
/// (`\\.\`) or a bare `\\server`.
pub fn split_unc(path: &str) -> Option<(String, String)> {
    let path = path.replace('/', "\\");
    let path = match path.strip_prefix("\\\\?\\UNC\\") {
        Some(rest) => format!("\\\\{rest}"),
        None => path,
    };
    let rest = path.strip_prefix("\\\\")?;
    if rest.starts_with(['.', '?']) && rest[1..].starts_with('\\') {
        return None;
    }
    let mut parts = rest.split('\\');
    let server = parts.next().filter(|s| !s.is_empty())?;
    let share = parts.next().filter(|s| !s.is_empty())?;
    let mut below: Vec<&str> = Vec::new();
    for part in parts {
        match part {
            "" | "." => {}
            ".." => {
                below.pop();
            }
            _ => below.push(part),
        }
    }
    Some((format!("\\\\{server}\\{share}"), below.join("\\")))
}

/// A UNC path from its share and the rest.
pub fn join(share: &str, rest: &str) -> String {
    if rest.is_empty() {
        share.to_string()
    } else {
        format!("{share}\\{rest}")
    }
}

/// The network path a path a program gave names, if it names one: a
/// UNC path, or a path on a drive letter mapped to a share; relative
/// paths against the current directory.
pub fn remote_path(ctx: &ApiContext, guest: &[u8]) -> Option<String> {
    let redirector = redirector()?;
    let absolute = crate::win32::crt::absolute(ctx, guest);
    let text = String::from_utf8_lossy(&absolute).replace('/', "\\");
    if text.starts_with("\\\\") {
        let (share, rest) = split_unc(&text)?;
        return Some(join(&share, &rest));
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        let letter = bytes[0].to_ascii_uppercase() as char;
        let share = redirector.connection_of(letter)?;
        let (share, rest) = split_unc(&format!("{share}\\{}", &text[2..]))?;
        return Some(join(&share, &rest));
    }
    None
}

/// Whether a drive letter is mapped to a share.
pub fn mapped(letter: u8) -> bool {
    redirector().is_some_and(|r| r.connection_of(letter.to_ascii_uppercase() as char).is_some())
}

/// The drive letters mapped to shares, as GetLogicalDrives' bits.
pub fn mapped_letters() -> u32 {
    let Some(redirector) = redirector() else { return 0 };
    redirector.connections().into_iter().filter_map(|(letter, _)| letter).fold(0, |mask, l| mask | 1 << (l as u8 - b'A'))
}

// ── Files opened on a share ─────────────────────────────────────────────

/// A handle's file on a share: where it is, the local copy its handle
/// has, and what to write back.
#[derive(Clone, Debug)]
pub struct Opened {
    pub remote: String,
    pub copy: std::path::PathBuf,
    pub caller: Caller,
    /// The handle may write: what it holds goes back when it closes.
    pub writes: bool,
    /// The MD5 of what was read (what changed is written back).
    pub digest: [u8; 16],
}

/// A process's handles to files on shares, and its searches of folders
/// on shares.
#[derive(Debug, Default)]
pub struct Handles {
    pub files: std::collections::HashMap<u32, Opened>,
    pub finds: std::collections::HashMap<u32, (Vec<Entry>, usize)>,
}

/// The remote files open now, machine-wide (WNetCancelConnection2 does
/// not drop a connection that has some, unless forced: measured,
/// ERROR_OPEN_FILES).
static OPEN_FILES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    // Unit tests run in parallel: each thread its own machine.
    static TEST_OPEN_FILES: core::cell::RefCell<Vec<String>> = const { core::cell::RefCell::new(Vec::new()) };
}

fn with_open_files<R>(f: impl FnOnce(&mut Vec<String>) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_OPEN_FILES.with(|files| f(&mut files.borrow_mut()));
    }
    f(&mut OPEN_FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// Whether a file is open on `remote` (a share, or a folder of one) or
/// below it.
pub fn files_open_under(remote: &str) -> bool {
    let remote = remote.trim_end_matches('\\').to_lowercase();
    with_open_files(|files| files.iter().any(|f| f.to_lowercase() == remote || f.to_lowercase().starts_with(&format!("{remote}\\"))))
}

fn digest(data: &[u8]) -> [u8; 16] {
    let mut md5 = crate::win32::hash::Md5::default();
    md5.update(data);
    md5.finish()
}

static COPIES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

/// Where a handle's copy of a remote file is kept.
fn copy_path() -> Option<std::path::PathBuf> {
    let folder = crate::win32::crt::host_path(b"C:\\WINDOWS\\Temp\\OTW-net")?;
    let _ = std::fs::create_dir_all(&folder);
    let n = COPIES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    #[cfg(feature = "std")]
    let n = format!("{}-{n}", std::process::id());
    Some(folder.join(format!("{n}.tmp")))
}

/// CreateFile of a file on a share: `disposition` and the access as
/// CreateFileA has them. The local copy, open, and whether the file was
/// there; or the error.
pub fn open(caller: &Caller, remote: &str, disposition: u32, read: bool, write: bool) -> Result<(std::fs::File, Opened, bool), u32> {
    let redirector = redirector().ok_or(errors::BAD_NETPATH)?;
    let found = redirector.info(caller, remote);
    let exists = match &found {
        Ok(entry) if entry.directory() => return Err(errors::ACCESS_DENIED),
        Ok(_) => true,
        Err(errors::FILE_NOT_FOUND) => false,
        Err(code) => return Err(*code),
    };
    // CREATE_NEW, CREATE_ALWAYS, OPEN_EXISTING, OPEN_ALWAYS,
    // TRUNCATE_EXISTING.
    let (create, truncate) = match (disposition, exists) {
        (1, true) => return Err(errors::FILE_EXISTS),
        (1, false) | (2, _) | (4, false) => (true, true),
        (3 | 5, false) => return Err(errors::FILE_NOT_FOUND),
        (5, true) => (false, true),
        (3 | 4, true) => (false, false),
        _ => return Err(errors::INVALID_PARAMETER),
    };
    let data = if truncate {
        // The file is made (or emptied) as it is opened.
        redirector.write(caller, remote, &[])?;
        Vec::new()
    } else {
        redirector.read(caller, remote)?
    };
    let _ = create;
    let copy = copy_path().ok_or(errors::ACCESS_DENIED)?;
    std::fs::write(&copy, &data).map_err(|_| errors::ACCESS_DENIED)?;
    let file = std::fs::OpenOptions::new().read(true).write(true).open(&copy).map_err(|_| errors::ACCESS_DENIED)?;
    let _ = read;
    with_open_files(|files| files.push(remote.to_string()));
    Ok((file, Opened { remote: remote.to_string(), copy, caller: caller.clone(), writes: write, digest: digest(&data) }, exists))
}

/// A handle to a file on a share closed (its file already let go of):
/// what it holds goes back if it may write and it changed; the copy is
/// deleted.
pub fn closed(opened: Opened) {
    with_open_files(|files| {
        if let Some(at) = files.iter().position(|f| *f == opened.remote) {
            files.remove(at);
        }
    });
    if opened.writes {
        if let (Some(redirector), Ok(data)) = (redirector(), std::fs::read(&opened.copy)) {
            if digest(&data) != opened.digest {
                if let Err(code) = redirector.write(&opened.caller, &opened.remote, &data) {
                    eprintln!("OTW: writing {} back to its share: error {code}", opened.remote);
                }
            }
        }
    }
    let _ = std::fs::remove_file(&opened.copy);
}

/// A WIN32_FIND_DATAA for a remote entry (`name` in the call's form).
pub fn find_data(entry: &Entry, name: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0u8; 320];
    bytes[0..4].copy_from_slice(&entry.attributes.to_le_bytes());
    bytes[4..12].copy_from_slice(&entry.created.to_le_bytes());
    bytes[12..20].copy_from_slice(&entry.accessed.to_le_bytes());
    bytes[20..28].copy_from_slice(&entry.written.to_le_bytes());
    let size = if entry.directory() { 0 } else { entry.size };
    bytes[28..32].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
    bytes[32..36].copy_from_slice(&(size as u32).to_le_bytes());
    let n = name.len().min(259);
    bytes[44..44 + n].copy_from_slice(&name[..n]);
    let short = entry.short.as_bytes();
    let n = short.len().min(13);
    bytes[304..304 + n].copy_from_slice(&short[..n]);
    bytes
}

/// WIN32_FILE_ATTRIBUTE_DATA (GetFileAttributesEx).
pub fn attribute_data(entry: &Entry) -> Vec<u8> {
    let mut data = entry.attributes.to_le_bytes().to_vec();
    for time in [entry.created, entry.accessed, entry.written] {
        data.extend_from_slice(&time.to_le_bytes());
    }
    let size = if entry.directory() { 0 } else { entry.size };
    data.extend_from_slice(&((size >> 32) as u32).to_le_bytes());
    data.extend_from_slice(&(size as u32).to_le_bytes());
    data
}

/// The entries a search of `pattern` in the remote folder `dir` finds,
/// `.` and `..` among them as the server lists them (at a share's root
/// too, `..` with its folder's parent's attributes: measured).
pub fn search(caller: &Caller, dir: &str, pattern: &[u8]) -> Result<Vec<Entry>, u32> {
    let redirector = redirector().ok_or(errors::BAD_NETPATH)?;
    let mut entries = redirector.list(caller, dir).map_err(|code| if code == errors::FILE_NOT_FOUND { errors::PATH_NOT_FOUND } else { code })?;
    let matches = |name: &str| crate::win32::kernel32::wildcard_match(pattern, name.as_bytes());
    entries.retain(|e| matches(&e.name) || (!e.short.is_empty() && matches(&e.short)));
    if entries.is_empty() {
        return Err(errors::FILE_NOT_FOUND);
    }
    Ok(entries)
}

// ── The file functions on shares ────────────────────────────────────────
//
// Each answers for a path on a share (None: not one, the function goes
// on as for a drive), setting the last error as Windows does. The
// network is waited for without the process's lock (`slow::io`).

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// A result as a BOOL, its error set.
fn done(ctx: &ApiContext, result: Result<(), u32>) -> u32 {
    match result {
        Ok(()) => {
            set_error(ctx, 0);
            1
        }
        Err(code) => {
            set_error(ctx, code);
            0
        }
    }
}

const INVALID: u32 = u32::MAX;

/// The remote path and the caller, when `path` is on a share.
fn remote(ctx: &ApiContext, path: &[u8]) -> Option<(&'static dyn Redirector, String, Caller)> {
    let remote = remote_path(ctx, path)?;
    Some((redirector()?, remote, Caller::of(ctx)))
}

/// CreateFileA: the handle, or INVALID_HANDLE_VALUE.
pub fn create_file(ctx: &ApiContext, path: &[u8], access: u32, disposition: u32) -> Option<u32> {
    let (_, remote, caller) = remote(ctx, path)?;
    let (read, write, _) = crate::win32::kernel32::file_access(access);
    let opened = crate::win32::slow::io(ctx, move || open(&caller, &remote, disposition, read, write));
    Some(match opened {
        Ok((file, opened, existed)) => {
            let handle = match crate::win32::crt::register_file(ctx, file) {
                Ok(handle) => handle,
                Err(code) => {
                    set_error(ctx, code);
                    return Some(INVALID);
                }
            };
            let mut shared = ctx.shared.borrow_mut();
            shared.file_paths.insert(handle, path.to_vec());
            shared.ext.get_mut::<Handles>().files.insert(handle, opened);
            // CREATE_ALWAYS and OPEN_ALWAYS say that it was there.
            shared.last_error = if existed && matches!(disposition, 2 | 4) { errors::ALREADY_EXISTS } else { 0 };
            handle
        }
        Err(code) => {
            set_error(ctx, code);
            INVALID
        }
    })
}

/// Whether a file or search on a share has the handle value `handle`
/// (#1466: `handle_values`).
pub fn names(shared: &crate::win32::SharedState, handle: u32) -> bool {
    shared.ext.find::<Handles>().is_some_and(|h| h.files.contains_key(&handle) || h.finds.contains_key(&handle))
}

/// A handle closed: its file on a share, if it is one, written back.
pub fn close(ctx: &ApiContext, handle: u32) {
    let opened = ctx.shared.borrow_mut().ext.get_mut::<Handles>().files.remove(&handle);
    if let Some(opened) = opened {
        crate::win32::slow::io(ctx, move || closed(opened));
    }
}

/// A UNC path that names no share (`\\server`, `\\server\`): ERROR_BAD_PATHNAME
/// to the attribute functions (measured).
fn names_no_share(ctx: &ApiContext, path: &[u8]) -> bool {
    let absolute = crate::win32::crt::absolute(ctx, path);
    redirector().is_some() && crate::win32::crt::is_unc(&absolute) && split_unc(&String::from_utf8_lossy(&absolute)).is_none()
}

/// GetFileAttributesA.
pub fn attributes(ctx: &ApiContext, path: &[u8]) -> Option<u32> {
    if names_no_share(ctx, path) {
        set_error(ctx, 161);
        return Some(INVALID);
    }
    let (redirector, remote, caller) = remote(ctx, path)?;
    Some(match crate::win32::slow::io(ctx, move || redirector.info(&caller, &remote)) {
        Ok(entry) => {
            set_error(ctx, 0);
            entry.attributes
        }
        Err(code) => {
            set_error(ctx, code);
            INVALID
        }
    })
}

/// GetFileAttributesExW: its WIN32_FILE_ATTRIBUTE_DATA at `out`.
pub fn attributes_ex(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, path: &[u8], out: u64) -> Option<u32> {
    if names_no_share(ctx, path) {
        set_error(ctx, 161);
        return Some(0);
    }
    let (redirector, remote, caller) = remote(ctx, path)?;
    Some(match crate::win32::slow::io(ctx, move || redirector.info(&caller, &remote)) {
        Ok(entry) => {
            let _ = memory.write_bytes_at(out, &attribute_data(&entry));
            set_error(ctx, 0);
            1
        }
        Err(code) => {
            set_error(ctx, code);
            0
        }
    })
}

/// SetFileAttributesA.
pub fn set_file_attributes(ctx: &ApiContext, path: &[u8], attributes: u32) -> Option<u32> {
    let (redirector, remote, caller) = remote(ctx, path)?;
    // FILE_ATTRIBUTE_NORMAL alone is "none".
    let attributes = if attributes == 0x80 { 0x80 } else { attributes & 0x0000_31a7 };
    Some(done(ctx, crate::win32::slow::io(ctx, move || redirector.set_attributes(&caller, &remote, attributes))))
}

/// DeleteFileA.
pub fn delete_file(ctx: &ApiContext, path: &[u8]) -> Option<u32> {
    let (redirector, remote, caller) = remote(ctx, path)?;
    Some(done(ctx, crate::win32::slow::io(ctx, move || redirector.remove(&caller, &remote, false))))
}

/// CreateDirectoryA and RemoveDirectoryA.
pub fn directory(ctx: &ApiContext, path: &[u8], create: bool) -> Option<u32> {
    let (redirector, remote, caller) = remote(ctx, path)?;
    Some(done(
        ctx,
        crate::win32::slow::io(ctx, move || if create { redirector.create_dir(&caller, &remote) } else { redirector.remove(&caller, &remote, true) }),
    ))
}

/// MoveFileA, MoveFileExA and CopyFileA when either path is on a share:
/// a move on one share is a rename there; anything else is a copy (and
/// for a move, the source deleted after).
pub fn move_or_copy(ctx: &ApiContext, from: &[u8], to: &[u8], moving: bool, replace: bool) -> Option<u32> {
    let (from_remote, to_remote) = (remote_path(ctx, from), remote_path(ctx, to));
    if from_remote.is_none() && to_remote.is_none() {
        return None;
    }
    let redirector = redirector()?;
    let caller = Caller::of(ctx);
    let same_share = match (&from_remote, &to_remote) {
        (Some(a), Some(b)) => split_unc(a).map(|(s, _)| s.to_lowercase()) == split_unc(b).map(|(s, _)| s.to_lowercase()),
        _ => false,
    };
    if moving && same_share {
        let (from, to) = (from_remote.unwrap(), to_remote.unwrap());
        return Some(done(ctx, crate::win32::slow::io(ctx, move || redirector.rename(&caller, &from, &to, replace))));
    }
    // The source's bytes (from the share, or from the drive).
    let data = match &from_remote {
        Some(remote) => {
            let (remote, caller) = (remote.clone(), caller.clone());
            crate::win32::slow::io(ctx, move || redirector.read(&caller, &remote))
        }
        None => match crate::win32::crt::resolve(ctx, from, crate::win32::security::FileOp::Read) {
            Ok(host) => std::fs::read(host).map_err(|_| errors::FILE_NOT_FOUND),
            Err(code) => Err(code),
        },
    };
    let data = match data {
        Ok(data) => data,
        Err(code) => {
            set_error(ctx, code);
            return Some(0);
        }
    };
    let written = match &to_remote {
        Some(remote) => {
            let (remote, caller) = (remote.clone(), caller.clone());
            crate::win32::slow::io(ctx, move || {
                if !replace && redirector.info(&caller, &remote).is_ok() {
                    return Err(errors::FILE_EXISTS);
                }
                redirector.write(&caller, &remote, &data)
            })
        }
        None => match crate::win32::crt::resolve(ctx, to, crate::win32::security::FileOp::Write) {
            Ok(host) if !replace && host.exists() => Err(errors::FILE_EXISTS),
            Ok(host) => std::fs::write(host, &data).map_err(|_| errors::ACCESS_DENIED),
            Err(code) => Err(code),
        },
    };
    if written.is_ok() && moving {
        let removed = match &from_remote {
            Some(remote) => {
                let remote = remote.clone();
                crate::win32::slow::io(ctx, move || redirector.remove(&caller, &remote, false))
            }
            None => crate::win32::crt::resolve(ctx, from, crate::win32::security::FileOp::Delete).and_then(|host| std::fs::remove_file(host).map_err(|_| errors::ACCESS_DENIED)),
        };
        return Some(done(ctx, removed));
    }
    Some(done(ctx, written))
}

/// FindFirstFileA of `path` (a folder and a pattern): the search's
/// handle, the first entry at `out` (whole: a 64-bit program's may be
/// above 4 GiB, #2028).
pub fn find_first(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, path: &[u8], out: u64) -> Option<u32> {
    // (A drive's root keeps its `\`: `Z:` alone is its own folder, #1586.)
    let (dir, pattern) = match crate::win32::crt::split_folder(path) {
        Some((dir, name)) => (dir.to_vec(), name.to_vec()),
        None => (Vec::new(), path.to_vec()),
    };
    // `\\server\share\*` is split at the share; `\\server\*` names no
    // share.
    let dir = if dir.is_empty() { b".".to_vec() } else { dir };
    let absolute = crate::win32::crt::absolute(ctx, &dir);
    let text = String::from_utf8_lossy(&absolute).replace('/', "\\");
    if redirector().is_some() && crate::win32::crt::is_unc(text.as_bytes()) && split_unc(&text).is_none() {
        // (Measured: `\\localhost\*` is ERROR_BAD_NET_NAME,
        // `\\localhost\smb479` ERROR_FILE_NOT_FOUND.)
        set_error(ctx, if pattern.contains(&b'*') || pattern.contains(&b'?') { errors::BAD_NET_NAME } else { errors::FILE_NOT_FOUND });
        return Some(INVALID);
    }
    let (_, remote, caller) = remote(ctx, &dir)?;
    let pattern_text = pattern.clone();
    let found = crate::win32::slow::io(ctx, move || search(&caller, &remote, &pattern_text));
    Some(match found {
        Ok(entries) => {
            let name = crate::win32::crt::path_out(ctx, memory, entries[0].name.as_bytes());
            let _ = memory.write_bytes_at(out, &find_data(&entries[0], &name));
            let mut shared = ctx.shared.borrow_mut();
            let Some(handle) = shared.alloc_kernel_handle() else { return Some(INVALID) };
            shared.ext.get_mut::<Handles>().finds.insert(handle, (entries, 1));
            shared.last_error = 0;
            handle
        }
        Err(code) => {
            set_error(ctx, code);
            INVALID
        }
    })
}

/// FindNextFileA of a search of a share (None: not one).
pub fn find_next(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, handle: u32, out: u64) -> Option<u32> {
    let entry = {
        let mut shared = ctx.shared.borrow_mut();
        let (entries, next) = shared.ext.get_mut::<Handles>().finds.get_mut(&handle)?;
        let entry = entries.get(*next).cloned();
        if entry.is_some() {
            *next += 1;
        }
        entry
    };
    Some(match entry {
        Some(entry) => {
            let name = crate::win32::crt::path_out(ctx, memory, entry.name.as_bytes());
            let _ = memory.write_bytes_at(out, &find_data(&entry, &name));
            1
        }
        None => {
            set_error(ctx, 18); // ERROR_NO_MORE_FILES
            0
        }
    })
}

/// The name of the entry a search of a share gave last (FindFirstFileW
/// and FindNextFileW give it whole).
pub fn found_name(ctx: &ApiContext, handle: u32) -> Option<String> {
    let shared = ctx.shared.borrow();
    let (entries, next) = shared.ext.get::<Handles>().finds.get(&handle)?;
    entries.get(next.checked_sub(1)?).map(|e| e.name.clone())
}

/// FindClose of a search of a share: whether it was one.
pub fn find_close(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow_mut().ext.get_mut::<Handles>().finds.remove(&handle).is_some()
}

/// GetDriveTypeA: DRIVE_REMOTE (4) for a mapped drive's root and for a
/// share's root given with its closing `\` when the share is there;
/// DRIVE_NO_ROOT_DIR (1) for any other UNC path (measured: without the
/// `\`, a share that is not there, a server's name alone).
pub fn drive_type(ctx: &ApiContext, path: &[u8]) -> Option<u32> {
    let text = String::from_utf8_lossy(path).replace('/', "\\");
    if crate::win32::crt::is_unc(text.as_bytes()) {
        let redirector = redirector()?;
        let root = match split_unc(&text) {
            Some((share, rest)) if rest.is_empty() && text.ends_with('\\') => share,
            _ => return Some(1),
        };
        let caller = Caller::of(ctx);
        let there = crate::win32::slow::io(ctx, move || redirector.info(&caller, &root).is_ok_and(|e| e.directory()));
        return Some(if there { 4 } else { 1 });
    }
    let bytes = text.as_bytes();
    (bytes.len() >= 2 && bytes[1] == b':' && mapped(bytes[0])).then_some(4)
}

/// GetVolumeInformationA of a share's root (or a mapped drive's): the
/// arguments as the function has them.
pub fn volume_information(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, path: &[u8], args: &[u32]) -> Option<u32> {
    // A share's root without its closing `\` is no root (measured:
    // ERROR_INVALID_NAME).
    if redirector().is_some() && crate::win32::crt::is_unc(path) && !path.ends_with(b"\\") && !path.ends_with(b"/") {
        set_error(ctx, 123);
        return Some(0);
    }
    let (redirector, remote, caller) = remote(ctx, path)?;
    let (share, _) = split_unc(&remote)?;
    Some(match crate::win32::slow::io(ctx, move || redirector.volume(&caller, &share)) {
        Ok(volume) => {
            // (The buffers and the outs whole: a 64-bit program's may be
            // above 4 GiB, #2375.)
            let out = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            if out(1) != 0 && args[2] > 0 {
                let mut label = crate::win32::crt::path_out(ctx, memory, volume.label.as_bytes());
                label.truncate(args[2] as usize - 1);
                label.push(0);
                let _ = memory.write_bytes_at(out(1), &label);
            }
            for (index, value) in [(3, volume.serial), (4, volume.max_component), (5, volume.flags)] {
                if out(index) != 0 {
                    let _ = memory.write_bytes_at(out(index), &value.to_le_bytes());
                }
            }
            if out(6) != 0 && args[7] > 0 {
                let mut name = volume.file_system.into_bytes();
                name.truncate(args[7] as usize - 1);
                name.push(0);
                let _ = memory.write_bytes_at(out(6), &name);
            }
            set_error(ctx, 0);
            1
        }
        Err(code) => {
            set_error(ctx, code);
            0
        }
    })
}

/// GetDiskFreeSpaceExA of a folder on a share: (free to the caller,
/// total, free).
pub fn disk_space(ctx: &ApiContext, path: &[u8]) -> Option<Result<(u64, u64, u64), u32>> {
    let (redirector, remote, caller) = remote(ctx, path)?;
    let (share, _) = split_unc(&remote)?;
    Some(crate::win32::slow::io(ctx, move || redirector.volume(&caller, &share)).map(|v| (v.free_bytes, v.total_bytes, v.free_bytes)))
}

/// SetCurrentDirectoryA to a folder on a share: a UNC path can be the
/// current directory (a mapped drive's is its letter's path).
pub fn set_current_directory(ctx: &ApiContext, path: &[u8]) -> Option<u32> {
    let (redirector, remote, caller) = remote(ctx, path)?;
    let found = crate::win32::slow::io(ctx, move || redirector.info(&caller, &remote));
    Some(match found {
        Ok(entry) if entry.directory() => {
            let mut absolute = crate::win32::crt::absolute(ctx, path);
            // (`.`, `..` and the closing `\` taken out.)
            if crate::win32::crt::is_unc(&absolute) {
                let text = String::from_utf8_lossy(&absolute).replace('/', "\\");
                if let Some((share, rest)) = split_unc(&text) {
                    absolute = join(&share, &rest).into_bytes();
                }
            } else {
                absolute = crate::win32::crt::full_path_name(b"C:\\", &absolute);
                while absolute.len() > 3 && absolute.ends_with(b"\\") {
                    absolute.pop();
                }
            }
            ctx.shared.borrow_mut().current_dir = absolute;
            set_error(ctx, 0);
            1
        }
        Ok(_) => {
            set_error(ctx, 267); // ERROR_DIRECTORY
            0
        }
        Err(code) => {
            set_error(ctx, code);
            0
        }
    })
}

#[cfg(test)]
#[path = "netfs_tests.rs"]
mod tests;
