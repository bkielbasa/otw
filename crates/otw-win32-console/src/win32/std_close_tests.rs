//! The handle calls on the standard values -10, -11 and -12, and
//! CloseHandle of one (`std1231.c`, #1231), against what Windows did
//! (`testdata/std1231-windows.txt`, the same on Server 2025 and 2022,
//! 64-bit and 32-bit): with a console (made with the process, and by
//! AllocConsole), and with pipes and files for standard handles. The
//! value stands for the standard handle; CloseHandle closes that and
//! leaves NULL behind, so the value is no handle any more.
//!
//! With a console (#1244) GetStdHandle answers handles of their own, and
//! the console calls take those but refuse the values
//! (ERROR_INVALID_HANDLE); CloseHandle of such a handle closes it and the
//! value, but GetStdHandle goes on answering it (`closereal`). The
//! handles' numbers differ from Windows' (which differ from run to run):
//! the `handles:` line is left out, their low bits compared.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../otw-win32-core/src/win32/testdata/std1231-windows.txt");
const OUT: u32 = 0x2C00;
const BYTE: u32 = 0x2D00;

/// Windows' lines for case `mode`, up to its child's exit (its `exit`
/// line left out).
fn windows(mode: &str) -> String {
    let start = WINDOWS.find(&format!("== {mode} ==\n")).unwrap_or_else(|| panic!("no `{mode}`"));
    let section = &WINDOWS[start..];
    let end = section[3..].find("\n== ").map_or(section.len(), |at| at + 4);
    section[..end].lines().filter(|l| !l.starts_with("exit ")).map(|l| format!("{l}\n")).collect()
}

/// `text` without the handles' numbers (see the module).
fn without_numbers(text: &str) -> String {
    text.lines().filter(|l| !l.starts_with("handles: ")).map(|l| format!("{l}\n")).collect()
}

const KEY: u32 = 0x2E00;
const INFO: u32 = 0x2F00;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    fn call(&mut self, name: &str, strings: &[&str], rest: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            self.m.write_bytes(at, &crate::win32::nt6::testing::guest_string(name, text)).unwrap();
            args.push(u64::from(at));
        }
        args.extend_from_slice(rest);
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(&args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn value(&self, handle: i64) -> u64 {
        if self.x64 { handle as u64 } else { u64::from(handle as u32) }
    }

    /// A process of its own (`kobj`), for the consoles' sake.
    fn own(x64: bool) -> Self {
        let p = Process::new(x64);
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        p.ctx.shared.borrow_mut().pid = pid;
        p
    }

    fn ok_or(&mut self, out: &mut String, what: &str, name: &str, args: &[u64]) -> bool {
        match self.call(name, &[], args) {
            (0, code) => write!(out, ", {what} err {code}").unwrap(),
            _ => write!(out, ", {what} ok").unwrap(),
        }
        out.ends_with(" ok")
    }

    /// GetStdHandle(`which`) as `std1231.c` names it.
    fn std_kind(&mut self, which: i64, before: Option<u64>) -> &'static str {
        let handle = self.call("GetStdHandle", &[], &[u64::from(which as u32)]).0;
        match handle {
            0 => "null",
            h if h == self.value(-1) => "invalid",
            h if h == self.value(which) => "itself",
            h if Some(h) == before => "handle as before",
            _ => "handle",
        }
    }

    /// `std1231.c`'s describe.
    fn describe_std(&mut self, name: &str, h: u64, which: Option<i64>, before: Option<u64>) -> String {
        let mut out = format!("{name}:");
        if let Some(which) = which {
            write!(out, " getstd {},", self.std_kind(which, before)).unwrap();
        }
        let (kind, code) = self.call("GetFileType", &[], &[h]);
        let kind = ["unknown", "disk", "char", "pipe"].get(kind as usize).copied().unwrap_or("unknown");
        write!(out, " type {kind}").unwrap();
        if code != 0 {
            write!(out, " (err {code})").unwrap();
        }
        match self.call("GetHandleInformation", &[], &[h, u64::from(OUT)]) {
            (0, code) => write!(out, ", information err {code}").unwrap(),
            _ => write!(out, ", information {}", self.m.read_u32(OUT).unwrap()).unwrap(),
        }
        self.ok_or(&mut out, "console mode", "GetConsoleMode", &[h, u64::from(OUT)]);
        self.ok_or(&mut out, "flush", "FlushFileBuffers", &[h]);
        self.m.write_bytes(BYTE, b"x").unwrap();
        self.ok_or(&mut out, "write", "WriteFile", &[h, u64::from(BYTE), 1, u64::from(OUT), 0]);
        let me = self.value(-1);
        if self.ok_or(&mut out, "duplicate", "DuplicateHandle", &[me, h, me, u64::from(OUT), 0, 0, 2]) {
            let copy = if self.x64 { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) };
            assert_eq!(self.call("CloseHandle", &[], &[copy]).0, 1, "{name}: its copy");
        }
        out.push('\n');
        out
    }

    fn close_line(&mut self, name: &str, h: u64) -> String {
        match self.call("CloseHandle", &[], &[h]) {
            (0, code) => format!("{name}: err {code}\n"),
            _ => format!("{name}: ok\n"),
        }
    }

    fn all_three(&mut self, when: &str, out_before: Option<u64>) -> String {
        let mut out = String::new();
        for which in [-10, -11, -12] {
            let before = if which == -11 { out_before } else { None };
            out += &self.describe_std(&format!("{which} {when}"), self.value(which), Some(which), before);
        }
        out
    }

    /// A key record typed `c` at `at` (INPUT_RECORD, KEY_EVENT).
    fn key(&mut self, at: u32, c: u8) {
        self.m.write_bytes(at, &[0; 20]).unwrap();
        self.m.write_u32(at, 1).unwrap();
        self.m.write_u32(at + 4, 1).unwrap();
        self.m.write_bytes(at + 8, &1u16.to_le_bytes()).unwrap();
        self.m.write_bytes(at + 14, &[c, 0]).unwrap();
    }

    /// `std1231.c`'s input_calls (#1244).
    fn input_calls(&mut self, name: &str, h: u64) -> String {
        let mut out = format!("{name}:");
        self.ok_or(&mut out, "set mode", "SetConsoleMode", &[h, 0]);
        self.ok_or(&mut out, "events", "GetNumberOfConsoleInputEvents", &[h, u64::from(OUT)]);
        self.ok_or(&mut out, "peek", "PeekConsoleInputA", &[h, u64::from(KEY + 0x40), 1, u64::from(OUT)]);
        self.key(KEY, b'c');
        self.ok_or(&mut out, "write input", "WriteConsoleInputA", &[h, u64::from(KEY), 1, u64::from(OUT)]);
        self.ok_or(&mut out, "read", "ReadConsoleA", &[h, u64::from(BYTE), 1, u64::from(OUT), 0]);
        out.push('\n');
        out
    }

    /// `std1231.c`'s screen_calls (#1244).
    fn screen_calls(&mut self, name: &str, h: u64, mode: u32, attributes: u16) -> String {
        let mut out = format!("{name}:");
        self.ok_or(&mut out, "screen info", "GetConsoleScreenBufferInfo", &[h, u64::from(INFO + 0x40)]);
        self.ok_or(&mut out, "set mode", "SetConsoleMode", &[h, u64::from(mode)]);
        self.m.write_bytes(BYTE, b"y").unwrap();
        self.ok_or(&mut out, "write console", "WriteConsoleA", &[h, u64::from(BYTE), 1, u64::from(OUT), 0]);
        self.ok_or(&mut out, "attribute", "SetConsoleTextAttribute", &[h, u64::from(attributes)]);
        out.push('\n');
        out
    }

    /// `std1231.c`'s console_lines (#1244), but for the `handles:` line.
    fn console_lines(&mut self) -> String {
        let [input, output, error] = [-10i32, -11, -12].map(|which| self.call("GetStdHandle", &[], &[u64::from(which as u32)]).0);
        let distinct = if input != output && output != error && input != error { "yes" } else { "no" };
        let mut out = format!("handle bits: {} {} {}, distinct {distinct}\n", input & 3, output & 3, error & 3);
        self.call("GetConsoleMode", &[], &[input, u64::from(OUT)]);
        let in_mode = self.m.read_u32(OUT).unwrap();
        self.call("GetConsoleMode", &[], &[output, u64::from(OUT)]);
        let out_mode = self.m.read_u32(OUT).unwrap();
        self.call("GetConsoleScreenBufferInfo", &[], &[output, u64::from(INFO)]);
        let attributes = u16::from_le_bytes(self.m.read_bytes(INFO + 8, 2).unwrap().try_into().unwrap());
        self.call("SetConsoleMode", &[], &[input, 0]);
        self.key(KEY, b'a');
        self.key(KEY + 20, b'b');
        let written = self.call("WriteConsoleInputA", &[], &[input, u64::from(KEY), 2, u64::from(OUT)]).0;
        writeln!(out, "input written: {}", if written != 0 { "ok" } else { "err" }).unwrap();
        out += &self.input_calls("console -10", self.value(-10));
        out += &self.input_calls("console real -10", input);
        out += &self.screen_calls("console -11", self.value(-11), out_mode, attributes);
        out += &self.screen_calls("console real -11", output, out_mode, attributes);
        out += &self.screen_calls("console -12", self.value(-12), out_mode, attributes);
        out += &self.screen_calls("console real -12", error, out_mode, attributes);
        self.call("SetConsoleMode", &[], &[input, u64::from(in_mode)]);
        out += "inheritable copy of real -11:";
        let me = self.value(-1);
        match self.call("DuplicateHandle", &[], &[me, output, me, u64::from(OUT), 0, 1, 2]) {
            (0, code) => write!(out, " err {code}").unwrap(),
            _ => {
                let copy = if self.x64 { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) };
                write!(out, " ok, bits {}, {}", copy & 3, if copy == output { "the same" } else { "another" }).unwrap();
                match self.call("GetHandleInformation", &[], &[copy, u64::from(OUT + 0x10)]) {
                    (0, code) => write!(out, ", information err {code}").unwrap(),
                    _ => write!(out, ", information {}", self.m.read_u32(OUT + 0x10).unwrap()).unwrap(),
                }
                self.ok_or(&mut out, "console mode", "GetConsoleMode", &[copy, u64::from(OUT + 0x10)]);
                self.call("CloseHandle", &[], &[copy]);
            }
        }
        out.push('\n');
        out
    }

    /// `std1231.c`'s child in the `closereal` case (#1244).
    fn child_closing_the_handle(&mut self) -> String {
        let real = self.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0;
        let mut out = self.close_line("close real -11", real);
        out += &self.all_three("after closing real -11", Some(real));
        out += &self.describe_std("old -11", real, None, None);
        out += &self.close_line("close -11", self.value(-11));
        out
    }

    /// `std1231.c`'s child, after its standard handles are set up; with
    /// `console_lines` in the console cases.
    fn child(&mut self, console: bool) -> String {
        let mut out = self.all_three("before", None);
        let real = self.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0;
        out += &self.describe_std("real -11 before", real, None, None);
        if console {
            out += &self.console_lines();
        }
        out += &self.close_line("close -11", self.value(-11));
        out += &self.all_three("after closing -11", Some(real));
        out += &self.describe_std("old -11", real, None, None);
        out += &self.close_line("close -11 again", self.value(-11));
        out += &self.close_line("close old -11", real);
        out += &self.close_line("close -10", self.value(-10));
        out += &self.close_line("close -12", self.value(-12));
        out += &self.all_three("after closing all", Some(real));
        out
    }

    /// SetStdHandle of each, made inheritable (as a child's are).
    fn set_std(&mut self, handles: [u64; 3]) {
        for (which, handle) in [-10i64, -11, -12].into_iter().zip(handles) {
            assert_eq!(self.call("SetHandleInformation", &[], &[handle, 1, 1]).0, 1);
            assert_eq!(self.call("SetStdHandle", &[], &[u64::from(which as u32), handle]).0, 1);
        }
    }
}

fn each_bitness(test: impl Fn(bool)) {
    for x64 in [false, true] {
        test(x64);
    }
}

#[test]
fn closing_the_consoles_standard_output_closes_it_as_on_windows() {
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let pid = p.ctx.shared.borrow().pid;
        crate::win32::console::with(|s| {
            let id = s.create("std1231");
            s.attach(pid, id);
        });
        let out = format!("== console ==\n{}", p.child(true));
        assert_eq!(out, without_numbers(&windows("console")), "x64 {x64}");
    });
}

#[test]
fn closing_standard_output_after_alloc_console_closes_it_as_on_windows() {
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let made = if p.call("AllocConsole", &[], &[]).0 != 0 { "ok" } else { "failed" };
        let out = format!("== allocconsole ==\nAllocConsole {made}\n{}", p.child(true));
        assert_eq!(out, without_numbers(&windows("allocconsole")), "x64 {x64}");
    });
}

#[test]
fn closing_a_piped_standard_output_closes_the_pipe_as_on_windows() {
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let mut ends = Vec::new();
        for i in 0..3 {
            let (read, write) = (OUT + 0x100 + 0x10 * i, OUT + 0x108 + 0x10 * i);
            assert_eq!(p.call("CreatePipe", &[], &[u64::from(read), u64::from(write), 0, 0]).0, 1);
            ends.push((u64::from(p.m.read_u32(read).unwrap()), u64::from(p.m.read_u32(write).unwrap())));
        }
        p.set_std([ends[0].0, ends[1].1, ends[2].1]);
        // The probe's parent reads what the child writes as it comes: its
        // FlushFileBuffers waits for that (#2492).
        let pid = p.ctx.shared.borrow().pid;
        let readers = [("stdout", ends[1].0), ("stderr", ends[2].0)].map(|(name, read)| {
            let reader = std::thread::spawn(move || {
                let mut parent = Process::new(x64);
                parent.ctx.shared.borrow_mut().pid = pid;
                let mut received = 0;
                while let Some(Ok(bytes)) = crate::win32::ipc::pipe_read(&parent.ctx, &mut parent.m, read as u32, 64) {
                    received += bytes.len();
                }
                received
            });
            (name, reader)
        });
        let mut out = format!("== pipes ==\n{}", p.child(false));
        for (name, reader) in readers {
            writeln!(out, "{name} pipe received {} bytes", reader.join().unwrap()).unwrap();
        }
        assert_eq!(out, windows("pipes"), "x64 {x64}");
    });
}

#[test]
fn closing_standard_output_to_a_file_closes_the_file_as_on_windows() {
    let drive = crate::win32::crt::TestDir::drive("std1231");
    std::fs::create_dir_all(drive.join("Std1231Dir")).unwrap();
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let names = ["in", "out", "err"];
        let handles = names.map(|name| p.call("CreateFileA", &[&format!("C:\\Std1231Dir\\std1231-{name}.data")], &[0xC000_0000, 7, 0, 2, 0, 0]).0);
        p.set_std(handles);
        let mut out = format!("== files ==\n{}", p.child(false));
        for (name, file) in [("stdin", "in"), ("stdout", "out"), ("stderr", "err")] {
            let size = std::fs::metadata(drive.join("Std1231Dir").join(format!("std1231-{file}.data"))).unwrap().len();
            writeln!(out, "{name} file received {size} bytes").unwrap();
        }
        assert_eq!(out, windows("files"), "x64 {x64}");
    });
}

#[test]
fn set_std_handle_gives_a_closed_value_a_handle_again() {
    // (What a program does after closing it: a handle in its place.)
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let (read, write) = (OUT + 0x100, OUT + 0x108);
        assert_eq!(p.call("CreatePipe", &[], &[u64::from(read), u64::from(write), 0, 0]).0, 1);
        let pipe = u64::from(p.m.read_u32(write).unwrap());
        let out = p.value(-11);
        assert_eq!(p.call("CloseHandle", &[], &[out]).0, 1);
        assert_eq!(p.call("GetFileType", &[], &[out]), (0, 6));
        assert_eq!(p.call("SetStdHandle", &[], &[u64::from(-11i32 as u32), pipe]).0, 1);
        assert_eq!(p.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0, pipe);
        assert_eq!(p.call("GetFileType", &[], &[out]), (3, 0), "x64 {x64}");
    });
}

#[test]
fn closing_the_handle_get_std_handle_answered_leaves_it_answered_as_on_windows() {
    // (#1244: Windows' GetStdHandle goes on answering the closed handle.)
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let pid = p.ctx.shared.borrow().pid;
        crate::win32::console::with(|s| {
            let id = s.create("std1231");
            s.attach(pid, id);
        });
        let out = format!("== closereal ==\n{}", p.child_closing_the_handle());
        assert_eq!(out, windows("closereal"), "x64 {x64}");
        // A new console gives it handles again.
        assert_eq!(p.call("FreeConsole", &[], &[]).0, 1);
        assert_eq!(p.call("AllocConsole", &[], &[]).0, 1);
        let handle = p.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0;
        assert_eq!(p.call("GetConsoleMode", &[], &[handle, u64::from(OUT)]).0, 1, "x64 {x64}");
    });
}

#[test]
fn the_console_calls_refuse_the_values_and_the_handle_calls_take_them() {
    // (#1244: the values stand for the handles to the handle calls only.)
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let pid = p.ctx.shared.borrow().pid;
        crate::win32::console::with(|s| {
            let id = s.create("std1231");
            s.attach(pid, id);
        });
        let value = p.value(-11);
        let handle = p.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0;
        assert_ne!(handle, value, "a handle of its own");
        assert_eq!(handle & 3, 0);
        assert_eq!(p.call("GetConsoleMode", &[], &[value, u64::from(OUT)]), (0, 6));
        assert_eq!(p.call("GetConsoleMode", &[], &[handle, u64::from(OUT)]).0, 1);
        p.m.write_bytes(BYTE, b"z").unwrap();
        assert_eq!(p.call("WriteFile", &[], &[value, u64::from(BYTE), 1, u64::from(OUT), 0]).0, 1);
        assert_eq!(p.call("WriteFile", &[], &[handle, u64::from(BYTE), 1, u64::from(OUT), 0]).0, 1);
        assert_eq!(p.call("GetFileType", &[], &[handle]).0, 2);
        // A copy's inheritance is its own.
        let me = p.value(-1);
        assert_eq!(p.call("DuplicateHandle", &[], &[me, handle, me, u64::from(OUT), 0, 0, 2]).0, 1);
        let copy = if x64 { p.m.read_u64(OUT).unwrap() } else { u64::from(p.m.read_u32(OUT).unwrap()) };
        let inherited = |p: &mut Process| {
            assert_eq!(p.call("GetHandleInformation", &[], &[copy, u64::from(OUT + 0x10)]).0, 1);
            p.m.read_u32(OUT + 0x10).unwrap()
        };
        assert_eq!(inherited(&mut p), 0);
        assert_eq!(p.call("SetHandleInformation", &[], &[copy, 1, 1]).0, 1);
        assert_eq!(inherited(&mut p), 1);
        assert_eq!(p.call("GetHandleInformation", &[], &[handle, u64::from(OUT + 0x10)]).0, 1);
        assert_eq!(p.m.read_u32(OUT + 0x10), Some(1), "the standard handle's is its own");
        // SetStdHandle of the handle keeps it the console's.
        assert_eq!(p.call("SetStdHandle", &[], &[u64::from(-11i32 as u32), handle]).0, 1);
        assert_eq!(p.ctx.shared.borrow().std_handles[1], 0);
        assert_eq!(p.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0, handle, "x64 {x64}");
    });
}

#[test]
fn without_a_console_get_std_handle_answers_the_value() {
    // (The headless runner's output: OTW's own, as before #1244.)
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let value = p.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0;
        assert_eq!(value as u32, -11i32 as u32, "x64 {x64}");
    });
}
