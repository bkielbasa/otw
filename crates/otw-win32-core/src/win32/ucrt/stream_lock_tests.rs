//! The C runtime's locks (`stream_lock`): what one stdio call writes, and
//! what a thread writes between `_lock_file` and `_unlock_file`, reaches
//! the stream in one piece whatever other threads write. VLC's log lines
//! were mixed character by character: MinGW's `vfprintf` writes each with
//! an `fputc` a character, with stderr locked around them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{crt::TestDir, nt6::testing::Sparse, ApiContext, GuestMemory, GuestMemoryAt};

const UCRT: &str = "ucrtbase.dll";
const MSVCRT: &str = "msvcrt.dll";
const KERNEL32: &str = "KERNEL32.dll";

/// The program's memory as its running thread has it: one that waits
/// comes off the CPU (`off`), its call made again later.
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
}

// SAFETY: a host thread touches it with the test's mutex held, as the
// runner's threads do with the process's lock.
unsafe impl Send for Program {}

impl Program {
    fn new(ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        Self { ctx, memory: Running { m: Sparse::new(ptr_size), thread: 1, off: false } }
    }

    /// `thread`'s call, made once: None when the thread came off the CPU
    /// waiting (the call is to be made again).
    fn once(&mut self, thread: u32, dll: &str, name: &str, args: &[u64]) -> Option<u64> {
        self.ctx.shared.borrow_mut().sync.waits.remove(&thread);
        (self.memory.thread, self.memory.off) = (thread, false);
        // (A 32-bit caller's stack slots after the arguments.)
        let x64 = self.memory.ptr_size() == 8;
        let slots = args.iter().copied().chain([0; 24]).take(args.len().max(24)).collect();
        let args = if x64 { Args::new(args.to_vec(), true) } else { Args::new(slots, false) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, dll, &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{dll}!{name} not handled"));
        (!self.memory.off).then(|| outcome.wide.unwrap_or(u64::from(outcome.value)))
    }

    fn call(&mut self, thread: u32, dll: &str, name: &str, args: &[u64]) -> u64 {
        self.once(thread, dll, name, args).unwrap_or_else(|| panic!("{name} waits"))
    }

    fn text(&mut self, at: u64, text: &str) -> u64 {
        self.memory.write_bytes_at(at, format!("{text}\0").as_bytes()).unwrap();
        at
    }

    /// A stream writing C:\OUT.TXT.
    fn open(&mut self, dll: &str) -> u64 {
        let (name, mode) = (self.text(0x1000, "C:\\OUT.TXT"), self.text(0x1100, "wb"));
        let file = self.call(1, dll, "fopen", &[name, mode]);
        assert_ne!(file, 0);
        file
    }
}

const TEXT: u64 = 0x2000;
const FORMAT: u64 = 0x2100;
const LIST: u64 = 0x2200;

/// The ways to write the text at [`TEXT`] to `file` in one call.
fn writers(file: u64) -> Vec<(&'static str, &'static str, Vec<u64>)> {
    vec![
        (UCRT, "fputs", vec![TEXT, file]),
        (UCRT, "fwrite", vec![TEXT, 1, 4, file]),
        (UCRT, "__stdio_common_vfprintf", vec![0, file, FORMAT, 0, LIST]),
        (MSVCRT, "fputs", vec![TEXT, file]),
        (MSVCRT, "fprintf", vec![file, FORMAT, TEXT]),
        (MSVCRT, "vfprintf", vec![file, FORMAT, LIST]),
    ]
}

#[test]
fn a_call_waits_for_the_thread_that_has_the_streams_lock() {
    let drive = TestDir::drive("stream-lock");
    for index in 0..writers(0).len() {
        let mut p = Program::new(8);
        let file = p.open(UCRT);
        p.text(TEXT, "two\n");
        p.text(FORMAT, "%s");
        p.memory.write_u64_at(LIST, TEXT).unwrap();
        let (dll, name, args) = writers(file).swap_remove(index);
        p.call(1, dll, "_lock_file", &[file]);
        p.call(1, dll, "_lock_file", &[file]); // (Again: it counts.)
        p.call(1, dll, "fputc", &[u64::from(b'o'), file]);
        assert_eq!(p.once(2, dll, name, &args), None, "{dll}!{name} waits");
        p.call(1, dll, "fputc", &[u64::from(b'n'), file]);
        p.call(1, dll, "_unlock_file", &[file]);
        assert_eq!(p.once(2, dll, name, &args), None, "{dll}!{name} waits until it is given back as often");
        let rest = p.text(0x2300, "e\n");
        p.call(1, dll, "fputs", &[rest, file]);
        p.call(1, dll, "_unlock_file", &[file]);
        p.call(2, dll, name, &args);
        p.call(1, dll, "fputc", &[u64::from(b'.'), file]);
        p.call(1, dll, "fclose", &[file]);
        assert_eq!(std::fs::read(drive.join("OUT.TXT")).unwrap(), b"one\ntwo\n.", "{dll}!{name}");
    }
}

#[test]
fn the_nolock_functions_do_not_wait() {
    let _drive = TestDir::drive("stream-nolock");
    let mut p = Program::new(8);
    let file = p.open(UCRT);
    p.text(TEXT, "two\n");
    p.call(1, UCRT, "_lock_file", &[file]);
    assert_eq!(p.once(2, UCRT, "_fwrite_nolock", &[TEXT, 1, 4, file]), Some(4));
    assert_eq!(p.once(2, UCRT, "_fputc_nolock", &[65, file]), Some(65));
    assert_eq!(p.once(2, UCRT, "_fflush_nolock", &[file]), Some(0));
    assert_eq!(p.once(2, UCRT, "fclose", &[file]), None, "fclose waits for the thread that has it");
    p.call(1, UCRT, "_unlock_file", &[file]);
    p.call(2, UCRT, "fclose", &[file]);
}

#[test]
fn mingws_own_lock_file_is_the_streams_lock() {
    // MinGW's `_lock_file` for MSVCRT.DLL: `_lock(16 + index)` for a
    // stream of `__iob_func`, EnterCriticalSection of the section behind
    // another's FILE.
    let _drive = TestDir::drive("stream-mingw-lock");
    for (ptr_size, size) in [(8, 48), (4, 32)] {
        let mut p = Program::new(ptr_size);
        let iob = p.call(1, MSVCRT, "__iob_func", &[]);
        for index in 0..3 {
            let file = iob + index * size;
            p.call(1, MSVCRT, "_lock", &[16 + index]);
            assert_eq!(p.once(2, MSVCRT, "fflush", &[file]), None, "stream {index}, {ptr_size}");
            assert_eq!(p.once(2, MSVCRT, "_lock_file", &[file]), None, "stream {index}, {ptr_size}");
            let other = iob + (index + 1) % 3 * size;
            assert_ne!(p.once(2, MSVCRT, "fflush", &[other]), None, "another stream's is another lock");
            p.call(1, MSVCRT, "_unlock", &[16 + index]);
            p.call(2, MSVCRT, "_lock_file", &[file]);
            assert_eq!(p.once(1, MSVCRT, "_lock", &[16 + index]), None);
            p.call(2, MSVCRT, "_unlock_file", &[file]);
        }
        let file = p.open(MSVCRT);
        p.call(1, KERNEL32, "EnterCriticalSection", &[file + size]);
        assert_eq!(p.once(2, MSVCRT, "fflush", &[file]), None, "{ptr_size}");
        p.call(1, KERNEL32, "LeaveCriticalSection", &[file + size]);
        p.call(2, MSVCRT, "fflush", &[file]);
        p.call(1, MSVCRT, "fclose", &[file]);
        // No lock of MSVCRT's: nothing.
        p.call(1, MSVCRT, "_lock", &[36]);
        p.call(2, MSVCRT, "_lock", &[36]);
    }
}

#[test]
fn lines_of_threads_that_write_at_once_arrive_whole() {
    const THREADS: u32 = 4;
    const LINES: u32 = 90;
    let drive = TestDir::drive("stream-threads");
    let mut p = Program::new(8);
    let file = p.open(UCRT);
    let program = ::std::sync::Arc::new(::std::sync::Mutex::new(p));
    let start = ::std::sync::Arc::new(::std::sync::Barrier::new(THREADS as usize));
    let line = |thread: u32, n: u32| format!("[{thread:016x}] main decoder debug: line {n}");
    let threads: Vec<_> = (1..=THREADS)
        .map(|thread| {
            let (program, start) = (program.clone(), start.clone());
            ::std::thread::spawn(move || {
                // (The mutex, the process's lock, given up at each call's
                // end, and while the thread is off the CPU.)
                let call = |dll: &str, name: &str, args: &[u64]| loop {
                    let done = program.lock().unwrap().once(thread, dll, name, args);
                    ::std::thread::yield_now();
                    if let Some(value) = done {
                        return value;
                    }
                };
                let at = 0x10_0000 * u64::from(thread);
                let (text, format, list) = (at, at + 0x1000, at + 0x2000);
                start.wait();
                for n in 0..LINES {
                    let whole = format!("{}\n", line(thread, n));
                    {
                        let mut p = program.lock().unwrap();
                        p.text(text, &whole);
                        p.text(format, "%s");
                        p.memory.write_u64_at(list, text).unwrap();
                    }
                    match n % 6 {
                        0 => call(UCRT, "fputs", &[text, file]),
                        1 => call(UCRT, "fwrite", &[text, 1, whole.len() as u64, file]),
                        2 => call(MSVCRT, "fprintf", &[file, format, text]),
                        3 => call(MSVCRT, "vfprintf", &[file, format, list]),
                        4 => call(UCRT, "__stdio_common_vfprintf", &[0, file, format, 0, list]),
                        // As MinGW's vfprintf writes a line.
                        _ => {
                            call(MSVCRT, "_lock_file", &[file]);
                            for byte in whole.bytes() {
                                call(MSVCRT, "fputc", &[u64::from(byte), file]);
                            }
                            call(MSVCRT, "_unlock_file", &[file])
                        }
                    };
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    program.lock().unwrap().call(1, UCRT, "fclose", &[file]);
    let written = String::from_utf8(std::fs::read(drive.join("OUT.TXT")).unwrap()).unwrap();
    let mut written: Vec<&str> = written.lines().collect();
    let expected: Vec<String> = (1..=THREADS).flat_map(|thread| (0..LINES).map(move |n| line(thread, n))).collect();
    let torn: Vec<&&str> = written.iter().filter(|text| !expected.iter().any(|line| line == **text)).take(3).collect();
    assert!(torn.is_empty(), "torn lines: {torn:?}");
    written.sort_unstable();
    let mut expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    expected.sort_unstable();
    assert_eq!(written, expected);
}
