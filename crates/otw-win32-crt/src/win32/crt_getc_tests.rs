//! `fgetc` of a disk file takes the short way and answers as the usual
//! way does (#2981): the same calls are made with the short way on and
//! off, 64- and 32-bit, to the UCRT and to MSVCRT.DLL, and every answer
//! compared.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{crt::TestDir, crt_getc, nt6::testing::Sparse, ApiContext, GuestMemory};

const UCRT: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
const MSVCRT: &str = "MSVCRT.dll";
/// The programs: which runtime, and its pointers' size.
const PROGRAMS: [(&str, u32); 4] = [(UCRT, 8), (UCRT, 4), (MSVCRT, 8), (MSVCRT, 4)];
const EOF: i32 = -1;

/// The memory, with the thread that runs; one that waits comes off the
/// CPU (`off`), its call to be made again.
struct Running {
    m: Sparse,
    thread: u32,
    off: bool,
}

impl GuestMemory for Running {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn suspend_thread(&mut self) -> bool {
        self.off = true;
        true
    }
}

struct Program {
    ctx: ApiContext,
    memory: Running,
    dll: &'static str,
}

const NAME: u64 = 0x1000;
const MODE: u64 = 0x1100;
const BUFFER: u64 = 0x2000;

impl Program {
    fn new(dll: &'static str, ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        Self { ctx, memory: Running { m: Sparse::new(ptr_size), thread: 1, off: false }, dll }
    }

    /// The running thread's call as the kernel makes it; None when it
    /// came off the CPU waiting.
    fn once(&mut self, name: &str, args: &[u64]) -> Option<u64> {
        self.memory.off = false;
        self.ctx.shared.borrow_mut().sync.waits.remove(&self.memory.thread);
        let x64 = self.memory.ptr_size() == 8;
        // (A 32-bit caller's stack slots after the arguments.)
        let slots = args.iter().copied().chain([0; 24]).take(args.len().max(24)).collect();
        let args = if x64 { Args::new(args.to_vec(), true) } else { Args::new(slots, false) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, self.dll, &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        (!self.memory.off).then(|| outcome.wide.unwrap_or(u64::from(outcome.value)))
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.once(name, args).unwrap_or_else(|| panic!("{name} waits"))
    }

    fn int(&mut self, name: &str, args: &[u64]) -> i32 {
        self.call(name, args) as i32
    }

    fn open(&mut self, mode: &str) -> u64 {
        self.memory.write_bytes_at(NAME, b"C:\\IN.TXT\0").unwrap();
        self.memory.write_bytes_at(MODE, format!("{mode}\0").as_bytes()).unwrap();
        let file = self.call("fopen", &[NAME, MODE]);
        assert_ne!(file, 0, "{mode}");
        file
    }

    /// `length` characters by fread, as text.
    fn read(&mut self, file: u64, length: u64) -> Vec<u8> {
        let n = self.call("fread", &[BUFFER, 1, length, file]) as u32;
        self.memory.read_bytes_at(BUFFER, n as usize).unwrap()
    }
}

/// `steps`' answers in each program, the short way and the usual one the
/// same; how many calls the short way answered must be `taken`.
fn same(name: &str, content: &[u8], taken: u32, steps: impl Fn(&mut Program, &mut Vec<String>)) {
    let drive = TestDir::drive(name);
    for (dll, ptr_size) in PROGRAMS {
        let run = |off: bool| {
            ::std::fs::write(drive.join("IN.TXT"), content).unwrap();
            crt_getc::OFF.with(|o| o.set(off));
            crt_getc::TAKEN.with(|n| n.set(0));
            let mut answers = Vec::new();
            steps(&mut Program::new(dll, ptr_size), &mut answers);
            crt_getc::OFF.with(|o| o.set(false));
            (answers, crt_getc::TAKEN.with(core::cell::Cell::get))
        };
        let (short, usual) = (run(false), run(true));
        assert_eq!(short.0, usual.0, "{dll}, {ptr_size}");
        assert_eq!((short.1, usual.1), (taken, 0), "{dll}, {ptr_size}: the calls taken");
    }
}

#[test]
fn only_a_c_runtimes_own_functions_are_taken() {
    for dll in [UCRT, "API-MS-WIN-CRT-STDIO-L1-1-0.DLL", "ucrtbase.dll", "msvcrt.dll"] {
        assert!(crt_getc::serves(dll, "fgetc") && crt_getc::serves(dll, "getc"), "{dll}");
        for name in ["fgetwc", "getchar", "_getc_nolock", "fgets", "fputc", ""] {
            assert!(!crt_getc::serves(dll, name), "{dll}!{name}");
        }
    }
    for dll in ["KERNEL32.dll", "crtdll.dll", "libc.dll", ""] {
        assert!(!crt_getc::serves(dll, "fgetc"), "{dll}");
    }
}

#[test]
fn text_mode_reads_the_same_characters_to_the_end() {
    // CR LF is LF, a CR alone stays, one CR LF lies across two fills
    // (4096 bytes each), and Ctrl+Z ends the text.
    let mut content = b"one\r\ntwo\rthree\r\n".to_vec();
    content.resize(4095, b'.');
    content.extend_from_slice(b"\r\nlast\r\n\x1Ahidden");
    // 4095 characters less the two CRs of a CR LF make the first fill
    // with the LF after them, 4094; the second "last\n", 5. Each fill's
    // first character goes the usual way.
    same("getc-text", &content, 4093 + 4, |p, out| {
        let file = p.open("r");
        let mut text = Vec::new();
        loop {
            match p.int("fgetc", &[file]) {
                EOF => break,
                c => text.push(c as u8),
            }
        }
        assert!(text.starts_with(b"one\ntwo\rthree\n..") && text.ends_with(b".\nlast\n"), "{}", text.len());
        out.push(format!("{} {:?}", text.len(), text));
        let (end, error) = (p.int("feof", &[file]) != 0, p.int("ferror", &[file]));
        assert!(end && error == 0);
        // At the end it stays at the end.
        assert_eq!((p.int("getc", &[file]), p.int("feof", &[file]) != 0), (EOF, true));
        out.push(p.int("ftell", &[file]).to_string());
    });
}

#[test]
fn a_binary_byte_is_itself() {
    let content: Vec<u8> = (0..=255).collect();
    same("getc-binary", &content, 255, |p, out| {
        let file = p.open("rb");
        // (0xFF is 255, not EOF; Ctrl+Z and CR are bytes.)
        for byte in 0..256 {
            assert_eq!(p.int("getc", &[file]), byte);
        }
        assert_eq!(p.int("feof", &[file]), 0, "the end is seen by a read past it");
        assert_eq!(p.int("getc", &[file]), EOF);
        out.push(format!("{}", p.int("feof", &[file]) != 0));
    });
}

#[test]
fn ungetc_comes_first_and_the_buffer_after_it() {
    same("getc-unget", b"abcdef", 5, |p, _| {
        let file = p.open("rb");
        // Before a fill, a byte given back goes the usual way; the next
        // read fills the buffer.
        assert_eq!(p.int("ungetc", &[u64::from(b'W'), file]), i32::from(b'W'));
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'W'));
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'a')); // The fill.
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'b')); // Taken: 1.
        assert_eq!(p.int("ungetc", &[u64::from(b'X'), file]), i32::from(b'X'));
        assert_eq!(p.int("ftell", &[file]), 1);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'X')); // 2.
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'c')); // 3.
        assert_eq!(p.int("ungetc", &[u64::from(b'Y'), file]), i32::from(b'Y'));
        // fseek within the binary fill moves past it.
        assert_eq!(p.int("fseek", &[file, 4, 0]), 0);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'e')); // 4.
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'f')); // 5.
        assert_eq!(p.int("fgetc", &[file]), EOF);
        // After the end one can be given back, and is read.
        assert_eq!(p.int("ungetc", &[u64::from(b'Z'), file]), i32::from(b'Z'));
        assert_eq!(p.int("feof", &[file]), 0);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'Z'));
        assert_eq!(p.int("fgetc", &[file]), EOF);
    });
}

#[test]
fn it_goes_on_where_fread_fgets_and_fseek_leave_off() {
    let content: Vec<u8> = (0..1200).flat_map(|n| format!("line {n}\r\n").into_bytes()).collect();
    for mode in ["r", "rb", "r+"] {
        // Two taken a round, but for the character that follows a seek.
        same("getc-mix", &content, 5, |p, out| {
            let file = p.open(mode);
            let two = |p: &mut Program| format!("{} {} at {}", p.int("fgetc", &[file]), p.int("getc", &[file]), p.int("ftell", &[file]));
            out.push(two(p)); // (The first fills.)
            let line = p.call("fgets", &[BUFFER, 100, file]);
            assert_eq!(line, BUFFER);
            assert!(p.memory.read_bytes_at(BUFFER, 5).unwrap().starts_with(b"ne 0"));
            out.push(two(p));
            out.push(format!("{:?}", p.read(file, 5000)));
            out.push(two(p));
            assert_eq!(p.int("fseek", &[file, 10, 0]), 0);
            assert_eq!(p.int("fgetc", &[file]), i32::from(content[10]));
            out.push(format!("{:?} at {}", p.read(file, 3), p.int("ftell", &[file])));
            assert_eq!(p.int("fclose", &[file]), 0);
        });
    }
}

#[test]
fn what_an_update_stream_wrote_is_written_before_it_reads() {
    same("getc-update", b"abcdef", 2, |p, out| {
        let file = p.open("r+b");
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'a'));
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'b')); // Taken.
        assert_eq!(p.int("fseek", &[file, 2, 0]), 0);
        assert_eq!(p.int("fputc", &[u64::from(b'!'), file]), i32::from(b'!'));
        // (Without the fseek the standard asks for between them.)
        out.push(p.int("fgetc", &[file]).to_string());
        assert_eq!(p.int("fseek", &[file, 0, 0]), 0);
        out.push(format!("{:?}", p.read(file, 3)));
        assert_eq!(p.int("fseek", &[file, 2, 0]), 0);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'!'));
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'd')); // Taken.
    });
}

#[test]
fn a_locked_stream_gives_its_characters_to_the_thread_that_has_it() {
    let drive = TestDir::drive("getc-lock");
    for (dll, ptr_size) in PROGRAMS {
        ::std::fs::write(drive.join("IN.TXT"), b"abcdef").unwrap();
        crt_getc::TAKEN.with(|n| n.set(0));
        let mut p = Program::new(dll, ptr_size);
        let file = p.open("rb");
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'a'));
        p.call("_lock_file", &[file]);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'b'), "its holder reads");
        p.memory.thread = 2;
        assert_eq!(p.once("fgetc", &[file]), None, "another thread waits ({dll}, {ptr_size})");
        assert_eq!(p.once("getc", &[file]), None);
        p.memory.thread = 1;
        assert_eq!(p.int("getc", &[file]), i32::from(b'c'), "the one that waits took nothing");
        p.call("_unlock_file", &[file]);
        p.memory.thread = 2;
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'd'));
        // It holds no lock afterwards: the first thread goes on.
        p.memory.thread = 1;
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'e'));
        assert_eq!(crt_getc::TAKEN.with(core::cell::Cell::get), 4, "{dll}, {ptr_size}");
    }
}

#[test]
fn threads_that_read_one_stream_share_out_its_characters() {
    let drive = TestDir::drive("getc-threads");
    let content: Vec<u8> = (0..9000u32).map(|n| (n % 251) as u8).collect();
    ::std::fs::write(drive.join("IN.TXT"), &content).unwrap();
    let mut p = Program::new(UCRT, 8);
    let file = p.open("rb");
    // Each character once and in order, whichever thread's call it is.
    for (n, &byte) in content.iter().enumerate() {
        p.memory.thread = 1 + (n % 3) as u32;
        assert_eq!(p.int("fgetc", &[file]), i32::from(byte), "{n}");
    }
    assert_eq!(p.int("fgetc", &[file]), EOF);
}

#[test]
fn what_is_no_stream_on_a_file_goes_the_usual_way() {
    let drive = TestDir::drive("getc-other");
    for (dll, ptr_size) in PROGRAMS {
        ::std::fs::write(drive.join("IN.TXT"), b"abc").unwrap();
        let mut p = Program::new(dll, ptr_size);
        let file = p.open("rb");
        p.int("fgetc", &[file]);
        let mut short = |file: u64| crate::win32::ucrt::waiting_character(&p.ctx, &mut p.memory, file);
        // NULL, a pointer into the stream, and one whose low half is it.
        assert_eq!((short(0), short(file + 8), short(file + (1 << 32))), (None, None, None));
        assert_eq!((short(file), short(file), short(file)), (Some(b'b'), Some(b'c'), None));
        // The standard input, on a file too (its descriptor is 0).
        let input = match dll {
            MSVCRT => p.call("__iob_func", &[]),
            _ => p.call("__acrt_iob_func", &[0]),
        };
        assert_eq!(crate::win32::ucrt::waiting_character(&p.ctx, &mut p.memory, input), None);
        // Closed, it is no stream.
        p.call("fclose", &[file]);
        assert_eq!(crate::win32::ucrt::waiting_character(&p.ctx, &mut p.memory, file), None);
    }
}
