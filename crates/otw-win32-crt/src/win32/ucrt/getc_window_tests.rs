//! A 64-bit program's own `fgetc` and `ungetc` over the fill its `FILE`
//! shows (#3030): the machine code runs on OTW's x86 interpreter over
//! the memory the calls work on, and makes the call (counted) when it
//! goes on to it, as the import does. The same steps with no window ever
//! shown are every call made: the answers must be the same. What Windows
//! answers after `ungetc` is replayed from
//! `testdata/getc3030-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::getc_native::{FGETC_X64, UNGETC_X64};
use super::getc_window::{self, BUFFER, CLOSED, END, WORD};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{placed, Args, Native, SystemCalls};
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Mode, Seg};
use crate::win32::{crt::TestDir, nt6::testing::Sparse, ApiContext, GuestMemory, GuestMemoryAt};

const UCRT: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
const KEPT: &str = include_str!("testdata/getc3030-windows.txt");
const EOF: i32 = -1;

const NAME: u64 = 0x1000;
const MODE: u64 = 0x1100;
const BYTES: u64 = 0x2000;
const FGETC: u64 = 0x4000;
const UNGETC: u64 = 0x4100;
const THUNK: u64 = 0x4800;
const RETURN: u64 = 0x4900;
/// Each thread's stack and information block, by its number.
const STACK: u64 = 0x5000;
const TEB: u64 = 0x6000;

/// The memory, with the thread that runs; one that waits comes off the
/// CPU (`off`), its call to be made again.
struct Running {
    m: Sparse,
    thread: u32,
    off: bool,
    /// The two functions as placed, from `FGETC` on.
    code: Vec<u8>,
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

/// The processor's view of it.
impl Memory for Running {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let bytes = self.m.read_bytes_at(address, buf.len()).ok_or(Fault { address, access: Access::Read })?;
        buf.copy_from_slice(&bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        self.m.write_bytes_at(address, data).ok_or(Fault { address, access: Access::Write })
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let code = address.checked_sub(FGETC).and_then(|at| self.code.get(at as usize..)).filter(|code| !code.is_empty());
        let code = code.ok_or(Fault { address, access: Access::Execute })?;
        let count = buf.len().min(code.len());
        buf[..count].copy_from_slice(&code[..count]);
        Ok(count)
    }
}

struct Program {
    ctx: ApiContext,
    memory: Running,
    dll: &'static str,
    /// The system calls made.
    calls: u32,
    /// The characters the program's own code answered.
    served: u32,
}

impl Program {
    fn new(ptr_size: u32) -> Self {
        Self::with_dll(UCRT, ptr_size, false)
    }

    fn with_dll(dll: &'static str, ptr_size: u32, arm64: bool) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr_size == 8;
            shared.arm64 = arm64;
        }
        let mut code = vec![0xF4; (RETURN - FGETC) as usize + 1];
        for (at, native) in [(FGETC, &FGETC_X64[..]), (UNGETC, &UNGETC_X64[..])] {
            let native: &'static [u8] = native;
            let placed = placed(Native { code: native, slow: true }, at, THUNK);
            code[(at - FGETC) as usize..][..placed.len()].copy_from_slice(&placed);
        }
        let mut memory = Running { m: Sparse::new(ptr_size), thread: 1, off: false, code };
        for thread in 1..=3u32 {
            memory.write_u32(TEB as u32 + thread * 0x100 + 0x48, thread).unwrap();
        }
        Self { ctx, memory, dll, calls: 0, served: 0 }
    }

    /// The running thread's call as the kernel makes it; None when it
    /// came off the CPU waiting.
    fn once(&mut self, name: &str, args: &[u64]) -> Option<u64> {
        self.memory.off = false;
        self.calls += 1;
        self.ctx.shared.borrow_mut().sync.waits.remove(&self.memory.thread);
        let x64 = self.memory.ptr_size() == 8;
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

    /// The function at `code` on the processor, as the running thread:
    /// its answer, or None when it went on to its system call (the
    /// arguments as they came).
    fn machine(&mut self, code: u64, args: [u64; 2]) -> Option<i32> {
        let thread = u64::from(self.memory.thread);
        let stack = STACK + thread * 0x100;
        self.memory.write_bytes_at(stack, &RETURN.to_le_bytes()).unwrap();
        let mut cpu = Cpu::new();
        cpu.mode = Mode::Long64;
        cpu.base[Seg::Gs as usize] = TEB + thread * 0x100;
        cpu.gpr[reg::ESP] = stack;
        cpu.gpr[reg::ECX] = args[0];
        cpu.gpr[reg::EDX] = args[1];
        cpu.rip = code;
        assert_eq!(cpu.run(&mut self.memory, 100), Exit::Halt);
        if cpu.rip & !1 == THUNK {
            // (`fgetc` has one argument: RDX is its own to change.)
            let second = if code == UNGETC { cpu.gpr[reg::EDX] } else { args[1] };
            assert_eq!((cpu.gpr[reg::ESP], cpu.gpr[reg::ECX], second), (stack, args[0], args[1]));
            return None;
        }
        assert_eq!((cpu.rip & !1, cpu.gpr[reg::ESP]), (RETURN, stack + 8));
        self.served += 1;
        Some(cpu.gpr[reg::EAX] as i32)
    }

    /// `fgetc` as the program's import: its own code, then the call.
    fn fgetc(&mut self, file: u64) -> i32 {
        match self.machine(FGETC, [file, 0]) {
            Some(character) => character,
            None => self.int("fgetc", &[file]),
        }
    }

    /// The same, when the call may wait.
    fn fgetc_once(&mut self, file: u64) -> Option<i32> {
        match self.machine(FGETC, [file, 0]) {
            Some(character) => Some(character),
            None => self.once("fgetc", &[file]).map(|c| c as i32),
        }
    }

    fn ungetc(&mut self, character: i32, file: u64) -> i32 {
        let character = u64::from(character as u32);
        match self.machine(UNGETC, [character, file]) {
            Some(character) => character,
            None => self.int("ungetc", &[character, file]),
        }
    }

    fn text(&mut self, at: u64, text: &str) {
        self.memory.write_bytes_at(at, format!("{text}\0").as_bytes()).unwrap();
    }

    fn open(&mut self, mode: &str) -> u64 {
        self.text(NAME, "C:\\IN.TXT");
        self.text(MODE, mode);
        let file = self.call("fopen", &[NAME, MODE]);
        assert_ne!(file, 0, "{mode}");
        file
    }

    /// `length` characters by fread, as text.
    fn fread(&mut self, file: u64, length: u64) -> String {
        let n = self.call("fread", &[BYTES, 1, length, file]) as usize;
        String::from_utf8_lossy(&self.memory.read_bytes_at(BYTES, n).unwrap()).into_owned()
    }

    /// The rest of the stream as Visual C++'s `std::ifstream` reads it:
    /// a character, given back, and read again.
    fn ifstream(&mut self, file: u64) -> Vec<u8> {
        let mut text = Vec::new();
        loop {
            let character = self.fgetc(file);
            if character == EOF {
                return text;
            }
            assert_eq!(self.ungetc(character, file), character);
            assert_eq!(self.fgetc(file), character);
            text.push(character as u8);
        }
    }

    fn shown(&self, file: u64) -> bool {
        getc_window::shown(&self.ctx, file)
    }

    /// The place the `FILE` shows.
    fn place(&mut self, file: u64) -> u32 {
        self.memory.read_u32_at(file + u64::from(WORD)).unwrap()
    }
}

/// `steps`' answers with the windows and with every call made: the same.
/// The program with the windows, for what else a test looks at.
fn same(name: &str, content: &[u8], steps: impl Fn(&mut Program, &mut Vec<String>)) -> Program {
    let drive = TestDir::drive(name);
    let run = |off: bool| {
        ::std::fs::write(drive.join("IN.TXT"), content).unwrap();
        getc_window::OFF.with(|o| o.set(off));
        let mut program = Program::new(8);
        let mut answers = Vec::new();
        steps(&mut program, &mut answers);
        getc_window::OFF.with(|o| o.set(false));
        (answers, program)
    };
    let (shown, calls) = (run(false), run(true));
    assert_eq!(shown.0, calls.0);
    assert_eq!(calls.1.served, 0, "no window, no character from the program's code");
    assert!(shown.1.served > 0 && shown.1.calls < calls.1.calls, "{} of {} calls left", shown.1.calls, calls.1.calls);
    shown.1
}

/// `size` bytes read as `std::ifstream` reads them: the system calls made
/// and the characters the program's own code answered.
fn megabyte(name: &str, size: usize, windows: bool) -> (u32, u32) {
    let content: Vec<u8> = (0..size).map(|i| if i % 61 == 60 { b'\n' } else { b'a' + (i % 23) as u8 }).collect();
    let drive = TestDir::drive(name);
    ::std::fs::write(drive.join("IN.TXT"), &content).unwrap();
    getc_window::OFF.with(|o| o.set(!windows));
    let mut p = Program::new(8);
    let file = p.open("rb");
    assert!(p.ifstream(file) == content);
    assert_eq!(p.int("fclose", &[file]), 0);
    getc_window::OFF.with(|o| o.set(false));
    (p.calls, p.served)
}

#[test]
fn a_megabyte_read_as_ifstream_reads_it_is_a_call_for_each_fill() {
    // fopen, fclose, the first character of each of 256 fills and the
    // read that finds the end.
    assert_eq!(megabyte("getc3030-megabyte", 1 << 20, true), (2 + 256 + 1, 3 * (1 << 20) - 256));
}

#[test]
fn without_a_window_it_is_three_calls_a_character() {
    // (64 KiB; a megabyte so, measured once: 3,145,731 calls.)
    assert_eq!(megabyte("getc3030-calls-only", 1 << 16, false), (2 + 3 * (1 << 16) + 1, 0));
}

#[test]
fn text_mode_reads_the_same_characters_to_the_end() {
    // CR LF is LF, a CR alone stays, one CR LF lies across two fills
    // (4096 bytes each), and Ctrl+Z ends the text.
    let mut content = b"one\r\ntwo\rthree\r\n".to_vec();
    content.resize(4095, b'.');
    content.extend_from_slice(b"\r\nlast\r\n\x1Ahidden");
    let p = same("getc3030-text", &content, |p, out| {
        let file = p.open("r");
        let text = p.ifstream(file);
        assert!(text.starts_with(b"one\ntwo\rthree\n..") && text.ends_with(b".\nlast\n"), "{}", text.len());
        out.push(format!("{} {:?}", text.len(), text));
        out.push(format!("{} {} {}", p.int("feof", &[file]), p.int("ferror", &[file]), p.int("ftell", &[file])));
        // At the end it stays at the end, and shows nothing.
        out.push(format!("{} {}", p.fgetc(file), p.shown(file)));
    });
    assert!(p.calls < 20, "{}", p.calls);
}

#[test]
fn the_calls_find_the_stream_where_the_programs_code_left_it() {
    let content: Vec<u8> = (0..10_000u32).map(|i| b"0123456789abcdefghijklmnopqrstuvwxyz\n"[(i % 37) as usize]).collect();
    for mode in ["rb", "r"] {
        same("getc3030-calls", &content, |p, out| {
            let file = p.open(mode);
            let mut say = |what: &str, answer: String| out.push(format!("{what}: {answer}"));
            // Five characters, the last two by the program's code alone
            // once the first call showed the fill.
            let read: Vec<i32> = (0..5).map(|_| p.fgetc(file)).collect();
            say("fgetc", format!("{read:?}"));
            let at = p.int("ftell", &[file]);
            say("ftell", at.to_string());
            let back = p.ungetc(read[4], file);
            let again = p.fgetc(file);
            say("ungetc", format!("{back} {again} {}", p.int("ftell", &[file])));
            let bytes = p.fread(file, 7);
            say("fread", bytes);
            let next = p.fgetc(file);
            p.text(BYTES, "");
            let line = p.call("fgets", &[BYTES, 100, file]);
            let got = String::from_utf8_lossy(&p.memory.read_bytes_at(BYTES, 40).unwrap()).into_owned();
            say("fgets", format!("{next} {} {got:?}", line != 0));
            // Another character than the one read, and one more read.
            let read = p.fgetc(file);
            let other = p.ungetc(i32::from(b'#'), file);
            say("ungetc of another", format!("{read} {other} {} {}", p.fgetc(file), p.fgetc(file)));
            say("feof, ferror", format!("{} {}", p.int("feof", &[file]), p.int("ferror", &[file])));
            // The descriptor is where the fill left it, and a read of it
            // takes what follows the fill.
            let fd = p.int("_fileno", &[file]);
            let position = p.int("_lseek", &[fd as u64, 0, 1]);
            let read = p.call("_read", &[fd as u64, BYTES, 3]);
            say("_read", format!("{position} {read} {:?}", p.memory.read_bytes_at(BYTES, 3)));
            // fseek, and the code reads from there; back by SEEK_CUR.
            say("fseek", p.int("fseek", &[file, 5000, 0]).to_string());
            let read: Vec<i32> = (0..3).map(|_| p.fgetc(file)).collect();
            say("fgetc", format!("{read:?} {}", p.int("ftell", &[file])));
            let back = p.int("fseek", &[file, -2i64 as u64, 1]);
            say("fseek back", format!("{back} {} {}", p.int("ftell", &[file]), p.fgetc(file)));
            // The file's end by fseek and a read past it; then rewind.
            say("fseek end", format!("{} {} {}", p.int("fseek", &[file, 0, 2]), p.fgetc(file), p.int("feof", &[file])));
            p.call("rewind", &[file]);
            say("rewind", format!("{} {} {}", p.fgetc(file), p.fgetc(file), p.int("ftell", &[file])));
            // A buffer of 64 bytes: the fills are that long.
            say("setvbuf", p.int("setvbuf", &[file, 0, 0, 64]).to_string());
            let read: Vec<i32> = (0..200).map(|_| p.fgetc(file)).collect();
            say("fgetc", format!("{read:?} {}", p.int("ftell", &[file])));
            // The same stream on the file anew.
            let anew = p.call("freopen", &[NAME, MODE, file]);
            let read: Vec<i32> = (0..3).map(|_| p.fgetc(file)).collect();
            say("freopen", format!("{} {read:?} {}", anew == file, p.int("ftell", &[file])));
            say("fclose", p.int("fclose", &[file]).to_string());
        });
    }
}

/// What a line of the kept output's calls answer here (`machine`: the
/// 64-bit UCRT import's own code first; else every call a system call).
fn replayed(p: &mut Program, machine: bool, mode: &str, scenario: &str, calls: &str) -> String {
    let next = |p: &mut Program, file: u64| if machine { p.fgetc(file) } else { p.int("fgetc", &[file]) };
    let file = p.open(if mode == "text" { "r" } else { "rb" });
    let mut out = format!("{mode} {scenario}:");
    for call in calls.split_whitespace() {
        let name = call.split('=').next().unwrap();
        let answer = match name {
            "fgetc" => next(p, file),
            "ftell" => p.int("ftell", &[file]),
            "feof" => i32::from(p.int("feof", &[file]) != 0),
            "fseek" => p.int("fseek", &[file, 0, u64::from(scenario == "seek-cur")]),
            "read" => (0..12).take_while(|_| next(p, file) != EOF).count() as i32,
            _ => {
                let character = name.strip_prefix("ungetc(").and_then(|rest| rest.strip_suffix(')')).expect(call);
                let character: i32 = character.parse().unwrap();
                if machine {
                    p.ungetc(character, file)
                } else {
                    p.int("ungetc", &[u64::from(character as u32), file])
                }
            }
        };
        out += &format!(" {name}={answer}");
    }
    assert_eq!(p.int("fclose", &[file]), 0);
    out
}

#[test]
fn after_ungetc_the_stream_is_where_windows_has_it() {
    let drive = TestDir::drive("getc3030-windows");
    ::std::fs::write(drive.join("IN.TXT"), b"ab\r\ncd\r\nef").unwrap();
    let mut differs = Vec::new();
    let mut served = 0;
    for line in KEPT.lines().filter(|line| !line.starts_with('#')) {
        let (head, calls) = line.split_once(':').unwrap();
        let (mode, scenario) = head.split_once(' ').unwrap();
        let mut p = Program::new(8);
        let got = replayed(&mut p, true, mode, scenario, calls);
        if got != line {
            differs.push(format!("x64 window: {got}"));
        }
        served += p.served;
        // And when the system call serves every fgetc and ungetc (#3085):
        // 64-bit UCRT with no window, 32-bit, ARM64, and MSVCRT.
        for (dll, ptr_size, arm64) in [(UCRT, 8, false), (UCRT, 4, false), (UCRT, 8, true), ("MSVCRT.dll", 8, false), ("MSVCRT.dll", 4, false)] {
            getc_window::OFF.with(|o| o.set(true));
            let mut p = Program::with_dll(dll, ptr_size, arm64);
            let got = replayed(&mut p, false, mode, scenario, calls);
            getc_window::OFF.with(|o| o.set(false));
            if got != line {
                differs.push(format!("{dll} {ptr_size} arm64={arm64}: {got}"));
            }
        }
    }
    assert!(differs.is_empty(), "{}", differs.join("\n"));
    assert!(served > 40, "{served}");
}

#[test]
fn ungetc_distinguishes_eof_from_0xff_refuses_before_start_and_serves_nolock() {
    let drive = TestDir::drive("getc3085-edges");
    ::std::fs::write(drive.join("IN.TXT"), b"ab\r\ncd\r\nef").unwrap();
    for ptr_size in [8, 4] {
        let mut p = Program::with_dll(UCRT, ptr_size, false);
        let file = p.open("rb");
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'a'));
        // EOF (-1) changes nothing; 0x1FF != EOF, so its low byte 0xFF goes back.
        assert_eq!(p.int("ungetc", &[u64::from((-1i32) as u32), file]), EOF);
        assert_eq!(p.int("ftell", &[file]), 1);
        assert_eq!(p.int("ungetc", &[0x1FF, file]), 0xFF);
        assert_eq!(p.int("ftell", &[file]), 0);
        // Already at the fill's start: a second ungetc fails with EOF.
        assert_eq!(p.int("ungetc", &[u64::from(b'z'), file]), EOF);
        assert_eq!(p.int("fgetc", &[file]), 0xFF);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'b'));
        // _ungetc_nolock answers the low byte, keeps the byte over binary
        // SEEK_CUR, and refuses at the fill's start after SEEK_SET.
        assert_eq!(p.int("_ungetc_nolock", &[0x162, file]), 0x62);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'b'));
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'\r'));
        assert_eq!(p.int("_ungetc_nolock", &[u64::from(b'\n'), file]), i32::from(b'\n'));
        assert_eq!(p.int("fseek", &[file, 0, 1]), 0);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'\n'));
        assert_eq!(p.int("fclose", &[file]), 0);

        let file = p.open("rb");
        assert_eq!((p.int("fgetc", &[file]), p.int("fgetc", &[file])), (i32::from(b'a'), i32::from(b'b')));
        assert_eq!(p.int("fseek", &[file, 0, 0]), 0);
        assert_eq!(p.int("_ungetc_nolock", &[u64::from(b'q'), file]), EOF);
        assert_eq!(p.int("fgetc", &[file]), i32::from(b'a'));
        assert_eq!(p.int("fclose", &[file]), 0);

        let file = p.open("r");
        assert_eq!((p.int("fgetc", &[file]), p.int("fgetc", &[file]), p.int("fgetc", &[file])), (97, 98, 10));
        assert_eq!(p.int("_ungetc_nolock", &[10, file]), 10);
        assert_eq!(p.int("ftell", &[file]), 2);
        assert_eq!(p.int("fclose", &[file]), 0);
    }
}

#[test]
fn two_threads_share_out_the_characters_and_a_locked_stream_waits() {
    let drive = TestDir::drive("getc3030-threads");
    ::std::fs::write(drive.join("IN.TXT"), b"abcdefghijklmnop").unwrap();
    let mut p = Program::new(8);
    let file = p.open("rb");
    let mut text = Vec::new();
    for turn in 0..6 {
        p.memory.thread = 1 + turn % 2;
        text.push(p.fgetc(file) as u8);
    }
    assert_eq!((text.as_slice(), p.calls, p.served), (&b"abcdef"[..], 2, 5));
    // Thread 2 locks the stream: its own code reads on, thread 1's goes
    // on to the call, which waits and takes nothing.
    p.memory.thread = 2;
    p.call("_lock_file", &[file]);
    assert_eq!((p.fgetc(file), p.served), (i32::from(b'g'), 6));
    p.memory.thread = 1;
    assert_eq!(p.fgetc_once(file), None, "the other thread waits");
    assert_eq!(p.machine(UNGETC, [u64::from(b'g'), file]), None, "and gives nothing back");
    p.memory.thread = 2;
    assert_eq!((p.fgetc(file), p.ungetc(i32::from(b'h'), file), p.fgetc(file), p.served), (i32::from(b'h'), i32::from(b'h'), i32::from(b'h'), 9));
    p.call("_unlock_file", &[file]);
    p.memory.thread = 1;
    assert_eq!(p.fgetc_once(file), Some(i32::from(b'i')));
    assert_eq!((p.fgetc(file), p.int("ftell", &[file])), (i32::from(b'j'), 10));
}

#[test]
fn a_window_is_taken_back_by_any_call_and_shown_by_one_given_the_stream() {
    let drive = TestDir::drive("getc3030-calls-between");
    ::std::fs::write(drive.join("IN.TXT"), b"abcdefgh").unwrap();
    let mut p = Program::new(8);
    let file = p.open("rb");
    assert!(!p.shown(file) && p.place(file) == CLOSED, "nothing was read yet");
    assert_eq!(p.fgetc(file), i32::from(b'a'));
    assert!(p.shown(file) && p.place(file) == 1);
    assert_eq!(p.memory.read_u32_at(file + u64::from(END)), Some(8));
    let room = p.memory.read_u32_at(file + u64::from(BUFFER)).unwrap();
    assert_eq!(p.memory.read_bytes_at(u64::from(room), 8).unwrap(), b"abcdefgh");
    assert_eq!((p.fgetc(file), p.place(file)), (i32::from(b'b'), 2));
    // A call that has nothing to do with the stream: OTW has the place
    // again, and the next character is a call, which shows the fill.
    let generation = p.memory.read_u32_at(file + u64::from(WORD) + 4).unwrap();
    p.call("_errno", &[]);
    assert!(!p.shown(file) && p.place(file) == CLOSED);
    assert_eq!((p.machine(FGETC, [file, 0]), p.fgetc(file)), (None, i32::from(b'c')));
    assert!(p.shown(file) && p.place(file) == 3);
    assert_ne!(p.memory.read_u32_at(file + u64::from(WORD) + 4).unwrap(), generation, "a new generation each time");
    // A call into the C runtime that called the program back is not
    // over: what the program calls from inside it shows nothing, and
    // the runtime's own code finds the stream where the calls left it.
    assert!(getc_window::runtime_call(&p.ctx, "ucrtbase.dll") && !getc_window::runtime_call(&p.ctx, "KERNEL32.dll"));
    assert_eq!((p.int("fgetc", &[file]), p.shown(file)), (i32::from(b'd'), false));
    assert_eq!((p.fgetc(file), p.shown(file)), (i32::from(b'e'), false));
    getc_window::call_over(&p.ctx, &mut p.memory, true);
    assert!(p.shown(file) && p.place(file) == 5);
    // `_lock_file` and `_unlock_file` show it too.
    for name in ["_lock_file", "_unlock_file"] {
        p.call("_errno", &[]);
        p.call(name, &[file]);
        assert!(p.shown(file), "{name}");
    }
    assert_eq!((p.fgetc(file), p.served), (i32::from(b'f'), 2));
}

#[test]
fn a_closed_stream_and_a_file_used_again_show_nothing_of_before() {
    let drive = TestDir::drive("getc3030-closed");
    ::std::fs::write(drive.join("IN.TXT"), b"first").unwrap();
    let mut p = Program::new(8);
    let file = p.open("rb");
    assert_eq!((p.fgetc(file), p.fgetc(file), p.shown(file)), (i32::from(b'f'), i32::from(b'i'), true));
    assert_eq!(p.int("fclose", &[file]), 0);
    assert!(!p.shown(file) && p.place(file) == CLOSED);
    assert_eq!(p.machine(FGETC, [file, 0]), None, "a closed stream's FILE");
    assert_eq!(p.machine(UNGETC, [u64::from(b'i'), file]), None);
    // Another file, its stream in the same block and its first fill as
    // long as the one before: the window holds the new text.
    ::std::fs::write(drive.join("IN.TXT"), b"other").unwrap();
    let again = p.open("rb");
    assert_eq!(again, file, "the block is used again");
    assert!(!p.shown(file) && p.place(file) == CLOSED);
    assert_eq!((p.machine(FGETC, [file, 0]), p.fgetc(file), p.fgetc(file)), (None, i32::from(b'o'), i32::from(b't')));
    let room_now = p.memory.read_u32_at(file + u64::from(BUFFER)).unwrap();
    assert_eq!(p.memory.read_bytes_at(u64::from(room_now), 5).unwrap(), b"other");
    // freopen: the same.
    ::std::fs::write(drive.join("IN.TXT"), b"third").unwrap();
    assert_eq!(p.call("freopen", &[NAME, MODE, file]), file);
    assert!(!p.shown(file));
    assert_eq!((p.machine(FGETC, [file, 0]), p.fgetc(file), p.fgetc(file)), (None, i32::from(b't'), i32::from(b'h')));
    assert_eq!(p.int("fclose", &[file]), 0);
}

#[test]
fn streams_that_are_not_a_disk_files_buffered_bytes_stay_calls() {
    let drive = TestDir::drive("getc3030-not");
    ::std::fs::write(drive.join("IN.TXT"), b"abcdefgh").unwrap();
    // Without a buffer.
    let mut p = Program::new(8);
    let file = p.open("rb");
    assert_eq!(p.int("setvbuf", &[file, 0, 4, 0]), 0);
    assert_eq!((p.fgetc(file), p.fgetc(file), p.shown(file), p.served), (i32::from(b'a'), i32::from(b'b'), false, 0));
    // Before any fill, a character given back waits in front of it;
    // once a fill is read, another character given back replaces the
    // byte in the fill and the window shows the updated fill.
    let file = p.open("rb");
    assert_eq!((p.ungetc(i32::from(b'@'), file), p.shown(file)), (i32::from(b'@'), false));
    assert_eq!((p.fgetc(file), p.shown(file)), (i32::from(b'@'), false));
    assert_eq!((p.fgetc(file), p.shown(file)), (i32::from(b'a'), true));
    assert_eq!((p.ungetc(i32::from(b'#'), file), p.shown(file)), (i32::from(b'#'), true));
    let served_before = p.served;
    assert_eq!((p.fgetc(file), p.fgetc(file), p.served), (i32::from(b'#'), i32::from(b'b'), served_before + 2));
    // The file's end noted: nothing shown until it is taken back.
    let file = p.open("rb");
    assert_eq!(p.ifstream(file), b"abcdefgh");
    assert!(!p.shown(file) && p.int("feof", &[file]) != 0);
    assert_eq!((p.ungetc(i32::from(b'h'), file), p.shown(file), p.int("feof", &[file])), (i32::from(b'h'), false, 0));
    assert_eq!((p.fgetc(file), p.fgetc(file)), (i32::from(b'h'), EOF));
    // A stream for update with a character written and waiting.
    let file = p.open("r+b");
    assert_eq!(p.fgetc(file), i32::from(b'a'));
    assert_eq!(p.int("fseek", &[file, 0, 1]), 0);
    assert_eq!((p.int("fputc", &[u64::from(b'X'), file]), p.shown(file)), (i32::from(b'X'), false));
    assert_eq!(p.int("fflush", &[file]), 0);
    assert_eq!(p.int("fseek", &[file, 0, 1]), 0);
    assert_eq!((p.fgetc(file), p.fgetc(file), p.shown(file)), (i32::from(b'c'), i32::from(b'd'), true));
    assert_eq!(p.int("fclose", &[file]), 0);
    // A stream in a Unicode mode, and standard input.
    let served = p.served;
    let file = p.open("r, ccs=UTF-8");
    p.fgetc(file);
    p.call("fgetwc", &[file]);
    assert!(!p.shown(file));
    let stdin = p.call("__acrt_iob_func", &[0]);
    p.once("feof", &[stdin]);
    p.call("_lock_file", &[stdin]);
    p.call("_unlock_file", &[stdin]);
    assert!(!p.shown(stdin) && p.machine(FGETC, [stdin, 0]).is_none());
    assert_eq!(p.served, served);
}

#[test]
fn a_32_bit_and_an_arm64_program_are_shown_nothing() {
    let drive = TestDir::drive("getc3030-others");
    ::std::fs::write(drive.join("IN.TXT"), b"abcdefgh").unwrap();
    let name = |name: &str| ImportName::ByName(name.into());
    for (ptr_size, arm64) in [(4, false), (8, true)] {
        let mut p = Program::new(ptr_size);
        p.ctx.shared.borrow_mut().arm64 = arm64;
        let file = p.open("rb");
        let before = p.memory.read_bytes_at(file, 0x70).unwrap();
        let read: Vec<i32> = (0..3).map(|_| p.int("fgetc", &[file])).collect();
        assert_eq!((read, p.shown(file)), (vec![97, 98, 99], false), "{ptr_size} {arm64}");
        // (Its lock aside, nothing of the block was written.)
        let after = p.memory.read_bytes_at(file, 0x70).unwrap();
        assert_eq!(after[0x58..], before[0x58..], "{ptr_size} {arm64}");
        if arm64 {
            assert!(SystemCalls::native_x64(&p.ctx, UCRT, &name("fgetc")).is_none());
        }
    }
    // The code is the UCRT's imports' in a 64-bit x86 program; MSVCRT's
    // standard streams have no room behind them.
    let p = Program::new(8);
    for function in ["fgetc", "getc", "ungetc"] {
        let native = SystemCalls::native_x64(&p.ctx, UCRT, &name(function)).expect(function);
        assert!(native.slow && native.code.len() > 0x40, "{function}");
        assert!(SystemCalls::native_x64(&p.ctx, "msvcrt.dll", &name(function)).is_none(), "{function}");
    }
    for function in ["fgetwc", "_fgetc_nolock", "fgets", "getchar"] {
        assert!(!super::getc_native::is(function), "{function}");
    }
}
