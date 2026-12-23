//! OTW's own writes into a pipe wait for room in the reader's buffer as
//! WriteFile does (#1581): the C runtime's entries of 32- and 64-bit
//! programs (UCRT and MSVCRT) and a pseudo console's output, the reader
//! in another process on another thread. Each blocked write returns with
//! the read that makes room: the tests' fallback look is 10 s away
//! (`quota::FALLBACK`) and the tests give it 5, and nothing here sleeps.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::kobj::Object;
use crate::win32::nt6::testing::Sparse;

const BUF: u64 = 0x1_0000;
const FMT: u64 = 0x8000;
const OUT: u64 = 0x8100;
const EPIPE: u32 = 32;
const EINVAL: u32 = 22;
/// What the fflush entry writes into its stream's buffer (of 4096).
const FLUSHED: usize = 1000;

/// A pipe from a new process (`writer_pid`, its handle `writer`) to
/// another (`reader_pid`, `reader`), the reader's buffer `size` bytes.
struct Between {
    pipe: u64,
    reader_pid: u32,
    reader: u32,
    writer_pid: u32,
    writer: u32,
}

fn between(size: u32, message: bool) -> Between {
    let reader_pid = kobj::with(|k| k.new_pid(0, false));
    let writer_pid = kobj::with(|k| k.new_pid(reader_pid, false));
    kobj::with(|k| {
        let pipe = k.new_pipe("");
        let p = k.pipes.get_mut(&pipe).unwrap();
        p.connected = true;
        p.sizes = [size; 2];
        p.message = message;
        let reader = k.create(reader_pid, Object::PipeEnd { pipe, side: 0 }).unwrap();
        let writer = k.create(writer_pid, Object::PipeEnd { pipe, side: 1 }).unwrap();
        Between { pipe, reader_pid, reader, writer_pid, writer }
    })
}

/// A C runtime call of a 32-bit (`m.1` 4) or 64-bit program, as its
/// import makes it.
fn crt(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let x64 = m.1 == 8;
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{dll} {name}"));
    if x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
}

/// The writing process: its standard handles the pipe's write end.
fn process(pid: u32, handle: u32, ptr: u32) -> (ApiContext, Sparse) {
    let (ctx, m) = if ptr == 8 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().std_handles = [handle; 3];
    (ctx, m)
}

fn errno(ctx: &ApiContext, m: &mut Sparse) -> (u32, u32) {
    let block = crate::win32::ucrt::errno_block(ctx, m);
    (m.read_u32(block).unwrap(), m.read_u32(block + 4).unwrap())
}

/// Until a write into `pipe`'s reader waits (its push moves the change
/// count).
fn until_waiting(pipe: u64) {
    loop {
        let generation = kobj::generation();
        if kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| !p.stalled[0].is_empty())) {
            return;
        }
        kobj::wait_change(generation, std::time::Duration::from_secs(10));
    }
}

/// Read `len` bytes from the reader's end, as many reads as it takes.
fn read_all(b: &Between, len: usize) -> Vec<u8> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = b.reader_pid;
    let mut got = Vec::new();
    while got.len() < len {
        let read = pipe_read(&ctx, &mut crate::win32::heap::NoGuestMemory, b.reader, 1 << 20).expect("a pipe").expect("bytes");
        got.extend_from_slice(&read);
    }
    got
}

type Call = fn(&ApiContext, &mut Sparse, &str, usize) -> u64;

/// The UCRT's `stdout` (MSVCRT's streams are the UCRT's, `msvcrt::ucrt_stream`).
fn stdout(ctx: &ApiContext, m: &mut Sparse, dll: &str) -> u64 {
    crt(ctx, m, dll, "__acrt_iob_func", &[1])
}

/// Each entry, writing `len` bytes of `w` (at BUF, a C string).
const ENTRIES: [(&str, &str, Call); 8] = [
    ("ucrtbase.dll", "_write", |ctx, m, dll, len| crt(ctx, m, dll, "_write", &[1, BUF, len as u64])),
    ("ucrtbase.dll", "fwrite", |ctx, m, dll, len| {
        let out = stdout(ctx, m, dll);
        crt(ctx, m, dll, "fwrite", &[BUF, 1, len as u64, out])
    }),
    ("ucrtbase.dll", "fputs", |ctx, m, dll, _| {
        let out = stdout(ctx, m, dll);
        crt(ctx, m, dll, "fputs", &[BUF, out])
    }),
    ("ucrtbase.dll", "puts", |ctx, m, dll, _| crt(ctx, m, dll, "puts", &[BUF])),
    // A stream's buffer flushed: the write of less than it waited there.
    ("ucrtbase.dll", "fflush", |ctx, m, dll, _| {
        let out = stdout(ctx, m, dll);
        assert_eq!(crt(ctx, m, dll, "fwrite", &[BUF, 1, FLUSHED as u64, out]), FLUSHED as u64, "into the stream's buffer");
        crt(ctx, m, dll, "fflush", &[out])
    }),
    ("msvcrt.dll", "_write", |ctx, m, dll, len| crt(ctx, m, dll, "_write", &[1, BUF, len as u64])),
    ("msvcrt.dll", "puts", |ctx, m, dll, _| crt(ctx, m, dll, "puts", &[BUF])),
    ("msvcrt.dll", "printf", |ctx, m, dll, _| crt(ctx, m, dll, "printf", &[FMT, BUF])),
];

/// More than the reader's buffer through each entry: the writer waits
/// (its write in the pipe, its call not returned) until the reader, in
/// another process, takes it, and returns with that read.
#[test]
fn each_c_runtime_write_waits_for_the_reader_to_make_room() {
    const LEN: usize = 10_000;
    for ptr in [4, 8] {
        for (dll, name, entry) in ENTRIES {
            let what = format!("{dll} {name} of a {}-bit program", ptr * 8);
            let b = between(16, false);
            let (tx, rx) = ::std::sync::mpsc::channel();
            let (writer_pid, writer) = (b.writer_pid, b.writer);
            let thread = ::std::thread::spawn(move || {
                let (ctx, mut m) = process(writer_pid, writer, ptr);
                m.write_bytes(BUF as u32, &[[b'w'; LEN].as_slice(), &[0]].concat()).unwrap();
                m.write_bytes(FMT as u32, b"%s\0").unwrap();
                let ret = entry(&ctx, &mut m, dll, LEN);
                // (A stream writes whole buffers of what it is given at
                // once and keeps the rest, as on Windows: flushed, all of
                // it arrives.)
                crt(&ctx, &mut m, dll, "fflush", &[0]);
                tx.send(ret).unwrap();
            });
            until_waiting(b.pipe);
            assert!(rx.try_recv().is_err(), "{what}: returned before anything was read");
            // (puts ends the line: CR LF in text mode.)
            let expected = match name {
                "puts" => LEN + 2,
                "fflush" => FLUSHED,
                _ => LEN,
            };
            let got = read_all(&b, expected);
            let ret = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or_else(|_| panic!("{what}: not woken by the read"));
            thread.join().unwrap();
            assert_eq!(got.len(), expected, "{what}");
            assert!(got[..expected.min(LEN)].iter().all(|&c| c == b'w'), "{what}");
            match name {
                "_write" => assert_eq!(ret, LEN as u64, "{what}"),
                "fwrite" => assert_eq!(ret, LEN as u64, "{what}: its items"),
                "printf" => assert_eq!(ret as u32, LEN as u32, "{what}: its characters"),
                _ => assert!(ret as u32 as i32 >= 0, "{what}: {ret:#x}"),
            }
            kobj::with(|k| {
                k.close(b.reader_pid, b.reader);
                k.close(b.writer_pid, b.writer);
            });
        }
    }
}

/// The reader closing while a `_write` waits: -1, errno EPIPE, _doserrno
/// ERROR_BROKEN_PIPE (WriteFile's error, `pipe1518.c q-anon-close-write`);
/// the next one, the reader gone before it: -1, EINVAL, ERROR_NO_DATA,
/// what the C runtime makes of WriteFile's; an fwrite then: no items.
#[test]
fn the_reader_closing_fails_the_runtime_s_write_with_epipe_then_einval() {
    for ptr in [4, 8] {
        let b = between(16, false);
        let (writer_pid, writer) = (b.writer_pid, b.writer);
        let thread = ::std::thread::spawn(move || {
            let (ctx, mut m) = process(writer_pid, writer, ptr);
            m.write_bytes(BUF as u32, &[b'w'; 100]).unwrap();
            let broken = crt(&ctx, &mut m, "ucrtbase.dll", "_write", &[1, BUF, 100]) as u32 as i32;
            let broken = (broken, errno(&ctx, &mut m), ctx.shared.borrow().last_error);
            let gone = crt(&ctx, &mut m, "ucrtbase.dll", "_write", &[1, BUF, 100]) as u32 as i32;
            let gone = (gone, errno(&ctx, &mut m));
            let out = stdout(&ctx, &mut m, "ucrtbase.dll");
            let items = crt(&ctx, &mut m, "ucrtbase.dll", "fwrite", &[BUF, 1, 5000, out]);
            (broken, gone, items, errno(&ctx, &mut m).0)
        });
        until_waiting(b.pipe);
        kobj::with(|k| k.close(b.reader_pid, b.reader));
        kobj::notify();
        let (broken, gone, items, fwrite_errno) = thread.join().unwrap();
        assert_eq!(broken, (-1, (EPIPE, ERROR_BROKEN_PIPE), ERROR_BROKEN_PIPE), "{}-bit", ptr * 8);
        assert_eq!(gone, (-1, (EINVAL, ERROR_NO_DATA)), "{}-bit", ptr * 8);
        assert_eq!((items, fwrite_errno), (0, EINVAL), "{}-bit", ptr * 8);
        kobj::with(|k| k.close(b.writer_pid, b.writer));
    }
}

/// A message pipe: the runtime's write is one message, in the pipe whole
/// while it waits, read in one piece.
#[test]
fn a_message_pipe_takes_the_runtime_s_write_as_one_message() {
    let b = between(16, true);
    let (writer_pid, writer) = (b.writer_pid, b.writer);
    let thread = ::std::thread::spawn(move || {
        let (ctx, mut m) = process(writer_pid, writer, 8);
        m.write_bytes(BUF as u32, &[b'm'; 100]).unwrap();
        crt(&ctx, &mut m, "ucrtbase.dll", "_write", &[1, BUF, 100])
    });
    until_waiting(b.pipe);
    assert_eq!(kobj::with(|k| k.pipes[&b.pipe].messages[0].iter().copied().collect::<Vec<_>>()), [100]);
    assert_eq!(read_all(&b, 100), [b'm'; 100]);
    assert_eq!(thread.join().unwrap(), 100);
    kobj::with(|k| {
        k.close(b.reader_pid, b.reader);
        k.close(b.writer_pid, b.writer);
    });
}

/// What fits returns at once, as before; a PIPE_NOWAIT pipe with no room
/// takes nothing and does not wait.
#[test]
fn a_write_that_fits_and_a_nowait_one_return_at_once() {
    let b = between(4096, false);
    let (ctx, mut m) = process(b.writer_pid, b.writer, 4);
    m.write_bytes(BUF as u32, &[b'w'; 100]).unwrap();
    assert_eq!(crt(&ctx, &mut m, "ucrtbase.dll", "_write", &[1, BUF, 100]), 100);
    assert_eq!(kobj::with(|k| k.pipes[&b.pipe].inbound[0].len()), 100);

    let small = between(16, false);
    kobj::with(|k| k.pipes.get_mut(&small.pipe).unwrap().mode[1] = message::PIPE_NOWAIT);
    let (ctx, mut m) = process(small.writer_pid, small.writer, 4);
    assert_eq!(super::write_waiting(&ctx, &mut m, small.writer, &[b'w'; 100]), Some(Ok(0)));
    assert_eq!(kobj::with(|k| k.pipes[&small.pipe].inbound[0].len()), 0);
    kobj::with(|k| {
        for x in [&b, &small] {
            k.close(x.reader_pid, x.reader);
            k.close(x.writer_pid, x.writer);
        }
    });
}

/// A pseudo console whose terminal does not read: the attached program's
/// WriteFile to its console waits once the output pipe is full, and
/// returns with the terminal's read; its text arrives whole.
#[test]
fn a_pseudo_console_s_output_waits_for_its_terminal_to_read() {
    use crate::win32::console;
    let b = between(16, false);
    let terminal = ApiContext::default();
    terminal.shared.borrow_mut().pid = b.reader_pid;
    let mut tm = Sparse::new(4);
    // The terminal's ends: its input pipe's read end, the output's write
    // end (here the writer's handle, given to the terminal).
    let (input, output) = kobj::with(|k| {
        let inp = k.new_pipe("");
        k.pipes.get_mut(&inp).unwrap().connected = true;
        let input = k.create(b.reader_pid, Object::PipeEnd { pipe: inp, side: 0 }).unwrap();
        let output = k.duplicate(b.writer_pid, b.writer, b.reader_pid, None).unwrap();
        (input, output)
    });
    let size = 80 | (25 << 16);
    let kernel = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]| crt(ctx, m, "KERNEL32.dll", name, args);
    assert_eq!(kernel(&terminal, &mut tm, "CreatePseudoConsole", &[size, u64::from(input), u64::from(output), 0, OUT]), 0);
    let hpcon = tm.read_u32(OUT as u32).unwrap();
    let child_pid = b.writer_pid;
    console::with(|s| s.attach(child_pid, hpcon & 0xFFFF));
    let thread = ::std::thread::spawn(move || {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = child_pid;
        let mut m = Sparse::new(4);
        m.write_bytes(BUF as u32, &[b'c'; 100]).unwrap();
        let ok = crt(&ctx, &mut m, "KERNEL32.dll", "WriteFile", &[u64::from(console::STD_HANDLES[1]), BUF, 100, OUT, 0]);
        (ok, m.read_u32(OUT as u32).unwrap())
    });
    until_waiting(b.pipe);
    assert_eq!(read_all(&b, 100), [b'c'; 100]);
    assert_eq!(thread.join().unwrap(), (1, 100));
    assert_eq!(kernel(&terminal, &mut tm, "ClosePseudoConsole", &[u64::from(hpcon)]), 0);
    kobj::with(|k| {
        k.close(b.reader_pid, b.reader);
        k.close(b.writer_pid, b.writer);
        k.close(b.reader_pid, input);
    });
}
