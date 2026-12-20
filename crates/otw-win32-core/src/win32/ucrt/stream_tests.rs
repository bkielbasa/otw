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
            k.pipes.get_mut(&pipe).unwrap().connected = true;
        }
        (k.create(pid, Object::PipeEnd { pipe: out, side: 1 }), k.create(pid, Object::PipeEnd { pipe: inp, side: 0 }), k.create(pid, Object::PipeEnd { pipe: out, side: 0 }), k.create(pid, Object::PipeEnd { pipe: inp, side: 1 }))
    });
    ctx.shared.borrow_mut().std_handles = [input, output, output];
    assert_eq!(fd_write(&ctx, 1, b"printed"), Some(7));
    assert_eq!(crate::win32::ipc::pipe_read(&ctx, reader, 64), Some(Ok(b"printed".to_vec())));
    assert_eq!(crate::win32::ipc::pipe_write(&ctx, writer, b"typed"), Some(Ok(5)));
    kobj::with(|k| k.close(pid, writer));
    assert_eq!(fd_read(&ctx, 0, 64), Some(b"typed".to_vec()));
    assert_eq!(fd_read(&ctx, 0, 64), Some(Vec::new()), "the end of the input");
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
