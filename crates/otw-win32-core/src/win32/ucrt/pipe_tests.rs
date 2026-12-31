//! `_pipe` (#2083): GLib's g_spawn makes its helper's pipes with it and
//! GIMP its plug-ins'. Two descriptors, read end first, that carry what
//! is written; inheritable handles unless `_O_NOINHERIT`; the text mode
//! asked for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::{x64, Sparse};
use crate::win32::{kobj, ApiContext, GuestMemory};

const O_BINARY: u64 = 0x8000;
const O_TEXT: u64 = 0x4000;
const O_NOINHERIT: u64 = 0x80;
const FDS: u32 = 0x1000;
const BUF: u32 = 0x2000;
const INFO: u32 = 0x3000;

fn process() -> (ApiContext, Sparse) {
    let (ctx, memory) = x64();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    (ctx, memory)
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let count = crate::win32::ucrt::arg_count(name).unwrap();
    let mut all = args.to_vec();
    all.resize(all.len().max(count), 0);
    crate::win32::ucrt::call(ctx, memory, name, &all).unwrap().wide.unwrap()
}

fn kernel(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    super::kernel(ctx, memory, name, args)
}

/// `_pipe(FDS, 4096, textmode)`: its result and the two descriptors.
fn pipe(ctx: &ApiContext, memory: &mut Sparse, textmode: u64) -> (u64, [u32; 2]) {
    memory.write_bytes(FDS, &[0xCC; 8]).unwrap();
    let result = call(ctx, memory, "_pipe", &[u64::from(FDS), 4096, textmode]);
    (result, [memory.read_u32(FDS).unwrap(), memory.read_u32(FDS + 4).unwrap()])
}

/// Whether the handle of descriptor `fd` is inherited (HANDLE_FLAG_INHERIT).
fn inherited(ctx: &ApiContext, memory: &mut Sparse, fd: u32) -> bool {
    let handle = call(ctx, memory, "_get_osfhandle", &[u64::from(fd)]) as u32;
    assert_eq!(kernel(ctx, memory, "GetHandleInformation", &[handle, INFO]), 1);
    memory.read_u32(INFO).unwrap() & 1 != 0
}

#[test]
fn a_pipe_is_two_descriptors_and_carries_what_is_written() {
    let (ctx, mut m) = process();
    assert_eq!(crate::win32::ucrt::arg_count("_pipe"), Some(3));
    let (result, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    assert_eq!(result, 0);
    assert!(read >= 3 && write >= 3 && read != write, "{read} {write}");
    m.write_bytes(BUF, b"plug-in").unwrap();
    assert_eq!(call(&ctx, &mut m, "_write", &[u64::from(write), u64::from(BUF), 7]), 7);
    m.write_bytes(BUF, &[0; 7]).unwrap();
    assert_eq!(call(&ctx, &mut m, "_read", &[u64::from(read), u64::from(BUF), 7]), 7);
    assert_eq!(m.read_bytes(BUF, 7).unwrap(), b"plug-in");
    // The write end closed: the end of the data.
    assert_eq!(call(&ctx, &mut m, "_close", &[u64::from(write)]), 0);
    assert_eq!(call(&ctx, &mut m, "_read", &[u64::from(read), u64::from(BUF), 7]), 0);
    assert_eq!(call(&ctx, &mut m, "_close", &[u64::from(read)]), 0);
}

/// GCC's driver, its standard output and error one pipe an IDE reads,
/// hands each program it starts a `_dup` of them and closes the copies
/// after: the pipe stays for the linker's errors (#2963).
#[test]
fn closing_a_copy_of_a_standard_descriptor_leaves_the_pipe() {
    let (ctx, mut m) = process();
    assert_ne!(kernel(&ctx, &mut m, "CreatePipe", &[FDS, FDS + 4, 0, 0]), 0);
    let (read, write) = (m.read_u32(FDS).unwrap(), m.read_u32(FDS + 4).unwrap());
    ctx.shared.borrow_mut().std_handles[1] = write;
    ctx.shared.borrow_mut().std_handles[2] = write;
    m.write_bytes(BUF, b"error").unwrap();
    for _child in ["cc1", "as", "collect2"] {
        let copies = [1, 2].map(|fd| call(&ctx, &mut m, "_dup", &[fd]));
        let handles = copies.map(|fd| call(&ctx, &mut m, "_get_osfhandle", &[fd]) as u32);
        assert!(handles[0] != handles[1] && !handles.contains(&write), "{handles:?} {write}");
        assert!(copies.iter().all(|&fd| inherited(&ctx, &mut m, fd as u32)));
        assert_eq!(call(&ctx, &mut m, "_write", &[copies[1], u64::from(BUF), 5]), 5);
        for fd in copies {
            assert_eq!(call(&ctx, &mut m, "_close", &[fd]), 0);
        }
        assert_eq!(crate::win32::ipc::pipe_write(&ctx, handles[1], b"x"), None, "the copy is closed");
    }
    assert_eq!(call(&ctx, &mut m, "_write", &[2, u64::from(BUF), 5]), 5);
    let reader = call(&ctx, &mut m, "_open_osfhandle", &[u64::from(read), O_BINARY]);
    assert_eq!(call(&ctx, &mut m, "_read", &[reader, u64::from(BUF), 64]), 20);
}

/// Standard output put on a pipe for a while and back (`_dup`, `_dup2`,
/// `_dup2`): the pipe's reader then sees its end.
#[test]
fn a_descriptor_put_back_closes_the_pipe_it_had() {
    let (ctx, mut m) = process();
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    let saved = call(&ctx, &mut m, "_dup", &[1]);
    assert_eq!(call(&ctx, &mut m, "_dup2", &[u64::from(write), 1]), 0);
    assert_eq!(call(&ctx, &mut m, "_close", &[u64::from(write)]), 0);
    m.write_bytes(BUF, b"out").unwrap();
    assert_eq!(call(&ctx, &mut m, "_write", &[1, u64::from(BUF), 3]), 3);
    assert_eq!(call(&ctx, &mut m, "_dup2", &[saved, 1]), 0);
    assert_eq!(call(&ctx, &mut m, "_read", &[u64::from(read), u64::from(BUF), 64]), 3);
    assert_eq!(call(&ctx, &mut m, "_read", &[u64::from(read), u64::from(BUF), 64]), 0, "the end");
}

#[test]
fn a_pipes_handles_are_inherited_unless_noinherit() {
    let (ctx, mut m) = process();
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    assert!(inherited(&ctx, &mut m, read) && inherited(&ctx, &mut m, write));
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY | O_NOINHERIT);
    assert!(!inherited(&ctx, &mut m, read) && !inherited(&ctx, &mut m, write));
}

#[test]
fn a_pipes_descriptors_are_in_the_text_mode_asked_for() {
    let (ctx, mut m) = process();
    // _setmode answers the mode it replaces.
    let (_, [read, write]) = pipe(&ctx, &mut m, O_BINARY);
    assert_eq!(call(&ctx, &mut m, "_setmode", &[u64::from(read), O_TEXT]), O_BINARY);
    assert_eq!(call(&ctx, &mut m, "_setmode", &[u64::from(write), O_TEXT]), O_BINARY);
    let (_, [read, _]) = pipe(&ctx, &mut m, O_TEXT);
    assert_eq!(call(&ctx, &mut m, "_setmode", &[u64::from(read), O_BINARY]), O_TEXT);
}

#[test]
fn a_pipe_without_its_array_is_einval() {
    let (ctx, mut m) = process();
    assert_eq!(call(&ctx, &mut m, "_pipe", &[0, 4096, O_BINARY]) as i32, -1);
    let at = call(&ctx, &mut m, "_errno", &[]) as u32;
    assert_eq!(m.read_u32(at).unwrap(), 22);
}

// ── Formatted input (`scanf`) on pipes (#2678) ──────────────────────────

const FORMAT: u32 = 0x4000;
const LIST: u32 = 0x5000;
const NUMBERS: u32 = 0x6000;
const TEXT_OUT: u32 = 0x7000;
const MODE_STR: u32 = 0x7800;
const DEAD: u32 = 0xdead_beef;
const UCRT: &str = "ucrtbase.dll";
const MSVCRT: &str = "msvcrt.dll";

/// A process reading a pipe on a thread that comes off the CPU whenever a
/// read waits, as `console/made_again_tests.rs` drives one.
struct PipeReader {
    ctx: ApiContext,
    m: crate::win32::sync::limit_testing::Worker,
    pid: u32,
    thread: u32,
    stream: u32,
    read_fd: u32,
    writer: u32,
}

impl PipeReader {
    /// A pipe in `mode` (`O_TEXT` or `O_BINARY`): `as_stdin` puts its read
    /// end on standard input (`__acrt_iob_func(0)`, buffered 4096 bytes),
    /// else opens a stream on its descriptor with `_fdopen` (unbuffered).
    fn new(ptr_size: u32, mode: u32, as_stdin: bool) -> Self {
        use crate::win32::kobj::Object;
        use crate::win32::sync::limit_testing::{hold_clocks, Worker};
        hold_clocks();
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let thread = crate::win32::tid::next_id();
        let mut p = Self { ctx, m: Worker::of(ptr_size, thread), pid, thread, stream: 0, read_fd: 0, writer: 0 };
        let (reader, writer) = kobj::with(|k| {
            let pipe = k.new_pipe("");
            let pipe_obj = k.pipes.get_mut(&pipe).unwrap();
            pipe_obj.connected = true;
            pipe_obj.sizes = [4096; 2];
            (k.create(pid, Object::PipeEnd { pipe, side: 0 }).unwrap(), k.create(pid, Object::PipeEnd { pipe, side: 1 }).unwrap())
        });
        p.writer = writer;
        if as_stdin {
            p.ctx.shared.borrow_mut().std_handles[0] = reader;
            p.crt("_setmode", &[0, mode]);
            p.stream = p.crt("__acrt_iob_func", &[0]);
        } else {
            p.read_fd = p.crt("_open_osfhandle", &[reader, mode]);
            p.m.write_bytes(MODE_STR, if mode == O_BINARY as u32 { b"rb\0" } else { b"r\0" }).unwrap();
            p.stream = p.crt("_fdopen", &[p.read_fd, MODE_STR]);
        }
        assert_ne!(p.stream, 0);
        p
    }

    fn sys(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        use crate::win32::sync::limit_testing::back_on_the_cpu;
        let mut padded = args.iter().map(|&a| u64::from(a)).collect::<Vec<_>>();
        if dll == MSVCRT && padded.len() < 28 {
            padded.resize(28, 0);
        }
        let args = Args::new(padded, self.m.ptr_size() == 8);
        loop {
            let answer = SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0)
                .unwrap_or_else(|| panic!("{dll}:{name}"))
                .value;
            if !self.m.is_off() || self.ctx.shared.borrow().sync.waits_for_thread(self.thread) {
                return answer;
            }
            back_on_the_cpu(&self.ctx, &mut self.m);
        }
    }

    fn crt(&mut self, name: &str, args: &[u32]) -> u32 {
        self.sys(UCRT, name, args)
    }

    fn write(&self, bytes: &[u8]) {
        assert_eq!(crate::win32::ipc::pipe_write(&self.ctx, self.writer, bytes), Some(Ok(bytes.len())));
    }

    fn close_writer(&mut self) {
        if self.writer != 0 {
            kobj::with(|k| k.close(self.pid, self.writer));
            self.writer = 0;
            kobj::notify();
        }
    }

    /// Run `dll:name(args)`; each time the thread comes off the CPU, write
    /// the next chunk of `chunks` (an empty chunk closes the write end) and
    /// put the thread back on the CPU.
    fn made_again(&mut self, dll: &str, name: &str, args: &[u32], chunks: &[&[u8]]) -> u32 {
        use crate::win32::sync::limit_testing::back_on_the_cpu;
        let mut chunks = chunks.iter();
        loop {
            let answer = self.sys(dll, name, args);
            if !self.m.is_off() {
                assert_eq!(chunks.next(), None, "{dll}:{name} answered before all chunks were needed");
                return answer;
            }
            let chunk = chunks.next().unwrap_or_else(|| panic!("{dll}:{name} came off the CPU with no more chunks"));
            if chunk.is_empty() {
                self.close_writer();
            } else {
                self.write(chunk);
            }
            back_on_the_cpu(&self.ctx, &mut self.m);
        }
    }

    fn prepare_slots(&mut self, slots: &[u32]) {
        let size = self.m.ptr_size();
        for i in 0..4 {
            self.m.write_u32(NUMBERS + 4 * i, DEAD).unwrap();
        }
        for (i, &slot) in slots.iter().enumerate() {
            self.m.write_ptr(LIST + i as u32 * size, u64::from(slot)).unwrap();
        }
    }

    fn vfscanf(&mut self, options: u32, format: &str, slots: &[u32], chunks: &[&[u8]]) -> i32 {
        self.m.write_bytes(FORMAT, &[format.as_bytes(), &[0]].concat()).unwrap();
        self.prepare_slots(slots);
        let opts: &[u32] = if self.m.ptr_size() == 8 { &[options] } else { &[options, 0] };
        self.made_again(UCRT, "__stdio_common_vfscanf", &[opts, &[self.stream, FORMAT, 0, LIST]].concat(), chunks) as i32
    }

    fn vfwscanf(&mut self, options: u32, format: &str, slots: &[u32], chunks: &[&[u8]]) -> i32 {
        let wide: Vec<u8> = format.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(FORMAT, &wide).unwrap();
        self.prepare_slots(slots);
        let opts: &[u32] = if self.m.ptr_size() == 8 { &[options] } else { &[options, 0] };
        self.made_again(UCRT, "__stdio_common_vfwscanf", &[opts, &[self.stream, FORMAT, 0, LIST]].concat(), chunks) as i32
    }

    fn scanf(&mut self, format: &str, chunks: &[&[u8]]) -> i32 {
        self.vfscanf(0, format, &[NUMBERS, NUMBERS + 4, NUMBERS + 8, NUMBERS + 12], chunks)
    }

    fn number(&mut self, i: u32) -> i32 {
        self.m.read_u32(NUMBERS + 4 * i).unwrap() as i32
    }

    fn fgets(&mut self, chunks: &[&[u8]]) -> Option<String> {
        let stream = self.stream;
        let got = self.made_again(UCRT, "fgets", &[TEXT_OUT, 64, stream], chunks);
        (got != 0).then(|| self.m.read_bytes(TEXT_OUT, 64).unwrap().into_iter().take_while(|&b| b != 0).map(char::from).collect())
    }

    fn fgetc(&mut self, chunks: &[&[u8]]) -> i32 {
        let stream = self.stream;
        self.made_again(UCRT, "fgetc", &[stream], chunks) as i32
    }

    fn fread(&mut self, count: u32, chunks: &[&[u8]]) -> Vec<u8> {
        let stream = self.stream;
        let got = self.made_again(UCRT, "fread", &[TEXT_OUT, 1, count, stream], chunks) as usize;
        self.m.read_bytes(TEXT_OUT, got).unwrap()
    }

    fn feof(&mut self) -> u32 {
        let stream = self.stream;
        self.crt("feof", &[stream])
    }

    fn ferror(&mut self) -> u32 {
        let stream = self.stream;
        self.crt("ferror", &[stream])
    }

    fn errno(&mut self) -> u32 {
        let at = self.crt("_errno", &[]);
        self.m.read_u32(at).unwrap()
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        self.close_writer();
        crate::win32::console_base::process_ended(self.pid);
        kobj::with(|k| k.end(self.pid, 0));
    }
}

/// A read of a pipe that answers at once whatever is in it, its end in
/// PIPE_NOWAIT or a server's no client came to: nothing in it ends the
/// call, which does not come off the CPU to be made again for ever.
#[test]
fn reads_of_an_empty_nowait_or_listening_pipe_answer_at_once() {
    type Change = fn(&mut kobj::Pipe);
    let nowait: Change = |p| p.mode[0] |= 1; // PIPE_NOWAIT
    let listening: Change = |p| (p.name, p.connected) = ("\\\\.\\pipe\\otw2678".into(), false);
    for (ptr_size, as_stdin, change) in [4, 8].into_iter().flat_map(|w| [true, false].into_iter().flat_map(move |s| [nowait, listening].map(|c| (w, s, c)))) {
        let empty = || {
            let p = PipeReader::new(ptr_size, O_TEXT as u32, as_stdin);
            kobj::with(|k| {
                let Some(&kobj::Object::PipeEnd { pipe, .. }) = k.get(p.pid, p.writer) else { panic!("the write end") };
                change(k.pipes.get_mut(&pipe).unwrap());
            });
            p
        };
        assert_eq!(empty().fgetc(&[]), -1);
        assert_eq!(empty().fgets(&[]), None);
        assert_eq!(empty().fread(4, &[]), b"");
        assert_eq!(empty().scanf("%d", &[]), -1);
        let mut p = empty();
        let fd = p.read_fd;
        assert_eq!(p.made_again(UCRT, "_read", &[fd, TEXT_OUT, 4], &[]), 0);
        p.write(b"12");
        assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 12), "what is there is read");
    }
}

#[test]
fn two_scanfs_of_a_closed_pipe_get_both_numbers_and_leave_the_rest() {
    for ptr_size in [4, 8] {
        for as_stdin in [true, false] {
            let mut p = PipeReader::new(ptr_size, O_TEXT as u32, as_stdin);
            p.write(b"1\r\n2\r\nrest\r\n");
            p.close_writer();
            assert_eq!((p.scanf("%d", &[]), p.number(0), p.feof()), (1, 1, 0), "{ptr_size} stdin={as_stdin}");
            assert_eq!((p.scanf("%d", &[]), p.number(0), p.feof()), (1, 2, 0), "{ptr_size} stdin={as_stdin}");
            assert_eq!(p.fgets(&[]).as_deref(), Some("\n"));
            assert_eq!(p.fgets(&[]).as_deref(), Some("rest\n"));
            assert_eq!((p.scanf("%d", &[]), p.feof(), p.ferror()), (-1, 1, 0));
        }
    }
}

#[test]
fn scanf_of_an_open_pipe_returns_without_writer_close_and_keeps_unused_bytes() {
    for ptr_size in [4, 8] {
        for mode in [O_TEXT as u32, O_BINARY as u32] {
            for as_stdin in [true, false] {
                let mut p = PipeReader::new(ptr_size, mode, as_stdin);
                // Writer wrote "5\n" and keeps the write end open: returns at once.
                p.write(b"5\n");
                assert_eq!((p.scanf("%d", &[]), p.number(0), p.feof()), (1, 5, 0), "{ptr_size} {mode:#x} stdin={as_stdin}");
                assert_eq!(p.fgetc(&[]), i32::from(b'\n'));

                // Two numbers and trailing text in one write, writer still open.
                p.write(b"1\n2\n42abc");
                assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 1));
                assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 2));
                assert_eq!(p.fgets(&[]).as_deref(), Some("\n"));
                assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 42));
                // 'a' stopped %d and was pushed back; "bc" stayed in the stream/pipe.
                assert_eq!(p.fread(3, &[]), b"abc");

                // ungetc before scanf joins with what comes from the pipe.
                let stream = p.stream;
                assert_eq!(p.crt("ungetc", &[u32::from(b'7'), stream]), u32::from(b'7'));
                p.write(b"8 ");
                assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 78));
                assert_eq!(p.fgetc(&[]), i32::from(b' '));

                // Matching failure returns 0 at once and leaves the bytes for fgets.
                p.write(b"xyz\n");
                assert_eq!(p.scanf("%d", &[]), 0);
                assert_eq!(p.fgets(&[]).as_deref(), Some("xyz\n"));
            }
        }
    }
}

#[test]
fn scanf_of_a_pipe_preserves_partial_reads_when_its_thread_comes_off_the_cpu() {
    for ptr_size in [4, 8] {
        for as_stdin in [true, false] {
            let mut p = PipeReader::new(ptr_size, O_TEXT as u32, as_stdin);
            // Empty pipe -> off CPU -> "12" (still starved!) -> off CPU -> "3\r\n" -> 123.
            assert_eq!(p.scanf("%d", &[b"12", b"3\r\n"]), 1, "{ptr_size} stdin={as_stdin}");
            assert_eq!(p.number(0), 123);
            assert_eq!(crate::win32::ucrt::times_held(&p.ctx, &mut p.m, p.stream.into()), 0, "stream lock released");
            assert_eq!(p.fgetc(&[]), i32::from(b'\n'));

            // Two fields across several writes, with CR and LF split across writes.
            assert_eq!(p.scanf("%d %d", &[b"1", b"2\r", b"\n", b"34", b" 5\r\n"]), 2);
            assert_eq!((p.number(0), p.number(1)), (12, 34));
            assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 5));
            assert_eq!(p.fgets(&[]).as_deref(), Some("\n"));

            // Partial number "77" then writer closes without a delimiter: 77 and EOF.
            assert_eq!(p.scanf("%d", &[b"77", b""]), 1);
            assert_eq!((p.number(0), p.feof(), p.ferror()), (77, 1, 0));
            assert_eq!(p.scanf("%d", &[]), -1);

            // fgets and fread on a pipe also keep what they read across waits off the CPU,
            // and a lone CR's lookahead byte (`FdText::ahead`) is read without waiting.
            let mut q = PipeReader::new(ptr_size, O_TEXT as u32, as_stdin);
            assert_eq!(q.fgets(&[b"he", b"llo\r\n"]).as_deref(), Some("hello\n"));
            assert_eq!(q.fread(5, &[b"fr", b"ead"]), b"fread");
            q.write(b"9\rx");
            assert_eq!((q.scanf("%d", &[]), q.number(0)), (1, 9));
            assert_eq!(q.fgetc(&[]), i32::from(b'\r'));
            assert_eq!(q.fgetc(&[]), i32::from(b'x'), "from ahead without waiting on the open pipe");
        }
    }
}

/// A long word is not gone over again for each of its bytes, and what is
/// read ahead for that is neither waited for nor lost.
#[test]
fn scanf_of_a_long_word_of_a_pipe_reads_ahead_only_what_is_there() {
    const LONG: u32 = 0x10_0000;
    const LENGTH: usize = 100_000;
    let word: Vec<u8> = (0..LENGTH).map(|i| b'a' + (i % 23) as u8).collect();
    let scanned = || crate::win32::ucrt::console_read::SCANNED.with(|s| s.replace(0));
    for (ptr_size, mode, as_stdin) in [4, 8].into_iter().flat_map(|w| [O_TEXT, O_BINARY].into_iter().flat_map(move |m| [true, false].map(|s| (w, m as u32, s)))) {
        let of = format!("{ptr_size} {mode:#x} stdin={as_stdin}");
        let mut p = PipeReader::new(ptr_size, mode, as_stdin);
        p.write(&[&word[..], b" 12 rest\n"].concat());
        scanned();
        assert_eq!(p.vfscanf(0, "%s", &[LONG], &[]), 1, "{of}");
        assert!(scanned() < 40 * LENGTH, "{of}");
        assert!(p.m.read_bytes(LONG, LENGTH + 1).unwrap() == [&word[..], &[0]].concat(), "{of}");
        assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 12), "{of}");
        assert_eq!(p.fgets(&[]).as_deref(), Some(" rest\n"), "{of}");

        // The word in pieces, the last one's end a CR whose next byte is
        // not written yet: nothing past the word is waited for (a buffer's
        // fill takes the CR and looks at the byte after it).
        let short = &word[..1000];
        let last: &[u8] = if as_stdin { b" " } else { b" \r" };
        assert_eq!(p.vfscanf(0, "%s", &[LONG], &[&short[..300], &short[300..301], &short[301..], last]), 1, "{of}");
        assert!(p.m.read_bytes(LONG, 1001).unwrap() == [short, &[0]].concat(), "{of}");
        assert_eq!(p.fgetc(&[]), i32::from(b' '), "{of}");

        // A Ctrl+Z read ahead ends the stream only when it is reached.
        if mode == O_TEXT as u32 {
            let mut p = PipeReader::new(ptr_size, mode, as_stdin);
            p.write(&[short, b" 7\x1a after"].concat());
            assert_eq!((p.vfscanf(0, "%s", &[LONG], &[]), p.feof()), (1, 0), "{of}");
            assert_eq!((p.scanf("%d", &[]), p.number(0)), (1, 7), "{of}");
            assert_eq!((p.scanf("%d", &[]), p.feof()), (-1, 1), "{of}");
        }
    }
}

#[test]
fn stream_lock_stays_held_while_scanf_waits_off_the_cpu_on_a_pipe() {
    let mut p = PipeReader::new(8, O_TEXT as u32, false);
    p.m.write_bytes(FORMAT, b"%d\0").unwrap();
    p.prepare_slots(&[NUMBERS]);
    p.crt("__stdio_common_vfscanf", &[0, p.stream, FORMAT, 0, LIST]);
    assert!(p.m.is_off());
    let held = |p: &mut PipeReader| crate::win32::ucrt::times_held(&p.ctx, &mut p.m, p.stream.into());
    for chunk in [&b"4"[..], &b"5\n"[..]] {
        assert_eq!(held(&mut p), 1);
        p.write(chunk);
        crate::win32::sync::limit_testing::back_on_the_cpu(&p.ctx, &mut p.m);
        let got = p.crt("__stdio_common_vfscanf", &[0, p.stream, FORMAT, 0, LIST]);
        assert_eq!(p.m.is_off(), chunk == b"4");
        if !p.m.is_off() {
            assert_eq!((got, p.number(0)), (1, 45));
        }
    }
    assert_eq!(held(&mut p), 0);
}

#[test]
fn wide_scanf_msvcrt_forms_ctrl_z_and_high_pointers_work_on_pipes() {
    for ptr_size in [4, 8] {
        // Wide __stdio_common_vfwscanf and MSVCRT's scanf / fscanf / wscanf / fwscanf / scanf_s.
        let mut p = PipeReader::new(ptr_size, O_TEXT as u32, true);
        assert_eq!(p.vfwscanf(2, "%s %d", &[TEXT_OUT, NUMBERS], &[b"hi ", b"7\r\n"]), 2);
        let word: Vec<u16> = p.m.read_bytes(TEXT_OUT, 6).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!((word.as_slice(), p.number(0)), (&[u16::from(b'h'), u16::from(b'i'), 0][..], 7));
        assert_eq!(p.crt("fgetwc", &[p.stream]), u32::from(b'\n'));

        // MSVCRT scanf and wscanf on stdin pipe, plus fscanf and fwscanf on _fdopen pipe.
        p.m.write_bytes(FORMAT, b"%d\0").unwrap();
        assert_eq!(p.made_again(MSVCRT, "scanf", &[FORMAT, NUMBERS], &[b"19\n"]) as i32, 1);
        assert_eq!(p.number(0), 19);
        // (What is left is in MSVCRT's stdin, not in the UCRT's, #2878.)
        let stdin = p.sys(MSVCRT, "__iob_func", &[]);
        assert_eq!(p.made_again(MSVCRT, "fgetc", &[stdin], &[]), u32::from(b'\n'));
        let wide_fmt: Vec<u8> = "%d\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        p.m.write_bytes(FORMAT, &wide_fmt).unwrap();
        assert_eq!(p.made_again(MSVCRT, "wscanf", &[FORMAT, NUMBERS], &[b"23\n"]) as i32, 1);
        assert_eq!(p.number(0), 23);
        assert_eq!(p.made_again(MSVCRT, "fgetc", &[stdin], &[]), u32::from(b'\n'));

        let mut fp = PipeReader::new(ptr_size, O_TEXT as u32, false);
        fp.m.write_bytes(FORMAT, b"%d\0").unwrap();
        let stream = fp.stream;
        assert_eq!(fp.made_again(MSVCRT, "fscanf", &[stream, FORMAT, NUMBERS], &[b"31\n"]) as i32, 1);
        assert_eq!(fp.number(0), 31);
        assert_eq!(fp.fgetc(&[]), i32::from(b'\n'));
        fp.m.write_bytes(FORMAT, &wide_fmt).unwrap();
        assert_eq!(fp.made_again(MSVCRT, "fwscanf", &[stream, FORMAT, NUMBERS], &[b"37\n"]) as i32, 1);
        assert_eq!(fp.number(0), 37);
        assert_eq!(fp.fgetc(&[]), i32::from(b'\n'));

        // scanf_s overflow stops as soon as the buffer overflows, without waiting for writer close.
        fp.write(b"abcdef");
        assert_eq!(fp.vfscanf(1, "%s", &[TEXT_OUT, 4], &[]), 0);
        assert_eq!(fp.errno(), 12, "ENOMEM");
        assert_eq!(fp.fread(2, &[]), b"ef");

        // Text-mode Ctrl+Z ends the stream even while the writer keeps the pipe open.
        fp.write(b"\x1a");
        assert_eq!((fp.scanf("%d", &[]), fp.feof()), (-1, 1));

        // Leading whitespace only before writer close -> EOF (-1).
        let mut ws = PipeReader::new(ptr_size, O_TEXT as u32, false);
        assert_eq!((ws.scanf("%d", &[b"  \r\n", b""]), ws.feof()), (-1, 1));
    }

    // 64-bit pointers above 4 GiB (MSYS2 heap at 0x8_0000_0000).
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().x64 = true;
    let mut m = crate::win32::nt6::testing::High::new();
    use crate::win32::GuestMemoryAt;
    let run = |ctx: &ApiContext, m: &mut crate::win32::nt6::testing::High, name: &str, args: &[u64]| {
        crate::win32::ucrt::call(ctx, m, name, args).unwrap().wide.unwrap()
    };
    assert_eq!(run(&ctx, &mut m, "_pipe", &[u64::from(FDS), 4096, O_TEXT]), 0);
    let (read_fd, write_fd) = (m.read_u32(FDS).unwrap(), m.read_u32(FDS + 4).unwrap());
    m.write_bytes(BUF, b"word 88\nextra\n").unwrap();
    assert_eq!(run(&ctx, &mut m, "_write", &[u64::from(write_fd), u64::from(BUF), 14]), 14);
    m.write_bytes(MODE_STR, b"r\0").unwrap();
    let stream = run(&ctx, &mut m, "_fdopen", &[u64::from(read_fd), u64::from(MODE_STR)]);
    let high = 0x8_0000_0000u64;
    m.write_bytes_at(high + 0x100, b"%s %d\0").unwrap();
    m.write_u64_at(high + 0x200, high + 0x300).unwrap();
    m.write_u64_at(high + 0x208, high + 0x400).unwrap();
    assert_eq!(run(&ctx, &mut m, "__stdio_common_vfscanf", &[0, stream, high + 0x100, 0, high + 0x200]), 2);
    assert_eq!(m.read_bytes_at(high + 0x300, 5), Some(b"word\0".to_vec()));
    assert_eq!(m.read_u32_at(high + 0x400), Some(88));
    // And the rest of the pipe ("extra\n") is still there for fgets at a high buffer.
    assert_eq!(run(&ctx, &mut m, "fgetc", &[stream]), u64::from(b'\n'));
    assert_eq!(run(&ctx, &mut m, "fgets", &[high + 0x500, 64, stream]), high + 0x500);
    assert_eq!(m.read_bytes_at(high + 0x500, 7), Some(b"extra\n\0".to_vec()));
}
