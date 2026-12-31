use otw_win32_core::win32::ucrt::streambuf;
// A stream's buffer (#999) against Windows: `testdata/probe999-crt-*.txt`
// are the output of `scripts/windows-oracle/probe999.c`'s `crt` part
// (ucrtbase.dll and msvcrt.dll, Windows Server 2025 and 2022, run
// 50509892105), replayed here line by line for the UCRT, 64-bit
// MSVCRT.DLL and 32-bit MSVCRT.DLL: the same calls on a file of the
// test's own drive C:, in the order the probe made them (its printf's
// arguments right to left, as MSVC evaluates them), the line OTW's
// answers make compared with Windows' whole. The `exit` lines (a child
// process each) are held by `the_process_end_writes_the_buffers`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use otw_win32_core::win32::nt6::testing::Sparse;
use super::*;

const PATH: u32 = 0x1000;
const MODE: u32 = 0x1100;
const TEXT: u32 = 0x1200;
const VBUF: u32 = 0x2000;
const BIG: u32 = 0x10000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dll {
    Ucrt,
    Msvcrt64,
    Msvcrt32,
}

struct Memory {
    bytes: Sparse,
    x86: bool,
    /// The thread that calls is a worker, not the process's last (#1019).
    worker: bool,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            bytes: otw_win32_core::win32::nt6::testing::Sparse(Default::default(), 0),
            x86: false,
            worker: false,
        }
    }
}


impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.x86 {
            4
        } else {
            8
        }
    }
    fn end_thread(&mut self, _code: u32) -> bool {
        self.worker
    }
}

struct Probe {
    ctx: ApiContext,
    m: Memory,
    dll: Dll,
    drive: std::path::PathBuf,
}

impl Probe {
    fn new(dll: Dll) -> Self {
        let drive = otw_win32_core::win32::crt::TestDir::drive(&format!("streambuf-{dll:?}")).kept();
        let mut probe = Self { ctx: ApiContext::default(), m: Memory { x86: dll == Dll::Msvcrt32, ..Memory::default() }, dll, drive };
        probe.m.write_bytes(PATH, b"C:\\PROBE999.TMP\0").unwrap();
        probe
    }

    /// An `int` (or `long`) answer.
    fn int(&mut self, name: &str, args: &[u64]) -> i64 {
        match self.dll {
            Dll::Ucrt => i64::from(otw_win32_core::win32::ucrt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as i32),
            Dll::Msvcrt64 => i64::from(otw_win32_core::win32::msvcrt64::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as i32),
            Dll::Msvcrt32 => {
                let slots: Vec<u32> = args.iter().map(|&a| a as u32).collect();
                let import = otw_win32_core::kernel::pe::ImportName::ByName(name.into());
                i64::from(otw_win32_core::win32::msvcrt::call(&self.ctx, &mut self.m, &import, &slots).unwrap_or_else(|| panic!("{name}")).value as i32)
            }
        }
    }

    /// A pointer answer.
    fn ptr(&mut self, name: &str, args: &[u64]) -> u64 {
        match self.dll {
            Dll::Msvcrt32 => self.int(name, args) as u32 as u64,
            Dll::Ucrt => otw_win32_core::win32::ucrt::call(&self.ctx, &mut self.m, name, args).unwrap().wide.unwrap(),
            Dll::Msvcrt64 => otw_win32_core::win32::msvcrt64::call(&self.ctx, &mut self.m, name, args).unwrap().wide.unwrap(),
        }
    }

    fn errno_at(&mut self) -> u32 {
        self.ptr("_errno", &[]) as u32
    }

    fn serr(&mut self) -> u32 {
        let at = self.errno_at();
        let value = self.m.read_u32(at).unwrap();
        self.m.write_u32(at, 0).unwrap();
        value
    }

    fn disk(&self) -> i64 {
        std::fs::metadata(self.drive.join("PROBE999.TMP")).map_or(-1, |m| m.len() as i64)
    }

    fn open(&mut self, mode: &str) -> u64 {
        self.m.write_bytes(MODE, mode.as_bytes()).unwrap();
        self.m.write_bytes(MODE + mode.len() as u32, &[0]).unwrap();
        let file = self.ptr("fopen", &[u64::from(PATH), u64::from(MODE)]);
        assert_ne!(file, 0, "fopen {mode}");
        file
    }

    fn fputs(&mut self, text: &str, file: u64) -> i64 {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.m.write_bytes(TEXT + text.len() as u32, &[0]).unwrap();
        self.int("fputs", &[u64::from(TEXT), file])
    }

    fn fill(&mut self, file: u64, from: usize, to: usize) {
        for i in from..to {
            self.int("fputc", &[if i % 10 == 9 { 10 } else { u64::from(b'x') }, file]);
        }
    }

    /// The probe's `tell`: " KEY=FTELL/LSEEK", the position asked first.
    fn tell(&mut self, key: &str, file: u64) -> String {
        let fd = self.int("_fileno", &[file]) as u64;
        let at = self.int("_lseek", &[fd, 0, 1]);
        let told = self.int("ftell", &[file]);
        format!(" {key}={told}/{at}")
    }

    /// The probe's `make`: lines of eight letters and CR LF, a Ctrl+Z at `z`.
    fn make(&self, size: usize, z: i64) {
        let mut content: Vec<u8> = (0..size)
            .map(|i| match i % 10 {
                8 => b'\r',
                9 => b'\n',
                k => b'a' + ((i / 10 + k) % 26) as u8,
            })
            .collect();
        if z >= 0 && (z as usize) < size {
            content[z as usize] = 0x1A;
        }
        std::fs::write(self.drive.join("PROBE999.TMP"), content).unwrap();
    }

    fn read_case(&mut self, name: &str, mode: &str, size: usize, z: i64) -> String {
        self.make(size, z);
        let mut out = String::new();
        let file = self.open(mode);
        let vbuf = if name.ends_with("-vbuf100") {
            Some(100)
        } else if name.ends_with("-nobuf") {
            Some(0)
        } else {
            None
        };
        if let Some(v) = vbuf {
            let kind = if v != 0 { streambuf::IOFBF } else { streambuf::IONBF };
            out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, u64::from(kind), v]));
        }
        let mut n = 0;
        while self.int("fgetc", &[file]) != -1 {
            n += 1;
            if [1, 100, 4000, 4096, 5000].contains(&n) {
                out += &self.tell(&format!("at{n}"), file);
            }
        }
        out += &format!(" count={n} feof={}", u32::from(self.int("feof", &[file]) != 0));
        out += &self.tell("end", file);
        out += &format!(" fseek={}", self.int("fseek", &[file, 0, 1]));
        out += &self.tell("then", file);
        let next: Vec<String> = (0..3).map(|_| self.int("fgetc", &[file]).to_string()).collect();
        out += &format!(" next={}", next.join(","));
        out += &self.tell("after", file);
        self.int("fclose", &[file]);
        out
    }

    fn fread_case(&mut self, mode: &str, size: usize, z: i64, ask: u64) -> String {
        self.make(size, z);
        let file = self.open(mode);
        let mut out = format!(" got={}", self.int("fread", &[u64::from(BIG), 1, ask, file]));
        out += &self.tell("tell", file);
        out += &format!(" got2={}", self.int("fread", &[u64::from(BIG), 1, ask, file]));
        out += &self.tell("tell2", file);
        self.int("fclose", &[file]);
        out
    }

    fn write_case(&mut self, case: &str, mode: &str) -> String {
        let file = self.open(mode);
        let mut out = String::new();
        let (nbf, fbf, lbf) = (u64::from(streambuf::IONBF), u64::from(streambuf::IOFBF), u64::from(streambuf::IOLBF));
        match case {
            "fputs" => {
                let d = self.disk();
                out += &format!(" ret={} disk={d}", self.fputs("abc\n", file));
                let d = self.disk();
                out += &format!(" ftell={} disk={d}", self.int("ftell", &[file]));
                let d = self.disk();
                out += &format!(" fflush={} disk={d}", self.int("fflush", &[file]));
                let d = self.disk();
                out += &format!(" fclose={} disk={d}", self.int("fclose", &[file]));
                return out;
            }
            "fill" => {
                let mut at = 0;
                for mark in [1, 512, 4095, 4096, 4097, 8191, 8192, 8193, 12289] {
                    self.fill(file, at, mark);
                    at = mark;
                    out += &format!(" {at}:disk={}", self.disk());
                }
            }
            "fwrite-big" => {
                self.int("fputc", &[u64::from(b'a'), file]);
                self.m.write_bytes(BIG, &[b'z'; 9000]).unwrap();
                let d = self.disk();
                out += &format!(" ret={} disk={d}", self.int("fwrite", &[u64::from(BIG), 1, 9000, file]));
                out += &format!(" ftell={}", self.int("ftell", &[file]));
            }
            "nobuf" | "lbf" | "setbuf-null" => {
                match case {
                    "nobuf" => out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, nbf, 0])),
                    "lbf" => out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, lbf, 100])),
                    _ => {
                        self.int("setbuf", &[file, 0]);
                    }
                }
                let d = self.disk();
                out += &format!(" ret={} disk={d}", self.fputs("abc\n", file));
                self.int("fclose", &[file]);
                return out;
            }
            "fbf100" => {
                out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, fbf, 100]));
                for (from, to) in [(0, 99), (99, 100), (100, 101), (101, 250)] {
                    self.fill(file, from, to);
                    out += &format!(" {to}:disk={}", self.disk());
                }
            }
            "own100" | "setbuf" => {
                let marks: &[usize] = if case == "setbuf" {
                    self.int("setbuf", &[file, u64::from(VBUF)]);
                    &[511, 512, 513]
                } else {
                    out += &format!(" setvbuf={}", self.int("setvbuf", &[file, u64::from(VBUF), fbf, 100]));
                    &[100, 101]
                };
                let mut at = 0;
                for &mark in marks {
                    self.fill(file, at, mark);
                    at = mark;
                    out += &format!(" {at}:disk={}", self.disk());
                }
            }
            _ if case.starts_with("fbf-size") => {
                let size: u64 = case["fbf-size".len()..].parse().unwrap();
                self.serr();
                out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, fbf, size]));
                out += &format!(" errno={}", self.serr());
                self.fill(file, 0, 600);
                out += &format!(" 600:disk={}", self.disk());
                self.fill(file, 600, 5000);
                out += &format!(" 5000:disk={}", self.disk());
            }
            "bad-mode" => {
                self.serr();
                out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, 5, 100]));
                out += &format!(" errno={}", self.serr());
            }
            "late" => {
                self.fputs("abc", file);
                out += &format!(" disk={}", self.disk());
                out += &format!(" setvbuf={}", self.int("setvbuf", &[file, 0, nbf, 0]));
                let d = self.disk();
                out += &format!(" errno={} disk={d}", self.serr());
                let d = self.disk();
                out += &format!(" ret={} disk={d}", self.fputs("de", file));
                self.int("fclose", &[file]);
                out += &format!(" closed:disk={}", self.disk());
                return out;
            }
            "fseek" => {
                self.fputs("abc\n", file);
                let d = self.disk();
                out += &format!(" fseek={} disk={d}", self.int("fseek", &[file, 0, 1]));
                self.fputs("de", file);
                let d = self.disk();
                out += &format!(" fseek0={} disk={d}", self.int("fseek", &[file, 0, 0]));
            }
            "flushall" => {
                self.fputs("abc\n", file);
                let d = self.disk();
                out += &format!(" flushall={} disk={d}", self.int("_flushall", &[]));
                self.fputs("de", file);
                let d = self.disk();
                out += &format!(" fflush-null={} disk={d}", self.int("fflush", &[0]));
            }
            "w+read" => {
                self.fputs("abc\n", file);
                let before = self.disk();
                let r = self.int("fseek", &[file, 0, 0]);
                out += &format!(" disk={} fseek0={r} disk={before}", self.disk());
                out += &format!(" fgetc={}", self.int("fgetc", &[file]));
                out += &self.tell("tell", file);
            }
            other => panic!("{other}"),
        }
        self.int("fclose", &[file]);
        if matches!(case, "fill" | "fwrite-big") {
            out += &format!(" closed:disk={}", self.disk());
        }
        out
    }

    /// OTW's answer to a line of the probe's: the text after "=>".
    fn line(&mut self, line: &str) -> Option<String> {
        let (call, _) = line.split_once(" =>")?;
        let words: std::collections::HashMap<&str, &str> = call.split(' ').skip(1).filter_map(|w| w.split_once('=')).collect();
        let number = |key: &str| words[key].parse::<i64>().unwrap();
        Some(match call.split(' ').next()? {
            "read" => self.read_case(words["case"], words["mode"], number("size") as usize, number("z")),
            "fread" => self.fread_case(words["mode"], number("size") as usize, number("z"), number("ask") as u64),
            "write" => self.write_case(words["case"], words["mode"]),
            _ => return None,
        })
    }
}

fn replay(text: &str, dll: Dll) -> usize {
    let mut probe = Probe::new(dll);
    let (mut checked, mut failures) = (0, Vec::new());
    for line in text.lines() {
        let Some(got) = probe.line(line) else { continue };
        // (What the probe's own invalid-parameter handler printed.)
        let want = line.split_once(" =>").unwrap().1.replace(" invalid-parameter", "");
        checked += 1;
        if got != want {
            failures.push(format!("{line}\n    OTW:{got}"));
        }
    }
    assert!(failures.is_empty(), "{dll:?}: {} of {checked} differ:\n{}", failures.len(), failures.join("\n"));
    checked
}

/// #999: reads (fgetc to the end, ftell and the descriptor's position on
/// the way, fseek(0, SEEK_CUR) and on; fread), what reaches the disk as
/// a stream is written, setvbuf, setbuf, fseek, _flushall: every line
/// of the UCRT's.
#[test]
fn the_ucrts_stream_buffer_is_windows() {
    assert_eq!(replay(include_str!("../../../../otw-win32-core/src/win32/ucrt/testdata/probe999-crt-ucrtbase.txt"), Dll::Ucrt), 34 + 2 * 23);
}

/// The same of MSVCRT.DLL's, 64-bit and 32-bit (Windows gave both
/// run-times the same answers but for the UCRT's invalid-parameter
/// handler).
#[test]
fn msvcrts_stream_buffer_is_windows() {
    for dll in [Dll::Msvcrt64, Dll::Msvcrt32] {
        assert_eq!(replay(include_str!("../../../../otw-win32-core/src/win32/ucrt/testdata/probe999-crt-msvcrt.txt"), dll), 34 + 2 * 23, "{dll:?}");
    }
}

/// #999, probe999.c's `exit` lines: a child process wrote "abc\n" to a
/// stream of a file and ended; the file had it after exit, _exit,
/// ExitProcess (and FreeLibrary of the run-time before ExitProcess,
/// ExitThread of its last thread, a return from main), not after
/// TerminateProcess. (FreeLibrary itself writes them only when the DLL
/// goes, #1019's `end1019` lines: OTW's run-time DLLs never go.)
#[test]
fn the_process_end_writes_the_buffers() {
    for how in ["exit", "_exit", "ExitProcess", "TerminateProcess"] {
        let mut probe = Probe::new(Dll::Ucrt);
        let file = probe.open("w");
        probe.fputs("abc\n", file);
        assert_eq!(probe.disk(), 0, "{how}: waiting");
        let outcome = match how {
            "exit" | "_exit" => otw_win32_core::win32::ucrt::call(&probe.ctx, &mut probe.m, how, &[3]),
            _ => otw_win32_core::win32::dispatch_with_memory(&probe.ctx, &mut probe.m, "KERNEL32.dll", &otw_win32_core::kernel::pe::ImportName::ByName(how.into()), &[if how == "ExitProcess" { 3 } else { u32::MAX }, 3], 0),
        };
        let _ = outcome;
        let written = std::fs::read(probe.drive.join("PROBE999.TMP")).unwrap();
        assert_eq!(written, if how == "TerminateProcess" { &b""[..] } else { &b"abc\r\n"[..] }, "{how}");
    }
}

// ── The standard streams (#1019) ────────────────────────────────────────

/// What a standard stream of probe999.c's `std1019` lines goes to.
enum StdTo {
    /// A file (its handle).
    File(u32),
    /// A pipe (its read end, its write end).
    Pipe(u32, u32),
    /// The process's console.
    Console,
}

impl Probe {
    /// A probe of a process of its own (its state's, drawn as every
    /// test state's is): pipes and consoles are the whole kernel's.
    fn process(dll: Dll) -> Self {
        Self::new(dll)
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> u64 {
        let outcome = otw_win32_core::win32::ipc::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(outcome.value as u64)
    }

    fn pipe(&mut self) -> (u32, u32) {
        assert_eq!(self.kernel("CreatePipe", &[0x3000, 0x3008, 0, 1 << 16]), 1);
        (self.m.read_u32(0x3000).unwrap(), self.m.read_u32(0x3008).unwrap())
    }

    /// The bytes waiting in a pipe.
    fn waiting(&mut self, read: u32) -> i64 {
        assert_eq!(self.kernel("PeekNamedPipe", &[u64::from(read), 0, 0, 0, 0x3010, 0]), 1);
        i64::from(self.m.read_u32(0x3010).unwrap())
    }

    /// The probe's `arrived`: a file's size, the bytes waiting in the
    /// pipe, the console's characters that are not spaces.
    fn arrived(&mut self, to: &StdTo) -> i64 {
        match *to {
            StdTo::File(_) => std::fs::metadata(self.drive.join("PROBE1019.OUT")).map_or(-1, |m| m.len() as i64),
            StdTo::Pipe(read, _) => self.waiting(read),
            StdTo::Console => {
                let pid = self.ctx.shared.borrow().pid;
                crate::win32::console::with(|s| {
                    let console = s.console_of(pid).expect("a console");
                    let screen = s.consoles[&console].screen();
                    let (_, height) = screen.size();
                    (0..height).map(|y| screen.row(y).iter().filter(|c| c.ch != u16::from(b' ') && c.ch != 0).count() as i64).sum()
                })
            }
        }
    }

    /// The child of a `std1019` line: its log, then the parent's
    /// ` code=3` and, for a file or a pipe, what it held at the end.
    fn std_case(&mut self, which: &str, target: &str, vbuf: &str) -> String {
        let index: usize = match which {
            "in" => 0,
            "out" => 1,
            _ => 2,
        };
        let to = match target {
            "file" => {
                let handle = otw_win32_core::win32::crt::open_file(&self.ctx, b"C:\\PROBE1019.OUT", true, true, true, true, false).unwrap();
                StdTo::File(handle)
            }
            "pipe" => {
                let (read, write) = self.pipe();
                StdTo::Pipe(read, write)
            }
            _ => {
                assert!(crate::win32::console::alloc(&self.ctx, "probe1019"));
                StdTo::Console
            }
        };
        let stream = self.ptr("__acrt_iob_func", &[index as u64]);
        let stream = match self.dll {
            // (The probe's msvcrt streams: `__iob_func`'s.)
            Dll::Msvcrt64 => self.ptr("__iob_func", &[]) + 48 * index as u64,
            _ => stream,
        };
        if index == 0 {
            let lines: Vec<u8> = (0..5000).map(|i| b"line\r\n"[i % 6]).collect();
            let handle = match to {
                StdTo::File(handle) => {
                    std::fs::write(self.drive.join("PROBE1019.OUT"), &lines).unwrap();
                    handle
                }
                StdTo::Pipe(read, write) => {
                    assert_eq!(otw_win32_core::win32::crt::write_file(&self.ctx, &mut otw_win32_core::win32::heap::NoGuestMemory, write, &lines), Some(5000));
                    read
                }
                StdTo::Console => unreachable!(),
            };
            self.ctx.shared.borrow_mut().std_handles[0] = handle;
            let mut out = format!(" isatty={}", self.int("_isatty", &[0]));
            if vbuf == "nbf" {
                out += &format!(" setvbuf={}", self.int("setvbuf", &[stream, 0, u64::from(streambuf::IONBF), 0]));
            }
            let place = |probe: &mut Self| match to {
                StdTo::File(handle) => format!(" pos={}", otw_win32_core::win32::crt::seek_file(&probe.ctx, handle, 0, 1).unwrap()),
                StdTo::Pipe(read, _) => format!(" left={}", probe.waiting(read)),
                StdTo::Console => unreachable!(),
            };
            out += &format!(" fgetc={}", self.int("fgetc", &[stream]));
            out += &place(self);
            self.m.write_bytes(BIG, &[0; 64]).unwrap();
            self.ptr("fgets", &[u64::from(BIG), 64, stream]);
            let line = self.m.read_bytes(BIG, 64).unwrap();
            out += &format!(" fgets={}", line.iter().position(|&b| b == 0).unwrap());
            out += &place(self);
            return out;
        }
        if let StdTo::File(handle) | StdTo::Pipe(_, handle) = to {
            self.ctx.shared.borrow_mut().std_handles[index] = handle;
        }
        let mut out = format!(" isatty={}", self.int("_isatty", &[index as u64]));
        let (nbf, fbf, lbf) = (u64::from(streambuf::IONBF), u64::from(streambuf::IOFBF), u64::from(streambuf::IOLBF));
        match vbuf {
            "nbf" => out += &format!(" setvbuf={}", self.int("setvbuf", &[stream, 0, nbf, 0])),
            "fbf100" => out += &format!(" setvbuf={}", self.int("setvbuf", &[stream, 0, fbf, 100])),
            "lbf100" => out += &format!(" setvbuf={}", self.int("setvbuf", &[stream, 0, lbf, 100])),
            _ => {}
        }
        out += &format!(" start={}", self.arrived(&to));
        self.int("fputc", &[u64::from(b'a'), stream]);
        out += &format!(" fputc={}", self.arrived(&to));
        self.fputs("bc\n", stream);
        out += &format!(" fputs={}", self.arrived(&to));
        self.m.write_bytes(BIG, &[b'x'; 5000]).unwrap();
        self.int("fwrite", &[u64::from(BIG), 1, 5000, stream]);
        out += &format!(" fwrite5000={}", self.arrived(&to));
        // WriteFile on the same handle.
        match to {
            StdTo::File(handle) | StdTo::Pipe(_, handle) => assert_eq!(otw_win32_core::win32::crt::write_file(&self.ctx, &mut self.m, handle, b"W"), Some(1)),
            StdTo::Console => assert!(crate::win32::console::write_std(&self.ctx, &mut self.m, index as u32, b"W")),
        }
        out += &format!(" WriteFile={}", self.arrived(&to));
        self.fputs("d", stream);
        out += &format!(" d={}", self.arrived(&to));
        self.int("fflush", &[stream]);
        out += &format!(" fflush={}", self.arrived(&to));
        self.fputs("e", stream);
        out += &format!(" e={}", self.arrived(&to));
        // The child returns 3 from main: exit(3).
        let _ = otw_win32_core::win32::ucrt::call(&self.ctx, &mut self.m, "exit", &[3]);
        out += " code=3";
        let got = match to {
            StdTo::File(_) => std::fs::read(self.drive.join("PROBE1019.OUT")).unwrap(),
            StdTo::Pipe(read, _) => {
                let n = self.waiting(read);
                self.kernel("PeekNamedPipe", &[u64::from(read), 0x10_0000, n as u64, 0x3010, 0, 0]);
                self.m.read_bytes(0x10_0000, n as usize).unwrap()
            }
            StdTo::Console => return out,
        };
        out += &format!(" final={} tail=", got.len());
        for b in &got[got.len().saturating_sub(24)..] {
            out += &format!("{b:02x}");
        }
        if let Some(at) = got.iter().position(|&b| b == b'W') {
            out += &format!(" W@{at}");
        }
        out
    }
}

fn replay_std(text: &str, dll: Dll) -> usize {
    let (mut checked, mut failures) = (0, Vec::new());
    for line in text.lines() {
        let Some((call, want)) = line.split_once(" =>") else { continue };
        let words: std::collections::HashMap<&str, &str> = call.split(' ').skip(1).filter_map(|w| w.split_once('=')).collect();
        if !call.starts_with("std1019 ") {
            continue;
        }
        let mut probe = Probe::process(dll);
        let got = probe.std_case(words["stream"], words["target"], words["vbuf"]);
        crate::win32::console::process_ended(probe.pid());
        checked += 1;
        if got != want {
            failures.push(format!("{line}\n    OTW:{got}"));
        }
    }
    assert!(failures.is_empty(), "{dll:?}: {} of {checked} differ:\n{}", failures.len(), failures.join("\n"));
    checked
}

/// #1019, probe999.c's `std1019` lines (Windows Server 2025 and 2022 the
/// same, run 50516063300): stdout on a file or a pipe has the run-time's
/// 4096 bytes as a stream on a file has (a WriteFile on its handle comes
/// before what waits), stderr none; on the console each call's text goes
/// at once; setvbuf gives any of them its buffer, the console's too;
/// stdin on a file or a pipe fills 4096 bytes at a time (two with
/// `_IONBF`); `_isatty` is 64 for the console, 0 for a file or a pipe.
#[test]
fn the_ucrts_standard_streams_are_buffered_as_on_windows() {
    assert_eq!(replay_std(include_str!("../../../../otw-win32-core/src/win32/ucrt/testdata/probe1019-std-ucrtbase.txt"), Dll::Ucrt), 28);
}

/// The same of MSVCRT.DLL's (`__iob_func`'s) streams, whose stderr on a
/// file or a pipe is buffered as its stdout is.
#[test]
fn msvcrts_standard_streams_are_buffered_as_on_windows() {
    assert_eq!(replay_std(include_str!("../../../../otw-win32-core/src/win32/ucrt/testdata/probe1019-std-msvcrt.txt"), Dll::Msvcrt64), 28);
}

/// #2878: everything written to stdout goes through its one buffer, so it
/// arrives in a pipe in the order it was written, once. puts and putchar
/// went past the buffer, and MSVCRT's printf had another than its
/// `__iob_func`'s stdout: LosslessCut read ffprobe's JSON with a `}`
/// before its `{`.
#[test]
fn what_is_written_to_stdout_arrives_in_its_order() {
    const FORMAT: u32 = 0x1300;
    for dll in [Dll::Ucrt, Dll::Msvcrt64, Dll::Msvcrt32] {
        let mut probe = Probe::process(dll);
        let (read, write) = probe.pipe();
        probe.ctx.shared.borrow_mut().std_handles[1] = write;
        let stdout = match dll {
            Dll::Ucrt => probe.ptr("__acrt_iob_func", &[1]),
            Dll::Msvcrt64 => probe.ptr("__iob_func", &[]) + 48,
            Dll::Msvcrt32 => probe.ptr("__iob_func", &[]) + 32,
        };
        probe.fputs("{", stdout);
        assert_eq!(probe.int("putchar", &[u64::from(b'}')]), i64::from(b'}'));
        probe.m.write_bytes(FORMAT, b"[%d]\0").unwrap();
        match dll {
            Dll::Ucrt => {
                probe.m.write_bytes(0x1400, &7u64.to_le_bytes()).unwrap();
                probe.int("__stdio_common_vfprintf", &[0, stdout, u64::from(FORMAT), 0, 0x1400]);
            }
            Dll::Msvcrt64 | Dll::Msvcrt32 => {
                let mut slots = vec![0; 32];
                (slots[0], slots[1]) = (u64::from(FORMAT), 7);
                probe.int("printf", &slots);
            }
        }
        probe.m.write_bytes(TEXT, b"line\0").unwrap();
        assert!(probe.int("puts", &[u64::from(TEXT)]) >= 0);
        probe.int("fputc", &[u64::from(b'.'), stdout]);
        assert_eq!(probe.waiting(read), 0, "{dll:?}: all of it waits in the buffer");
        assert_eq!(probe.int("fflush", &[stdout]), 0);
        let came = otw_win32_core::win32::crt::read_file(&probe.ctx, &mut probe.m, read, 100).unwrap();
        assert_eq!(String::from_utf8_lossy(&came), "{}[7]line\r\n.", "{dll:?}");
    }
}

/// #1019, probe999.c's `end1019` lines: the last thread's ExitThread
/// writes the buffers as ExitProcess does (stdout on a file too); a
/// worker's that is not the last does not.
#[test]
fn the_last_threads_exit_writes_the_buffers() {
    for last in [true, false] {
        let mut probe = Probe::process(Dll::Ucrt);
        let out = otw_win32_core::win32::crt::open_file(&probe.ctx, b"C:\\PROBE1019.OUT", true, true, true, true, false).unwrap();
        probe.ctx.shared.borrow_mut().std_handles[1] = out;
        let file = probe.open("w");
        probe.fputs("abc\n", file);
        let stdout = probe.ptr("__acrt_iob_func", &[1]);
        probe.fputs("out\n", stdout);
        probe.m.worker = !last;
        let outcome = otw_win32_core::win32::dispatch_with_memory(&probe.ctx, &mut probe.m, "KERNEL32.dll", &otw_win32_core::kernel::pe::ImportName::ByName("ExitThread".into()), &[3], 0);
        let ended = outcome.and_then(|o| o.exit_code);
        let read = |name: &str| std::fs::read(probe.drive.join(name)).unwrap();
        if last {
            assert_eq!(ended, Some(3));
            assert_eq!(read("PROBE999.TMP"), b"abc\r\n");
            assert_eq!(read("PROBE1019.OUT"), b"out\r\n");
        } else {
            assert_eq!(ended, None, "a worker ends, not the process");
            assert_eq!(read("PROBE999.TMP"), b"");
            assert_eq!(read("PROBE1019.OUT"), b"");
        }
    }
}
