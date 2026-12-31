//! File descriptors: the low-level I/O (`_open`, `_read`, `_write`) and
//! standard error's lines.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Files ────────────────────────────────────────────────────────────────

pub(super) fn fd_of(ctx: &ApiContext, fd: i32) -> Option<Fd> {
    match fd {
        0..=2 => Some(state(ctx, |s| s.fds.get(&fd).copied()).unwrap_or_else(|| {
            // A pipe or file its parent gave it as a standard handle.
            match ctx.shared.borrow().std_handles[fd as usize] {
                0 => Fd::Std(fd as u32),
                handle => Fd::File(handle),
            }
        })),
        _ => state(ctx, |s| s.fds.get(&fd).copied()),
    }
}

pub(super) fn new_fd(ctx: &ApiContext, fd: Fd) -> i32 {
    state(ctx, |s| {
        let mut n = 3;
        while s.fds.contains_key(&n) {
            n += 1;
        }
        s.fds.insert(n, fd);
        n
    })
}

/// A descriptor's translation mode (#942): text unless set.
pub(super) fn fd_mode(ctx: &ApiContext, fd: i32) -> textmode::Mode {
    state(ctx, |s| s.fd_text.get(&fd).map(|t| t.mode).unwrap_or_default())
}

pub(super) fn set_fd_mode(ctx: &ApiContext, fd: i32, mode: textmode::Mode) {
    state(ctx, |s| s.fd_text.entry(fd).or_default().mode = mode);
}

/// The C runtime's other flags of a descriptor (`FdText::flags`, #2145).
pub(super) fn set_fd_flags(ctx: &ApiContext, fd: i32, flags: u8) {
    state(ctx, |s| s.fd_text.entry(fd).or_default().flags = flags);
}

/// The mode a stream's descriptor is in.
pub(super) fn stream_mode(ctx: &ApiContext, file: u64) -> textmode::Mode {
    stream(ctx, file).map(|s| fd_mode(ctx, s.fd)).unwrap_or_default()
}

/// The mode a file opened without one is in: `_fmode`'s (binary when a
/// program set it to `_O_BINARY`, by `_set_fmode` or through
/// `__p__fmode`).
pub(super) fn default_mode(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> textmode::Mode {
    let at = static_block(ctx, memory, "fmode", 4);
    match memory.read_u32(at).unwrap_or(0) {
        textmode::O_BINARY => textmode::Mode::Binary,
        _ => textmode::Mode::Text,
    }
}

/// Whether standard descriptor `fd` (0, 1, 2) has no handle for good: the
/// process started without that standard handle and the program put no
/// other descriptor there. Windows' C runtime makes it -2 then
/// (`_get_osfhandle`, `_fileno`), its reads and writes fail with EBADF,
/// and a console got later does not change it (`std1209.c`'s "the C
/// runtime", Server 2025 and 2022, the DLL's and the static one, #1224).
pub(super) fn std_lost(ctx: &ApiContext, fd: i32) -> bool {
    (0..=2).contains(&fd) && ctx.shared.borrow().crt_no_std[fd as usize] && !state(ctx, |s| s.fds.contains_key(&fd))
}

/// Standard output or error (`fd` 1 or 2) to OTW's log, where it goes
/// without a console, a line at a time: on the bare-metal kernel the
/// serial port, about 3 ms a line. VLC's stderr (a character a call,
/// MinGW's putc through _flsbuf) held vlc.exe's lock 1.5-2 ms a call that
/// way: the writes that print (stdout's each, stderr's that end a line)
/// are made without the process's lock (#203).
fn to_log(ctx: &ApiContext, fd: i32, bytes: &[u8]) -> Option<()> {
    match fd {
        1 => crate::win32::slow::blocking(ctx, || {
            let mut out = std::io::stdout();
            out.write_all(bytes).ok()?;
            let _ = out.flush();
            Some(())
        }),
        2 => {
            let write = || to_stderr(bytes);
            if bytes.contains(&b'\n') {
                crate::win32::slow::blocking(ctx, write)
            } else {
                write()
            }
        }
        _ => None,
    }
}

/// Write `bytes` to descriptor `fd` as its mode says (`textmode`):
/// how many of `bytes` went.
pub(super) fn fd_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, bytes: &[u8]) -> Option<usize> {
    if std_lost(ctx, fd) {
        // No handle: it fails as on Windows (EBADF), and OTW's log keeps
        // what it wrote, as it did (#1224).
        let _ = to_log(ctx, fd, bytes);
        return None;
    }
    let mode = fd_mode(ctx, fd);
    let translated = |bytes: &[u8]| textmode::written(mode, bytes);
    match fd_of(ctx, fd)? {
        // The console, when the process has one.
        Fd::Std(which @ (1 | 2)) if crate::win32::dlls::registry::console().write_std(ctx, memory, which, &translated(bytes)) => Some(bytes.len()),
        Fd::Std(which @ (1 | 2)) => {
            to_log(ctx, which as i32, bytes)?;
            Some(bytes.len())
        }
        Fd::Std(_) => None,
        Fd::File(handle) => {
            let out = translated(bytes);
            if lock_refuses(ctx, handle, out.len(), true) {
                return None;
            }
            // A pipe's write waits for room as WriteFile's does; failed,
            // errno and _doserrno are the C runtime's for its error
            // (`_write`: ERROR_ACCESS_DENIED EBADF, else `_dosmaperr`:
            // the reader gone while it waited, ERROR_BROKEN_PIPE, EPIPE;
            // gone before, ERROR_NO_DATA, EINVAL), #1581.
            let written = match crt::write_handle(ctx, memory, handle, &out) {
                Ok(written) => written,
                Err(0) => return None,
                Err(code) => {
                    pipe_failed(ctx, memory, code);
                    return None;
                }
            };
            Some(if written == out.len() { bytes.len() } else { written.min(bytes.len()) })
        }
    }
}

/// A write to a pipe failed with Win32 error `code`: errno and
/// _doserrno as `_write` leaves them.
fn pipe_failed(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) {
    if code == 5 {
        set_errno(ctx, memory, EBADF);
        let block = errno_block(ctx, memory);
        let _ = memory.write_u32(block + 4, code);
    } else {
        set_dos_error(ctx, memory, code);
    }
}

/// A program's stderr with no console, gathered into whole lines before
/// it reaches the runner's own stderr (`lockless`'s `fputc` too).
///
/// msvcrt's stderr is unbuffered: VLC writes its log a character a call
/// (#220). The runner's own diagnostics (`[gl frames]`, `[class]`) go to
/// the same stderr from other host threads, a whole line a write, and one
/// landed in the middle of VLC's "Decoder wait done" line: the log said
/// `main input debug: Dec[gl frames] draws are...` and then `oder wait
/// done in 2646 ms`, and vlc_play's test, which looks for the line, failed
/// as though VLC had stalled (#366). Written a line at a time, under
/// stderr's lock as a diagnostic is, neither cuts the other.
pub struct StderrLines(std::sync::Mutex<crate::platform::lines::Lines>);

impl StderrLines {
    pub const fn new() -> Self {
        Self(std::sync::Mutex::new(crate::platform::lines::Lines::new()))
    }

    /// Take `bytes`; `out` gets the lines they complete, each with its
    /// line break, all in one write (outside this gatherer's lock).
    pub fn write(&self, bytes: &[u8], out: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
        let mut whole = Vec::new();
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write(bytes, &mut |line| {
            whole.extend_from_slice(line);
            whole.push(b'\n');
        });
        if whole.is_empty() {
            return Some(());
        }
        out(&whole)
    }

    /// Hand out a line not ended yet (the program ends).
    pub fn flush(&self, out: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
        let mut rest = Vec::new();
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).flush(&mut |line| rest.extend_from_slice(line));
        if rest.is_empty() {
            return Some(());
        }
        rest.push(b'\n');
        out(&rest)
    }
}

impl Default for StderrLines {
    fn default() -> Self {
        Self::new()
    }
}

/// The programs' stderr ([`StderrLines`]).
static STDERR_LINES: StderrLines = StderrLines::new();

/// Write `bytes` of a program's stderr (no console) to the runner's
/// stderr, a whole line at a time ([`StderrLines`]).
pub(crate) fn to_stderr(bytes: &[u8]) -> Option<()> {
    STDERR_LINES.write(bytes, |lines| std::io::stderr().write_all(lines).ok())
}

/// A program ends: what it wrote to stderr after its last line break.
pub(crate) fn flush_stderr() {
    let _ = STDERR_LINES.flush(|rest| std::io::stderr().write_all(rest).ok());
}

/// Read up to `length` bytes from descriptor `fd`, as its mode says: a
/// text-mode one's CR LF a line feed, its Ctrl+Z the end (#942).
pub(super) fn fd_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, length: usize) -> Option<Vec<u8>> {
    match fd_mode(ctx, fd) {
        textmode::Mode::Text => fd_read_text(ctx, memory, fd, length).map(|(text, _)| text),
        _ => fd_read_raw(ctx, memory, fd, length),
    }
}

/// A text-mode read: the text and the bytes it was made of (`_read`
/// leaves those past the text in the buffer, as Windows' does).
pub(super) fn fd_read_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, length: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    if state(ctx, |s| s.fd_text.get(&fd).is_some_and(|t| t.ended)) {
        return Some((Vec::new(), Vec::new()));
    }
    let raw = fd_read_raw(ctx, memory, fd, length)?;
    let next = || fd_read_raw(ctx, memory, fd, 1).and_then(|b| b.first().copied());
    let unread = |byte: u8| {
        let back = match fd_of(ctx, fd) {
            Some(Fd::File(handle)) if !is_pipe(ctx, fd) => crt::seek_file(ctx, handle, -1, 1).is_some(),
            _ => false,
        };
        if !back {
            state(ctx, |s| s.fd_text.entry(fd).or_default().ahead = Some(byte));
        }
    };
    let (text, ended) = textmode::read_text(&raw, next, unread);
    if ended {
        state(ctx, |s| s.fd_text.entry(fd).or_default().ended = true);
    }
    Some((text, raw))
}

/// Read up to `length` bytes from descriptor `fd` as they are.
pub(super) fn fd_read_raw(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, length: usize) -> Option<Vec<u8>> {
    fd_read_raw_in(ctx, memory, fd, length, false)
}

fn fd_read_raw_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, length: usize, no_wait: bool) -> Option<Vec<u8>> {
    if std_lost(ctx, fd) {
        return None;
    }
    let ahead = state(ctx, |s| s.fd_text.get_mut(&fd).and_then(|t| t.ahead.take()));
    if let Some(byte) = ahead {
        let mut out = vec![byte];
        if length > 1 {
            out.extend(fd_read_raw_in(ctx, memory, fd, length - 1, true).unwrap_or_default());
        }
        return Some(out);
    }
    match fd_of(ctx, fd)? {
        Fd::Std(0) => {
            let read = crate::win32::dlls::registry::console().read_std(ctx, memory, length).unwrap_or_else(|| Some(Vec::new()));
            if read.is_none() {
                failed(ctx, crate::win32::console_base::ERROR_OPERATION_ABORTED);
            }
            read
        }
        Fd::Std(_) => Some(Vec::new()),
        Fd::File(handle) if crate::win32::ipc::is_pipe_end(ctx, handle) => console_read::read_pipe(ctx, memory, handle, length, no_wait),
        Fd::File(handle) if lock_refuses(ctx, handle, length, false) => None,
        Fd::File(handle) => crt::read_file(ctx, memory, handle, length),
    }
}

/// Whether a byte-range lock refuses this read or write of `length`
/// bytes of a descriptor's file where it would be made (`nt::io_blocked`,
/// as ReadFile and WriteFile ask): the C runtime's I/O goes through them
/// on Windows, and fails as they do (#1179, lock1179.c): the last error
/// ERROR_LOCK_VIOLATION, nothing read or written, the position where it
/// was; the C call then says EACCES ([`call`]).
fn lock_refuses(ctx: &ApiContext, handle: u32, length: usize, write: bool) -> bool {
    if !crate::win32::nt::io_blocked(ctx, handle, length as u64, write) {
        return false;
    }
    failed(ctx, crate::win32::locks::ERROR_LOCK_VIOLATION);
    true
}

/// A read or write of this call failed with Win32 error `error`.
fn failed(ctx: &ApiContext, error: u32) {
    ctx.shared.borrow_mut().last_error = error;
    state(ctx, |s| s.io_failed = Some(error));
}

/// Whether a read or write of this call failed (so far): refused by a
/// lock, or cancelled. A stream it failed takes its error flag, not its
/// end-of-file one.
pub(super) fn io_failed(ctx: &ApiContext) -> bool {
    state(ctx, |s| s.io_failed.is_some())
}

/// A descriptor was positioned: what a text-mode read left is gone.
pub(super) fn fd_positioned(ctx: &ApiContext, fd: i32) {
    state(ctx, |s| {
        if let Some(t) = s.fd_text.get_mut(&fd) {
            t.ended = false;
            t.ahead = None;
        }
    });
}

/// Open a file by C library flags (`_O_*`) in translation mode `mode`:
/// its descriptor, or the Win32 error (for `set_dos_error`).
pub(super) fn open_path(ctx: &ApiContext, path: &[u8], flags: u32, mode: textmode::Mode) -> Result<i32, u32> {
    let access = flags & 3;
    let (read, write) = (access != 1, access != 0);
    let create = flags & 0x100 != 0;
    let truncate = flags & 0x200 != 0;
    let exclusive = flags & 0x400 != 0;
    // _O_APPEND: every write at the end, whatever _lseek did (#580).
    let append = flags & 8 != 0;
    match crt::open_file_with(ctx, path, read, write, create, truncate, exclusive && create, append) {
        Ok(handle) => {
            // Its path, as CreateFile notes one: the file's byte-range
            // locks are found by it (`nt::io_blocked`, #1179).
            ctx.shared.borrow_mut().file_paths.entry(handle).or_insert_with(|| path.to_vec());
            if flags & 8 != 0 {
                crt::seek_file(ctx, handle, 0, 2);
            }
            // Its handle is inheritable unless _O_NOINHERIT (0x80): a
            // child the C runtime starts gets the descriptor (#2145).
            let no_inherit = flags & 0x80 != 0;
            crate::win32::spawn::set_own_inheritable(ctx, handle, !no_inherit);
            let fd = new_fd(ctx, Fd::File(handle));
            set_fd_mode(ctx, fd, mode);
            let append = if flags & 8 != 0 { inherit::FAPPEND } else { 0 };
            set_fd_flags(ctx, fd, append | if no_inherit { inherit::FNOINHERIT } else { 0 });
            Ok(fd)
        }
        Err(error) => Err(error),
    }
}

/// A stream opened with a "ccs=" mode (#942): one for writing to an
/// empty file begins it with the byte order mark; one for reading takes
/// its mode from the mark the file begins with (and skips it), or from
/// the name when there is none (`textmode::Ccs::reading`).
pub(super) fn unicode_start(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32, flags: u32, ccs: textmode::Ccs) {
    let Some(Fd::File(handle)) = fd_of(ctx, fd) else { return };
    let size = crt::file_size(ctx, handle).unwrap_or(0);
    if flags & 3 != 0 && size == 0 {
        let _ = crt::write_file(ctx, memory, handle, ccs.mark());
        return;
    }
    if flags & 3 != 1 {
        let start = crt::read_file(ctx, memory, handle, 3).unwrap_or_default();
        let (mode, skip) = ccs.reading(&start);
        crt::seek_file(ctx, handle, skip as i64, 0);
        set_fd_mode(ctx, fd, mode);
    }
}

/// The next UTF-16 unit of a stream that is not in text mode (#942):
/// binary, two bytes as they are; UTF-16, a unit with CR LF a line
/// feed; UTF-8, a character's bytes as its unit, CR LF a line feed.
/// None at the end (a byte short of a unit is the end too).
pub(super) fn wide_unit(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, mode: textmode::Mode) -> Option<u16> {
    let unit = |ctx: &ApiContext, memory: &mut dyn GuestMemory| -> Option<u16> {
        let bytes = stream_read(ctx, memory, file, 2);
        (bytes.len() == 2).then(|| u16::from_le_bytes([bytes[0], bytes[1]]))
    };
    let unread = |ctx: &ApiContext, bytes: &[u8]| {
        update_stream(ctx, file, |s| {
            s.pushed.extend(bytes.iter().rev());
            s.eof = false;
        })
    };
    match mode {
        textmode::Mode::Text | textmode::Mode::Binary => unit(ctx, memory),
        textmode::Mode::Utf16 => match unit(ctx, memory)? {
            0x0D => match unit(ctx, memory) {
                Some(0x0A) => Some(0x0A),
                Some(other) => {
                    unread(ctx, &other.to_le_bytes());
                    Some(0x0D)
                }
                None => Some(0x0D),
            },
            other => Some(other),
        },
        textmode::Mode::Utf8 => {
            let first = *stream_read(ctx, memory, file, 1).first()?;
            let more = match first {
                0xC2..=0xDF => 1,
                0xE0..=0xEF => 2,
                0xF0..=0xF4 => 3,
                _ => 0,
            };
            let mut bytes = vec![first];
            if more > 0 {
                bytes.extend(stream_read(ctx, memory, file, more));
            }
            if bytes == [b'\r'] {
                match stream_read(ctx, memory, file, 1).first() {
                    Some(b'\n') => return Some(0x0A),
                    Some(&other) => unread(ctx, &[other]),
                    None => {}
                }
            }
            let text = String::from_utf8_lossy(&bytes);
            text.encode_utf16().next()
        }
    }
}

/// Rename a file (guest paths): the Win32 error if it failed.
pub(super) fn rename(ctx: &ApiContext, from: &[u8], to: &[u8]) -> Result<(), u32> {
    let from = crt::resolve(ctx, from, FileOp::Delete)?;
    let to = crt::replacing_whole(|| crt::resolve(ctx, to, FileOp::Write))?;
    // (The file as it is before the move: its handles and locks are
    // found by it after.)
    let (from_key, to_key) = (from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned());
    let moved = crate::win32::shares::File::of(&from_key);
    // A file open without FILE_SHARE_DELETE is not moved: -1, EACCES,
    // _doserrno ERROR_SHARING_VIOLATION, as MoveFile; asked before the
    // new name is found taken (lock1182.c, #1182). (The new name is never
    // replaced, so its handles are not asked.)
    crate::win32::shares::with(|s| s.may_move(&from_key, None))?;
    // A name that is taken is not replaced: -1, EEXIST, _doserrno
    // ERROR_ALREADY_EXISTS (the host's rename would replace it).
    if to != from && std::fs::symlink_metadata(&to).is_ok() {
        return Err(183);
    }
    crt::move_host(&from, &to).map_err(|error| win32_error_of(&error))?;
    // The handles open on the file, and their byte-range locks, are now
    // on the new name, as after MoveFile (#1128).
    crate::win32::shares::with(|s| s.rename(&moved, &to_key));
    crate::win32::locks::with(|l| l.rename(&moved.key, &to_key));
    crt::note_moved(&from, &to);
    Ok(())
}
