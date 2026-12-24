//! Tests of descriptors and streams: standard error's lines, opening,
//! appending and failures.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{Sparse, errno_of, on_drive};
use super::*;

#[test]
fn a_program_s_stderr_reaches_the_log_a_whole_line_at_a_time() {
    // #366: VLC's log came a character a call, and a line of the
    // runner's own, written by another thread between two of them,
    // cut "Decoder wait done" in two. Each completed line is now one
    // write, so a diagnostic falls between lines.
    let gather = StderrLines::new();
    let log = std::cell::RefCell::new(Vec::<u8>::new());
    let sink = |bytes: &[u8]| {
        log.borrow_mut().extend_from_slice(bytes);
        Some(())
    };
    let text = b"main input debug: Decoder wait done in 2646 ms\n";
    for (i, c) in text.iter().enumerate() {
        gather.write(&[*c], sink).unwrap();
        if i == 23 {
            // The runner's diagnostic, a whole line under stderr's lock.
            log.borrow_mut().extend_from_slice(b"[gl frames] draws are whole rectangles in integers\n");
        }
    }
    let log = String::from_utf8(log.into_inner()).unwrap();
    assert_eq!(log, "[gl frames] draws are whole rectangles in integers\nmain input debug: Decoder wait done in 2646 ms\n");
}

#[test]
fn several_lines_in_one_write_go_out_together_and_the_rest_waits_for_its_end() {
    let gather = StderrLines::new();
    let mut writes = Vec::new();
    gather.write(b"one\r\ntwo\nthr", |b| { writes.push(b.to_vec()); Some(()) }).unwrap();
    assert_eq!(writes, [b"one\ntwo\n".to_vec()]);
    gather.write(b"ee", |_| panic!("no line ended")).unwrap();
    // The program ends: its last words without a line break.
    gather.flush(|b| { writes.push(b.to_vec()); Some(()) }).unwrap();
    assert_eq!(writes[1], b"three\n");
    gather.flush(|_| panic!("nothing is left")).unwrap();
}

#[test]
fn standard_output_goes_to_the_pipe_a_parent_gave() {
    // A console program started with its output on a pipe: printf
    // (the C library's standard output) writes there; standard input
    // reads the other pipe until its writer is gone.
    use crate::win32::kobj::{self, Object};
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let (output, input, reader, writer) = kobj::with(|k| {
        let out = k.new_pipe("");
        let inp = k.new_pipe("");
        for pipe in [out, inp] {
            // (As CreatePipe(0) makes them: a write of the C runtime waits
            // for room as WriteFile does, #1581.)
            let p = k.pipes.get_mut(&pipe).unwrap();
            p.connected = true;
            p.sizes = [4096; 2];
        }
        (k.create(pid, Object::PipeEnd { pipe: out, side: 1 }).unwrap(), k.create(pid, Object::PipeEnd { pipe: inp, side: 0 }).unwrap(), k.create(pid, Object::PipeEnd { pipe: out, side: 0 }).unwrap(), k.create(pid, Object::PipeEnd { pipe: inp, side: 1 }).unwrap())
    });
    ctx.shared.borrow_mut().std_handles = [input, output, output];
    assert_eq!(fd_write(&ctx, &mut crate::win32::heap::NoGuestMemory, 1, b"printed"), Some(7));
    assert_eq!(crate::win32::ipc::pipe_read(&ctx, &mut crate::win32::heap::NoGuestMemory, reader, 64), Some(Ok(b"printed".to_vec())));
    assert_eq!(crate::win32::ipc::pipe_write(&ctx, writer, b"typed"), Some(Ok(5)));
    kobj::with(|k| k.close(pid, writer));
    assert_eq!(fd_read(&ctx, &mut crate::win32::heap::NoGuestMemory, 0, 64), Some(b"typed".to_vec()));
    assert_eq!(fd_read(&ctx, &mut crate::win32::heap::NoGuestMemory, 0, 64), Some(Vec::new()), "the end of the input");
}

#[test]
fn the_find_functions_are_the_ucrts_too() {
    // #482: LibreOffice imports them from api-ms-win-crt-filesystem.
    let (ctx, mut m) = on_drive("find");
    for name in ["_findfirst64i32", "_wfindfirst64i32", "_findnext64i32", "_wfindnext64i32", "_findclose"] {
        assert!(arg_count(name).is_some(), "{name}");
    }
    m.write_bytes(0x200, b"C:\\EXISTS.TXT\0").unwrap();
    let handle = call(&ctx, &mut m, "_findfirst64i32", &[0x200, 0x1000]).unwrap().wide.unwrap();
    assert_ne!(handle, u64::MAX);
    assert_eq!(m.read_bytes(0x1000 + 36, 11).unwrap(), b"EXISTS.TXT\0");
    assert_eq!(call(&ctx, &mut m, "_findnext64i32", &[handle, 0x1000]).unwrap().wide, Some(u64::MAX), "nothing more");
    assert_eq!(call(&ctx, &mut m, "_findclose", &[handle]).unwrap().wide, Some(0));
    m.write_bytes(0x200, b"C:\\MISSING.TXT\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "_findfirst64i32", &[0x200, 0x1000]).unwrap().wide, Some(u64::MAX));
}

#[test]
fn wsopen_opens_a_binary_file_as_ffmpeg_reads_it() {
    // #2001: FFmpeg's file protocol opens with _wsopen(path, _O_RDONLY |
    // _O_BINARY | _O_NOINHERIT, _SH_DENYNO, 0666), reads its probe and
    // seeks back. Stubbed, _wsopen answered 0 (standard input) and OBS's
    // PNGs were "Invalid data found when processing input".
    let (ctx, mut m) = on_drive("wsopen");
    let root = crate::win32::crt::drive_root();
    let png: Vec<u8> = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\r\n\x1a\nend".to_vec();
    std::fs::write(root.join("OVERFLOW.PNG"), &png).unwrap();
    m.write_bytes(0x200, b"C:\\OVERFLOW.PNG\0").unwrap();
    let wide: Vec<u8> = "C:\\OVERFLOW.PNG\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x300, &wide).unwrap();
    for (name, path) in [("_sopen", 0x200u64), ("_wsopen", 0x300)] {
        assert_eq!(arg_count(name), Some(4));
        let fd = call(&ctx, &mut m, name, &[path, 0x8080, 0x40, 0o666]).unwrap().wide.unwrap();
        assert!(fd > 2, "{name}: a descriptor of its own, not a standard one: {fd}");
        for _ in 0..2 {
            assert_eq!(call(&ctx, &mut m, "_read", &[fd, 0x1000, 2048]).unwrap().wide, Some(png.len() as u64), "{name}");
            assert_eq!(m.read_bytes(0x1000, png.len()).unwrap(), png, "{name}: the bytes as they are, untranslated");
            assert_eq!(call(&ctx, &mut m, "_lseeki64", &[fd, 0, 0]).unwrap().wide, Some(0), "{name}");
        }
        assert_eq!(call(&ctx, &mut m, "_close", &[fd]).unwrap().wide, Some(0));
    }
    m.write_bytes(0x200, b"C:\\MISSING.PNG\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "_sopen", &[0x200, 0x8080, 0x40, 0o666]).unwrap().wide, Some(u64::MAX), "a missing file: -1");
}

#[test]
fn sopen_dispatch_opens_as_sopen_s() {
    // #482: LibreOffice 26.8's inlined _sopen_s calls the narrow one;
    // stubbed, it ended the process in terminate().
    let (ctx, mut m) = on_drive("sopen");
    m.write_bytes(0x200, b"C:\\EXISTS.TXT\0").unwrap();
    let wide: Vec<u8> = "C:\\EXISTS.TXT\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x300, &wide).unwrap();
    for (name, path) in [("_sopen_dispatch", 0x200u64), ("_wsopen_dispatch", 0x300)] {
        assert_eq!(arg_count(name), Some(6));
        // (path, _O_RDONLY | _O_BINARY, _SH_DENYNO, 0, &fd, secure)
        assert_eq!(call(&ctx, &mut m, name, &[path, 0x8000, 0x40, 0, 0x400, 1]).unwrap().wide, Some(0), "{name}");
        let fd = m.read_u32(0x400).unwrap();
        assert_eq!(call(&ctx, &mut m, "_read", &[fd as u64, 0x500, 4]).unwrap().wide, Some(1));
        assert_eq!(call(&ctx, &mut m, "_close", &[fd as u64]).unwrap().wide, Some(0));
    }
}

#[test]
fn a_stream_opened_to_append_writes_at_the_end_whatever_fseek_did() {
    // #580: "a" and "a+" (and _O_APPEND) write every time at the end.
    let (ctx, mut m) = on_drive("append");
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    m.write_bytes(0x200, b"C:\\EXISTS.TXT\0").unwrap();
    m.write_bytes(0x300, b"a\0").unwrap();
    m.write_bytes(0x380, b"a+\0").unwrap();
    let write = |m: &mut Sparse, stream: u64, text: &[u8]| {
        m.write_bytes(0x500, text).unwrap();
        assert_eq!(call(&ctx, m, "fwrite", &[0x500, 1, text.len() as u64, stream]).unwrap().wide, Some(text.len() as u64));
    };
    let file = call(&ctx, &mut m, "fopen", &[0x200, 0x300]).unwrap().wide.unwrap();
    assert_ne!(file, 0);
    write(&mut m, file, b"1");
    assert_eq!(call(&ctx, &mut m, "fseek", &[file, 0, 0]).unwrap().wide, Some(0));
    write(&mut m, file, b"2");
    assert_eq!(call(&ctx, &mut m, "fclose", &[file]).unwrap().wide, Some(0));
    assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"x12");
    // "a+": reads where it seeks, writes at the end.
    let file = call(&ctx, &mut m, "fopen", &[0x200, 0x380]).unwrap().wide.unwrap();
    assert_eq!(call(&ctx, &mut m, "fseek", &[file, 0, 0]).unwrap().wide, Some(0));
    assert_eq!(call(&ctx, &mut m, "fread", &[0x600, 1, 1, file]).unwrap().wide, Some(1));
    assert_eq!(m.read_bytes(0x600, 1).unwrap(), b"x");
    write(&mut m, file, b"3");
    assert_eq!(call(&ctx, &mut m, "fclose", &[file]).unwrap().wide, Some(0));
    assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"x123");
    // _open(_O_WRONLY | _O_APPEND), _lseek to the start, _write.
    let fd = call(&ctx, &mut m, "_open", &[0x200, 0x9, 0]).unwrap().wide.unwrap();
    assert_ne!(fd, u64::MAX);
    assert_eq!(call(&ctx, &mut m, "_lseek", &[fd, 0, 0]).unwrap().wide, Some(0));
    m.write_bytes(0x500, b"4").unwrap();
    assert_eq!(call(&ctx, &mut m, "_write", &[fd, 0x500, 1]).unwrap().wide, Some(1));
    assert_eq!(call(&ctx, &mut m, "_close", &[fd]).unwrap().wide, Some(0));
    assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"x1234");
    // Without _O_APPEND: where it seeks.
    let fd = call(&ctx, &mut m, "_open", &[0x200, 0x1, 0]).unwrap().wide.unwrap();
    m.write_bytes(0x500, b"X").unwrap();
    assert_eq!(call(&ctx, &mut m, "_write", &[fd, 0x500, 1]).unwrap().wide, Some(1));
    assert_eq!(call(&ctx, &mut m, "_close", &[fd]).unwrap().wide, Some(0));
    assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"X1234");
}

/// CPython's `subprocess` keeps each pipe end as a descriptor
/// (`msvcrt.open_osfhandle`) and closes it with `_close`: the run-time
/// closes the handle, so the reader sees the end of the pipe; `_close`
/// said EBADF and left the pipe open, and `communicate` failed or a child
/// waited for its input forever (#1913).
#[test]
fn closing_a_descriptor_of_a_pipe_end_closes_the_pipe() {
    use crate::win32::kobj::{self, Object};
    let (ctx, mut m) = on_drive("pipeclose");
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let (reader, writer) = kobj::with(|k| {
        let pipe = k.new_pipe("");
        let p = k.pipes.get_mut(&pipe).unwrap();
        p.connected = true;
        p.sizes = [4096; 2];
        (k.create(pid, Object::PipeEnd { pipe, side: 0 }).unwrap(), k.create(pid, Object::PipeEnd { pipe, side: 1 }).unwrap())
    });
    let value = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap();
    let read_fd = value(&ctx, &mut m, "_open_osfhandle", &[u64::from(reader), 0x8000]);
    let write_fd = value(&ctx, &mut m, "_open_osfhandle", &[u64::from(writer), 0x8001]);
    m.write_bytes(0x300, b"piped").unwrap();
    assert_eq!(value(&ctx, &mut m, "_write", &[write_fd, 0x300, 5]), 5);
    assert_eq!(value(&ctx, &mut m, "_close", &[write_fd]), 0);
    assert_eq!(value(&ctx, &mut m, "_read", &[read_fd, 0x400, 64]), 5);
    assert_eq!(m.read_bytes(0x400, 5).unwrap(), b"piped");
    assert_eq!(value(&ctx, &mut m, "_read", &[read_fd, 0x400, 64]), 0, "the writer is gone: the end of the pipe");
    assert_eq!(value(&ctx, &mut m, "_close", &[read_fd]), 0);
    assert!(kobj::with(|k| k.get(pid, reader).is_none()), "the handle is closed");
    assert_eq!(value(&ctx, &mut m, "_close", &[read_fd]), u64::MAX);
    assert_eq!(errno_of(&ctx, &mut m).0, 9, "EBADF");
}

/// A worker thread (2) of a 64-bit process: it comes off the CPU when it
/// waits.
struct Worker(Vec<u8>);
impl GuestMemory for Worker {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        2
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
}

/// `_read` of an empty pipe whose writer is still there comes off the CPU
/// (the call made again), as ReadFile's wait does, instead of waiting in
/// the call with every other thread of the process stopped: CPython's
/// `communicate` reads the child's output on threads of its own while
/// the first writes the child's input (#1913).
#[test]
fn reading_an_empty_pipe_lets_the_other_threads_run() {
    use crate::win32::kobj::{self, Object};
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let mut m = Worker(vec![0; 0x1000]);
    let (reader, writer) = kobj::with(|k| {
        let pipe = k.new_pipe("");
        let p = k.pipes.get_mut(&pipe).unwrap();
        p.connected = true;
        p.sizes = [4096; 2];
        (k.create(pid, Object::PipeEnd { pipe, side: 0 }).unwrap(), k.create(pid, Object::PipeEnd { pipe, side: 1 }).unwrap())
    });
    let fd = call(&ctx, &mut m, "_open_osfhandle", &[u64::from(reader), 0x8000]).unwrap().wide.unwrap();
    call(&ctx, &mut m, "_read", &[fd, 0x400, 64]);
    assert!(ctx.shared.borrow().sync.waits.contains_key(&2), "off the CPU, waiting to be run again");
    ctx.shared.borrow_mut().sync.waits.clear();
    assert_eq!(crate::win32::ipc::pipe_write(&ctx, writer, b"out"), Some(Ok(3)));
    assert_eq!(call(&ctx, &mut m, "_read", &[fd, 0x400, 64]).unwrap().wide, Some(3));
    assert_eq!(m.read_bytes(0x400, 3).unwrap(), b"out");
    kobj::with(|k| k.close(pid, writer));
    assert_eq!(call(&ctx, &mut m, "_read", &[fd, 0x400, 64]).unwrap().wide, Some(0), "the end of the pipe, at once");
    assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
}

#[test]
fn a_duplicated_descriptor_keeps_the_file_open() {
    // #482: libxml2 opens a file, dups the descriptor, closes the first
    // and reads the second: LibreOffice's help files read as EBADF.
    let (ctx, mut m) = on_drive("dup");
    let wide: Vec<u8> = "C:\\EXISTS.TXT\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x200, &wide).unwrap();
    let first = call(&ctx, &mut m, "_wopen", &[0x200, 0x8000, 0x1B6]).unwrap().wide.unwrap();
    assert_ne!(first, u64::MAX);
    let second = call(&ctx, &mut m, "_dup", &[first]).unwrap().wide.unwrap();
    assert_ne!(second, first);
    assert_eq!(call(&ctx, &mut m, "_close", &[first]).unwrap().wide, Some(0));
    assert_eq!(call(&ctx, &mut m, "_read", &[second, 0x400, 16]).unwrap().wide, Some(1));
    assert_eq!(m.read_bytes(0x400, 1).unwrap(), b"x");
    assert_eq!(call(&ctx, &mut m, "_close", &[second]).unwrap().wide, Some(0));
    assert_eq!(call(&ctx, &mut m, "_read", &[second, 0x400, 16]).unwrap().wide, Some(u64::MAX), "closed");
}

#[test]
fn a_failed_open_sets_errno_and_doserrno_from_the_win32_error() {
    // #160: VLC's first start logged "cannot open config file
    // (...vlcrc): No error".
    let (ctx, mut m) = on_drive("open");
    m.write_bytes(0x100, b"C:\\MISSING.TXT\0").unwrap();
    m.write_bytes(0x180, b"r\0").unwrap();
    let wide: Vec<u8> = "C:\\MISSING.TXT\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x200, &wide).unwrap();
    let wmode: Vec<u8> = "rt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x280, &wmode).unwrap();
    for (function, args) in [
        ("fopen", vec![0x100, 0x180]),
        ("_wfopen", vec![0x200, 0x280]),
        ("_fsopen", vec![0x100, 0x180, 0]),
        ("_open", vec![0x100, 0, 0]),
        ("_wopen", vec![0x200, 0x4000, 0]),
    ] {
        call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
        let result = call(&ctx, &mut m, function, &args).unwrap().wide.unwrap();
        assert!(result == 0 || result == u64::MAX, "{function} failed");
        assert_eq!(errno_of(&ctx, &mut m), (ENOENT, 2), "{function}");
    }
    // _sopen_s gives the errno back too, and -1 as the descriptor.
    call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
    assert_eq!(call(&ctx, &mut m, "_sopen_s", &[0x300, 0x100, 0, 0x40, 0]).unwrap().wide, Some(ENOENT as u64));
    assert_eq!(m.read_u32(0x300), Some(u32::MAX));
    assert_eq!(errno_of(&ctx, &mut m), (ENOENT, 2));
    // Creating a file that must not exist (_O_CREAT | _O_EXCL).
    m.write_bytes(0x400, b"C:\\EXISTS.TXT\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "_open", &[0x400, 0x0501, 0x180]).unwrap().wide, Some(u64::MAX));
    assert_eq!(errno_of(&ctx, &mut m), (17, 80), "EEXIST, ERROR_FILE_EXISTS");
}

#[test]
fn failed_file_calls_set_errno_and_doserrno() {
    let (ctx, mut m) = on_drive("calls");
    m.write_bytes(0x100, b"C:\\MISSING.TXT\0").unwrap();
    m.write_bytes(0x200, b"C:\\DIR\0").unwrap();
    m.write_bytes(0x300, b"C:\\ELSEWHERE.TXT\0").unwrap();
    let mut failing = |function: &str, args: &[u64], expected: (u32, u32)| {
        call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
        call(&ctx, &mut m, "_set_doserrno", &[0]).unwrap();
        assert_eq!(call(&ctx, &mut m, function, args).unwrap().wide, Some(u64::MAX), "{function} failed");
        assert_eq!(errno_of(&ctx, &mut m), expected, "{function}");
    };
    failing("_access", &[0x100, 0], (ENOENT, 2));
    failing("_stat64", &[0x100, 0x1000], (ENOENT, 2));
    failing("remove", &[0x100], (ENOENT, 2));
    failing("rename", &[0x100, 0x300], (ENOENT, 2));
    failing("_mkdir", &[0x200], (17, 183)); // EEXIST, ERROR_ALREADY_EXISTS
    failing("_rmdir", &[0x100], (ENOENT, 2));
}

#[test]
fn removing_a_file_that_is_not_there_in_program_files_is_enoent_for_a_standard_user() {
    // #162: Firefox's updater, unelevated, removes its stale lock file
    // first; anything but ENOENT is "Update already in progress".
    use crate::win32::security::{Sid, Token};
    let (ctx, mut m) = on_drive("protected");
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    std::fs::create_dir_all(root.join("Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(root.join("Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
    ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
    m.write_bytes(0x100, &wide("C:\\Program Files\\Mozilla Firefox/updated.update_in_progress.lock")).unwrap();
    m.write_bytes(0x200, &wide("C:\\Program Files\\Mozilla Firefox\\firefox.exe")).unwrap();
    m.write_bytes(0x300, &wide("C:\\Program Files\\Mozilla Firefox\\gone\\x.lock")).unwrap();
    let mut failing = |function: &str, args: &[u64], expected: (u32, u32)| {
        call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
        assert_eq!(call(&ctx, &mut m, function, args).unwrap().wide, Some(u64::MAX), "{function} failed");
        assert_eq!(errno_of(&ctx, &mut m), expected, "{function}");
    };
    failing("_wremove", &[0x100], (ENOENT, 2));
    failing("_wunlink", &[0x100], (ENOENT, 2));
    // A folder on the way that is not there: ERROR_PATH_NOT_FOUND.
    failing("_wremove", &[0x300], (ENOENT, 3));
    // Renaming one that is not there.
    failing("_wrename", &[0x100, 0x200], (ENOENT, 2));
    // One that is there stays the administrators' to delete.
    failing("_wremove", &[0x200], (13, 5)); // EACCES, ERROR_ACCESS_DENIED
    assert!(root.join("Program Files/Mozilla Firefox/firefox.exe").exists());
    // Opening one that is not there for writing (no _O_CREAT).
    failing("_wopen", &[0x100, 2, 0], (ENOENT, 2));
    // Creating one there is still denied.
    failing("_wopen", &[0x100, 0x102, 0x180], (13, 5));
}

/// What chsize1190.c prints, done here (#1190): `_chsize` (round 0) or
/// `_chsize_s` (round 1) growing, cutting and keeping a file's size, with
/// read-only, write-only, text-mode and appending descriptors and ones
/// not open.
fn chsize1190(ctx: &ApiContext, m: &mut Sparse, root: &std::path::Path, round: u32) -> String {
    use core::fmt::Write as _;
    let path = root.join("CHSIZE.DAT");
    m.write_bytes(0x200, b"C:\\CHSIZE.DAT\0").unwrap();
    let mut out = String::new();
    let value = |m: &mut Sparse, name: &str, args: &[u64]| call(ctx, m, name, args).unwrap().wide.unwrap() as i64;
    let writable = |yes: bool| {
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(!yes);
        std::fs::set_permissions(&path, permissions).unwrap();
    };
    let make = |m: &mut Sparse, flags: u64, size: usize, fill: &[u8]| {
        if path.exists() {
            writable(true);
        }
        std::fs::write(&path, fill.iter().cycle().take(size).copied().collect::<Vec<u8>>()).unwrap();
        value(m, "_open", &[0x200, flags, 0])
    };
    let after = |m: &mut Sparse, out: &mut String, fd: i64| {
        let (size, at) = (value(m, "_filelengthi64", &[fd as u64]), value(m, "_telli64", &[fd as u64]));
        writeln!(out, " size {size}, position {at}").unwrap();
    };
    let cut = |m: &mut Sparse, out: &mut String, what: &str, fd: i64, size: i64| {
        value(m, "_set_errno", &[0]);
        value(m, "_set_doserrno", &[0]);
        let (name, result) = match round {
            0 => ("_chsize", value(m, "_chsize", &[fd as u64, size as u64]) as i32),
            _ => ("_chsize_s", value(m, "_chsize_s", &[fd as u64, size as u64]) as i32),
        };
        let (errno, doserrno) = errno_of(ctx, m);
        write!(out, "{what}: {name}({size}) {result}, errno {errno}, _doserrno {doserrno},").unwrap();
        if fd >= 0 && value(m, "_telli64", &[fd as u64]) >= 0 {
            after(m, out, fd);
        } else {
            out.push('\n');
        }
    };
    let seek = |m: &mut Sparse, fd: i64, at: i64, whence: u64| value(m, "_lseeki64", &[fd as u64, at as u64, whence]);
    let zeros = |m: &mut Sparse, out: &mut String, fd: i64, from: i64, to: i64| {
        let keep = value(m, "_telli64", &[fd as u64]);
        seek(m, fd, from, 0);
        let (mut at, mut bad) = (from, 0i64);
        while at < to {
            let n = value(m, "_read", &[fd as u64, 0x1000, (to - at).min(256) as u64]) as i32;
            if n <= 0 {
                bad = -1;
                break;
            }
            bad += m.read_bytes(0x1000, n as usize).unwrap().iter().filter(|&&b| b != 0).count() as i64;
            at += n as i64;
        }
        let said = match bad {
            0 => "all zero",
            -1 => "short read",
            _ => "not zero",
        };
        writeln!(out, "  bytes {from}-{}: {said}", to - 1).unwrap();
        seek(m, fd, keep, 0);
    };
    let head = |m: &mut Sparse, out: &mut String, fd: i64, n: u64| {
        let keep = value(m, "_telli64", &[fd as u64]);
        seek(m, fd, 0, 0);
        let got = value(m, "_read", &[fd as u64, 0x1000, n]) as i32;
        out.push_str("  first bytes:");
        for byte in m.read_bytes(0x1000, got.max(0) as usize).unwrap() {
            write!(out, " {byte:02x}").unwrap();
        }
        out.push('\n');
        seek(m, fd, keep, 0);
    };
    let close = |m: &mut Sparse, fd: i64| value(m, "_close", &[fd as u64]);
    const RDWR: u64 = 2;
    const BINARY: u64 = 0x8000;
    writeln!(out, "\n== {}", if round == 0 { "_chsize" } else { "_chsize_s" }).unwrap();
    let o = &mut out;
    let fd = make(m, RDWR | BINARY, 10, b"abcdefghij");
    seek(m, fd, 4, 0);
    cut(m, o, "grow 10 to 100, position 4", fd, 100);
    zeros(m, o, fd, 10, 100);
    head(m, o, fd, 12);
    cut(m, o, "same size 100", fd, 100);
    cut(m, o, "shrink to 6, position 4", fd, 6);
    head(m, o, fd, 8);
    seek(m, fd, 50, 0);
    cut(m, o, "shrink to 3, position 50", fd, 3);
    cut(m, o, "grow to 20, position 50", fd, 20);
    zeros(m, o, fd, 3, 20);
    seek(m, fd, 0, 2);
    cut(m, o, "grow to 70000, position at the end 20", fd, 70000);
    zeros(m, o, fd, 20, 70000);
    cut(m, o, "to 0", fd, 0);
    cut(m, o, "size -1", fd, -1);
    cut(m, o, "size -100", fd, -100);
    close(m, fd);

    let fd = make(m, BINARY, 10, b"abcdefghij");
    cut(m, o, "read-only descriptor, grow to 20", fd, 20);
    cut(m, o, "read-only descriptor, shrink to 5", fd, 5);
    cut(m, o, "read-only descriptor, same size 10", fd, 10);
    close(m, fd);

    let fd = make(m, 1 | BINARY, 10, b"abcdefghij");
    cut(m, o, "write-only descriptor, grow to 30", fd, 30);
    cut(m, o, "write-only descriptor, shrink to 5", fd, 5);
    close(m, fd);

    let fd = make(m, RDWR | 0x4000, 4, b"ab\n");
    seek(m, fd, 2, 0);
    cut(m, o, "text descriptor, grow 4 to 12, position 2", fd, 12);
    head(m, o, fd, 12);
    close(m, fd);

    let fd = make(m, RDWR | 8 | BINARY, 10, b"abcdefghij");
    seek(m, fd, 3, 0);
    cut(m, o, "appending descriptor, grow to 25, position 3", fd, 25);
    zeros(m, o, fd, 10, 25);
    cut(m, o, "appending descriptor, shrink to 4", fd, 4);
    close(m, fd);

    let fd = make(m, RDWR | BINARY, 10, b"abcdefghij");
    writable(false);
    cut(m, o, "read-write descriptor of a file made read-only after, grow to 20", fd, 20);
    close(m, fd);
    writable(true);

    cut(m, o, "closed descriptor", fd, 10);
    cut(m, o, "descriptor -1", -1, 10);
    cut(m, o, "descriptor 5000", 5000, 10);
    out
}

#[test]
fn chsize_grows_with_zeros_cuts_and_keeps_the_position_as_on_windows() {
    // #1190: _chsize did nothing. Windows' answers: chsize1190.c, run
    // 50810957067 (Server 2025 and 2022 the same).
    let (ctx, mut m) = on_drive("chsize");
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    let mut ours = String::new();
    for round in 0..2 {
        ours += &chsize1190(&ctx, &mut m, &root, round);
    }
    let windows = include_str!("../testdata/chsize1190-windows.txt");
    let windows = windows.split_once('\n').unwrap().1;
    for (line, (ours, windows)) in ours.lines().zip(windows.lines()).enumerate() {
        assert_eq!(ours, windows, "line {}", line + 2);
    }
    assert_eq!(ours.lines().count(), windows.lines().count());
}

#[test]
fn the_c_runtime_with_no_standard_handles_answers_as_windows_and_a_console_got_later_changes_nothing() {
    // `std1209.c`'s "the C runtime" (#1224): a program started with no
    // standard handles (DETACHED_PROCESS, the UCRT DLL's; the static one
    // and a window program's printed the same). Its standard descriptors
    // are -2 for good: the stream functions answer as if they wrote,
    // errno EBADF; _write, _read, fflush and fgetc fail.
    const WINDOWS: &str = include_str!("../testdata/std1209-windows.txt");
    let section = "== the C runtime, DETACHED_PROCESS, its DLL (/MD), no standard handles";
    let windows: String = WINDOWS
        .lines()
        .skip_while(|l| *l != section)
        .skip(1)
        .take_while(|l| !l.is_empty())
        .filter(|l| l.starts_with("  crt "))
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(!windows.is_empty());
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.std_none = [true; 3];
        shared.crt_no_std = [true; 3];
    }
    let errno_at = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap() as u32;
    let stream = |m: &mut Sparse, i: u64| call(&ctx, m, "__acrt_iob_func", &[i]).unwrap().wide.unwrap();
    let (stdin, stdout, stderr) = (stream(&mut m, 0), stream(&mut m, 1), stream(&mut m, 2));
    m.write_bytes(0x500, b"x\0").unwrap();
    let mut ours = String::new();
    let mut line = |m: &mut Sparse, what: &str, name: &str, args: &[u64]| {
        m.write_u32(errno_at, 0).unwrap();
        let value = if name == "AllocConsole" {
            use crate::kernel::syscall::{Args, SystemCalls};
            let import = crate::win32::ImportName::ByName(name.into());
            u64::from(SystemCalls::call(&ctx, m, "KERNEL32.dll", &import, &Args::narrow(&[]), 0).unwrap().value)
        } else {
            let outcome = call(&ctx, m, name, args).unwrap();
            outcome.wide.unwrap_or(u64::from(outcome.value))
        };
        // (An int's -1 as one, an intptr_t's -2 as one.)
        let value = if value >> 32 == 0 { i64::from(value as u32 as i32) } else { value as i64 };
        ours += &format!("  crt {what}: {value}, errno {}\n", m.read_u32(errno_at).unwrap());
    };
    line(&mut m, "_fileno(stdin)", "_fileno", &[stdin]);
    line(&mut m, "_fileno(stdout)", "_fileno", &[stdout]);
    line(&mut m, "_fileno(stderr)", "_fileno", &[stderr]);
    for fd in 0..3 {
        line(&mut m, &format!("_get_osfhandle({fd})"), "_get_osfhandle", &[fd]);
    }
    line(&mut m, "_isatty(1)", "_isatty", &[1]);
    line(&mut m, "printf", "__stdio_common_vfprintf", &[0, stdout, 0x500, 0, 0]);
    line(&mut m, "fflush(stdout)", "fflush", &[stdout]);
    line(&mut m, "puts", "puts", &[0x500]);
    line(&mut m, "fputs(stderr)", "fputs", &[0x500, stderr]);
    line(&mut m, "fprintf(stderr)", "__stdio_common_vfprintf", &[0, stderr, 0x500, 0, 0]);
    line(&mut m, "_write(1)", "_write", &[1, 0x500, 1]);
    line(&mut m, "_write(2)", "_write", &[2, 0x500, 1]);
    line(&mut m, "_read(0)", "_read", &[0, 0x600, 1]);
    line(&mut m, "fgetc(stdin)", "fgetc", &[stdin]);
    line(&mut m, "AllocConsole", "AllocConsole", &[]);
    line(&mut m, "then _get_osfhandle(1)", "_get_osfhandle", &[1]);
    line(&mut m, "then printf", "__stdio_common_vfprintf", &[0, stdout, 0x500, 0, 0]);
    line(&mut m, "then fflush(stdout)", "fflush", &[stdout]);
    line(&mut m, "then _write(1)", "_write", &[1, 0x500, 1]);
    assert_eq!(ours, windows);
    // (The console it got is its standard handles' now, not the C
    // runtime's.)
    let pid = ctx.shared.borrow().pid;
    crate::win32::console::process_ended(pid);
}
