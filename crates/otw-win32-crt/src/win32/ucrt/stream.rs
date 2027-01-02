//! Streams (`FILE`): opening, buffering, reading, writing, seeking and
//! closing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// C library flags for an `fopen` mode.
pub(super) fn mode_flags(mode: &[u8]) -> Option<u32> {
    // (Spaces before the letter are skipped: `fopen("inv2424.tmp", " r")
    // => ret=ptr`, crt2480.)
    let mode = &mode[mode.iter().take_while(|&&byte| byte == b' ').count()..];
    let mut flags = match mode.first()? {
        b'r' => 0,
        b'w' => 1 | 0x100 | 0x200,
        b'a' => 1 | 0x100 | 8,
        _ => return None,
    };
    if mode.contains(&b'+') {
        flags = (flags & !3) | 2;
    }
    // "x": a file that is there is not opened (`fopen("inv2424.tmp",
    // "wx") => ret=NULL errno=17 dos=80`, crt2480).
    let letters = mode.split(|&byte| byte == b',').next().unwrap_or(mode);
    if flags & 0x100 != 0 && letters.contains(&b'x') {
        flags |= 0x400;
    }
    Some(flags)
}

/// A stream on `fd` (its translation mode is the descriptor's). Its lock
/// is in the block, behind the FILE (`stream_lock`).
pub(super) fn new_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32) -> u32 {
    let file = alloc(ctx, u64::from(getc_window::FILE_BYTES));
    let _ = memory.write_bytes(file, &[0u8; getc_window::FILE_BYTES as usize]);
    getc_window::new_file(ctx, memory, file);
    // _file at the C library's offset, for code that peeks.
    let _ = memory.write_u32(file + if memory.ptr_size() == 8 { 0x18 } else { 0x10 }, fd as u32);
    window::forget(ctx, file);
    state(ctx, |s| {
        s.streams.insert(file, Stream { fd, ..Stream::default() });
        s.buffers.remove(&file);
    });
    file
}

/// A stream opened with `mode` ("r", "w+b", ...): its buffer knows
/// whether it is for reading alone (#999).
pub(super) fn stream_opened(ctx: &ApiContext, file: u64, mode: &[u8]) {
    let read_only = mode.first() == Some(&b'r') && !mode.contains(&b'+');
    if let Some(file) = heap_block(file) {
        window::forget(ctx, file);
        getc_window::forget(ctx, file);
    }
    with_buffer(ctx, file, |b| *b = streambuf::StreamBuffer { read_only, ..Default::default() });
}

/// Standard stream `index` of the run-time whose call this is: MSVCRT's
/// are its `_iob`'s, so that its printf and puts share a buffer with what
/// the program writes to `stdout` itself (#2878).
pub(super) fn standard_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) -> u32 {
    if invalid::is_msvcrt(ctx, memory) {
        let size = if memory.ptr_size() == 8 { 48 } else { 32 };
        return msvcrt_iob(ctx, memory) + index * size;
    }
    let key = format!("iob{index}");
    if let Some(va) = state(ctx, |s| s.statics.get(&key).copied()) {
        return va;
    }
    let file = new_stream(ctx, memory, index as i32);
    update_stream(ctx, u64::from(file), |s| s.standard = Some(index));
    state(ctx, |s| s.statics.insert(key, file));
    file
}

/// The stream at `file`. A FILE is a block of OTW's heap, all of which
/// is below 4 GiB: a 64-bit program's pointer above is none of them,
/// though its low half may be one (#2247).
pub(super) fn stream(ctx: &ApiContext, file: u64) -> Option<Stream> {
    let file = heap_block(file)?;
    state(ctx, |s| s.streams.get(&file).cloned())
}

pub(super) fn update_stream(ctx: &ApiContext, file: u64, f: impl FnOnce(&mut Stream)) {
    let Some(file) = heap_block(file) else { return };
    state(ctx, |s| {
        if let Some(stream) = s.streams.get_mut(&file) {
            f(stream);
        }
    });
}

/// Whether what is written to stream `file` goes to the kernel's log as
/// it is: stderr, its descriptor and standard handle the process's own,
/// with no console (`fd_write`). `fputc` to it by the thread that has its
/// lock (`stream_lock`) is then answered without the process's lock
/// (`lockless::heap_call`, #220) until the thread gives the stream's back
/// or one of those changes (`forget_log_stream`).
pub(super) fn writes_to_log(ctx: &ApiContext, file: u64) -> bool {
    stream(ctx, file).is_some_and(|s| s.fd == 2)
        && matches!(fd_of(ctx, 2), Some(Fd::Std(2)))
        && !crate::win32::dlls::registry::console().is_console(ctx, crate::win32::console_base::STD_ERROR)
}

/// What decides where stderr goes changed (a stream or descriptor closed
/// or reopened, a standard handle set, a console attached): `fputc` takes
/// the lock again until it finds out anew.
pub fn forget_log_stream(ctx: &ApiContext) {
    ctx.shared.borrow().heap.set_log_stream(0, 0);
}

/// Whether stream `file` has a buffer (#999): one on a file of the
/// process's own (not a pipe or the console, whose writes OTW passes on
/// as they come), and a standard stream as `streambuf::standard_buffered`
/// says by where its descriptor goes (#1019).
pub(super) fn buffered(ctx: &ApiContext, file: u64, stream: &Stream) -> bool {
    if (0..=2).contains(&stream.fd) {
        let Some(target) = std_target(ctx, stream.fd) else { return false };
        return with_buffer(ctx, file, |b| streambuf::standard_buffered(stream.fd, target, stream.msvcrt, b));
    }
    matches!(fd_of(ctx, stream.fd), Some(Fd::File(handle)) if ctx.shared.borrow().files.contains_key(&handle))
}

/// Where standard descriptor `fd` goes (#1019): a file or a pipe, a
/// character device (the console, NUL), or OTW's log in place of a
/// console the process has not got.
fn std_target(ctx: &ApiContext, fd: i32) -> Option<streambuf::StdTarget> {
        Some(match fd_of(ctx, fd)? {
        Fd::Std(n) => {
            let handle = [crate::win32::console_base::STD_INPUT, crate::win32::console_base::STD_OUTPUT, crate::win32::console_base::STD_ERROR][n.min(2) as usize];
            if crate::win32::dlls::registry::console().is_console(ctx, handle) {
                streambuf::StdTarget::Console
            } else {
                streambuf::StdTarget::Log
            }
        }
        Fd::File(handle) if crate::win32::dlls::registry::console().is_console(ctx, handle) || crt::is_null_handle(ctx, handle) => streambuf::StdTarget::Console,
        Fd::File(_) => streambuf::StdTarget::File,
    })
}

/// `_isatty`: whether descriptor `fd` is a character device, as the
/// run-time's answer (64, its `FDEV` bit; Windows Server 2025 and 2022,
/// probe999.c `std1019`): the console (OTW's log stands for one), NUL;
/// not a file or a pipe, whichever descriptor it is (#1019).
pub(super) fn isatty(ctx: &ApiContext, fd: i32) -> u64 {
    let device = match fd_of(ctx, fd) {
        Some(Fd::Std(_)) => true,
        Some(Fd::File(handle)) => crate::win32::dlls::registry::console().is_console(ctx, handle) || crt::is_null_handle(ctx, handle),
        None => false,
    };
    if device { 64 } else { 0 }
}

/// Stream `file`'s buffer, changed by `f`. (A pointer above 4 GiB is no
/// stream of OTW's: `f` gets an empty buffer that is not kept, and the
/// stream at its low half keeps its own, #2247.)
pub(super) fn with_buffer<R>(ctx: &ApiContext, file: u64, f: impl FnOnce(&mut streambuf::StreamBuffer) -> R) -> R {
    match heap_block(file) {
        Some(file) => state(ctx, |s| f(s.buffers.entry(file).or_default())),
        None => f(&mut streambuf::StreamBuffer::default()),
    }
}

/// Write what waits in stream `file`'s buffer to its descriptor, in the
/// mode the descriptor has now (#999: Windows' `fputs("a\n")`,
/// `_setmode(_O_BINARY)`, `fputs("b\n")`, `_setmode(_O_TEXT)`,
/// `fclose` writes both with CR LF). Whether it all went.
pub(super) fn flush_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> bool {
    let waiting = with_buffer(ctx, file, |b| core::mem::take(&mut b.write));
    if waiting.is_empty() {
        return true;
    }
    let Some(stream) = stream(ctx, file) else { return false };
    if fd_write(ctx, memory, stream.fd, &waiting) == Some(waiting.len()) {
        return true;
    }
    update_stream(ctx, file, |s| s.error = true);
    false
}

/// Write every stream's buffer (fflush(NULL), _flushall, and the
/// process's end: exit, _exit and ExitProcess write them on Windows,
/// TerminateProcess not, #999).
pub(crate) fn flush_streams(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let mut files: Vec<u32> = state(ctx, |s| s.buffers.iter().filter(|(_, b)| !b.write.is_empty()).map(|(&va, _)| va).collect());
    files.sort_unstable();
    for file in files {
        flush_stream(ctx, memory, u64::from(file));
    }
}

/// A write to a stream that has read ahead (one for update written to
/// without fseek): the descriptor back where the program is first.
fn drop_read_ahead(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) {
    if with_buffer(ctx, file, |b| b.left()) > 0 {
        stream_seek(ctx, memory, file, 0, 1);
    }
}

pub(super) fn stream_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, bytes: &[u8]) -> Option<usize> {
    let stream = stream(ctx, file)?;
    // A standard stream with no handle (#1224): printf, puts, fputs and
    // fprintf answer as if written, the stream's error set (Windows: EBADF,
    // fflush -1); OTW's log keeps it (`fd_write`).
    if std_lost(ctx, stream.fd) {
        let _ = fd_write(ctx, memory, stream.fd, bytes);
        update_stream(ctx, file, |s| s.error = true);
        return Some(bytes.len());
    }
    let direct = !buffered(ctx, file, &stream) || fd_mode(ctx, stream.fd).unicode() || with_buffer(ctx, file, |b| b.unbuffered);
    if direct {
        if !flush_stream(ctx, memory, file) {
            return None;
        }
        drop_read_ahead(ctx, memory, file);
        let written = fd_write(ctx, memory, stream.fd, bytes);
        if written.is_none() {
            update_stream(ctx, file, |s| s.error = true);
        }
        return written;
    }
    drop_read_ahead(ctx, memory, file);
    for out in with_buffer(ctx, file, |b| b.plan_write(bytes)) {
        let (streambuf::Out::Flush(part) | streambuf::Out::Direct(part)) = out;
        if fd_write(ctx, memory, stream.fd, &part) != Some(part.len()) {
            update_stream(ctx, file, |s| s.error = true);
            return None;
        }
    }
    Some(bytes.len())
}

/// Fill stream `file`'s buffer from descriptor `fd`: whether any text
/// came. In text mode a Ctrl+Z ends the fill's text (the descriptor has
/// read past it all the same); the next fill goes on from there unless
/// the descriptor stopped there for good (a read that begins with one,
/// or one after the Ctrl+Z before the descriptor is positioned).
fn fill_buffer(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, fd: i32) -> bool {
    let size = with_buffer(ctx, file, |b| b.fill_size());
    let translated = fd_mode(ctx, fd) == textmode::Mode::Text;
    let (text, raw) = if translated {
        fd_read_text(ctx, memory, fd, size).unwrap_or_default()
    } else {
        let raw = fd_read_raw(ctx, memory, fd, size).unwrap_or_default();
        (raw.clone(), raw)
    };
    let ended = translated && state(ctx, |s| s.fd_text.get(&fd).is_some_and(|t| t.ended));
    let came = !text.is_empty();
    with_buffer(ctx, file, |b| b.filled(text, raw.last() == Some(&b'\r'), ended, translated));
    came
}

/// A read from a stream with a buffer (#999), as Windows' fread: what is
/// left of the last fill, then as many whole buffers as are asked
/// straight from the descriptor, then from a fill.
fn buffered_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, fd: i32, out: &mut Vec<u8>, length: usize) -> bool {
    flush_stream(ctx, memory, file);
    while out.len() < length {
        let need = length - out.len();
        let (left, size) = with_buffer(ctx, file, |b| (b.left(), b.fill_size()));
        if left > 0 {
            out.extend_from_slice(with_buffer(ctx, file, |b| b.take(need).to_vec()).as_slice());
            continue;
        }
        if need >= size {
            let more = fd_read(ctx, memory, fd, need - need % size).unwrap_or_default();
            if more.is_empty() {
                return false;
            }
            out.extend_from_slice(&more);
            continue;
        }
        if !fill_buffer(ctx, memory, file, fd) {
            return false;
        }
    }
    true
}

/// The next byte of stream `file` when it is at hand: one pushed back
/// (ungetc), or the next of its buffer's fill with nothing waiting to be
/// written. None: `stream_read` has to get it (a fill, the file's end, a
/// standard stream, a pipe or the console). What `fgetc` and `fgets` take
/// a byte at a time (#3007: Visual C++'s `std::ifstream` reads a file
/// with one `fgetc` and one `ungetc` for each character; 1.1 million
/// `fgetc` for LibreOffice's English dictionary), without the copies of
/// the stream's state a read of any length makes.
pub(super) fn ready_byte(ctx: &ApiContext, file: u64) -> Option<u8> {
    let key = heap_block(file)?;
    state(ctx, |s| {
        let stream = s.streams.get_mut(&key)?;
        if stream.fd <= 2 {
            return None;
        }
        if let Some(byte) = stream.pushed.pop() {
            return Some(byte);
        }
        let buffer = s.buffers.get_mut(&key)?;
        if !buffer.write.is_empty() {
            return None;
        }
        buffer.take(1).first().copied()
    })
}

pub(super) fn stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, length: usize) -> Vec<u8> {
    let Some(stream) = stream(ctx, file) else { return Vec::new() };
    if buffered(ctx, file, &stream) {
        let mut pushed = stream.pushed.clone();
        let mut out: Vec<u8> = Vec::new();
        while out.len() < length {
            match pushed.pop() {
                Some(b) => out.push(b),
                None => break,
            }
        }
        let whole = buffered_read(ctx, memory, file, stream.fd, &mut out, length);
        let failed = io_failed(ctx);
        update_stream(ctx, file, |s| {
            s.pushed = pushed;
            // A read a lock refused is an error, not the file's end
            // (#1179): a fill reads a whole buffer, so a lock anywhere in
            // it refuses even bytes before the lock (lock1179.c).
            if failed {
                s.error = true;
            } else if !whole {
                s.eof = true;
            }
        });
        return out;
    }
    let mut out: Vec<u8> = Vec::new();
    let mut pushed = stream.pushed.clone();
    while out.len() < length {
        match pushed.pop() {
            Some(b) => out.push(b),
            None => break,
        }
    }
    if out.len() < length {
        let more = fd_read(ctx, memory, stream.fd, length - out.len()).unwrap_or_default();
        let mut more_came = !more.is_empty();
        out.extend_from_slice(&more);
        // A pipe gives what its writer has written so far: a short read of
        // it is not its end (a `_popen` stream, a standard input a parent
        // gave a pipe); only an empty one is. Nor is a text-mode read
        // made shorter by its CR LFs (#942).
        let text = fd_mode(ctx, stream.fd) == textmode::Mode::Text && matches!(fd_of(ctx, stream.fd), Some(Fd::File(_)));
        while more_came && out.len() < length && (text || is_pipe(ctx, stream.fd)) {
            let more = fd_read(ctx, memory, stream.fd, length - out.len()).unwrap_or_default();
            more_came = !more.is_empty();
            out.extend_from_slice(&more);
        }
    }
    let eof = out.len() < length;
    let failed = io_failed(ctx);
    update_stream(ctx, file, |s| {
        s.pushed = pushed;
        // (A console read that was cancelled: ferror 1, feof 0,
        // `conread2633.c`.)
        if failed {
            s.error = true;
        } else if eof {
            s.eof = true;
        }
    });
    out
}

/// Whether descriptor `fd` is an end of a pipe (a handle that is not one of
/// the process's own files).
pub(super) fn is_pipe(ctx: &ApiContext, fd: i32) -> bool {
    match fd_of(ctx, fd) {
        Some(Fd::File(handle)) => handle != 0 && !ctx.shared.borrow().files.contains_key(&handle) && !crt::is_null_handle(ctx, handle),
        _ => false,
    }
}

/// `ungetc`: put the low byte of `c` back into stream `file`'s buffer
/// before its place (or in front of the stream when it has no fill);
/// None for EOF (`-1`) or at the start of a fill (#3085).
pub(super) fn stream_ungetc(ctx: &ApiContext, file: u64, c: u32) -> Option<u8> {
    if c == u32::MAX {
        return None;
    }
    let byte = c as u8;
    let stream = stream(ctx, file)?;
    if buffered(ctx, file, &stream) && stream.pushed.is_empty() {
        match with_buffer(ctx, file, |b| b.unget(byte)) {
            Some(true) => {
                update_stream(ctx, file, |s| s.eof = false);
                return Some(byte);
            }
            Some(false) => return None,
            None => with_buffer(ctx, file, |b| b.made |= !b.unbuffered),
        }
    }
    update_stream(ctx, file, |s| {
        s.pushed.push(byte);
        s.eof = false;
    });
    Some(byte)
}

pub(super) fn stream_seek(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, offset: i64, whence: u32) -> Option<u64> {
    let stream = stream(ctx, file)?;
    let Fd::File(handle) = fd_of(ctx, stream.fd)? else { return None };
    // (What waits is written first; from where the program is, its
    // position as ftell works it out, #999.)
    flush_stream(ctx, memory, file);
    let is_buffered = buffered(ctx, file, &stream);
    let (offset, whence) = if whence != 1 {
        (offset, whence)
    } else if is_buffered {
        (stream_tell(ctx, file)? as i64 + offset, 0)
    } else {
        (offset - stream.pushed.len() as i64, 1)
    };
    if is_buffered && stream.pushed.is_empty() && fd_mode(ctx, stream.fd) == textmode::Mode::Binary && !crt::is_null_handle(ctx, handle) {
        let target = match whence {
            0 => u64::try_from(offset).ok(),
            2 => crt::file_size(ctx, handle).and_then(|end| end.checked_add_signed(offset)),
            _ => None,
        };
        if let (Some(at), Some(target)) = (crt::seek_file(ctx, handle, 0, 1), target) {
            if with_buffer(ctx, file, |b| b.seek_within(at, target)) {
                fd_positioned(ctx, stream.fd);
                update_stream(ctx, file, |s| s.eof = false);
                return Some(target);
            }
        }
    }
    let position = crt::seek_file(ctx, handle, offset, whence)?;
    fd_positioned(ctx, stream.fd);
    with_buffer(ctx, file, |b| b.positioned());
    update_stream(ctx, file, |s| {
        s.pushed.clear();
        s.eof = false;
    });
    Some(position)
}

pub(super) fn stream_tell(ctx: &ApiContext, file: u64) -> Option<u64> {
    let stream = stream(ctx, file)?;
    let Fd::File(handle) = fd_of(ctx, stream.fd)? else { return Some(0) };
    let position = crt::seek_file(ctx, handle, 0, 1)?;
    // (As the run-time's _lseek: a Ctrl+Z read no longer ends the file.)
    fd_positioned(ctx, stream.fd);
    if buffered(ctx, file, &stream) {
        let text = fd_mode(ctx, stream.fd) == textmode::Mode::Text;
        // (Asked first: the buffer is looked at where it is, not copied.)
        let end = crt::file_size(ctx, handle).unwrap_or(position);
        let position = with_buffer(ctx, file, |b| if b.write.is_empty() { b.read_position(position, end, text) } else { b.write_position(position, text) });
        return Some(position.saturating_sub(stream.pushed.len() as u64));
    }
    Some(position.saturating_sub(stream.pushed.len() as u64))
}

/// `_close` and `fclose`: as `close_fd`, but a descriptor of a handle that
/// is not one of the process's files (a pipe's end `_open_osfhandle` took,
/// as CPython's `subprocess` does with each end it keeps) is closed with
/// CloseHandle, as the run-time does; false (EBADF) when that fails.
/// Before, the pipe stayed open: `_close` said EBADF, and a child reading
/// its standard input never saw it end (#1913).
pub(super) fn close_fd_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32) -> bool {
    let handle = match fd_of(ctx, fd) {
        Some(Fd::File(handle)) if is_pipe(ctx, fd) => handle,
        _ => return close_fd(ctx, fd),
    };
    forget_log_stream(ctx);
    let shared = state(ctx, |s| {
        s.fd_text.remove(&fd);
        s.fds.remove(&fd);
        s.fds.values().any(|other| *other == Fd::File(handle))
    });
    if shared {
        return true;
    }
    // (A pipe end is `ipc`'s; another kind of handle, the call's.)
    match crate::win32::ipc::call(ctx, memory, "CloseHandle", &[u64::from(handle)]) {
        Some(outcome) => outcome.value != 0,
        None => win32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[handle]) != 0,
    }
}

pub(super) fn close_fd(ctx: &ApiContext, fd: i32) -> bool {
    forget_log_stream(ctx);
    // (The handle, and whether another descriptor still has it.)
    let removed = state(ctx, |s| {
        s.fd_text.remove(&fd);
        s.fds.remove(&fd).map(|gone| (gone, s.fds.values().any(|other| *other == gone)))
    });
    match removed {
        // A descriptor `_dup` made shares the file with the one it was
        // made from (and its position, as the duplicated handle does on
        // Windows): the file stays open until the last is closed.
        // libxml2 opens a file, dups the descriptor and closes the first;
        // the file was closed under the second and every read of
        // LibreOffice's help files failed with EBADF (#482).
        Some((Fd::File(_), true)) => true,
        Some((Fd::File(handle), false)) => {
            // As CloseHandle: the handle's path and the locks of its open
            // file (when no duplicate keeps it) go with it (#1179).
            let pid = ctx.shared.borrow().pid;
            crate::win32::locks::with(|locks| locks.release(pid, Some(handle)));
            crate::win32::shares::release(pid, Some(handle));
            let closed = crt::close_file(ctx, handle);
            ctx.shared.borrow_mut().file_paths.remove(&handle);
            closed
        }
        Some((Fd::Std(_), _)) => true,
        None => (0..=2).contains(&fd),
    }
}

/// A path (or other text the C library keeps as OTW does, in UTF-8): a
/// wide one whole, a narrow one from the code page (#706).
pub(super) fn path_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u8> {
    if wide {
        crt::wide_path(&wstr(memory, va))
    } else {
        let bytes = cstr(memory, va);
        crt::path_in(ctx, memory, bytes)
    }
}
