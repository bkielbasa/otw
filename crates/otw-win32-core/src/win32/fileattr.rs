//! Files' attributes (#773) and 8.3 names (#772), as Windows gives them
//! (GetFileAttributes, FindFirstFile, GetShortPathName, ...), wherever
//! the file is.
//!
//! Attributes: on the bare-metal kernel the drive keeps them (FAT's
//! attribute byte, NTFS's $STANDARD_INFORMATION). On a host drive,
//! FILE_ATTRIBUTE_READONLY of a file is its write permission (what stops
//! the host writing it too), and the others SetFileAttributes keeps
//! (hidden, system, archive, temporary, ...; a folder's read-only) beside
//! it in an extended attribute
//! (`user.otw.attributes`), which goes with the file when it is moved and
//! away with it when it is deleted. A file nothing was set for is
//! FILE_ATTRIBUTE_ARCHIVE, as a file Windows makes is.
//!
//! 8.3 names: the drive's own where it keeps them (FAT's short entries,
//! NTFS's DOS names, on the bare-metal kernel); on a host drive the ones
//! NTFS would give the folder's names (`otw_fs::filesystem::short_names`),
//! which `crt` finds files by (#748).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::Path;

pub const READONLY: u32 = 0x1;
pub const HIDDEN: u32 = 0x2;
pub const SYSTEM: u32 = 0x4;
pub const DIRECTORY: u32 = 0x10;
pub const ARCHIVE: u32 = 0x20;
pub const NORMAL: u32 = 0x80;
pub const TEMPORARY: u32 = 0x100;
pub const OFFLINE: u32 = 0x1000;
pub const NOT_CONTENT_INDEXED: u32 = 0x2000;
pub const NO_SCRUB_DATA: u32 = 0x20000;
/// What SetFileAttributes keeps of what it is given (`attr1242.c`).
pub const KEPT: u32 = READONLY | HIDDEN | SYSTEM | ARCHIVE | TEMPORARY | OFFLINE | NOT_CONTENT_INDEXED | NO_SCRUB_DATA;
/// What CreateFile gives a file it makes of the attributes it is given:
/// not FILE_ATTRIBUTE_NOT_CONTENT_INDEXED nor NO_SCRUB_DATA
/// (`attr1242.c`). (Windows keeps FILE_ATTRIBUTE_ENCRYPTED too, and
/// encrypts the file: OTW has no encryption to give it.)
const CREATED: u32 = KEPT & !(NOT_CONTENT_INDEXED | NO_SCRUB_DATA);

/// The attributes CreateFile leaves a file with that it makes or empties
/// (`given`: the attribute bits of dwFlagsAndAttributes; `there`: the
/// attributes, as [`of`] gives them, of the file that was there, None if
/// none was; `replaced`: CREATE_ALWAYS, else TRUNCATE_EXISTING), as
/// `attr1242.c` measured on Windows: a new file has the ones given, and
/// archive; CREATE_ALWAYS adds them and archive to the file's own, and
/// may not replace a read-only file, nor a hidden or system one without
/// those given (ERROR_ACCESS_DENIED); TRUNCATE_EXISTING adds archive
/// alone. Err: a Win32 error code.
pub fn created(given: u32, there: Option<u32>, replaced: bool) -> Result<u32, u32> {
    let Some(there) = there.map(|a| a & KEPT) else {
        return Ok(given & CREATED | ARCHIVE);
    };
    if there & READONLY != 0 || (replaced && there & (HIDDEN | SYSTEM) & !given != 0) {
        return Err(5);
    }
    Ok(there | if replaced { given & CREATED } else { 0 } | ARCHIVE)
}

/// The FILE_ATTRIBUTE_* flags of the file or folder `host` (`metadata`
/// its metadata), as GetFileAttributes gives them: FILE_ATTRIBUTE_NORMAL
/// for a file with none.
pub fn of(host: &Path, metadata: &std::fs::Metadata) -> u32 {
    // A link's own metadata: the link's attributes (#1680).
    if let Some(own) = metadata.file_type().is_symlink().then(|| crate::win32::ntfile::symlink::own(host)).flatten() {
        return own.attributes();
    }
    let flags = if metadata.is_dir() { DIRECTORY } else { 0 } | kept_of(host, metadata);
    if flags == 0 {
        NORMAL
    } else {
        flags
    }
}

/// [`of`] for a path (None: not there).
pub fn of_path(host: &Path) -> Option<u32> {
    std::fs::metadata(host).ok().map(|metadata| of(host, &metadata))
}

/// [`of`] for an open file `handle` (`metadata` its metadata), found by
/// the path it was opened by; one opened otherwise, as a file nothing set
/// attributes for.
pub fn of_handle(ctx: &crate::win32::ApiContext, handle: u32, metadata: &std::fs::Metadata) -> u32 {
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned();
    match path.and_then(|guest| crate::win32::crt::host_path(&guest)) {
        Some(host) => of(&host, metadata),
        None if metadata.is_dir() => DIRECTORY,
        None => ARCHIVE,
    }
}

/// Whether `host` is a file marked read-only: one Windows does not let a
/// program write or delete (ERROR_ACCESS_DENIED). A folder's read-only
/// says nothing about what is in it.
pub fn read_only(host: &Path) -> bool {
    // (A file's read-only is its permission, on the host and on the
    // bare-metal kernel's drives alike: nothing beside it to read.)
    std::fs::metadata(host).is_ok_and(|m| !m.is_dir() && m.permissions().readonly())
}

/// What a file the attributes `attributes` describe is to the
/// attributes' rule: whether it is read-only. (For callers that have the
/// attributes already.)
pub fn is_read_only(attributes: u32) -> bool {
    attributes & (READONLY | DIRECTORY) == READONLY
}

/// Set `host`'s attributes as SetFileAttributes does: read-only, hidden,
/// system and archive as `attributes` says (FILE_ATTRIBUTE_NORMAL, or 0:
/// none); the others are not kept. Err: a Win32 error code.
pub fn set(host: &Path, attributes: u32) -> Result<(), u32> {
    let metadata = std::fs::metadata(host).map_err(|_| 2u32)?;
    set_kept(host, &metadata, attributes & KEPT)
}

/// Clear `host`'s read-only attribute, if it has it, its others kept
/// (what Windows Installer does before it replaces or removes a file it
/// installed read-only).
pub fn make_writable(host: &Path) {
    if read_only(host) {
        if let Some(attributes) = of_path(host) {
            let _ = set(host, attributes & !READONLY);
        }
    }
}

/// Give `to` the attributes `from` has (CopyFile copies them).
pub fn copy(from: &Path, to: &Path) {
    if let Some(attributes) = of_path(from) {
        let _ = set(to, attributes);
    }
}

#[cfg(not(feature = "std"))]
fn kept_of(_host: &Path, metadata: &std::fs::Metadata) -> u32 {
    metadata.attributes() & KEPT
}

#[cfg(not(feature = "std"))]
fn set_kept(host: &Path, _metadata: &std::fs::Metadata, kept: u32) -> Result<(), u32> {
    std::fs::set_attributes(host, kept).map_err(|error| if error.kind() == std::io::ErrorKind::NotFound { 2 } else { 5 })
}

/// The attributes a file or folder has when nothing set them.
#[cfg(feature = "std")]
fn default_kept(directory: bool) -> u32 {
    if directory {
        0
    } else {
        ARCHIVE
    }
}

/// What the side store keeps for a file or folder: all but a file's
/// read-only (its write permission).
#[cfg(feature = "std")]
fn side_kept(directory: bool) -> u32 {
    if directory {
        KEPT
    } else {
        KEPT & !READONLY
    }
}

#[cfg(feature = "std")]
fn kept_of(host: &Path, metadata: &std::fs::Metadata) -> u32 {
    let directory = metadata.is_dir();
    let mut kept = side::get(host).unwrap_or_else(|| default_kept(directory)) & side_kept(directory);
    if !directory && metadata.permissions().readonly() {
        kept |= READONLY;
    }
    kept
}

#[cfg(feature = "std")]
fn set_kept(host: &Path, metadata: &std::fs::Metadata, kept: u32) -> Result<(), u32> {
    let directory = metadata.is_dir();
    // (The side store is written while the file may be: Linux asks for
    // write permission to change a user extended attribute.)
    if !directory && metadata.permissions().readonly() {
        host_read_only(host, false)?;
    }
    let side = kept & side_kept(directory);
    let stored = if side == default_kept(directory) { side::remove(host) } else { side::set(host, side) };
    if !stored && std::env::var_os("OTW_TRACE_FILES").is_some() {
        eprintln!("[file] {host:?}: the host keeps no attributes {side:#x} for it");
    }
    if !directory {
        host_read_only(host, kept & READONLY != 0)?;
    }
    Ok(())
}

/// A host file's write permission off (read-only) or on: the owner's.
#[cfg(feature = "std")]
fn host_read_only(host: &Path, read_only: bool) -> Result<(), u32> {
    let mut permissions = std::fs::metadata(host).map_err(|_| 2u32)?.permissions();
    #[cfg(unix)]
    {
        use ::std::os::unix::fs::PermissionsExt;
        let mode = permissions.mode();
        permissions.set_mode(if read_only { mode & !0o222 } else { mode | 0o200 });
    }
    #[cfg(not(unix))]
    permissions.set_readonly(read_only);
    std::fs::set_permissions(host, permissions).map_err(|_| 5u32)
}

/// The host's extended attribute `user.otw.attributes`: the attributes
/// (four bytes, little-endian) a host file system has no place for.
#[cfg(all(feature = "std", unix))]
mod side {
    use ::std::ffi::CString;
    use ::std::os::unix::ffi::OsStrExt;
    use ::std::path::Path;

    const NAME: &[u8] = b"user.otw.attributes\0";

    fn c_path(path: &Path) -> Option<CString> {
        CString::new(path.as_os_str().as_bytes()).ok()
    }

    pub fn get(path: &Path) -> Option<u32> {
        let path = c_path(path)?;
        let mut value = [0u8; 4];
        // SAFETY: both names are NUL-terminated, the buffer is 4 bytes.
        #[cfg(target_os = "macos")]
        let read = unsafe { libc::getxattr(path.as_ptr(), NAME.as_ptr().cast(), value.as_mut_ptr().cast(), 4, 0, 0) };
        #[cfg(not(target_os = "macos"))]
        let read = unsafe { libc::getxattr(path.as_ptr(), NAME.as_ptr().cast(), value.as_mut_ptr().cast(), 4) };
        (read == 4).then(|| u32::from_le_bytes(value))
    }

    pub fn set(path: &Path, attributes: u32) -> bool {
        let Some(path) = c_path(path) else { return false };
        let value = attributes.to_le_bytes();
        // SAFETY: as in `get`.
        #[cfg(target_os = "macos")]
        let done = unsafe { libc::setxattr(path.as_ptr(), NAME.as_ptr().cast(), value.as_ptr().cast(), 4, 0, 0) };
        #[cfg(not(target_os = "macos"))]
        let done = unsafe { libc::setxattr(path.as_ptr(), NAME.as_ptr().cast(), value.as_ptr().cast(), 4, 0) };
        done == 0
    }

    /// No attributes kept beside it (true: none are now).
    pub fn remove(path: &Path) -> bool {
        let Some(c) = c_path(path) else { return false };
        // SAFETY: as in `get`.
        #[cfg(target_os = "macos")]
        let done = unsafe { libc::removexattr(c.as_ptr(), NAME.as_ptr().cast(), 0) };
        #[cfg(not(target_os = "macos"))]
        let done = unsafe { libc::removexattr(c.as_ptr(), NAME.as_ptr().cast()) };
        done == 0 || get(path).is_none()
    }
}

#[cfg(all(feature = "std", not(unix)))]
mod side {
    use ::std::path::Path;
    pub fn get(_path: &Path) -> Option<u32> {
        None
    }
    pub fn set(_path: &Path, _attributes: u32) -> bool {
        false
    }
    pub fn remove(_path: &Path) -> bool {
        true
    }
}

// ── 8.3 names ──

/// The entries of the folder `dir` and their 8.3 names (None: the name
/// is one itself), in the folder's order.
pub fn folder_short_names(dir: &Path) -> Vec<(String, Option<String>)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let entries: Vec<_> = entries.filter_map(Result::ok).collect();
    let names: Vec<String> = entries.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    #[cfg(not(feature = "std"))]
    let kept: Vec<&str> = entries.iter().map(|e| e.short_name()).collect();
    #[cfg(feature = "std")]
    let kept: Vec<&str> = Vec::new();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let short = otw_fs::filesystem::short_names_beside(&refs, &kept);
    names.into_iter().zip(short).collect()
}

/// The 8.3 name of `name` in a folder listed by [`folder_short_names`]
/// (None: it is one itself, or is not there).
pub fn short_name_in(listed: &[(String, Option<String>)], name: &str) -> Option<String> {
    listed.iter().find(|(long, _)| otw_fs::filesystem::same_name(long, name)).and_then(|(_, short)| short.clone())
}

/// Whether a FindFirstFile (NtQueryDirectoryFile) pattern finds an entry
/// named `name` whose 8.3 name is `short` (None: its name is one): by
/// either, as Windows matches both on a volume that keeps 8.3 names, so
/// `*.htm` finds `page.html` by `PAGE~1.HTM` (#775).
pub fn pattern_finds(pattern: &[u8], name: &[u8], short: Option<&str>) -> bool {
    crate::win32::kernel32::wildcard_match(pattern, name) || short.is_some_and(|short| crate::win32::kernel32::wildcard_match(pattern, short.as_bytes()))
}

/// Keep the entries of the folder `dir` (listed, with "." and ".." among
/// them maybe) that a search for `pattern` finds ([`pattern_finds`]). The
/// folder is listed for its 8.3 names only when an entry its name does
/// not match has one and the pattern could match it (it has a wildcard
/// or a `~`).
pub fn retain_found<T>(dir: &Path, pattern: &[u8], entries: &mut Vec<(Vec<u8>, T)>) {
    let by_name = |name: &[u8]| crate::win32::kernel32::wildcard_match(pattern, name);
    let dots = |name: &[u8]| name == b"." || name == b"..";
    let could_be_short = pattern.iter().any(|b| matches!(b, b'*' | b'?' | b'~'));
    let needs_short = could_be_short
        && entries.iter().any(|(name, _)| !dots(name) && !by_name(name) && !otw_fs::filesystem::fits_short(&String::from_utf8_lossy(name)));
    let listed = if needs_short { folder_short_names(dir) } else { Vec::new() };
    entries.retain(|(name, _)| {
        if by_name(name) {
            return true;
        }
        if !needs_short || dots(name) {
            return false;
        }
        pattern_finds(pattern, name, short_name_in(&listed, &String::from_utf8_lossy(name)).as_deref())
    });
}

/// The entry of a listed folder that `component` names: by its name in
/// any case, or by its 8.3 name.
fn entry_named<'a>(listed: &'a [(String, Option<String>)], component: &str) -> Option<&'a (String, Option<String>)> {
    listed
        .iter()
        .find(|(long, _)| otw_fs::filesystem::same_name(long, component))
        .or_else(|| listed.iter().find(|(_, short)| short.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(component))))
}

/// The attributes, 8.3 names (empty: none but its name) and reparse tags
/// (a link's, #1680; else 0) of entries a search of the folder `dir`
/// found (`.` and `..` among them), for FindFirstFile's WIN32_FIND_DATA
/// and NtQueryDirectoryFile's FILE_BOTH_DIR_INFORMATION. The folder is
/// listed for the 8.3 names only when an entry needs one.
pub fn details(dir: &Path, entries: &[(Vec<u8>, std::fs::Metadata)]) -> Vec<(u32, String, u32)> {
    let dots = |name: &[u8]| name == b"." || name == b"..";
    let needs_short = entries.iter().any(|(name, _)| !dots(name) && !otw_fs::filesystem::fits_short(&String::from_utf8_lossy(name)));
    let listed = if needs_short { folder_short_names(dir) } else { Vec::new() };
    entries
        .iter()
        .map(|(name, metadata)| {
            let text = String::from_utf8_lossy(name);
            let path = match name.as_slice() {
                b"." => dir.to_path_buf(),
                b".." => dir.parent().unwrap_or(dir).to_path_buf(),
                _ => dir.join(&*text),
            };
            let short = if dots(name) { String::new() } else { short_name_in(&listed, &text).unwrap_or_default() };
            match (!dots(name)).then(|| crate::win32::ntfile::symlink::own(&path)).flatten() {
                Some(own) => (own.attributes(), short, own.tag()),
                None => (of(&path, metadata), short, 0),
            }
        })
        .collect()
}

/// Which spelling of each component [`convert_path`] gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// GetShortPathName: each long name its 8.3 name.
    Short,
    /// GetLongPathName: each name as the drive spells it, long.
    Long,
}

/// A path's prefix that names no entry (`C:\`, `\\?\C:\`, `\\server\share\`,
/// `\`, or none) and the rest.
fn split_prefix(path: &str) -> (&str, &str) {
    let bytes = path.as_bytes();
    let mut at = 0;
    if path.starts_with("\\\\?\\") || path.starts_with("\\\\.\\") {
        at = 4;
    } else if path.starts_with("\\\\") {
        // \\server\share\
        let mut seen = 0;
        at = path.len();
        for (i, b) in bytes.iter().enumerate().skip(2) {
            if *b == b'\\' || *b == b'/' {
                seen += 1;
                if seen == 2 {
                    at = i + 1;
                    break;
                }
            }
        }
        return path.split_at(at);
    }
    if bytes.len() >= at + 2 && bytes[at + 1] == b':' && bytes[at].is_ascii_alphabetic() {
        at += 2;
    }
    if bytes.get(at).is_some_and(|b| *b == b'\\' || *b == b'/') {
        at += 1;
    }
    path.split_at(at)
}

/// `path` with each component spelled in `form`, as GetShortPathName and
/// GetLongPathName give it: each must be there (`list(folder)` lists the
/// folder a guest path names, as [`folder_short_names`] does; None: not
/// there). The prefix, separators, `.` and `..` stay as given.
/// Err: ERROR_FILE_NOT_FOUND or ERROR_PATH_NOT_FOUND.
pub fn convert_path(path: &str, form: Form, mut list: impl FnMut(&str) -> Option<Vec<(String, Option<String>)>>) -> Result<String, u32> {
    let (prefix, rest) = split_prefix(path);
    let mut out = String::from(prefix);
    let mut folder = String::from(prefix);
    let parts: Vec<&str> = rest.split(['\\', '/']).collect();
    let separators: Vec<char> = rest.chars().filter(|c| *c == '\\' || *c == '/').collect();
    let last = parts.len() - 1;
    for (i, part) in parts.iter().enumerate() {
        let spelled = if part.is_empty() || *part == "." || *part == ".." {
            part.to_string()
        } else {
            let listed = list(&folder).ok_or(3u32)?;
            let Some((long, short)) = entry_named(&listed, part) else {
                return Err(if i == last { 2 } else { 3 });
            };
            match form {
                // An 8.3 name stays as it was given.
                Form::Short => short.clone().unwrap_or_else(|| if otw_fs::filesystem::fits_short(part) { part.to_string() } else { long.clone() }),
                Form::Long => long.clone(),
            }
        };
        folder.push_str(part);
        out.push_str(&spelled);
        if let Some(separator) = separators.get(i) {
            folder.push('\\');
            out.push(*separator);
        }
    }
    Ok(out)
}

/// [`convert_path`] for a guest path (UTF-8) of the process, its folders
/// listed as the process may (relative to its current folder).
pub fn convert_guest(ctx: &crate::win32::ApiContext, path: &[u8], form: Form) -> Result<String, u32> {
    use crate::win32::security::FileOp;
    let paths = crate::win32::crt::Paths::of(ctx);
    let text = String::from_utf8_lossy(path).into_owned();
    crate::win32::slow::io(ctx, || {
        convert_path(&text, form, |folder| {
            let guest = if folder.is_empty() { "." } else { folder };
            let host = paths.resolve(guest.as_bytes(), FileOp::List).ok()?;
            host.is_dir().then(|| folder_short_names(&host))
        })
    })
}

/// GetShortPathNameA/W and GetLongPathNameA/W (path, buffer, length in
/// characters): the characters written (no NUL), or those the buffer
/// needs (with it) when it is too small; 0 with the error when a
/// component is not there.
pub fn path_name_api(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide = name.ends_with('W');
    let form = if name.starts_with("GetShort") { Form::Short } else { Form::Long };
    // The path and the buffer whole: Node's are in its heap, above 4 GiB
    // in a 64-bit program (#2375).
    let (path_va, buffer) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 1));
    let length = args.get(2).copied().unwrap_or(0);
    if path_va == 0 {
        ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
        return 0;
    }
    let path = if wide {
        crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, path_va))
    } else {
        crate::win32::crt::read_path_at(ctx, memory, path_va)
    };
    let converted = convert_guest(ctx, &path, form);
    if std::env::var_os("OTW_TRACE_FILES").is_some() {
        eprintln!("[file] {name} {:?} -> {converted:?}", String::from_utf8_lossy(&path));
    }
    let converted = match converted {
        Ok(converted) => converted,
        Err(code) => {
            ctx.shared.borrow_mut().last_error = code;
            return 0;
        }
    };
    if wide {
        let units: Vec<u16> = converted.encode_utf16().collect();
        if buffer == 0 || units.len() as u32 >= length {
            return units.len() as u32 + 1;
        }
        crate::win32::unicode::write_wide_at(memory, buffer, &units, true);
        units.len() as u32
    } else {
        let bytes = crate::win32::crt::path_out(ctx, memory, converted.as_bytes());
        crate::win32::copy_path_at(memory, buffer, length, &bytes)
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    fn temp(tag: &str) -> crate::win32::crt::TestDir {
        crate::win32::crt::TestDir::new(&format!("fileattr-{tag}"))
    }

    /// A host file's read-only is its write permission (#773): set, it
    /// is read-only to the host too; cleared, it can be written again.
    /// Hidden and system are kept beside it, and a file nothing was set
    /// for is FILE_ATTRIBUTE_ARCHIVE.
    #[test]
    fn host_files_keep_their_attributes() {
        let dir = temp("keep");
        let file = dir.join("ro.txt");
        ::std::fs::write(&file, b"x").unwrap();
        assert_eq!(of_path(&file), Some(ARCHIVE));
        assert!(!read_only(&file));
        set(&file, READONLY).unwrap();
        assert_eq!(of_path(&file), Some(READONLY));
        assert!(read_only(&file));
        assert!(::std::fs::metadata(&file).unwrap().permissions().readonly(), "the host's write permission is off");
        set(&file, NORMAL).unwrap();
        assert_eq!(of_path(&file), Some(NORMAL));
        assert!(!read_only(&file));
        ::std::fs::write(&file, b"y").unwrap();
        // Hidden and system (where the host keeps extended attributes; a
        // host file system without them keeps read-only alone).
        set(&file, READONLY | HIDDEN | SYSTEM).unwrap();
        if side::get(&file).is_some() {
            assert_eq!(of_path(&file), Some(READONLY | HIDDEN | SYSTEM));
            // Moved, it keeps them (MoveFile).
            let moved = dir.join("moved.txt");
            ::std::fs::rename(&file, &moved).unwrap();
            assert_eq!(of_path(&moved), Some(READONLY | HIDDEN | SYSTEM));
            set(&moved, ARCHIVE).unwrap();
            assert_eq!(of_path(&moved), Some(ARCHIVE));
            assert_eq!(side::get(&moved), None, "the default keeps nothing beside it");
        }
        // A folder's read-only is kept beside it: what is in it can still
        // be written.
        let sub = dir.join("sub");
        ::std::fs::create_dir(&sub).unwrap();
        assert_eq!(of_path(&sub), Some(DIRECTORY));
        set(&sub, READONLY).unwrap();
        ::std::fs::write(sub.join("in.txt"), b"z").unwrap();
        assert!(!read_only(&sub));
    }

    #[test]
    fn make_writable_and_copy() {
        let dir = temp("copy");
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        ::std::fs::write(&a, b"a").unwrap();
        ::std::fs::write(&b, b"b").unwrap();
        set(&a, READONLY).unwrap();
        copy(&a, &b);
        assert!(read_only(&b));
        make_writable(&b);
        assert!(!read_only(&b));
        assert_eq!(of_path(&b), Some(NORMAL), "its other attributes as they were");
        assert!(is_read_only(READONLY | ARCHIVE) && !is_read_only(READONLY | DIRECTORY));
    }

    fn listing() -> Vec<(String, Option<String>)> {
        let names = ["Program Files", "Windows", "readme.txt", "Long File Name.txt"];
        let short = otw_fs::filesystem::short_names(&names);
        names.iter().map(|n| n.to_string()).zip(short).collect()
    }

    /// GetShortPathName and GetLongPathName (#772): each component in
    /// the form asked for, the prefix and separators as given, an 8.3
    /// name as given; a component not there is an error.
    #[test]
    fn short_and_long_paths() {
        // (Every folder lists the same names here.)
        let list = |_: &str| -> Option<Vec<(String, Option<String>)>> { Some(listing()) };
        let short = |p: &str| convert_path(p, Form::Short, list);
        let long = |p: &str| convert_path(p, Form::Long, list);
        assert_eq!(short("C:\\Program Files\\Long File Name.txt"), Ok("C:\\PROGRA~1\\LONGFI~1.TXT".into()));
        assert_eq!(short("C:\\program files\\readme.txt"), Ok("C:\\PROGRA~1\\readme.txt".into()));
        assert_eq!(short("C:\\Program Files\\"), Ok("C:\\PROGRA~1\\".into()));
        assert_eq!(short("C:\\"), Ok("C:\\".into()));
        assert_eq!(short("\\\\?\\C:\\Program Files"), Ok("\\\\?\\C:\\PROGRA~1".into()));
        assert_eq!(short("C:/Program Files/readme.txt"), Ok("C:/PROGRA~1/readme.txt".into()));
        assert_eq!(short("C:\\Program Files\\none.txt"), Err(2));
        assert_eq!(short("C:\\None\\readme.txt"), Err(3));
        assert_eq!(long("C:\\PROGRA~1\\LONGFI~1.TXT"), Ok("C:\\Program Files\\Long File Name.txt".into()));
        assert_eq!(long("c:\\windows"), Ok("c:\\Windows".into()), "the drive's spelling; the drive letter as given");
        assert_eq!(long("C:\\PROGRA~1\\.\\README.TXT"), Ok("C:\\Program Files\\.\\readme.txt".into()));
        assert_eq!(long("readme.txt"), Ok("readme.txt".into()), "relative to the current folder");
    }

    /// What a program sees through the API (#772, #773): a read-only file
    /// does not open for writing, is not deleted or replaced, and its
    /// copy and its moved self keep it; GetShortPathName, GetLongPathName
    /// and FindFirstFile's cAlternateFileName give the 8.3 names a path
    /// opens the file by.
    #[test]
    fn programs_see_attributes_and_8_3_names() {
        use crate::win32::{GuestMemory, ImportName};
        let drive = crate::win32::crt::TestDir::drive("fileattr-api");
        ::std::fs::create_dir_all(drive.join("ATTRTEST/Sub Folder")).unwrap();
        for name in ["ro.txt", "plain.txt", "Long File Name.txt"] {
            ::std::fs::write(drive.join("ATTRTEST").join(name), b"data").unwrap();
        }
        let ctx = crate::win32::ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(4);
        let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
            let mut args = Vec::new();
            for (i, text) in strings.iter().enumerate() {
                let at = 0x1000 + 0x400 * i as u32;
                if name.ends_with('W') {
                    m.write_bytes(at, &crate::win32::nt6::testing::wide(text));
                } else {
                    m.write_bytes(at, &[text.as_bytes(), &[0]].concat());
                }
                args.push(at);
            }
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap().value;
            (value, ctx.shared.borrow().last_error)
        };
        let text_at = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| -> String {
            let bytes = m.read_bytes(at, 300).unwrap();
            String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap()]).into_owned()
        };
        let wide_at = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| -> String {
            let units: Vec<u16> = m.read_bytes(at, 600).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        };
        const RO: &str = "C:\\ATTRTEST\\ro.txt";
        const PLAIN: &str = "C:\\ATTRTEST\\plain.txt";
        assert_eq!(api(&mut m, "GetFileAttributesA", &[PLAIN], &[]), (ARCHIVE, 0));
        assert_eq!(api(&mut m, "SetFileAttributesA", &[RO], &[READONLY]), (1, 0));
        assert_eq!(api(&mut m, "GetFileAttributesA", &[RO], &[]), (READONLY, 0));
        assert_eq!(api(&mut m, "GetFileAttributesExW", &[RO], &[0, 0x8000]).0, 1);
        assert_eq!(m.read_u32(0x8000), Some(READONLY));
        assert_eq!(api(&mut m, "CreateFileA", &[RO], &[0x4000_0000, 3, 0, 3, 0x80, 0]), (u32::MAX, 5), "not for writing");
        let (reading, _) = api(&mut m, "CreateFileA", &[RO], &[0x8000_0000, 3, 0, 3, 0x80, 0]);
        assert_ne!(reading, u32::MAX, "for reading");
        api(&mut m, "CloseHandle", &[], &[reading]);
        assert_eq!(api(&mut m, "DeleteFileA", &[RO], &[]), (0, 5));
        assert_eq!(api(&mut m, "MoveFileExA", &[PLAIN, RO], &[1]), (0, 5), "not replaced");
        assert_eq!(api(&mut m, "CopyFileA", &[PLAIN, RO], &[0]), (0, 5), "not copied over");
        assert_eq!(api(&mut m, "CopyFileA", &[RO, "C:\\ATTRTEST\\copy.txt"], &[0]), (1, 0));
        assert_eq!(api(&mut m, "GetFileAttributesA", &["C:\\ATTRTEST\\copy.txt"], &[]).0, READONLY, "a copy keeps it");
        assert_eq!(api(&mut m, "MoveFileA", &["C:\\ATTRTEST\\copy.txt", "C:\\ATTRTEST\\moved.txt"], &[]), (1, 0), "a read-only file moves");
        assert_eq!(api(&mut m, "GetFileAttributesA", &["C:\\ATTRTEST\\moved.txt"], &[]).0, READONLY);
        assert_ne!(api(&mut m, "FindFirstFileA", &[RO], &[0x8000]).0, u32::MAX);
        assert_eq!(m.read_u32(0x8000), Some(READONLY), "FindFirstFile's dwFileAttributes");
        assert_eq!(api(&mut m, "SetFileAttributesA", &[RO], &[NORMAL]), (1, 0));
        assert_eq!(api(&mut m, "GetFileAttributesA", &[RO], &[]).0, NORMAL);
        assert_eq!(api(&mut m, "DeleteFileA", &[RO], &[]), (1, 0), "cleared, it goes");
        // 8.3 names.
        let long = "C:\\ATTRTEST\\Long File Name.txt";
        assert_eq!(api(&mut m, "GetShortPathNameA", &[long], &[0x3000, 260]), (24, 0));
        assert_eq!(text_at(&mut m, 0x3000), "C:\\ATTRTEST\\LONGFI~1.TXT");
        assert_eq!(api(&mut m, "GetShortPathNameA", &[long], &[0x3000, 5]), (25, 0), "too small: what it needs");
        assert_eq!(api(&mut m, "GetShortPathNameW", &["C:\\ATTRTEST\\Sub Folder"], &[0x3000, 260]), (20, 0));
        assert_eq!(wide_at(&mut m, 0x3000), "C:\\ATTRTEST\\SUBFOL~1");
        assert_eq!(api(&mut m, "GetShortPathNameA", &["C:\\ATTRTEST\\None.txt"], &[0x3000, 260]), (0, 2));
        assert_eq!(api(&mut m, "GetLongPathNameA", &["c:\\attrtest\\longfi~1.txt"], &[0x3000, 260]).1, 0);
        assert_eq!(text_at(&mut m, 0x3000), "c:\\ATTRTEST\\Long File Name.txt");
        assert_eq!(api(&mut m, "GetLongPathNameW", &["C:\\ATTRTEST\\SUBFOL~1"], &[0x3000, 260]).1, 0);
        assert_eq!(wide_at(&mut m, 0x3000), "C:\\ATTRTEST\\Sub Folder");
        assert_ne!(api(&mut m, "FindFirstFileA", &["C:\\ATTRTEST\\Long*"], &[0x8000]).0, u32::MAX);
        assert_eq!(text_at(&mut m, 0x8000 + 304), "LONGFI~1.TXT", "cAlternateFileName");
        assert_ne!(api(&mut m, "FindFirstFileA", &["C:\\ATTRTEST\\Sub*"], &[0x8000]).0, u32::MAX);
        assert_eq!(text_at(&mut m, 0x8000 + 304), "SUBFOL~1");
        assert_eq!(m.read_u32(0x8000), Some(DIRECTORY));
        // FindFirstFileW's WIN32_FIND_DATAW from it: cAlternateFileName
        // (at 44 + 520) too.
        let ansi = m.read_bytes(0x8000, 320).unwrap();
        let short: Vec<u16> = ansi[304..318].iter().take_while(|&&b| b != 0).map(|&b| u16::from(b)).collect();
        let wide = crate::win32::unicode::find_data_wide(&ansi[..44], &"Sub Folder".encode_utf16().collect::<Vec<_>>(), &short);
        m.write_bytes(0x9000, &wide);
        assert_eq!(wide_at(&mut m, 0x9000 + 44), "Sub Folder");
        assert_eq!(wide_at(&mut m, 0x9000 + 564), "SUBFOL~1");
        assert_ne!(api(&mut m, "FindFirstFileA", &[PLAIN], &[0x8000]).0, u32::MAX);
        assert_eq!(text_at(&mut m, 0x8000 + 304), "", "an 8.3 name has none other");
        // A pattern finds a file by its 8.3 name too (#775).
        assert_ne!(api(&mut m, "FindFirstFileA", &["C:\\ATTRTEST\\LONGFI~1.*"], &[0x8000]).0, u32::MAX);
        assert_eq!(text_at(&mut m, 0x8000 + 44), "Long File Name.txt");
        assert_eq!(api(&mut m, "FindFirstFileA", &["C:\\ATTRTEST\\*~9*"], &[0x8000]), (u32::MAX, 2));
        let (file, _) = api(&mut m, "CreateFileA", &["C:\\ATTRTEST\\LONGFI~1.TXT"], &[0x8000_0000, 3, 0, 3, 0x80, 0]);
        assert_ne!(file, u32::MAX, "its 8.3 name opens it");
    }

    /// FindFirstFile's patterns match an entry's 8.3 name too (#775), as
    /// on NTFS with 8.3 names: `*.htm` finds `page.html` (PAGE~1.HTM),
    /// `*~1*` every file with an alias, `README~1.*` the long name it
    /// stands for; a name that is 8.3 itself has no other to match.
    #[test]
    fn patterns_match_8_3_names() {
        assert!(pattern_finds(b"*.htm", b"page.html", Some("PAGE~1.HTM")));
        assert!(!pattern_finds(b"*.htm", b"page.html", None));
        assert!(pattern_finds(b"*.TXT", b"Long File Name.txt", Some("LONGFI~1.TXT")));
        assert!(pattern_finds(b"*.doc", b"report.docx", Some("REPORT~1.DOC")), "del *.doc takes .docx files too");
        assert!(!pattern_finds(b"*.xls", b"report.docx", Some("REPORT~1.DOC")));
        let dir = temp("patterns");
        for name in ["page.html", "index.htm", "Readme first.txt", "notes.txt", "Program Files"] {
            ::std::fs::write(dir.join(name), b"x").unwrap();
        }
        let found = |pattern: &str| -> Vec<String> {
            let mut entries: Vec<(Vec<u8>, ())> =
                [".", "..", "page.html", "index.htm", "Readme first.txt", "notes.txt", "Program Files"].iter().map(|n| (n.as_bytes().to_vec(), ())).collect();
            retain_found(&dir, pattern.as_bytes(), &mut entries);
            entries.into_iter().map(|(n, ())| String::from_utf8(n).unwrap()).collect()
        };
        assert_eq!(found("*.htm"), ["page.html", "index.htm"], "page.html by PAGE~1.HTM");
        assert_eq!(found("*~1*"), ["page.html", "Readme first.txt", "Program Files"], "every file with an 8.3 alias");
        assert_eq!(found("README~1.*"), ["Readme first.txt"]);
        assert_eq!(found("progra~1"), ["Program Files"], "an exact 8.3 name");
        assert_eq!(found("notes.txt"), ["notes.txt"]);
        assert_eq!(found("*.*").len(), 7);
        assert_eq!(found("*.doc"), Vec::<String>::new());
    }

    #[test]
    fn prefixes() {
        assert_eq!(split_prefix("C:\\a"), ("C:\\", "a"));
        assert_eq!(split_prefix("C:a"), ("C:", "a"));
        assert_eq!(split_prefix("\\\\?\\C:\\a"), ("\\\\?\\C:\\", "a"));
        assert_eq!(split_prefix("\\\\server\\share\\a"), ("\\\\server\\share\\", "a"));
        assert_eq!(split_prefix("\\a"), ("\\", "a"));
        assert_eq!(split_prefix("a\\b"), ("", "a\\b"));
    }
}

/// ATTRIB.EXE and ATTRIB32.EXE's `attr`, `short`, `pattern` and `times`
/// cases (attrib.c until #1048; #772, #773, #775, #738, #752, #778,
/// #784) line by line, without the programs: the same calls in the same
/// order on a host drive C:, as a 32- and a 64-bit program makes them,
/// saying what the guest says. (Its `msvcrt` and `ucrt` cases, #789, are
/// the tests of ucrt/stat.rs, msvcrt.rs and msvcrt64.rs.)
#[cfg(test)]
mod attrib_guest {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

    /// What the guest writes, a line per check.
    const EXPECTED: &[&str] = &[
        "attr plain 20",
        "attr folder 10",
        "attr set-ro 1",
        "attr ro 1",
        "attr ro-ex 1",
        "attr ro-find 1",
        "attr ro-write 10005",
        "attr ro-read 1",
        "attr ro-delete 10005",
        "attr ro-replace 10005",
        "attr ro-copy-over 10005",
        "attr ro-copy 1",
        "attr copy 1",
        "attr ro-move 1",
        "attr moved 1",
        "attr set-hidden 1",
        "attr hidden 6",
        "attr hidden-find 6",
        "attr set-normal 1",
        "attr normal 80",
        "attr normal-write 1",
        "attr normal-delete 1",
        "attr moved-delete 1",
        "attr set-folder-ro 1",
        "attr folder-ro 11",
        "attr in-ro-folder 1",
        "attr folder-again 10",
        "attr missing 2",
        "short a-length 18",
        "short a C:\\ATTRTEST\\LONGFI~1.TXT",
        "short w-length 1b",
        "short w C:\\ATTRTEST\\SUBFOL~1\\in.txt",
        "short small 19",
        "short plain C:\\ATTRTEST\\plain.txt",
        "short missing 20000",
        "short long-a-length 1e",
        "short long-a C:\\ATTRTEST\\Long File Name.txt",
        "short long-w c:\\ATTRTEST\\Sub Folder\\in.txt",
        "short find-a Long File Name.txt",
        "short find-a-alt LONGFI~1.TXT",
        "short find-w Sub Folder",
        "short find-w-alt SUBFOL~1",
        "short find-plain-alt 0",
        "short open-short 1",
        "short open-short-folder 1",
        "pattern htm index.htm,page.html",
        // (In NTFS's order, not by the names' bytes, #1587.)
        "pattern tilde page.html,Program Files,Readme first.txt",
        "pattern readme Readme first.txt",
        "pattern exact Program Files",
        "pattern none 10002",
        "pattern w page.html",
        "times set 1",
        "times get-created 01cbaa29b79ea680",
        "times get-accessed 01cd571c752a0000",
        "times get-written 01cd4af345131800",
        "times find-written 01cd4af345131800",
        "times ex-written 01cd4af345131800",
        "times keep 1",
        "times kept-get 01cd4af345131800",
        "times kept-closed 01cd4af345131800",
        "times resume 1",
        "times resumed-moved 1",
        "times folder-set 1",
        "times folder-written 01cd4af345131800",
        "times sub-set 1",
        "times sub-get-created 01cbaa29b7b17d07",
        "times sub-get-accessed 01cd571c75c0b43f",
        "times sub-get-written 01cd4af3460073e3",
        "times sub-info-created 01cbaa29b7b17d07",
        "times sub-info-accessed 01cd571c75c0b43f",
        "times sub-info-written 01cd4af3460073e3",
        "times sub-find-written 01cd4af3460073e3",
        "times sub-ex-written 01cd4af3460073e3",
        "times sub-ex-created 01cbaa29b7b17d07",
        "times sub-ex-accessed 01cd571c75c0b43f",
        "times y1965-set 1",
        "times y1965-created 0198990b3a637687",
        "times y1965-written 0198990b3a637687",
        "times y1965-find 0198990b3a637687",
        "times y1965-ex 0198990b3a637687",
        "times y1601-set 1",
        "times y1601-written FIRST",
        "times y1601-find FIRST",
        "times y1601-ex FIRST",
        "times y1979-set 1",
        "times y1979-written 01a8e73b4ca0a000",
        "times y1979-find 01a8e73b4ca0a000",
        "times y1979-ex 01a8e73b4ca0a000",
    ];

    const INVALID: u32 = u32::MAX;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    /// Where a call's results go.
    const OUT: u32 = 0x8_0000;

    // 2011-01-02 03:04:06.12, 2012-07-01 00:00, 2012-06-15 12:34:56 (UTC);
    // the same with parts of a second; 1965-06-15 12:00:00.1234567, the
    // first time a FILETIME names, and 1979-12-31 12:00.
    const CREATED: u64 = 0x01cb_aa29_b79e_a680;
    const ACCESSED: u64 = 0x01cd_571c_752a_0000;
    const WRITTEN: u64 = 0x01cd_4af3_4513_1800;
    const OLD_WRITTEN: u64 = 0x0198_990b_3a63_7687;
    const FIRST: u64 = 1;
    const DEC_1979: u64 = 0x01a8_e73b_4ca0_a000;

    struct Guest {
        ctx: ApiContext,
        m: Sparse,
        x64: bool,
        case: &'static str,
        lines: Vec<String>,
        /// Where the next string argument is written.
        next: u32,
    }

    impl Guest {
        fn call(&mut self, name: &str, args: &[u32]) -> u32 {
            let import = ImportName::ByName(name.into());
            let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
            SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
        }

        fn error(&self) -> u32 {
            self.ctx.shared.borrow().last_error
        }

        fn clear_error(&self) {
            self.ctx.shared.borrow_mut().last_error = 0;
        }

        fn place(&mut self, bytes: &[u8]) -> u32 {
            let at = self.next;
            self.next = 0x1_0000 + (self.next - 0x1_0000 + bytes.len() as u32 + 16) % 0x4_0000;
            self.m.write_bytes(at, bytes).unwrap();
            at
        }

        fn a(&mut self, text: &str) -> u32 {
            self.place(&[text.as_bytes(), &[0]].concat())
        }

        fn w(&mut self, text: &str) -> u32 {
            self.place(&crate::win32::nt6::testing::wide(text))
        }

        fn time(&mut self, value: u64) -> u32 {
            self.place(&value.to_le_bytes())
        }

        fn u64_at(&mut self, at: u32) -> u64 {
            u64::from_le_bytes(self.m.read_bytes(at, 8).unwrap().try_into().unwrap())
        }

        fn text_at(&mut self, at: u32) -> String {
            let bytes = self.m.read_bytes(at, 300).unwrap();
            String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap()]).into_owned()
        }

        fn wide_at(&mut self, at: u32) -> String {
            let units: Vec<u16> = self.m.read_bytes(at, 600).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        }

        fn say_text(&mut self, word: &str, text: &str) {
            self.lines.push(format!("{} {word} {text}", self.case));
        }

        fn say(&mut self, word: &str, value: u32) {
            self.say_text(word, &format!("{value:x}"));
        }

        fn say64(&mut self, word: &str, value: u64) {
            self.say_text(word, &format!("{value:016x}"));
        }

        /// A call's result and, when it failed, its error.
        fn say_result(&mut self, word: &str, done: u32) {
            let value = if done != 0 { 1 } else { 0x10000 | self.error() };
            self.say(word, value);
        }

        fn attributes(&mut self, path: &str) -> u32 {
            let path = self.a(path);
            self.call("GetFileAttributesA", &[path])
        }

        fn set_attributes(&mut self, path: &str, attributes: u32) -> u32 {
            let path = self.a(path);
            self.call("SetFileAttributesA", &[path, attributes])
        }

        fn open(&mut self, path: &str, access: u32, disposition: u32, flags: u32) -> u32 {
            let path = self.a(path);
            self.call("CreateFileA", &[path, access, 3, 0, disposition, flags, 0])
        }

        fn close(&mut self, handle: u32) {
            self.call("CloseHandle", &[handle]);
        }

        fn write(&mut self, file: u32, data: &[u8]) {
            let at = self.place(data);
            self.call("WriteFile", &[file, at, data.len() as u32, OUT + 0x800, 0]);
        }

        fn make_file(&mut self, path: &str) {
            let path = self.a(path);
            let file = self.call("CreateFileA", &[path, GENERIC_WRITE, 0, 0, 2, 0x80, 0]);
            assert_ne!(file, INVALID, "error {}", self.error());
            self.write(file, b"data");
            self.close(file);
        }

        /// Whether a file opens (1), else the error.
        fn say_made(&mut self, word: &str, path: &str, access: u32, disposition: u32) {
            self.clear_error();
            let file = self.open(path, access, disposition, 0x80);
            if file == INVALID {
                let error = self.error();
                self.say(word, 0x10000 | error);
            } else {
                self.close(file);
                self.say(word, 1);
            }
        }

        /// FindFirstFileA of `pattern` into OUT: whether it found one.
        fn find(&mut self, pattern: &str) -> bool {
            let pattern = self.a(pattern);
            let search = self.call("FindFirstFileA", &[pattern, OUT]);
            if search != INVALID {
                self.call("FindClose", &[search]);
            }
            search != INVALID
        }

        fn delete(&mut self, path: &str) -> u32 {
            let path = self.a(path);
            self.call("DeleteFileA", &[path])
        }

        fn case_attr(&mut self) {
            self.case = "attr";
            const RO: &str = "C:\\ATTRTEST\\ro.txt";
            const PLAIN: &str = "C:\\ATTRTEST\\plain.txt";
            const SUB: &str = "C:\\ATTRTEST\\Sub Folder";
            let value = self.attributes(PLAIN);
            self.say("plain", value);
            let value = self.attributes(SUB);
            self.say("folder", value);
            let done = self.set_attributes(RO, 1);
            self.say_result("set-ro", done);
            let value = self.attributes(RO);
            self.say("ro", value);
            let wide = self.w(RO);
            self.m.write_u32(OUT, 0).unwrap();
            self.call("GetFileAttributesExW", &[wide, 0, OUT]);
            let value = self.m.read_u32(OUT).unwrap();
            self.say("ro-ex", value);
            let value = if self.find(RO) { self.m.read_u32(OUT).unwrap() } else { u32::MAX };
            self.say("ro-find", value);
            self.say_made("ro-write", RO, GENERIC_WRITE, 3);
            self.say_made("ro-read", RO, GENERIC_READ, 3);
            self.clear_error();
            let done = self.delete(RO);
            self.say_result("ro-delete", done);
            let (from, to) = (self.a(PLAIN), self.a(RO));
            let done = self.call("MoveFileExA", &[from, to, 1]);
            self.say_result("ro-replace", done);
            let (from, to) = (self.a(PLAIN), self.a(RO));
            let done = self.call("CopyFileA", &[from, to, 0]);
            self.say_result("ro-copy-over", done);
            let (from, to) = (self.a(RO), self.a("C:\\ATTRTEST\\copy.txt"));
            let done = self.call("CopyFileA", &[from, to, 0]);
            self.say_result("ro-copy", done);
            let value = self.attributes("C:\\ATTRTEST\\copy.txt");
            self.say("copy", value);
            let (from, to) = (self.a("C:\\ATTRTEST\\copy.txt"), self.a("C:\\ATTRTEST\\moved.txt"));
            let done = self.call("MoveFileA", &[from, to]);
            self.say_result("ro-move", done);
            let value = self.attributes("C:\\ATTRTEST\\moved.txt");
            self.say("moved", value);
            let done = self.set_attributes(PLAIN, 2 | 4);
            self.say_result("set-hidden", done);
            let value = self.attributes(PLAIN);
            self.say("hidden", value);
            let value = if self.find("C:\\ATTRTEST\\pl*") { self.m.read_u32(OUT).unwrap() } else { u32::MAX };
            self.say("hidden-find", value);
            let done = self.set_attributes(RO, 0x80);
            self.say_result("set-normal", done);
            let value = self.attributes(RO);
            self.say("normal", value);
            self.say_made("normal-write", RO, GENERIC_WRITE, 3);
            let done = self.delete(RO);
            self.say_result("normal-delete", done);
            self.set_attributes("C:\\ATTRTEST\\moved.txt", 0);
            let done = self.delete("C:\\ATTRTEST\\moved.txt");
            self.say_result("moved-delete", done);
            let done = self.set_attributes(SUB, 1);
            self.say_result("set-folder-ro", done);
            let value = self.attributes(SUB);
            self.say("folder-ro", value);
            self.say_made("in-ro-folder", "C:\\ATTRTEST\\Sub Folder\\in.txt", GENERIC_WRITE, 2);
            self.set_attributes(SUB, 0x10);
            let value = self.attributes(SUB);
            self.say("folder-again", value);
            self.set_attributes(PLAIN, 0x20);
            let value = if self.attributes("C:\\ATTRTEST\\none.txt") == u32::MAX { self.error() } else { 0 };
            self.say("missing", value);
        }

        fn case_short(&mut self) {
            self.case = "short";
            const LONG: &str = "C:\\ATTRTEST\\Long File Name.txt";
            let path = self.a(LONG);
            let n = self.call("GetShortPathNameA", &[path, OUT, 300]);
            self.say("a-length", n);
            let text = self.text_at(OUT);
            self.say_text("a", &text);
            let path = self.w("C:\\ATTRTEST\\Sub Folder\\in.txt");
            let n = self.call("GetShortPathNameW", &[path, OUT, 300]);
            self.say("w-length", n);
            let text = self.wide_at(OUT);
            self.say_text("w", &text);
            let path = self.a(LONG);
            let n = self.call("GetShortPathNameA", &[path, OUT, 5]);
            self.say("small", n);
            let path = self.a("C:\\ATTRTEST\\plain.txt");
            self.call("GetShortPathNameA", &[path, OUT, 300]);
            let text = self.text_at(OUT);
            self.say_text("plain", &text);
            self.clear_error();
            let path = self.a("C:\\ATTRTEST\\No Such File.txt");
            let n = self.call("GetShortPathNameA", &[path, OUT, 300]);
            let error = self.error();
            self.say("missing", n | error << 16);
            let path = self.a("C:\\ATTRTEST\\LONGFI~1.TXT");
            let n = self.call("GetLongPathNameA", &[path, OUT, 300]);
            self.say("long-a-length", n);
            let text = self.text_at(OUT);
            self.say_text("long-a", &text);
            let path = self.w("c:\\attrtest\\subfol~1\\IN.TXT");
            self.call("GetLongPathNameW", &[path, OUT, 300]);
            let text = self.wide_at(OUT);
            self.say_text("long-w", &text);
            let found = self.find("C:\\ATTRTEST\\Long*");
            let (name, alternate) = if found { (self.text_at(OUT + 44), self.text_at(OUT + 304)) } else { ("-".into(), "-".into()) };
            self.say_text("find-a", &name);
            self.say_text("find-a-alt", &alternate);
            let pattern = self.w("C:\\ATTRTEST\\Sub*");
            let search = self.call("FindFirstFileW", &[pattern, OUT]);
            let (name, alternate) = if search != INVALID { (self.wide_at(OUT + 44), self.wide_at(OUT + 564)) } else { ("-".into(), "-".into()) };
            self.say_text("find-w", &name);
            self.say_text("find-w-alt", &alternate);
            if search != INVALID {
                self.call("FindClose", &[search]);
            }
            let value = if self.find("C:\\ATTRTEST\\plain.txt") { u32::from(self.m.read_bytes(OUT + 304, 1).unwrap()[0]) } else { 0xFFFF };
            self.say("find-plain-alt", value);
            self.say_made("open-short", "C:\\ATTRTEST\\LONGFI~1.TXT", GENERIC_READ, 3);
            self.say_made("open-short-folder", "C:\\ATTRTEST\\SUBFOL~1\\in.txt", GENERIC_READ, 3);
        }

        /// The names a search finds, in its order, comma-separated; or
        /// the error.
        fn say_found(&mut self, word: &str, pattern: &str) {
            self.clear_error();
            let pattern = self.a(pattern);
            let search = self.call("FindFirstFileA", &[pattern, OUT]);
            if search == INVALID {
                let error = self.error();
                return self.say(word, 0x10000 | error);
            }
            let mut names = Vec::new();
            loop {
                names.push(self.text_at(OUT + 44));
                if self.call("FindNextFileA", &[search, OUT]) == 0 {
                    break;
                }
            }
            self.call("FindClose", &[search]);
            self.say_text(word, &names.join(","));
        }

        fn case_pattern(&mut self) {
            self.case = "pattern";
            for folder in ["C:\\ATTRTEST\\PATTERNS", "C:\\ATTRTEST\\PATTERNS\\Program Files"] {
                let folder = self.a(folder);
                self.call("CreateDirectoryA", &[folder, 0]);
            }
            for name in ["page.html", "index.htm", "Readme first.txt", "notes.txt"] {
                self.make_file(&format!("C:\\ATTRTEST\\PATTERNS\\{name}"));
            }
            self.say_found("htm", "C:\\ATTRTEST\\PATTERNS\\*.htm");
            self.say_found("tilde", "C:\\ATTRTEST\\PATTERNS\\*~1*");
            self.say_found("readme", "C:\\ATTRTEST\\PATTERNS\\README~1.*");
            self.say_found("exact", "C:\\ATTRTEST\\PATTERNS\\progra~1");
            self.say_found("none", "C:\\ATTRTEST\\PATTERNS\\*.doc");
            let pattern = self.w("C:\\ATTRTEST\\PATTERNS\\PAGE~1.HTM");
            let search = self.call("FindFirstFileW", &[pattern, OUT]);
            let name = if search != INVALID { self.wide_at(OUT + 44) } else { "-".into() };
            self.say_text("w", &name);
            if search != INVALID {
                self.call("FindClose", &[search]);
            }
        }

        /// The file's times as GetFileTime gives them.
        fn file_times(&mut self, file: u32) -> [u64; 3] {
            self.m.write_bytes(OUT, &[0; 24]).unwrap();
            self.call("GetFileTime", &[file, OUT, OUT + 8, OUT + 16]);
            [self.u64_at(OUT), self.u64_at(OUT + 8), self.u64_at(OUT + 16)]
        }

        /// A file's write time as FindFirstFileA gives it.
        fn found_written(&mut self, path: &str) -> Option<u64> {
            self.find(path).then(|| self.u64_at(OUT + 20))
        }

        /// A file's WIN32_FILE_ATTRIBUTE_DATA at OUT.
        fn attribute_data(&mut self, path: &str) {
            let wide = self.w(path);
            self.m.write_bytes(OUT, &[0; 40]).unwrap();
            self.call("GetFileAttributesExW", &[wide, 0, OUT]);
        }

        fn say_listed(&mut self, word_find: &str, word_ex: Option<&str>, path: &str) {
            let written = self.found_written(path).unwrap_or(0);
            self.say64(word_find, written);
            if let Some(word) = word_ex {
                self.attribute_data(path);
                let written = self.u64_at(OUT + 20);
                self.say64(word, written);
            }
        }

        /// A time set on an open file, read back through GetFileTime, and
        /// through FindFirstFile and GetFileAttributesExW once closed: its
        /// write time, or "kept" for the one it had (a time refused).
        fn say_old(&mut self, word: &str, created: u64, written: u64) {
            const PATH: &str = "C:\\ATTRTEST\\old.txt";
            self.make_file(PATH);
            let file = self.open(PATH, GENERIC_READ | GENERIC_WRITE, 3, 0x80);
            let before = self.file_times(file);
            let (created_at, written_at) = (if created != 0 { self.time(created) } else { 0 }, self.time(written));
            let done = self.call("SetFileTime", &[file, created_at, 0, written_at]);
            self.say_result(&format!("{word}-set"), done);
            let got = self.file_times(file);
            let say_time = |guest: &mut Self, word: String, time: u64, before: u64| {
                if time == before {
                    guest.say_text(&word, "kept");
                } else {
                    guest.say64(&word, time);
                }
            };
            if created != 0 {
                say_time(self, format!("{word}-created"), got[0], before[0]);
            }
            say_time(self, format!("{word}-written"), got[2], before[2]);
            self.close(file);
            let found = self.found_written(PATH).unwrap_or(0);
            say_time(self, format!("{word}-find"), found, before[2]);
            self.attribute_data(PATH);
            let listed = self.u64_at(OUT + 20);
            say_time(self, format!("{word}-ex"), listed, before[2]);
            self.delete(PATH);
        }

        fn case_times(&mut self) {
            self.case = "times";
            const PATH: &str = "C:\\ATTRTEST\\times.txt";
            self.make_file(PATH);
            let file = self.open(PATH, GENERIC_READ | GENERIC_WRITE, 3, 0x80);
            let (created, accessed, written) = (self.time(CREATED), self.time(ACCESSED), self.time(WRITTEN));
            let done = self.call("SetFileTime", &[file, created, accessed, written]);
            self.say_result("set", done);
            let got = self.file_times(file);
            self.say64("get-created", got[0]);
            self.say64("get-accessed", got[1]);
            self.say64("get-written", got[2]);
            self.close(file);
            self.say_listed("find-written", Some("ex-written"), PATH);
            // -1: this handle's writes leave the write time.
            let file = self.open(PATH, GENERIC_WRITE, 3, 0x80);
            let keep = self.time(u64::MAX);
            let done = self.call("SetFileTime", &[file, 0, 0, keep]);
            self.say_result("keep", done);
            self.write(file, b"more data");
            let got = self.file_times(file);
            self.say64("kept-get", got[2]);
            self.close(file);
            self.say_listed("kept-closed", None, PATH);
            // -2 after it: they change it again.
            let file = self.open(PATH, GENERIC_WRITE, 3, 0x80);
            let (keep, resume) = (self.time(u64::MAX), self.time(u64::MAX - 1));
            self.call("SetFileTime", &[file, 0, 0, keep]);
            let done = self.call("SetFileTime", &[file, 0, 0, resume]);
            self.say_result("resume", done);
            self.write(file, b"and more");
            self.close(file);
            let moved = self.found_written(PATH).is_some_and(|written| written > WRITTEN);
            self.say("resumed-moved", u32::from(moved));
            // A folder's times.
            const FOLDER: &str = "C:\\ATTRTEST\\PATTERNS";
            let file = self.open(FOLDER, GENERIC_WRITE, 3, 0x0200_0000);
            let written = self.time(WRITTEN);
            let done = self.call("SetFileTime", &[file, 0, 0, written]);
            self.say_result("folder-set", done);
            self.close(file);
            self.say_listed("folder-written", None, FOLDER);
            // Parts of a second (#778), through every call that reads them.
            const SUBSEC: &str = "C:\\ATTRTEST\\subsec.txt";
            self.make_file(SUBSEC);
            let file = self.open(SUBSEC, GENERIC_READ | GENERIC_WRITE, 3, 0x80);
            let (created, accessed, written) = (self.time(CREATED + 1_234_567), self.time(ACCESSED + 9_876_543), self.time(WRITTEN + 15_555_555));
            let done = self.call("SetFileTime", &[file, created, accessed, written]);
            self.say_result("sub-set", done);
            let got = self.file_times(file);
            self.say64("sub-get-created", got[0]);
            self.say64("sub-get-accessed", got[1]);
            self.say64("sub-get-written", got[2]);
            self.close(file);
            let file = self.open(SUBSEC, GENERIC_READ, 3, 0x80);
            self.m.write_bytes(OUT, &[0; 60]).unwrap();
            self.call("GetFileInformationByHandle", &[file, OUT]);
            for (word, at) in [("sub-info-created", 4), ("sub-info-accessed", 12), ("sub-info-written", 20)] {
                let time = self.u64_at(OUT + at);
                self.say64(word, time);
            }
            self.close(file);
            self.say_listed("sub-find-written", Some("sub-ex-written"), SUBSEC);
            self.attribute_data(SUBSEC);
            let (created, accessed) = (self.u64_at(OUT + 4), self.u64_at(OUT + 12));
            self.say64("sub-ex-created", created);
            self.say64("sub-ex-accessed", accessed);
            // Before 1970 and in 1601 (#784); 1979-12-31 (FAT's edge).
            self.say_old("y1965", OLD_WRITTEN, OLD_WRITTEN);
            self.say_old("y1601", 0, FIRST);
            self.say_old("y1979", 0, DEC_1979);
        }
    }

    /// What the host's file system makes of 1601-01-01 00:00:00.0000001 as
    /// a file's write time, as a FILETIME (ext4 keeps nothing before 1901
    /// and sets its first second; tmpfs keeps it); None if it refuses it.
    fn host_first_time(folder: &::std::path::Path) -> Option<u64> {
        const EPOCH: u64 = 116_444_736_000_000_000;
        let probe = folder.join("first-time.probe");
        ::std::fs::write(&probe, b"x").unwrap();
        let file = ::std::fs::OpenOptions::new().write(true).open(&probe).unwrap();
        let first = ::std::time::UNIX_EPOCH.checked_sub(::std::time::Duration::new((EPOCH - 1) / 10_000_000, ((EPOCH - 1) % 10_000_000) as u32 * 100))?;
        let set = file.set_times(::std::fs::FileTimes::new().set_modified(first));
        let got = ::std::fs::metadata(&probe).unwrap().modified().unwrap();
        let _ = ::std::fs::remove_file(&probe);
        set.ok()?;
        Some(match got.duration_since(::std::time::UNIX_EPOCH) {
            Ok(after) => EPOCH + (after.as_nanos() / 100) as u64,
            Err(before) => EPOCH - before.duration().as_nanos().div_ceil(100) as u64,
        })
    }

    #[test]
    fn attrib_guest_lines_attributes_8_3_names_patterns_and_times() {
        for x64 in [false, true] {
            let drive = crate::win32::crt::TestDir::drive(&format!("attrib-guest-{}", if x64 { 64 } else { 32 }));
            let first = host_first_time(&drive);
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            let mut guest = Guest { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, case: "", lines: Vec::new(), next: 0x1_0000 };
            // The guest's `start`.
            for folder in ["C:\\ATTRTEST", "C:\\ATTRTEST\\Sub Folder"] {
                let folder = guest.a(folder);
                assert_eq!(guest.call("CreateDirectoryA", &[folder, 0]), 1);
            }
            for name in ["plain.txt", "ro.txt", "Long File Name.txt"] {
                guest.make_file(&format!("C:\\ATTRTEST\\{name}"));
            }
            guest.case_attr();
            guest.case_short();
            guest.case_pattern();
            guest.case_times();
            // (Linux keeps a birth time no call sets: macOS and Windows set it.)
            let settable = |l: &&str| cfg!(target_os = "macos") || !(l.starts_with("times ") && l.contains("-created "));
            // (1601 as the host keeps it; not looked at if it keeps none.)
            let in_1601 = |l: &&str| first.is_some() || !l.starts_with("times y1601-");
            let first = format!("{:016x}", first.unwrap_or(0));
            let expected: Vec<String> = EXPECTED.iter().copied().filter(settable).filter(in_1601).map(|l| l.replace("FIRST", &first)).collect();
            let lines: Vec<&str> = guest.lines.iter().map(String::as_str).filter(settable).filter(in_1601).collect();
            for (got, expected) in lines.iter().zip(&expected) {
                assert_eq!(got, expected, "x64 {x64}");
            }
            assert_eq!(lines.len(), expected.len(), "x64 {x64}");
            // (Read-only files go with their folder.)
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            drop(drive);
        }
    }
}
