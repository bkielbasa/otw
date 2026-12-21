//! The handle calls on the standard values -10, -11 and -12, and
//! CloseHandle of one (`std1231.c`, #1231), against what Windows did
//! (`testdata/std1231-windows.txt`, the same on Server 2025 and 2022,
//! 64-bit and 32-bit): with a console (made with the process, and by
//! AllocConsole), and with pipes and files for standard handles. The
//! value stands for the standard handle; CloseHandle closes that and
//! leaves NULL behind, so the value is no handle any more.
//!
//! OTW's console handles are the values themselves, so two things are
//! left out of the console's lines: GetStdHandle answering the value
//! (`itself`, a handle of its own on Windows) and GetConsoleMode of the
//! value (ERROR_INVALID_HANDLE on Windows, which does not take the value
//! for the handle there; OTW's GetStdHandle answers the value).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::handle_none_tests::Process;
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/std1231-windows.txt");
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

/// `text` without what OTW's console cannot answer as Windows does (see
/// the module): `itself` read as a handle, and the value's console mode.
fn without_console_values(text: &str) -> String {
    text.lines()
        .map(|line| {
            let line = line.replace("getstd itself", "getstd handle");
            if line.starts_with('-') {
                let mut parts: Vec<&str> = line.split(", ").collect();
                parts.retain(|part| !part.starts_with("console mode"));
                format!("{}\n", parts.join(", "))
            } else {
                format!("{line}\n")
            }
        })
        .collect()
}

impl Process {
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

    /// `std1231.c`'s child, after its standard handles are set up.
    fn child(&mut self) -> String {
        let mut out = self.all_three("before", None);
        let real = self.call("GetStdHandle", &[], &[u64::from(-11i32 as u32)]).0;
        out += &self.describe_std("real -11 before", real, None, None);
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
        let out = format!("== console ==\n{}", p.child());
        assert_eq!(without_console_values(&out), without_console_values(&windows("console")), "x64 {x64}");
    });
}

#[test]
fn closing_standard_output_after_alloc_console_closes_it_as_on_windows() {
    each_bitness(|x64| {
        let mut p = Process::own(x64);
        let made = if p.call("AllocConsole", &[], &[]).0 != 0 { "ok" } else { "failed" };
        let out = format!("== allocconsole ==\nAllocConsole {made}\n{}", p.child());
        assert_eq!(without_console_values(&out), without_console_values(&windows("allocconsole")), "x64 {x64}");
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
        let mut out = format!("== pipes ==\n{}", p.child());
        for (name, (read, _)) in [("stdout", ends[1]), ("stderr", ends[2])] {
            let available = u64::from(OUT + 0x80);
            assert_eq!(p.call("PeekNamedPipe", &[], &[read, 0, 0, 0, available, 0]).0, 1, "{name}");
            writeln!(out, "{name} pipe received {} bytes", p.m.read_u32(OUT + 0x80).unwrap()).unwrap();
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
        let mut out = format!("== files ==\n{}", p.child());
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
