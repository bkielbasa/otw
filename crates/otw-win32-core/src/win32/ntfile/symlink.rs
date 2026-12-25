//! Symbolic links and junctions (#1680): CreateSymbolicLinkW and A, the
//! reparse-point FSCTLs (FSCTL_SET_REPARSE_POINT, FSCTL_GET_REPARSE_POINT,
//! FSCTL_DELETE_REPARSE_POINT, through DeviceIoControl and
//! NtFsControlFile), and what the file functions say of a link, as
//! measured on Windows (`scripts/windows-oracle/ntfile1599.c link1680`,
//! Server 2025 and 2022, 64-bit and 32-bit alike; the data's layout is
//! `reparse`'s):
//!
//! - CreateSymbolicLink needs SeCreateSymbolicLinkPrivilege (an elevated
//!   administrator's), or SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE in
//!   developer mode (`AllowDevelopmentWithoutDevLicense` under
//!   `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock`):
//!   else ERROR_PRIVILEGE_NOT_HELD, before anything about the names. It
//!   sets the last error to 0 when it makes one; a name taken is
//!   ERROR_ALREADY_EXISTS (a folder's ERROR_ACCESS_DENIED), a folder not
//!   there ERROR_PATH_NOT_FOUND, an empty name too, an empty target
//!   ERROR_INVALID_REPARSE_DATA; flags beyond the two are ignored; the
//!   target need not be there. On FAT32 every link is
//!   ERROR_INVALID_FUNCTION. FSCTL_SET_REPARSE_POINT of a symbolic link
//!   needs the privilege or developer mode, a junction neither.
//! - A link is FILE_ATTRIBUTE_REPARSE_POINT and archive (a folder's link,
//!   junction or SYMBOLIC_LINK_FLAG_DIRECTORY: FILE_ATTRIBUTE_DIRECTORY)
//!   and 0 bytes to GetFileAttributes(Ex) and FindFirstFile (whose
//!   dwReserved0 is the tag), and to a handle opened with
//!   FILE_FLAG_OPEN_REPARSE_POINT (FileAttributeTagInformation: the
//!   tag), whose GetFinalPathNameByHandle is the link's. Opened otherwise,
//!   a handle is its target's (its path the target's, no reparse point:
//!   ERROR_NOT_A_REPARSE_POINT); a target not there ERROR_FILE_NOT_FOUND.
//! - DeleteFile deletes a file's link, not its target (a folder's link:
//!   ERROR_ACCESS_DENIED); RemoveDirectory a folder's link or junction,
//!   not what is in its target (a file's link: ERROR_DIRECTORY).
//! - FSCTL_SET_REPARSE_POINT needs a handle that may write data or
//!   attributes (else ERROR_ACCESS_DENIED); a junction goes on an empty
//!   folder (a full one ERROR_DIR_NOT_EMPTY, a file ERROR_DIRECTORY); over
//!   a reparse point of another tag ERROR_REPARSE_TAG_MISMATCH, of the
//!   same it replaces it. FSCTL_DELETE_REPARSE_POINT leaves the empty
//!   folder (or file) there.
//! - On a share (`\\localhost\C$`) Windows makes links as on its drive; a
//!   server that is not there is ERROR_BAD_NETPATH. OTW's SMB client
//!   makes none: a share it reaches gives ERROR_NOT_SUPPORTED, one it
//!   does not its error (ERROR_BAD_NETPATH without a redirector).
//!
//! Where OTW keeps them: on a host drive a link is a host symbolic link
//! whose text says it is a Windows link (`host`), which the host follows
//! as Windows would; links OTW shows host files through are none. The
//! bare-metal kernel's drives make none (drive C: is FAT32, where Windows
//! makes none either; NTFS's writer has no reparse points yet).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::Path;

use super::reparse::{self, Link, Target, IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
use crate::win32::security::FileOp;
use crate::win32::{ApiContext, GuestMemory};

pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
pub const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;
const SYMBOLIC_LINK_FLAG_DIRECTORY: u32 = 1;
const SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE: u32 = 2;
pub const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
pub const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
pub const FSCTL_DELETE_REPARSE_POINT: u32 = 0x0009_00AC;
/// Where developer mode is kept.
pub const DEVELOPER_MODE_KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock";
pub const DEVELOPER_MODE_VALUE: &str = "AllowDevelopmentWithoutDevLicense";

/// What a link is to the file functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A symbolic link to a file.
    File,
    /// A symbolic link to a folder (SYMBOLIC_LINK_FLAG_DIRECTORY).
    Directory,
    Junction,
}

/// A link on a drive, as Windows sees the name itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub kind: Kind,
    pub link: Link,
}

impl Own {
    /// What GetFileAttributes says of it.
    pub fn attributes(&self) -> u32 {
        FILE_ATTRIBUTE_REPARSE_POINT | if self.directory() { 0x10 } else { 0x20 }
    }

    pub fn directory(&self) -> bool {
        self.kind != Kind::File
    }

    pub fn tag(&self) -> u32 {
        self.link.tag
    }
}

/// The link of `kind` whose host form says it leads to `target`.
#[cfg(all(feature = "std", unix))]
fn link_of(kind: Kind, target: Target) -> Option<Link> {
    Some(match (kind, target) {
        (Kind::Junction, Target::Absolute(to)) => Link::junction_to(&to),
        (Kind::Junction, Target::Relative(to)) => Link { tag: IO_REPARSE_TAG_MOUNT_POINT, substitute: to.clone(), print: to, relative: false },
        (_, Target::Absolute(to)) => Link::symlink_to(&to).ok()?,
        (_, Target::Relative(to)) => Link { tag: IO_REPARSE_TAG_SYMLINK, substitute: to.clone(), print: to, relative: true },
    })
}

/// A host link's text and what it says (on a host drive, `std` and
/// unix). The text still leads where the Windows link does, so the host
/// follows it: `./` and the relative target (`/`-separated), or `/.` and
/// the target's host path; a target with no host path (a share's) `./`
/// and the Windows path, which leads nowhere. A folder's link ends in
/// `/`, a junction in `/.`. Links that start otherwise (those OTW shows
/// host files through) are no Windows links.
pub mod host {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::{Kind, Target};
    use std::path::{Path, PathBuf};

    /// Whether `text` is a drive's absolute path (`X:\`) or a UNC path.
    fn windows_absolute(text: &str) -> bool {
        let b = text.as_bytes();
        text.starts_with("\\\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
    }

    /// The host link's text for a link of `kind` to `target` (`host`: the
    /// absolute target's host path, if it has one).
    pub fn text(kind: Kind, target: &Target, host: Option<&Path>) -> String {
        let body = match (target, host) {
            (Target::Absolute(_), Some(host)) => format!("/.{}", host.to_string_lossy()),
            (Target::Absolute(windows), None) => format!("./{windows}"),
            (Target::Relative(text), _) => format!("./{}", text.trim_end_matches(['\\', '/']).replace('\\', "/")),
        };
        body + match kind {
            Kind::File => "",
            Kind::Directory => "/",
            Kind::Junction => "/.",
        }
    }

    /// What a host link's text says: its kind, and where it leads (an
    /// absolute target's host path, for `guest` to name). None: no
    /// Windows link.
    pub fn decode(text: &str) -> Option<(Kind, Result<PathBuf, Target>)> {
        let (body, kind) = match (text.strip_suffix("/."), text.strip_suffix('/')) {
            (Some(body), _) => (body, Kind::Junction),
            (None, Some(body)) => (body, Kind::Directory),
            (None, None) => (text, Kind::File),
        };
        if let Some(host) = body.strip_prefix("/.").filter(|rest| rest.starts_with('/')) {
            return Some((kind, Ok(PathBuf::from(host))));
        }
        let rest = body.strip_prefix("./").filter(|rest| !rest.is_empty())?;
        Some((kind, Err(if windows_absolute(rest) { Target::Absolute(rest.to_string()) } else { Target::Relative(rest.replace('/', "\\")) })))
    }

    /// The Windows path of host path `host`, on the drive whose folder it
    /// is in (not followed: the target of a link need not be there).
    pub fn guest(host: &Path) -> Option<String> {
        let roots = core::iter::once((b'C', Some(crate::win32::crt::drive_root()))).chain((b'D'..=b'Z').map(|l| (l, crate::win32::crt::drive_letter_root(l))));
        for (letter, root) in roots {
            let Some(root) = root else { continue };
            for root in [Some(root.clone()), root.canonicalize().ok()].into_iter().flatten() {
                if let Ok(rest) = host.strip_prefix(&root) {
                    let mut path = format!("{}:", letter as char);
                    for part in rest.components() {
                        path.push('\\');
                        path.push_str(&part.as_os_str().to_string_lossy());
                    }
                    if path.len() == 2 {
                        path.push('\\');
                    }
                    return Some(path);
                }
            }
        }
        None
    }
}

/// The Windows link the name `host` itself is, if it is one (never a
/// link OTW shows a host file through).
pub fn own(host: &Path) -> Option<Own> {
    #[cfg(all(feature = "std", unix))]
    {
        let text = ::std::fs::read_link(host).ok()?;
        let (kind, target) = host::decode(text.to_str()?)?;
        let target = match target {
            Ok(path) => Target::Absolute(host::guest(&path)?),
            Err(target) => target,
        };
        Some(Own { kind, link: link_of(kind, target)? })
    }
    #[cfg(not(all(feature = "std", unix)))]
    {
        let _ = host;
        None
    }
}

/// GetFileAttributes of the name `host`: a link's own, else the file's.
pub fn attributes_of_name(host: &Path) -> Option<u32> {
    match own(host) {
        Some(own) => Some(own.attributes()),
        None => crate::win32::fileattr::of_path(host),
    }
}

/// Whether the drive of `host` keeps links (a host drive does; the
/// bare-metal kernel's keep none, as FAT32 keeps none on Windows).
fn keeps_links(_host: &Path) -> bool {
    cfg!(all(feature = "std", unix))
}

/// The host path an absolute Windows target has (None: a share's).
#[cfg(all(feature = "std", unix))]
fn host_target(target: &Target) -> Option<std::path::PathBuf> {
    match target {
        Target::Absolute(to) if !to.starts_with("\\\\") => crate::win32::crt::host_path(to.as_bytes()),
        _ => None,
    }
}

/// Make `host` a link of `kind` to `target`.
fn make(host: &Path, kind: Kind, target: &Target) -> Result<(), u32> {
    #[cfg(all(feature = "std", unix))]
    {
        let text = host::text(kind, target, host_target(target).as_deref());
        ::std::os::unix::fs::symlink(text, host).map_err(|_| 5)
    }
    #[cfg(not(all(feature = "std", unix)))]
    {
        let _ = (host, kind, target);
        Err(1)
    }
}

/// Open the link at `host` itself (FILE_FLAG_OPEN_REPARSE_POINT): a
/// handle whose metadata is the link's.
pub fn open_own(host: &Path) -> Result<std::fs::File, u32> {
    #[cfg(all(feature = "std", target_os = "linux"))]
    {
        use ::std::os::unix::fs::OpenOptionsExt;
        ::std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_NOFOLLOW).open(host).map_err(|_| 5)
    }
    #[cfg(all(feature = "std", target_os = "macos"))]
    {
        use ::std::os::unix::fs::OpenOptionsExt;
        ::std::fs::OpenOptions::new().read(true).custom_flags(libc::O_SYMLINK).open(host).map_err(|_| 5)
    }
    #[cfg(not(all(feature = "std", any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = host;
        Err(50)
    }
}

/// Whether the process may make a symbolic link: its token holds
/// SeCreateSymbolicLinkPrivilege (an elevated administrator's, not
/// taken away), or `unprivileged` (the flag, or an FSCTL) in developer
/// mode.
pub(crate) fn may_make(ctx: &ApiContext, unprivileged: bool) -> bool {
    let privileged = {
        let shared = ctx.shared.borrow();
        shared.token.is_admin() && !shared.token.limits.no_privileges
    };
    privileged || (unprivileged && developer_mode())
}

/// Developer mode: AllowDevelopmentWithoutDevLicense set (a DWORD, not 0).
pub fn developer_mode() -> bool {
    crate::win32::registry::query(DEVELOPER_MODE_KEY, DEVELOPER_MODE_VALUE).is_some_and(|(kind, data)| kind == 4 && data.get(..4).is_some_and(|d| d != [0; 4]))
}

/// What a link on a share gets (None: the path is a drive's): the
/// redirector's error for a share it does not reach (ERROR_BAD_NETPATH
/// without a redirector), ERROR_NOT_SUPPORTED for one it does (OTW's SMB
/// client makes no links).
pub(crate) fn network_error(ctx: &ApiContext, absolute: &[u8]) -> Option<u32> {
    let Some(remote) = crate::win32::netfs::remote_path(ctx, absolute) else {
        return crate::win32::crt::is_unc(absolute).then_some(53);
    };
    let redirector = crate::win32::netfs::redirector()?;
    let (share, _) = crate::win32::netfs::split_unc(&remote)?;
    let caller = crate::win32::netfs::Caller::of(ctx);
    Some(match crate::win32::slow::io(ctx, move || redirector.info(&caller, &share)) {
        Ok(_) => 50,
        Err(error) => error,
    })
}

/// Make `link` (a guest path) a symbolic link to `target` with
/// CreateSymbolicLink's `flags`: the Win32 error it fails with.
pub(crate) fn make_symbolic_link(ctx: &ApiContext, link: &[u8], target: &str, flags: u32) -> Result<(), u32> {
    if link.is_empty() {
        return Err(3);
    }
    if !may_make(ctx, flags & SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE != 0) {
        return Err(ERROR_PRIVILEGE_NOT_HELD);
    }
    let target = Link::symlink_to(target)?.target();
    let absolute = crate::win32::crt::absolute(ctx, link);
    if let Some(error) = network_error(ctx, &absolute) {
        return Err(error);
    }
    let kind = if flags & SYMBOLIC_LINK_FLAG_DIRECTORY != 0 { Kind::Directory } else { Kind::File };
    let paths = crate::win32::crt::Paths::of(ctx);
    crate::win32::slow::io(ctx, move || {
        let host = paths.resolve(&absolute, FileOp::Write)?;
        if !keeps_links(&host) {
            return Err(1);
        }
        if !host.parent().is_some_and(Path::is_dir) {
            return Err(3);
        }
        // (Onto a folder, or a folder's link: ERROR_ACCESS_DENIED.)
        if let Ok(there) = std::fs::symlink_metadata(&host) {
            return Err(if there.is_dir() || own(&host).is_some_and(|own| own.directory()) { 5 } else { 183 });
        }
        make(&host, kind, &target)
    })
}

/// CreateSymbolicLinkW or CreateSymbolicLinkA(link, target, flags): 1
/// (the last error 0), or 0 and the last error.
pub fn create_symbolic_link(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, link: u64, target: u64, flags: u32) -> u32 {
    // (The names whole: a 64-bit program's may be above 4 GiB, #2007.)
    let read = |memory: &mut dyn GuestMemory, va: u64| {
        if wide { crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, va)) } else { crate::win32::crt::read_path_at(ctx, memory, va) }
    };
    let (link, target) = (read(memory, link), read(memory, target));
    let target = String::from_utf8_lossy(&target).into_owned();
    let done = make_symbolic_link(ctx, &link, &target, flags);
    if std::env::var_os("OTW_TRACE_FILES").is_some() {
        eprintln!("[file] CreateSymbolicLink {:?} -> {target:?} flags {flags:#x}: {done:?}", String::from_utf8_lossy(&link));
    }
    ctx.shared.borrow_mut().last_error = done.err().unwrap_or(0);
    u32::from(done.is_ok())
}

/// The link a handle opened with FILE_FLAG_OPEN_REPARSE_POINT is on
/// (None: a handle on a file, or one opened through a link).
pub(crate) fn own_of_handle(ctx: &ApiContext, handle: u32) -> Option<Own> {
    let guest = {
        let shared = ctx.shared.borrow();
        let link = shared.files.get(&handle).and_then(|f| f.metadata().ok()).is_some_and(|m| m.file_type().is_symlink());
        link.then(|| shared.file_paths.get(&handle).cloned()).flatten()?
    };
    own(&crate::win32::crt::host_path(&crate::win32::crt::absolute(ctx, &guest))?)
}

/// The path GetFinalPathNameByHandle gives for `handle`, opened by
/// `absolute`: with the links on the way followed (a handle opened
/// through a link is on its target), a link's own name kept for a handle
/// on it.
pub(crate) fn final_path(ctx: &ApiContext, handle: u32, absolute: Vec<u8>) -> Vec<u8> {
    #[cfg(all(feature = "std", unix))]
    {
        let Some(host) = crate::win32::crt::host_path(&absolute) else { return absolute };
        let on_link = own_of_handle(ctx, handle).is_some();
        let through = |path: &Path| path.ancestors().skip(usize::from(on_link)).any(|p| own(p).is_some());
        if !through(&host) {
            return absolute;
        }
        let found = match (on_link, host.parent(), host.file_name()) {
            (true, Some(parent), Some(name)) => crate::win32::crt::guest_path_of(parent).map(|mut path| {
                if !path.ends_with(b"\\") {
                    path.push(b'\\');
                }
                path.extend_from_slice(name.to_string_lossy().as_bytes());
                path
            }),
            _ => crate::win32::crt::guest_path_of(&host),
        };
        found.unwrap_or(absolute)
    }
    #[cfg(not(all(feature = "std", unix)))]
    {
        let _ = (ctx, handle);
        absolute
    }
}

/// FSCTL_GET_REPARSE_POINT on the file at `host`, opened on the link
/// itself if `on_link`, into `size` bytes: (Win32 error, 0 if none;
/// the bytes written).
fn get(host: &Path, on_link: bool, size: usize) -> (u32, Vec<u8>) {
    if !keeps_links(host) {
        return (1, Vec::new());
    }
    let Some(own) = on_link.then(|| own(host)).flatten() else {
        return (reparse::ERROR_NOT_A_REPARSE_POINT, Vec::new());
    };
    let data = own.link.to_bytes();
    match reparse::got(&data, size) {
        Ok((bytes, more)) => (if more { reparse::ERROR_MORE_DATA } else { 0 }, bytes.to_vec()),
        Err(error) => (error, Vec::new()),
    }
}

/// FSCTL_SET_REPARSE_POINT of `input` on the file or folder at `host`
/// through a handle granted `access` (`symbolic`: whether the process
/// may set a symbolic link's).
fn set(host: &Path, access: Option<u32>, input: &[u8], symbolic: bool) -> u32 {
    // FILE_WRITE_DATA or FILE_WRITE_ATTRIBUTES.
    if access.is_some_and(|access| access & 0x102 == 0) {
        return 5;
    }
    if !keeps_links(host) {
        return 1;
    }
    let link = match reparse::checked(input) {
        Ok(IO_REPARSE_TAG_MOUNT_POINT | IO_REPARSE_TAG_SYMLINK) => match Link::parse(input) {
            Ok(link) => link,
            Err(error) => return error,
        },
        // (A tag OTW keeps no data of.)
        Ok(_) => return 50,
        Err(error) => return error,
    };
    if link.tag == IO_REPARSE_TAG_SYMLINK && !symbolic {
        return ERROR_PRIVILEGE_NOT_HELD;
    }
    let there = own(host);
    if there.as_ref().is_some_and(|there| there.tag() != link.tag) {
        return reparse::ERROR_REPARSE_TAG_MISMATCH;
    }
    let Ok(metadata) = std::fs::symlink_metadata(host) else { return 2 };
    let directory = there.as_ref().map_or(metadata.is_dir(), Own::directory);
    if link.tag == IO_REPARSE_TAG_MOUNT_POINT && !directory {
        return 267;
    }
    if there.is_none() {
        if directory && std::fs::read_dir(host).is_ok_and(|mut entries| entries.next().is_some()) {
            return 145;
        }
        // (A file's data and a link: a host link has no room for both.)
        if !directory && metadata.len() > 0 {
            return 50;
        }
    }
    let kind = match (link.tag, directory) {
        (IO_REPARSE_TAG_MOUNT_POINT, _) => Kind::Junction,
        (_, true) => Kind::Directory,
        _ => Kind::File,
    };
    let removed = if there.is_some() || !directory { std::fs::remove_file(host) } else { std::fs::remove_dir(host) };
    if removed.is_err() {
        return 5;
    }
    make(host, kind, &link.target()).err().unwrap_or(0)
}

/// FSCTL_DELETE_REPARSE_POINT of `input` on the file at `host`, opened on
/// the link itself if `on_link`: the empty folder or file is left.
fn delete(host: &Path, on_link: bool, input: &[u8]) -> u32 {
    if !keeps_links(host) {
        return 1;
    }
    let there = on_link.then(|| own(host)).flatten();
    if let Err(error) = reparse::deleting(input, there.as_ref().map(Own::tag)) {
        return error;
    }
    let directory = there.is_some_and(|there| there.directory());
    if std::fs::remove_file(host).is_err() {
        return 5;
    }
    let left = if directory { std::fs::create_dir(host) } else { std::fs::write(host, b"") };
    u32::from(left.is_err()) * 5
}

/// The reparse-point FSCTLs on `handle` (`code`, with `input`, into
/// `size` bytes): None for another code, else (the Win32 error, 0 if
/// none; the bytes written).
pub(crate) fn control(ctx: &ApiContext, handle: u32, code: u32, input: &[u8], size: usize) -> Option<(u32, Vec<u8>)> {
    if !matches!(code, FSCTL_SET_REPARSE_POINT | FSCTL_GET_REPARSE_POINT | FSCTL_DELETE_REPARSE_POINT) {
        return None;
    }
    let guest = {
        let shared = ctx.shared.borrow();
        shared.files.contains_key(&handle).then(|| shared.file_paths.get(&handle).cloned()).flatten()
    };
    let Some(guest) = guest else { return Some((1, Vec::new())) };
    let absolute = crate::win32::crt::absolute(ctx, &guest);
    // (A share's file: OTW's SMB client keeps no reparse points.)
    if crate::win32::netfs::remote_path(ctx, &absolute).is_some() {
        return Some((50, Vec::new()));
    }
    let Some(host) = crate::win32::crt::host_path(&absolute) else { return Some((1, Vec::new())) };
    let on_link = super::query::opens_reparse(ctx, handle);
    let access = crate::win32::sync::access::file_of(ctx, handle);
    let symbolic = may_make(ctx, true);
    let input = input.to_vec();
    Some(crate::win32::slow::io(ctx, move || match code {
        FSCTL_GET_REPARSE_POINT => get(&host, on_link, size),
        FSCTL_SET_REPARSE_POINT => (set(&host, access, &input, symbolic), Vec::new()),
        _ => (delete(&host, on_link, &input), Vec::new()),
    }))
}

/// DeviceIoControl(handle, code, in, in size, out, out size, &returned,
/// overlapped) for the reparse-point FSCTLs: None for another code. The
/// arguments whole: a 64-bit program's buffers and out above 4 GiB were
/// read and written at their low halves (#2028).
pub fn device_io_control(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u64]) -> Option<u32> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let handle = super::query::handle_arg(ctx, arg(0))?;
    let input = if arg(2) == 0 { Vec::new() } else { memory.read_bytes_at(arg(2), arg(3) as u32 as usize).unwrap_or_default() };
    let (error, out) = control(ctx, handle, arg(1) as u32, &input, if arg(4) == 0 { 0 } else { arg(5) as u32 as usize })?;
    if !out.is_empty() {
        let _ = memory.write_bytes_at(arg(4), &out);
    }
    if matches!(error, 0 | reparse::ERROR_MORE_DATA) && arg(6) != 0 {
        let _ = memory.write_bytes_at(arg(6), &(out.len() as u32).to_le_bytes());
    }
    if error != 0 {
        ctx.shared.borrow_mut().last_error = error;
    }
    Some(u32::from(error == 0))
}

/// NtFsControlFile(handle, event, apc, apc context, IO_STATUS_BLOCK,
/// code, in, in size, out, out size) for the reparse-point FSCTLs: its
/// NTSTATUS, None for another code.
pub fn fs_control(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let handle = super::query::handle_arg(ctx, arg(0))?;
    // (The buffers and the status block whole, #1960.)
    let (input_at, output_at) = (arg(6), arg(8));
    let input = if input_at == 0 { Vec::new() } else { memory.read_bytes_at(input_at, arg(7) as u32 as usize).unwrap_or_default() };
    let (error, out) = control(ctx, handle, arg(5) as u32, &input, if output_at == 0 { 0 } else { arg(9) as u32 as usize })?;
    if !out.is_empty() {
        let _ = memory.write_bytes_at(output_at, &out);
    }
    let status = reparse::status_of(error);
    if matches!(error, 0 | reparse::ERROR_MORE_DATA) && arg(4) != 0 {
        super::query::write_io_status_at(memory, arg(4), status, out.len() as u64);
    }
    Some(status)
}

#[cfg(test)]
#[path = "symlink_tests.rs"]
mod tests;
