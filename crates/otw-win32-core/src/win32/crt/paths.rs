//! Guest paths: their text (code page or UTF-8), their host paths through the caller's token, the 32-bit redirector, full path names and the change notes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── A path's text ────────────────────────────────────────────────────────
//
// Inside OTW a guest path is UTF-8 (`translate` reads it so). A program's
// A function takes and gives its paths in the ANSI code page, as on
// Windows: "café" is 0x63 0x61 0x66 0xE9, and a name with a character the
// code page lacks reaches it with '?' there. Its W function takes and
// gives any Unicode name, and reaches the A function's code (OTW's W
// functions call their A ones) with the path in UTF-8. Which form an A
// function has is the call's: the program's own call (`SystemCalls::call`)
// is in the code page, a call of OTW's own code (`dispatch_with_memory`:
// a W function's, the shell's) in UTF-8 (#706).

/// Which form the paths of a thread's current call are in, while it lasts
/// (the form before it comes back when it is dropped).
pub struct PathText<'a> {
    ctx: &'a ApiContext,
    thread: u32,
    was_utf8: bool,
    utf8: bool,
}

impl<'a> PathText<'a> {
    /// OTW's own call: paths in UTF-8.
    pub fn utf8(ctx: &'a ApiContext, thread: u32) -> Self {
        Self::set(ctx, thread, true)
    }

    /// The program's call: paths in the code page.
    pub fn code_page(ctx: &'a ApiContext, thread: u32) -> Self {
        Self::set(ctx, thread, false)
    }

    pub(super) fn set(ctx: &'a ApiContext, thread: u32, utf8: bool) -> Self {
        let was_utf8 = mark_utf8(ctx, thread, utf8);
        Self { ctx, thread, was_utf8, utf8 }
    }
}

impl Drop for PathText<'_> {
    fn drop(&mut self) {
        if self.was_utf8 != self.utf8 {
            mark_utf8(self.ctx, self.thread, self.was_utf8);
        }
    }
}

/// Mark `thread`'s paths UTF-8 or not; whether they were.
fn mark_utf8(ctx: &ApiContext, thread: u32, utf8: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let list = &mut shared.utf8_paths;
    let at = list.iter().position(|&t| t == thread);
    match (at, utf8) {
        (Some(_), true) | (None, false) => {}
        (None, true) => list.push(thread),
        (Some(at), false) => {
            list.swap_remove(at);
        }
    }
    at.is_some()
}

/// Whether the current call of the thread `memory` runs takes its paths
/// in UTF-8 (OTW's own call) rather than in the code page.
pub fn paths_utf8(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    ctx.shared.borrow().utf8_paths.contains(&thread)
}

/// The file a name of its default stream (`name::$DATA`, any case) is of:
/// GetFileAttributes(Ex) of it answers the file's (a folder's is
/// ERROR_ACCESS_DENIED), as measured on Windows (#2036, `vol1990.c
/// attrs2014`, run 51681772610). None: not such a name.
pub fn default_stream(path: &[u8]) -> Option<&[u8]> {
    const STREAM: &[u8] = b"::$DATA";
    let at = path.len().checked_sub(STREAM.len())?;
    // (A name before it, past a drive's colon: `C::$DATA` is no stream of a file.)
    (at > 2 && path[at..].eq_ignore_ascii_case(STREAM) && !matches!(path[at - 1], b'\\' | b'/')).then(|| &path[..at])
}

/// A path an A function was given, as OTW's paths are (UTF-8): from the
/// code page for the program's call.
pub fn path_in(ctx: &ApiContext, memory: &dyn GuestMemory, bytes: Vec<u8>) -> Vec<u8> {
    if bytes.is_ascii() || paths_utf8(ctx, memory) {
        bytes
    } else if oem_file_apis(ctx) {
        let units = crate::win32::unicode::cp_to_wide(crate::win32::unicode::OEMCP, &bytes);
        String::from_utf16_lossy(&units).into_bytes()
    } else {
        ansi_path(&bytes)
    }
}

/// Whether the process's A file functions take their paths in the OEM
/// code page (SetFileApisToOEM, #1852): 437 rather than 1252, the
/// program's A calls' only. What they give back stays in the ANSI code
/// page (`api1852.c`, Server 2025: CreateFileA's 0x81 is ü, FindFirstFileA
/// and GetFullPathNameA give é as 0xE9).
fn oem_file_apis(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().file_apis_oem
}

/// Code-page bytes as a UTF-8 path.
pub fn ansi_path(bytes: &[u8]) -> Vec<u8> {
    crate::win32::unicode::ansi_to_string(bytes).into_bytes()
}

/// The NUL-terminated path an A function was given at `va` ([`path_in`]).
pub fn read_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> Vec<u8> {
    let bytes = read_cstr(memory, va);
    path_in(ctx, memory, bytes)
}

/// [`read_path`] at a whole address: a 64-bit program's text may be
/// above 4 GiB (#2007).
pub fn read_path_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    let bytes = crate::win32::read_cstr_at(memory, va);
    path_in(ctx, memory, bytes)
}

/// A path (UTF-8) as an A function gives it: in the code page for the
/// program's call, a best fit or '?' for what it lacks, as Windows gives
/// it (#707).
pub fn path_out(ctx: &ApiContext, memory: &dyn GuestMemory, path: &[u8]) -> Vec<u8> {
    if path.is_ascii() || paths_utf8(ctx, memory) {
        path.to_vec()
    } else {
        crate::win32::unicode::string_to_cp(&String::from_utf8_lossy(path))
    }
}

/// Text an A function was given (an environment variable's name or
/// value, #783) as a string: from the code page for the program's call
/// (0xE9 is é in Windows-1252), UTF-8 for OTW's own ([`path_in`]'s rule).
pub fn text_in(ctx: &ApiContext, memory: &dyn GuestMemory, bytes: &[u8]) -> String {
    if paths_utf8(ctx, memory) {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        String::from_utf16_lossy(&crate::win32::unicode::cp_to_wide(crate::win32::unicode::ACP, bytes))
    }
}

/// A path a W function was given (UTF-16) as OTW's paths are (UTF-8).
pub fn wide_path(units: &[u16]) -> Vec<u8> {
    String::from_utf16_lossy(units).into_bytes()
}

/// A path (UTF-8) as a W function gives it.
pub fn path_wide(path: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(path).encode_utf16().collect()
}

/// Translate a guest path to a host path. Existing components are matched
/// case-insensitively; missing ones are kept as given.
///
/// Always the drive's own file, never one OTW only shows there (a font
/// of OTW's set in the fonts folder: [`shown_path`]): what comes back
/// may be written, renamed or deleted, and callers do (a move put off
/// until restart, a sandbox's broker deleting for its child, attributes
/// set through a handle: #892).
pub fn host_path(guest: &[u8]) -> Option<PathBuf> {
    translate_for(guest, true).map(|(host, _)| host)
}

/// [`host_path`] for a caller that writes the file itself (`std::fs::write`
/// and the like) and not through an open ([`open_host_with`], which
/// refuses a file a drive only shows): on a drive that shows a host
/// folder, a file that is still a link to the host's becomes the drive's
/// own copy first, as [`resolve`] makes it for a write (#933).
/// `a_host_path_is_written_only_by_the_writers_listed` holds who writes
/// what [`host_path`] gave.
pub fn host_path_to_write(guest: &[u8]) -> Option<PathBuf> {
    let host = host_path(guest)?;
    #[cfg(all(feature = "std", unix))]
    if any_shown_drive() {
        own_on_shown_drive(&host, true);
    }
    Some(host)
}

/// The host file a guest path shows, to read and never to change: the
/// drive's own file, or where it has none a file OTW shows in its place
/// (a font of OTW's set in C:\WINDOWS\Fonts, on a host a file of
/// `fonts/` beside the sources).
pub fn shown_path(guest: &[u8]) -> Option<PathBuf> {
    translate(guest).map(|(host, _)| host)
}

/// Whether `host` is a file OTW shows on the drive without the drive
/// holding it: one in a folder OTW's fonts are read from that is not on
/// a drive. No guest call may change such a file (on a host it is the
/// checkout's `fonts/`, or the host's own fonts with OTW_FONT_DIRS).
/// Never on bare metal, where OTW's fonts are drive C:'s own files.
pub fn shown_only(host: &std::path::Path) -> bool {
    (crate::win32::fonts::is_in_font_dirs(host) && !(b'C'..=b'Z').filter_map(root_of).any(|root| host.starts_with(root))) || in_shown_folder(host)
}

/// Whether the guest path `guest` (absolute) shows such a file
/// ([`shown_only`]): a font of OTW's set the drive has no file of its
/// own for.
pub fn shows_only(guest: &[u8]) -> bool {
    let guest = &*dos_defined::through(guest);
    // (Asked on every open: nothing is looked up for a path elsewhere.)
    if in_fonts_folder(guest) {
        return translate(guest).is_some_and(|(host, _)| shown_only(&host));
    }
    // A file of the host folder a drive shows, until the drive has its
    // own copy (#894).
    let guest = guest.strip_prefix(b"\\\\?\\").unwrap_or(guest);
    guest.len() >= 2 && guest[1] == b':' && drive_shows(guest[0]).is_some() && translate(guest).is_some_and(|(host, _)| host.exists() && in_shown_folder(&host))
}

/// Whether a guest path is a file's in C:\WINDOWS\Fonts.
fn in_fonts_folder(guest: &[u8]) -> bool {
    const FOLDER: &[u8] = b"C:\\WINDOWS\\FONTS\\";
    let guest = guest.strip_prefix(b"\\\\?\\").unwrap_or(guest);
    guest.len() > FOLDER.len() && guest[..FOLDER.len()].iter().zip(FOLDER).all(|(&a, &b)| a.to_ascii_uppercase() == b || (a == b'/' && b == b'\\'))
}

/// The rights of a file handle that change the file beside its data
/// (which `kernel32::file_access` reads): FILE_WRITE_EA,
/// FILE_WRITE_ATTRIBUTES (SetFileTime, SetFileInformationByHandle),
/// DELETE, WRITE_DAC, WRITE_OWNER.
pub const CHANGING_RIGHTS: u32 = 0x10 | 0x100 | 0x1_0000 | 0x4_0000 | 0x8_0000;

/// The name in a folder of `names` whose 8.3 name is `alias`
/// (`otw_fs::filesystem::short_names`: what the file dialogs give an
/// old-style program for a name with a space, #748).
pub fn short_alias_of(names: &[String], alias: &str) -> Option<String> {
    if !alias.contains('~') {
        return None;
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let short = otw_fs::filesystem::short_names(&refs);
    short.iter().position(|s| s.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(alias))).map(|i| names[i].clone())
}

/// `components` below `root`, each spelled as its directory stores it
/// when it is there (any case names an entry, and its 8.3 name), else as
/// given.
#[cfg(feature = "std")]
pub(super) fn stored_names(root: &std::path::Path, components: &[&str]) -> Vec<String> {
    let mut path = root.to_path_buf();
    let mut names = Vec::new();
    for component in components {
        let listed = || std::fs::read_dir(&path).ok().into_iter().flatten().filter_map(Result::ok).map(|entry| entry.file_name().to_string_lossy().into_owned());
        let matched = listed().find(|name| otw_fs::filesystem::same_name(name, component)).or_else(|| {
            // (Listed again only for a name that may be an 8.3 one.)
            component.contains('~').then(|| short_alias_of(&listed().collect::<Vec<_>>(), component)).flatten()
        });
        let name = matched.unwrap_or_else(|| component.to_string());
        path.push(&name);
        names.push(name);
    }
    names
}

/// `components` below `root`, each spelled as its directory stores it
/// when it is there, else as given. The drive matches names in any case
/// and by 8.3 alias in one walk down the path: translating a path listed
/// every folder on it, a component at a time (each a walk from the root),
/// on every file call, and one of the folders was IndexedDB's, with a file
/// per record (Firefox's first run, #93).
#[cfg(not(feature = "std"))]
pub(super) fn stored_names(root: &std::path::Path, components: &[&str]) -> Vec<String> {
    std::fs::spelled(root, components)
}

/// A guest path's host file and the path spelled as the drive stores it
/// (`C:\Program Files\x` for `c:\progra~1\X`): what access is decided on.
pub(super) fn translate(guest: &[u8]) -> Option<(PathBuf, String)> {
    translate_for(guest, false)
}

/// [`translate`]; `changing`: for a call that writes the file or deletes
/// it, which is the drive's own file, never one of OTW's set of fonts.
/// On a host that set is `fonts/` beside the sources, shown in the fonts
/// folder: an installer that put its own Carlito-Regular.ttf in
/// C:\WINDOWS\Fonts (LibreOffice's, an older one whose full name is
/// "Carlito", not "Carlito Regular") wrote over the committed file, and
/// whatever read the set afterwards got the installer's fonts (#891).
/// A file the program put there is the one it reads back.
fn translate_for(guest: &[u8], changing: bool) -> Option<(PathBuf, String)> {
    // (On a drive a program defined as a folder: the folder's, #2260.)
    let guest = dos_defined::through(guest);
    let text = String::from_utf8_lossy(&guest).replace('/', "\\");
    // Win32 file namespace paths (\\?\C:\...) are the plain paths.
    let text = text.strip_prefix("\\\\?\\").map(str::to_string).unwrap_or(text);
    // (And `\\.\C:\...`, a file below a volume's device name, #2014.)
    let text = String::from_utf8_lossy(without_device_prefix(text.as_bytes())).into_owned();
    // The fonts folder shows the host's fonts (see `win32::fonts`).
    let upper = text.to_ascii_uppercase();
    if let Some(name) = upper.strip_prefix("C:\\WINDOWS\\FONTS\\") {
        if !changing && !name.contains('\\') && std::env::var_os("OTW_NO_HOST_FONTS").is_none() {
            if let Some(path) = crate::win32::fonts::db().host_path(name) {
                let own = on_drive(&text).is_some_and(|(own, _)| own != path && own.exists());
                if !own {
                    return Some((path, format!("C:\\WINDOWS\\FONTS\\{name}")));
                }
            }
        }
    }
    // (The folder is there for what is in it, #2146: `fonts_folder`.)
    if upper.starts_with("C:\\WINDOWS\\FONTS") {
        if let Some(root) = root_of(b'C') {
            make_fonts_folder(&root, upper.as_bytes());
        }
    }
    // (And System32 where drive C: has OTW's SYSTEM or SysWOW64, #2548.)
    if upper == "C:\\WINDOWS\\SYSTEM32" || upper.starts_with("C:\\WINDOWS\\SYSTEM32\\") {
        if let Some(root) = root_of(b'C') {
            make_system32_folder(&root);
        }
    }
    let found = on_drive(&text);
    // On a drive that only shows a host folder, what a caller may change
    // is in folders of the drive's own (#894): never a file reached
    // through a link to one of the host's folders, which deleting or
    // making a file would change.
    #[cfg(all(feature = "std", unix))]
    if changing && any_shown_drive() {
        if let Some((host, _)) = &found {
            own_on_shown_drive(host, false);
        }
    }
    found
}

/// The host file of a path on one of the drives, and the path as the
/// drive spells it.
pub(super) fn on_drive(text: &str) -> Option<(PathBuf, String)> {
    let mut rest = text;
    let mut drive = b'C';
    if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
        drive = rest.as_bytes()[0];
        rest = &rest[2..];
    }
    let root = root_of(drive)?;
    let _ = std::fs::create_dir_all(&root);
    // `..` goes up (not above the drive's root), then the names are
    // looked up as the drive spells them.
    let mut parts: Vec<&str> = Vec::new();
    for component in rest.split('\\').filter(|c| !c.is_empty() && *c != ".") {
        if component == ".." {
            parts.pop();
        } else {
            parts.push(component);
        }
    }
    let stored = stored_names(&root, &parts);
    let mut path = root.clone();
    for name in &stored {
        path.push(name);
    }
    let guest = format!("{}:\\{}", drive.to_ascii_uppercase() as char, stored.join("\\"));
    Some((path, guest))
}

/// The host file behind a guest path for `op`, as the process's token
/// allows (`security::access`): `Err(5)` (ERROR_ACCESS_DENIED) when it may
/// not, `Err(3)` off the drives. Every file API comes through here (or
/// [`host_path_in`] for reading), so a program cannot get around it.
/// Redirected to the user's virtual store (an old program writing to
/// `C:\WINDOWS`), the store's file comes back, its folder made — and for
/// a write to a file only the original has, a copy of the original first,
/// so the program changes its own copy of what was there.
pub fn resolve(ctx: &ApiContext, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    remember_drive_root(ctx, guest);
    let paths = Paths::of(ctx);
    // (Matching each component lists its folder: disk work.)
    crate::win32::slow::io(ctx, || paths.resolve(guest, op))
}

/// [`resolve`] past the file system redirector: the path as it is, for a
/// 32-bit process too (Windows Installer, a 64-bit service on Windows;
/// the loader's search by name, which takes only DLLs of the process's
/// kind wherever it finds them).
pub fn resolve_unredirected(ctx: &ApiContext, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    remember_drive_root(ctx, guest);
    let paths = Paths::of(ctx).unredirected();
    crate::win32::slow::io(ctx, || paths.resolve(guest, op))
}

/// What turning a process's guest paths into host files needs from the
/// process — who it acts as and its current directory — taken out of it,
/// so that the disk work can be done without the process's lock (`slow`).
#[derive(Clone, Debug)]
pub struct Paths {
    token: Token,
    dirs: CurrentDirs,
    /// A 32-bit process: it reads a 32-bit system file from the other of
    /// its system folders when its own lacks it ([`other_system_folder`]).
    x86: bool,
    /// A 32-bit process under WOW64 (one told it runs on 64-bit Windows).
    /// A Windows 95 program (`x86 && !wow64`) is told its system folder is
    /// `SYSTEM`, and knows nothing of `System32`.
    wow64: bool,
    /// A thread of a WOW64 process with the file system redirector on
    /// ([`wow64_path`]).
    redirect: bool,
}

impl Paths {
    pub fn of(ctx: &ApiContext) -> Self {
        let token = crate::win32::security::handles::effective(ctx);
        let shared = ctx.shared.borrow();
        let x86 = !shared.x64;
        let wow64 = x86 && shared.needs_nt;
        let redirect = wow64 && !shared.fs_redirection_off.contains(&shared.current_thread);
        Self { token, dirs: CurrentDirs::of_shared(&shared), x86, wow64, redirect }
    }

    /// The token the paths are checked for.
    pub fn token(&self) -> &Token {
        &self.token
    }

    /// The paths as they are, with no file system redirector (Windows
    /// Installer's, which is a 64-bit service on Windows).
    pub fn unredirected(mut self) -> Self {
        self.x86 = false;
        self.wow64 = false;
        self.redirect = false;
        self
    }

    /// [`absolute`] against the process's current directory, as the
    /// process's file system redirector shows it ([`wow64_path`]).
    pub fn absolute(&self, guest: &[u8]) -> Vec<u8> {
        let path = self.dirs.absolute(guest);
        if self.redirect { wow64_path(&path).unwrap_or(path) } else { path }
    }

    /// The fallback in OTW's other system folder for `path` (after
    /// [`Self::absolute`]): `SYSTEM` for a file in the 64-bit `System32`
    /// (`Sysnative` or unredirected `System32`, #2230, #2548) or in
    /// `SysWOW64`; `SysWOW64` for a Windows 95 program's `SYSTEM`. Never
    /// `SysWOW64` for a WOW64 process's `Sysnative` or `SYSTEM`.
    pub fn other_system_file(&self, path: &[u8]) -> Option<Vec<u8>> {
        system32_in_system(path).or_else(|| {
            if !self.x86 {
                None
            } else if self.wow64 {
                syswow64_in_system(path)
            } else {
                other_system_folder(path)
            }
        })
    }

    /// [`resolve`].
    pub fn resolve(&self, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
        let path = self.absolute(guest);
        let host = resolve_as(&self.token, &path, op);
        self.or_other_system_folder(&path, op, host, false)
    }

    /// [`resolve_existing`].
    pub fn resolve_existing(&self, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
        let path = self.absolute(guest);
        let host = resolve_checked(&self.token, &path, op, true);
        self.or_other_system_folder(&path, op, host, true)
    }

    /// Any process's 64-bit `System32` file or folder (`Sysnative`
    /// included, #2548) that is only in `SYSTEM` ([`system32_in_system`],
    /// #2230): there, whatever is done with it. Written in `System32` it
    /// would be a second copy, never loaded. A 32-bit process reading a
    /// file in one of its system folders that is only in the other: a
    /// drive's 32-bit system files from before SysWOW64 are in `SYSTEM`
    /// ([`other_system_folder`]).
    fn or_other_system_folder(&self, path: &[u8], op: FileOp, host: Result<PathBuf, u32>, existing: bool) -> Result<PathBuf, u32> {
        let missing = |host: &Result<PathBuf, u32>| match host {
            Ok(found) => !found.exists(),
            Err(code) => *code == 2 || *code == 3,
        };
        if let Some(other) = system32_in_system(path) {
            return if missing(&host) && self.is_in_system(path, &other, op) { resolve_checked(&self.token, &other, op, existing) } else { host };
        }
        if op != FileOp::Read || !self.x86 {
            return host;
        }
        let other = if self.wow64 { syswow64_in_system(path) } else { other_system_folder(path) };
        let Some(other) = other.filter(|_| missing(&host)) else { return host };
        match resolve_checked(&self.token, &other, op, existing) {
            Ok(other) if other.is_file() && !is_64_bit_image(&other) => Ok(other),
            _ => host,
        }
    }

    /// Whether `path`, which `System32` lacks, is `other` in `SYSTEM` for
    /// `op`: it is there, or it is to be made in a folder that is only
    /// there.
    fn is_in_system(&self, path: &[u8], other: &[u8], op: FileOp) -> bool {
        let there = |path: &[u8]| resolve_as(&self.token, path, FileOp::Read).is_ok_and(|host| host.exists());
        let folder = |path: &[u8]| path.iter().rposition(|&b| b == b'\\' || b == b'/').is_some_and(|cut| there(&path[..cut]));
        there(other) || matches!(op, FileOp::Write | FileOp::CreateFolder) && !folder(path) && folder(other)
    }
}

/// 64-bit Windows' system folder for 32-bit programs.
pub const SYSWOW64: &str = "C:\\WINDOWS\\SysWOW64";

/// The folders under `System32` that 64-bit Windows does not redirect for
/// 32-bit programs.
const NOT_REDIRECTED: [&str; 5] = ["catroot", "catroot2", "drivers\\etc", "logfiles", "spool"];

/// What a 32-bit program's path names under 64-bit Windows' file system
/// redirector, when it is not the path itself: `C:\WINDOWS\System32\...`
/// is `C:\WINDOWS\SysWOW64\...` (but for a few folders, [`NOT_REDIRECTED`]),
/// and `C:\WINDOWS\Sysnative\...` the 64-bit `C:\WINDOWS\SYSTEM32` (#2548).
/// `path` is absolute.
pub fn wow64_path(path: &[u8]) -> Option<Vec<u8>> {
    let under = |folder: &[u8]| -> Option<&[u8]> {
        let head = path.get(..folder.len())?;
        if !head.eq_ignore_ascii_case(folder) {
            return None;
        }
        let rest = &path[folder.len()..];
        (rest.is_empty() || rest[0] == b'\\' || rest[0] == b'/').then_some(rest)
    };
    if let Some(rest) = under(b"C:\\WINDOWS\\System32") {
        let inner = String::from_utf8_lossy(rest).replace('/', "\\");
        let inner = inner.trim_start_matches('\\');
        let exempt = NOT_REDIRECTED.iter().any(|folder| {
            inner.len() >= folder.len()
                && inner[..folder.len()].eq_ignore_ascii_case(folder)
                && inner[folder.len()..].chars().next().is_none_or(|c| c == '\\')
        });
        return (!exempt).then(|| [SYSWOW64.as_bytes(), rest].concat());
    }
    under(b"C:\\WINDOWS\\Sysnative").map(|rest| [b"C:\\WINDOWS\\SYSTEM32".as_slice(), rest].concat())
}

/// A file in `SysWOW64` as it may be in `SYSTEM` (a drive's 32-bit system
/// files from before OTW had `SysWOW64`).
fn syswow64_in_system(path: &[u8]) -> Option<Vec<u8>> {
    const WOW64: &[u8] = b"C:\\WINDOWS\\SysWOW64";
    let rest = path.get(..WOW64.len()).filter(|head| head.eq_ignore_ascii_case(WOW64)).and_then(|_| path.get(WOW64.len()..))?;
    let name = rest.strip_prefix(b"\\").or_else(|| rest.strip_prefix(b"/"))?;
    if name.is_empty() || name.iter().any(|&b| b == b'\\' || b == b'/') {
        return None;
    }
    Some([b"C:\\WINDOWS\\SYSTEM\\".as_slice(), name].concat())
}

/// The same file in the other of a 32-bit program's system folders:
/// `SysWOW64`'s in `SYSTEM` and the other way round. A drive's 32-bit
/// system files from before OTW had SysWOW64 are in `SYSTEM`, which a
/// Windows 95 program still has as its system folder.
pub fn other_system_folder(path: &[u8]) -> Option<Vec<u8>> {
    const SYSTEM: &[u8] = b"C:\\WINDOWS\\SYSTEM\\";
    const WOW64: &[u8] = b"C:\\WINDOWS\\SysWOW64\\";
    for (from, to) in [(WOW64, SYSTEM), (SYSTEM, WOW64)] {
        if !path.get(..from.len()).is_some_and(|head| head.eq_ignore_ascii_case(from)) {
            continue;
        }
        // A file in the folder itself, not further down.
        let name = &path[from.len()..];
        if name.is_empty() || name.iter().any(|&b| b == b'\\' || b == b'/') {
            return None;
        }
        return Some([to, name].concat());
    }
    None
}

/// A file or folder in the 64-bit `System32`, or further down, as it may
/// be in `SYSTEM`, OTW's 64-bit system folder, where its built-in
/// programs' files are and Windows Installer puts a 64-bit program's.
pub fn system32_in_system(path: &[u8]) -> Option<Vec<u8>> {
    const SYSTEM32: &[u8] = b"C:\\WINDOWS\\SYSTEM32";
    let rest = path.get(..SYSTEM32.len()).filter(|head| head.eq_ignore_ascii_case(SYSTEM32)).and_then(|_| path.get(SYSTEM32.len()..))?;
    let name = rest.strip_prefix(b"\\").or_else(|| rest.strip_prefix(b"/"))?;
    if name.iter().all(|&b| b == b'\\' || b == b'/') {
        return None;
    }
    Some([b"C:\\WINDOWS\\SYSTEM\\".as_slice(), name].concat())
}

/// Make drive C:'s `SYSTEM32` folder when a path names it (or something in
/// it) and the drive already has `WINDOWS\SYSTEM` or `WINDOWS\SysWOW64` (#2548).
fn make_system32_folder(root: &std::path::Path) {
    let folder = super::drive_file(root, "WINDOWS/SYSTEM32");
    if folder.exists() {
        return;
    }
    if super::drive_file(root, "WINDOWS/SYSTEM").is_dir() || super::drive_file(root, "WINDOWS/SysWOW64").is_dir() {
        let _ = std::fs::create_dir_all(&folder);
    }
}

/// What is in OTW's 64-bit `SYSTEM` as entries of `SYSTEM32` (`Sysnative`
/// or unredirected `System32`, #2548), or of a folder below it, that a
/// search of `pattern` finds: what `dir` (`host_dir`) has no entry of its
/// own for, added to `entries`. Disk work (`slow`); the folder is read
/// whole only for a pattern that may name several.
pub fn add_shown_system_files(
    paths: &Paths,
    dir: &[u8],
    host_dir: &std::path::Path,
    pattern: &[u8],
    entries: &mut Vec<(Vec<u8>, std::fs::Metadata)>,
) {
    let resolved = paths.absolute(dir);
    let text = String::from_utf8_lossy(&resolved).replace('/', "\\");
    let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
    let text = String::from_utf8_lossy(without_device_prefix(text.as_bytes())).into_owned();
    let text = text.trim_end_matches('\\');
    let below = if text.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM32") {
        String::new()
    } else if system32_in_system(text.as_bytes()).is_some() {
        text["C:\\WINDOWS\\SYSTEM32".len()..].replace('\\', "/")
    } else {
        return;
    };
    let Some(root) = root_of(b'C') else { return };
    let system_dir = super::drive_file(&root, &format!("WINDOWS/SYSTEM{below}"));
    if !system_dir.is_dir() || system_dir.as_path() == host_dir {
        return;
    }
    let listed = |name: &str| entries.iter().any(|(existing, _)| otw_fs::filesystem::same_name(&String::from_utf8_lossy(existing), name));
    let exact = std::str::from_utf8(pattern).ok().filter(|name| !name.is_empty() && !name.contains(['*', '?', '~', '<', '>', '"', '\\', '/']));
    let mut shown: Vec<(Vec<u8>, std::fs::Metadata)> = if let Some(name) = exact {
        // (Spelled as the folder has it.)
        let file = if listed(name) { None } else { Some(super::drive_file(&root, &format!("WINDOWS/SYSTEM{below}/{name}"))) };
        file.and_then(|file| Some((file.file_name()?.to_string_lossy().as_bytes().to_vec(), std::fs::metadata(&file).ok()?))).into_iter().collect()
    } else {
        std::fs::read_dir(&system_dir)
            .map(|it| {
                it.filter_map(Result::ok)
                    .filter_map(|e| Some((e.file_name().to_string_lossy().as_bytes().to_vec(), super::entry_metadata(&e).ok()?)))
                    .filter(|(name, _)| !listed(&String::from_utf8_lossy(name)))
                    .collect()
            })
            .unwrap_or_default()
    };
    crate::win32::fileattr::retain_found(&system_dir, pattern, &mut shown);
    entries.append(&mut shown);
}

/// Whether a file is a 64-bit (PE32+) image: not one a 32-bit program
/// finds in place of its own.
fn is_64_bit_image(host: &std::path::Path) -> bool {
    let Ok(bytes) = std::fs::read(host) else { return false };
    let Some(pe) = bytes.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return false };
    bytes.get(pe..pe + 4) == Some(b"PE\0\0".as_slice()) && bytes.get(pe + 24..pe + 26) == Some([0x0B, 0x02].as_slice())
}

/// [`resolve`] for a call that only works on a file that is there (open
/// an existing file for writing, change its attributes): a file that is
/// not there is `ERROR_FILE_NOT_FOUND` even where the process could not
/// write (#162).
pub fn resolve_existing(ctx: &ApiContext, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    remember_drive_root(ctx, guest);
    let paths = Paths::of(ctx);
    crate::win32::slow::io(ctx, || paths.resolve_existing(guest, op))
}

/// [`resolve`] for a full guest path, as `token` (the shell acting for
/// its user, a program being loaded).
pub fn resolve_as(token: &Token, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    resolve_checked(token, guest, op, false)
}

/// What Windows answers for a denied `op` on `host` before it checks the
/// caller's rights (#162): it looks the name up first. A folder on the way
/// that is not there is `ERROR_PATH_NOT_FOUND`; a file that is not there
/// is `ERROR_FILE_NOT_FOUND` for what needs the file (reading, listing,
/// deleting, being renamed, or `existing`: opening it for writing); a
/// folder that is there is `ERROR_ALREADY_EXISTS` for making it. `None`:
/// the denial stands (making a new file, writing one that is there).
pub fn lookup_error(host: &std::path::Path, op: FileOp, existing: bool) -> Option<u32> {
    let there = host.exists();
    if !there && !host.parent().is_some_and(|parent| parent.is_dir()) {
        return Some(3); // ERROR_PATH_NOT_FOUND
    }
    match op {
        FileOp::Read | FileOp::List | FileOp::Delete if !there => Some(2), // ERROR_FILE_NOT_FOUND
        FileOp::Write if existing && !there => Some(2),
        FileOp::CreateFolder if there => Some(183), // ERROR_ALREADY_EXISTS
        _ => None,
    }
}

pub(super) fn resolve_checked(token: &Token, guest: &[u8], op: FileOp, existing: bool) -> Result<PathBuf, u32> {
    use crate::win32::security::object_acl;
    let guest = &*dos_defined::through(guest);
    // A system DLL OTW provides is read, never changed (#2406).
    if matches!(op, FileOp::Write | FileOp::Delete) && crate::win32::system_files::protected(guest) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    // (Anything but reading and listing: making a folder too.)
    let (host, stored) = translate_for(guest, !matches!(op, FileOp::Read | FileOp::List)).ok_or(3u32)?;
    // A font of OTW's set the program opens to write: its own copy on
    // the drive (#891).
    let font = if op == FileOp::Write && !host.exists() { translate(guest).map(|(font, _)| font).filter(|font| *font != host && font.is_file()) } else { None };
    let making = matches!(op, FileOp::Write | FileOp::CreateFolder) && !existing && !host.exists();
    // Making one that is not there: what was kept for an old one of that
    // name (a DACL, a label, an owner) is gone with it (#530).
    if matches!(op, FileOp::Write | FileOp::CreateFolder) && object_acl::any_file_security() && !host.exists() {
        if let Some(object) = object_acl::file(&stored) {
            object_acl::forget_tree(&object);
        }
    }
    let exists = |path: &str| host_path(path.as_bytes()).is_some_and(|p| p.exists());
    match access::file(token, op, &stored, &exists) {
        Decision::Allow => {
            // Made in C:\ProgramData: its creator's to change (#537).
            if making && access::records_creator(&stored) {
                if let Some(object) = object_acl::file(&stored) {
                    object_acl::set_owner(object, object_acl::default_owner(token));
                }
            }
            if let Some(font) = font {
                if let Some(parent) = host.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::copy(font, &host);
            }
            // On a drive that only shows a host folder: what the call
            // changes is the drive's own first (#894).
            #[cfg(all(feature = "std", unix))]
            if op == FileOp::Write && any_shown_drive() {
                // (Not a copy of a file the caller replaces whole, #933.)
                own_on_shown_drive(&host, !REPLACING.with(std::cell::Cell::get));
            }
            Ok(host)
        }
        Decision::Deny => {
            if let Some(code) = lookup_error(&host, op, existing) {
                return Err(code);
            }
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!("[access] {} denied {op:?} {stored}", token.user.name);
            }
            Err(access::ACCESS_DENIED)
        }
        Decision::Redirect(store) => {
            let target = host_path(store.as_bytes()).ok_or(3u32)?;
            if matches!(op, FileOp::Write | FileOp::CreateFolder) {
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let original = font.as_ref().unwrap_or(&host);
                if !target.exists() && original.is_file() {
                    let _ = std::fs::copy(original, &target);
                }
            }
            Ok(target)
        }
    }
}

/// A guest path made absolute against the process's current directory
/// (`C:\` unless SetCurrentDirectory changed it), a drive-relative one
/// (`D:name`) against its drive's ([`CurrentDirs`]).
pub fn absolute(ctx: &ApiContext, guest: &[u8]) -> Vec<u8> {
    remember_drive_root(ctx, guest);
    CurrentDirs::of(ctx).absolute(guest)
}

/// GetFullPathName of `path` for the process: [`full_path_name`] against
/// its current directory, a drive-relative path against its drive's.
pub fn full_path_name_for(ctx: &ApiContext, path: &[u8]) -> Vec<u8> {
    remember_drive_root(ctx, path);
    CurrentDirs::of(ctx).full_path_name(path)
}

/// A path with a drive letter and no `\` after it (`X:`, `x:name`,
/// `X:..\a`, `X:*.txt`): the drive's letter, a capital, and the rest. Such
/// a path names a place in that drive's current directory.
pub fn drive_relative(path: &[u8]) -> Option<(u8, &[u8])> {
    let relative = path.len() >= 2 && path[1] == b':' && path[0].is_ascii_alphabetic() && !path.get(2).is_some_and(|&b| b == b'\\' || b == b'/');
    relative.then(|| (path[0].to_ascii_uppercase(), &path[2..]))
}

/// A path cut at its last `\` (or `/`) into the folder it names its last
/// part in and that part, the folder of something in a drive's root
/// keeping its `\` (`C:\a.txt`: `C:\`, never `C:`, which names C:'s
/// current directory, #1586), of something in the current drive's root
/// `\`. None: no folder named (`a.txt`, `X:a.txt`).
pub fn split_folder(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let cut = path.iter().rposition(|&b| b == b'\\' || b == b'/')?;
    let keep = match cut {
        0 => 1,
        2 if path[1] == b':' => 3,
        _ => cut,
    };
    Some((&path[..keep], &path[cut + 1..]))
}

/// `path` without the `\\.\` of a file below a volume's device name
/// (`\\.\C:\Windows` is `C:\Windows`, #2014); `\\.\C:` alone is the
/// volume, not a path.
pub fn without_device_prefix(path: &[u8]) -> &[u8] {
    match path.strip_prefix(b"\\\\.\\") {
        Some(rest) if rest.len() >= 3 && rest[0].is_ascii_alphabetic() && rest[1] == b':' && (rest[2] == b'\\' || rest[2] == b'/') => rest,
        _ => path,
    }
}

/// `tail` (a drive-relative path's rest) in folder `dir`.
fn in_folder(dir: &[u8], tail: &[u8]) -> Vec<u8> {
    if tail.is_empty() {
        return dir.to_vec();
    }
    let slash = if dir.ends_with(b"\\") || dir.ends_with(b"/") { b"".as_slice() } else { b"\\".as_slice() };
    [dir, slash, tail].concat()
}

/// The current directories a process's paths are taken against: its own,
/// and each other drive's as the process keeps them, in its `=X:`
/// environment variables (`=D:=D:\work`), as Windows does (#1586,
/// lbdir1566.c round 5, run 51296549993). A drive-relative path on the
/// current directory's drive is in the current directory; on another
/// drive in the folder its `=X:` variable names when that is a full path
/// (`C:\...`, any drive's) of a folder that is there, else in the drive's
/// root (a variable naming a removed folder, a relative path, `junk`).
/// SetCurrentDirectory does not change the variables (the C runtime's
/// `_chdir` does, `remember_current`); a child inherits them with the
/// rest of the environment; the C runtime's `environ` and `getenv` leave
/// them out.
#[derive(Clone, Debug, Default)]
pub struct CurrentDirs {
    current: Vec<u8>,
    drives: Vec<(u8, Vec<u8>)>,
}

impl CurrentDirs {
    pub fn of(ctx: &ApiContext) -> Self {
        Self::of_shared(&ctx.shared.borrow())
    }

    fn of_shared(shared: &crate::win32::SharedState) -> Self {
        Self { current: shared.current_dir.clone(), drives: crate::win32::env::drive_directories(&shared.env) }
    }

    /// A current directory and the `=X:` variables' (letter, value).
    pub fn new(current: &[u8], drives: &[(u8, &str)]) -> Self {
        Self { current: current.to_vec(), drives: drives.iter().map(|(l, v)| (l.to_ascii_uppercase(), v.as_bytes().to_vec())).collect() }
    }

    fn on_current_drive(&self, letter: u8) -> bool {
        self.current.len() >= 2 && self.current[1] == b':' && self.current[0].eq_ignore_ascii_case(&letter)
    }

    /// The folder a drive-relative path to drive `letter` starts from.
    pub fn of_drive(&self, letter: u8) -> Vec<u8> {
        if self.on_current_drive(letter) {
            return self.current.clone();
        }
        let full = |v: &[u8]| v.len() >= 3 && v[0].is_ascii_alphabetic() && v[1] == b':' && v[2] == b'\\';
        match self.drives.iter().find(|(l, _)| l.eq_ignore_ascii_case(&letter)) {
            Some((_, value)) if full(value) && host_path(value).is_some_and(|host| host.is_dir()) => value.clone(),
            _ => vec![letter.to_ascii_uppercase(), b':', b'\\'],
        }
    }

    /// A drive-relative path on another drive made a full one; any other
    /// path as it is.
    fn on_its_drive<'a>(&self, path: &'a [u8]) -> alloc::borrow::Cow<'a, [u8]> {
        match drive_relative(path) {
            Some((letter, tail)) if !self.on_current_drive(letter) => in_folder(&self.of_drive(letter), tail).into(),
            _ => path.into(),
        }
    }

    /// [`absolute_in`] these directories.
    pub fn absolute(&self, guest: &[u8]) -> Vec<u8> {
        absolute_in(&self.current, &self.on_its_drive(guest))
    }

    /// [`full_path_name`] in these directories.
    pub fn full_path_name(&self, path: &[u8]) -> Vec<u8> {
        full_path_name(&self.current, &self.on_its_drive(path))
    }
}

/// A drive-relative path on a drive other than the current directory's,
/// whose `=X:` variable is not set: Windows sets it to the drive's root
/// (`=Q:=Q:\` after GetFullPathName("Q:a"), even for a drive that is not
/// there; lbdir1566.c round 5). Only once the environment is made.
fn remember_drive_root(ctx: &ApiContext, path: &[u8]) {
    let Some((letter, _)) = drive_relative(path) else { return };
    let missing = {
        let shared = ctx.shared.borrow();
        let here = shared.current_dir.len() >= 2 && shared.current_dir[1] == b':' && shared.current_dir[0].eq_ignore_ascii_case(&letter);
        !here && crate::win32::env::is_made(&shared.env) && !crate::win32::env::drive_directories(&shared.env).iter().any(|(l, _)| *l == letter)
    };
    if missing {
        let letter = letter as char;
        crate::win32::env::set(ctx, &format!("={letter}:"), Some(&format!("{letter}:\\")));
    }
}

/// The C runtime's `_chdir`: the new current directory's drive's `=X:`
/// variable is it, as measured (`_wchdir("X:\SubDir")` sets
/// `=X:=X:\SubDir`, `_wchdir("C:")` `=C:=C:\`; lbdir1566.c round 5).
pub fn remember_current(ctx: &ApiContext) {
    let current = ctx.shared.borrow().current_dir.clone();
    if current.len() >= 2 && current[1] == b':' && current[0].is_ascii_alphabetic() {
        let letter = current[0].to_ascii_uppercase() as char;
        crate::win32::env::set(ctx, &format!("={letter}:"), Some(&String::from_utf8_lossy(&current)));
    }
}

/// Whether a path is a UNC path (`\\server\...`, `//server/...`), not a
/// device's (`\\.\`, `\\?\`).
pub fn is_unc(path: &[u8]) -> bool {
    let slash = |b: u8| b == b'\\' || b == b'/';
    path.len() > 2 && slash(path[0]) && slash(path[1]) && !(matches!(path[2], b'.' | b'?') && path.get(3).is_none_or(|&b| slash(b)))
}

/// A UNC path's `\\server\share`.
fn unc_root(path: &[u8]) -> Vec<u8> {
    let parts: Vec<&[u8]> = path[2..].split(|&b| b == b'\\' || b == b'/').take(2).collect();
    [b"\\\\".as_slice(), &parts.join(&b'\\')].concat()
}

/// [`absolute`] against `current` (a current directory).
pub fn absolute_in(current: &[u8], guest: &[u8]) -> Vec<u8> {
    // `C:name` with the current directory on C: is in it; on another
    // drive in its root ([`CurrentDirs`] knows the drives' own, #1586).
    if let Some((letter, tail)) = drive_relative(guest) {
        let here = current.len() >= 2 && current[1] == b':' && current[0].eq_ignore_ascii_case(&letter);
        let root = [letter, b':', b'\\'];
        return in_folder(if here { current } else { root.as_slice() }, tail);
    }
    // A network path (#479): `\\?\UNC\server\share` is `\\server\share`.
    if let Some(rest) = guest.strip_prefix(b"\\\\?\\UNC\\") {
        return [b"\\\\".as_slice(), rest].concat();
    }
    let guest = guest.strip_prefix(b"\\\\?\\").unwrap_or(guest);
    // `\\.\C:\x` names C:\x as `\\?\C:\x` does (#2014).
    let guest = without_device_prefix(guest);
    let has_drive = guest.len() >= 2 && guest[1] == b':';
    if has_drive || is_unc(guest) {
        return guest.to_vec();
    }
    if guest.first().is_some_and(|b| *b == b'\\' || *b == b'/') {
        // The root of the current drive (of the current share, #479).
        if is_unc(current) {
            return [unc_root(current).as_slice(), guest].concat();
        }
        let drive = if current.len() >= 2 && current[1] == b':' { current[..2].to_vec() } else { b"C:".to_vec() };
        return [drive.as_slice(), guest].concat();
    }
    let mut path = current.to_vec();
    if !path.ends_with(b"\\") {
        path.push(b'\\');
    }
    path.extend_from_slice(guest);
    path
}

/// GetFullPathName: `path` made absolute against `current_dir` with `.`
/// and `..` resolved, as Windows does it. Device and file namespace paths
/// (`\\?\C:\...`, `\\.\PIPE\...`) come back as they are: SQLite opens
/// Firefox's `\\?\` paths through GetFullPathNameW, and `C:` put before
/// one named a file that is not there.
pub fn full_path_name(current_dir: &[u8], path: &[u8]) -> Vec<u8> {
    if path.starts_with(b"\\\\?\\") || path.starts_with(b"\\\\.\\") {
        return path.to_vec();
    }
    // Relative to a current directory on a share (#479).
    let has_drive = path.len() >= 2 && path[1] == b':';
    if is_unc(current_dir) && !is_unc(path) && !has_drive {
        return full_path_name(b"C:\\", &absolute_in(current_dir, path));
    }
    let path: Vec<u8> = path.iter().map(|&b| if b == b'/' { b'\\' } else { b }).collect();
    let drive = if current_dir.len() >= 2 && current_dir[1] == b':' { current_dir[..2].to_vec() } else { b"C:".to_vec() };
    // The root that `..` may not climb above, and the rest of the path.
    let (root, rest): (Vec<u8>, Vec<u8>) = if path.starts_with(b"\\\\") {
        // \\server\share is the root of a UNC path.
        let parts: Vec<&[u8]> = path[2..].splitn(3, |&b| b == b'\\').collect();
        let share = parts.iter().take(2).copied().collect::<Vec<_>>().join(&b'\\');
        ([b"\\\\".as_slice(), &share].concat(), parts.get(2).map(|r| r.to_vec()).unwrap_or_default())
    } else if path.len() >= 2 && path[1] == b':' {
        let tail = &path[2..];
        if tail.first() == Some(&b'\\') {
            (path[..2].to_vec(), tail.to_vec())
        } else if current_dir.len() >= 2 && current_dir[..2].eq_ignore_ascii_case(&path[..2]) {
            // C:name is relative to the current directory of that drive,
            // spelled as it is (`c:a` in `C:\x` is `C:\x\a`).
            (current_dir[..2].to_vec(), [&current_dir[2..], b"\\".as_slice(), tail].concat())
        } else {
            // Another drive's root ([`CurrentDirs`] knows the drives'
            // own), its letter a capital (#1586, lbdir1566.c round 5).
            (path[..2].to_ascii_uppercase(), [b"\\".as_slice(), tail].concat())
        }
    } else if path.first() == Some(&b'\\') {
        (drive, path.clone())
    } else {
        let dir = if current_dir.len() >= 2 && current_dir[1] == b':' { &current_dir[2..] } else { b"\\".as_slice() };
        (drive, [dir, b"\\".as_slice(), &path].concat())
    };
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in rest.split(|&b| b == b'\\') {
        match part {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut full = root;
    for part in &parts {
        full.push(b'\\');
        full.extend_from_slice(part);
    }
    // A path that names a folder keeps its closing backslash (and a
    // drive's root is `C:\`).
    if (parts.is_empty() || path.ends_with(b"\\")) && !full.ends_with(b"\\") {
        full.push(b'\\');
    }
    full
}

/// A virtualized process's virtual-store copy of a folder, when it has
/// one: its contents show as part of the folder (FindFirstFile).
pub fn virtual_dir(ctx: &ApiContext, guest: &[u8]) -> Option<PathBuf> {
    let (_, stored) = translate(&absolute(ctx, guest))?;
    let token = ctx.shared.borrow().token.clone();
    let store = access::virtual_store_path(&token, &stored)?;
    host_path(store.as_bytes()).filter(|p| p.is_dir())
}

/// The host file behind a guest path, to read or ask about (relative
/// paths resolved against the current directory): [`resolve`] for
/// [`FileOp::Read`], `None` when the process may not.
pub fn host_path_in(ctx: &ApiContext, guest: &[u8]) -> Option<PathBuf> {
    match resolve(ctx, guest, FileOp::Read) {
        Ok(path) => Some(path),
        Err(code) => {
            ctx.shared.borrow_mut().last_error = code;
            None
        }
    }
}

/// Why moving `from` to `to` failed, as Windows says it: no such file
/// (2), no such folder to move it to (3), or access denied (5).
pub fn move_error(from: &std::path::Path, to: &std::path::Path) -> u32 {
    if !from.exists() {
        2
    } else if to.parent().is_some_and(|p| !p.is_dir()) {
        3
    } else {
        5
    }
}

/// What a host file or folder on one of the drives is to what OTW keeps
/// for files (`object_acl`): its guest path's object. None off the drives.
pub fn object_of_host(host: &std::path::Path) -> Option<crate::win32::security::object_acl::Object> {
    let (letter, rest) = (b'C'..=b'Z').find_map(|letter| {
        let root = root_of(letter)?;
        host.strip_prefix(&root).ok().map(|rest| (letter, rest.to_path_buf()))
    })?;
    let mut path = format!("{}:", letter as char);
    for component in rest.components() {
        path.push('\\');
        path.push_str(&component.as_os_str().to_string_lossy());
    }
    crate::win32::security::object_acl::file(&path)
}

/// Cover `to` with what is kept for `from` before `move_host` renames it
/// (#536, #3067): every move a program asks for (MoveFile, MoveFileEx,
/// NtSetInformationFile's rename, ReplaceFile, SHFileOperation, the CRT's
/// rename, the moves pending until a restart) goes through `move_host`.
pub(super) fn cover_move(from: &std::path::Path, to: &std::path::Path) -> Option<crate::win32::security::object_acl::CoveredMove> {
    use crate::win32::security::object_acl;
    if !object_acl::any_file_security() || std::fs::symlink_metadata(from).is_err() {
        return None;
    }
    let (from_obj, to_obj) = (object_of_host(from)?, object_of_host(to)?);
    object_acl::cover_move(&from_obj, &to_obj, from.is_dir())
}

/// A file or folder (and what was in it) was deleted: what is kept for it
/// is forgotten (#536).
pub fn note_deleted(host: &std::path::Path) {
    use crate::win32::security::object_acl;
    if !object_acl::any_file_security() {
        return;
    }
    if let Some(object) = object_of_host(host) {
        object_acl::forget_tree(&object);
    }
}

/// A file or folder `token`'s process made at `host` without a descriptor
/// of its own (a copy): it inherits what its folder hands down, and is
/// its creator's where that matters (`object_acl::created`).
pub fn note_made(token: &Token, host: &std::path::Path) {
    use crate::win32::security::object_acl;
    if !object_acl::any_file_security() {
        return;
    }
    if let Some(object) = object_of_host(host) {
        object_acl::created(object, object_acl::default_owner(token));
    }
}
