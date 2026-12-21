//! The standard handles a child gets (`std1209.c`, #1209), against what
//! Windows did (`testdata/std1209-windows.txt`): a file, a pipe or NUL as
//! its standard output, inheritable or not, bInheritHandles TRUE or FALSE,
//! with STARTF_USESTDHANDLES or as the parent's own; a handle list; a
//! console program and a window program. (OTW's "no standard handle" is
//! the console's, 0: the child's 0 is replayed as Windows' NULL, without
//! what the calls answer for it, #1224. The console's own handles and a console
//! of the child's own are not replayed.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, LaunchOptions};

const WINDOWS: &str = include_str!("testdata/std1209-windows.txt");
const OUT: &str = "C:\\Std1209Dir\\out.data";
const OTHER: &str = "C:\\Std1209Dir\\other.data";
const SA: u32 = 0x2E00;
const SCRATCH: u32 = 0x2C00;

/// The lines of `section`, each with its newline. (Of a NULL standard
/// handle only that it is: OTW's 0 is the console's.)
fn windows(section: &str) -> String {
    let lines = WINDOWS.lines().skip_while(|l| *l != format!("== {section}")).skip(1);
    let null = |l: &str| l.find(": null, ").map_or(l.to_string(), |at| l[..at + 6].to_string());
    let found: String = lines.take_while(|l| !l.is_empty()).map(|l| format!("{}\n", null(l))).collect();
    assert!(!found.is_empty(), "no `{section}`");
    found
}

/// A handle that is none: its type and information (which OTW answers
/// for any value, #1223) left out.
const NO_HANDLE: &str = ", type unknown (err 6), information err 6";

/// `out` is what Windows printed for `section` (a line of no handle
/// without its type and information).
fn same_as_windows(out: &str, section: &str) {
    let expected = windows(section);
    let strip = |line: &str| match (line.find(", type "), line.find(", console mode")) {
        (Some(from), Some(to)) => format!("{}{}", &line[..from], &line[to..]),
        _ => line.to_string(),
    };
    let ours: String = out
        .lines()
        .zip(expected.lines().chain(std::iter::repeat("")))
        .map(|(line, windows)| format!("{}\n", if windows.contains(NO_HANDLE) { strip(line) } else { line.to_string() }))
        .collect();
    let expected: String = expected.lines().map(|line| format!("{}\n", if line.contains(NO_HANDLE) { strip(line) } else { line.to_string() })).collect();
    assert_eq!(ours, expected, "{section}");
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn new() -> Self {
        Self { ctx: ApiContext::default(), m: Sparse::new(4) }
    }

    /// KERNEL32's `name` with `strings` first (each written out), then
    /// `rest`: its value and last error.
    fn call(&mut self, name: &str, strings: &[&str], rest: &[u32]) -> (u32, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
            args.push(at);
        }
        args.extend_from_slice(rest);
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = crate::win32::ImportName::ByName(name.into());
        let value = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::narrow(&args), 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, self.ctx.shared.borrow().last_error)
    }

    /// `std1209.c`'s err_or: ", WHAT ok" or ", WHAT err N".
    fn err_or(&mut self, what: &str, name: &str, args: &[u32]) -> String {
        match self.call(name, &[], args) {
            (0, code) => format!(", {what} err {code}"),
            _ => format!(", {what} ok"),
        }
    }

    /// A SECURITY_ATTRIBUTES, inheritable or not.
    fn sa(&mut self, inheritable: bool) -> u32 {
        for (i, value) in [12, 0, u32::from(inheritable)].into_iter().enumerate() {
            self.m.write_u32(SA + 4 * i as u32, value).unwrap();
        }
        SA
    }

    /// `std1209.c`'s make: the handle of `kind` to write to, and a pipe's
    /// read end (not inheritable).
    fn make(&mut self, kind: &str, inheritable: bool) -> (u32, u32) {
        let sa = self.sa(inheritable);
        let (handle, read) = match kind {
            "file" => (self.call("CreateFileA", &[OUT], &[0xC000_0000, 3, sa, 2, 0, 0]).0, 0),
            "NUL" => (self.call("CreateFileA", &["NUL"], &[0xC000_0000, 3, sa, 3, 0, 0]).0, 0),
            "pipe" => {
                assert_eq!(self.call("CreatePipe", &[], &[SCRATCH, SCRATCH + 4, sa, 0]).0, 1);
                let (read, write) = (self.m.read_u32(SCRATCH).unwrap(), self.m.read_u32(SCRATCH + 4).unwrap());
                assert_eq!(self.call("SetHandleInformation", &[], &[read, 1, 0]).0, 1);
                (write, read)
            }
            _ => unreachable!("{kind}"),
        };
        assert!(handle != 0 && handle != u32::MAX, "{kind}");
        (handle, read)
    }

    /// The other file, inheritable.
    fn other(&mut self) -> u32 {
        let sa = self.sa(true);
        self.call("CreateFileA", &[OTHER], &[0xC000_0000, 3, sa, 2, 0, 0]).0
    }

    /// `std1209.c`'s arrived: the bytes that reached the file or pipe.
    fn arrived(&mut self, kind: &str, handle: u32, read: u32) -> String {
        match kind {
            "file" => match self.call("GetFileSizeEx", &[], &[handle, SCRATCH]) {
                (0, code) => format!("  arrived: err {code}\n"),
                _ => format!("  arrived: {} bytes\n", self.m.read_u32(SCRATCH).unwrap()),
            },
            "pipe" => match self.call("PeekNamedPipe", &[], &[read, 0, 0, 0, SCRATCH, 0]) {
                (0, code) => format!("  arrived: err {code}\n"),
                _ => format!("  arrived: {} bytes\n", self.m.read_u32(SCRATCH).unwrap()),
            },
            _ => String::new(),
        }
    }

    fn close(&mut self, handle: u32) {
        if handle != 0 {
            assert_eq!(self.call("CloseHandle", &[], &[handle]).0, 1);
        }
    }

    /// The child CreateProcess starts with `options` (a window program
    /// unless `console`), and its report: `std1209.c`'s describe of its
    /// three standard handles, given `given`.
    fn run(&self, options: LaunchOptions, console: bool, given: [u32; 3]) -> String {
        let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\STD1209.EXE", b"STD1209.EXE child", b"", options, true);
        let mut child = Process { ctx: ApiContext { shared: started.state(), ..Default::default() }, m: Sparse::new(4) };
        if !console {
            crate::win32::console::process_starting(&child.ctx, false, "STD1209W.EXE");
        }
        let mut out = String::new();
        for (index, name) in ["input", "output", "error"].into_iter().enumerate() {
            // (OTW's 0 is no standard handle: the console's, GetStdHandle's
            // pseudo handle. Windows' NULL.)
            let h = child.ctx.shared.borrow().std_handles[index];
            let value = match h {
                0 => "null",
                u32::MAX => "-1",
                h if h == given[index] => "same",
                _ => "other",
            };
            write!(out, "  {name}: {value}").unwrap();
            if h == 0 {
                out.push('\n');
                continue;
            }
            let (kind, code) = child.call("GetFileType", &[], &[h]);
            let kind = ["unknown", "disk", "char", "pipe"].get(kind as usize).copied().unwrap_or("unknown");
            write!(out, ", type {kind}").unwrap();
            if code != 0 {
                write!(out, " (err {code})").unwrap();
            }
            match child.call("GetHandleInformation", &[], &[h, SCRATCH]) {
                (0, code) => write!(out, ", information err {code}").unwrap(),
                _ => out += if child.m.read_u32(SCRATCH).unwrap() & 1 != 0 { ", inheritable" } else { ", not inheritable" },
            }
            out += &child.err_or("console mode", "GetConsoleMode", &[h, SCRATCH]);
            if index > 0 {
                child.m.write_bytes(SCRATCH + 0x10, b"x").unwrap();
                out += &child.err_or("write", "WriteFile", &[h, SCRATCH + 0x10, 1, SCRATCH, 0]);
            }
            out.push('\n');
        }
        let pid = child.ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.close_all(pid));
        out
    }

    /// SetStdHandle of all three.
    fn set_std(&mut self, handles: [u32; 3]) {
        for (index, handle) in handles.into_iter().enumerate() {
            self.call("SetStdHandle", &[], &[(-10 - index as i32) as u32, handle]);
        }
    }
}

fn drive() -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive("std1209");
    std::fs::create_dir_all(drive.join("Std1209Dir")).unwrap();
    drive
}

fn yes(b: bool) -> &'static str {
    if b { "TRUE" } else { "FALSE" }
}

fn inheritable_name(b: bool) -> &'static str {
    if b { "inheritable" } else { "not inheritable" }
}

/// One case: the parent's output `kind`, given with STARTF_USESTDHANDLES
/// (`usestd`) or as its own; started with `options`, a console program or
/// not. Its report and what arrived.
fn case(parent: &mut Process, kind: &str, inheritable: bool, usestd: bool, options: LaunchOptions, console: bool, list_other: Option<bool>) -> String {
    let (h, read) = parent.make(kind, inheritable);
    let other = list_other.map(|_| parent.other());
    let mut options = options;
    if let Some(other_only) = list_other {
        options.handles = Some(vec![if other_only { other.unwrap() } else { h }]);
    }
    let given = if usestd {
        options.std_handles = Some([0, h, 0]);
        [0, h, 0]
    } else {
        parent.set_std([0, h, 0]);
        parent.ctx.shared.borrow().std_handles
    };
    let mut out = parent.run(options, console, given);
    parent.set_std([0, 0, 0]);
    out += &parent.arrived(kind, h, read);
    parent.close(h);
    parent.close(read);
    if let Some(other) = other {
        parent.close(other);
    }
    out
}

#[test]
fn standard_handles_given_with_startf_usestdhandles_are_the_childs_only_when_inherited_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::new();
    for kind in ["file", "pipe", "NUL"] {
        for inheritable in [true, false] {
            for inherit in [true, false] {
                let section = format!("STARTF_USESTDHANDLES, output {kind}, {}, bInheritHandles {}", inheritable_name(inheritable), yes(inherit));
                let out = case(&mut parent, kind, inheritable, true, LaunchOptions { inherit, ..Default::default() }, true, None);
                same_as_windows(&out, &section);
            }
        }
    }
}

#[test]
fn a_console_program_that_inherits_nothing_gets_its_parents_standard_handles_duplicated_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::new();
    for kind in ["file", "pipe", "NUL"] {
        for inheritable in [true, false] {
            for inherit in [true, false] {
                let section =
                    format!("no STARTF_USESTDHANDLES, the parent's output {kind}, {}, bInheritHandles {}", inheritable_name(inheritable), yes(inherit));
                let out = case(&mut parent, kind, inheritable, false, LaunchOptions { inherit, ..Default::default() }, true, None);
                same_as_windows(&out, &section);
            }
        }
    }
}

#[test]
fn a_standard_handle_a_handle_list_leaves_out_is_not_the_childs_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::new();
    for kind in ["file", "pipe"] {
        for other_only in [false, true] {
            let which = if other_only { "naming another file only" } else { "naming it" };
            let section = format!("a handle list {which}, output {kind}, inheritable, bInheritHandles TRUE");
            let out = case(&mut parent, kind, true, true, LaunchOptions { inherit: true, ..Default::default() }, true, Some(other_only));
            same_as_windows(&out, &section);
        }
    }
}

#[test]
fn a_window_program_gets_no_duplicated_standard_handles_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::new();
    for kind in ["file", "pipe"] {
        for usestd in [true, false] {
            for inheritable in [true, false] {
                for inherit in [true, false] {
                    let how = if usestd { "STARTF_USESTDHANDLES" } else { "no STARTF_USESTDHANDLES (the parent's output)" };
                    let section =
                        format!("window program, {how}, output {kind}, {}, bInheritHandles {}", inheritable_name(inheritable), yes(inherit));
                    let out = case(&mut parent, kind, inheritable, usestd, LaunchOptions { inherit, ..Default::default() }, false, None);
                    same_as_windows(&out, &section);
                }
            }
        }
    }
}

#[test]
fn a_child_in_a_console_of_its_own_or_none_gets_none_of_its_parents_standard_handles_as_on_windows() {
    // CREATE_NEW_CONSOLE, DETACHED_PROCESS, CREATE_NO_WINDOW without
    // STARTF_USESTDHANDLES: the console's (Windows: a new console's
    // handles, or none), not the parent's file.
    let _drive = drive();
    let mut parent = Process::new();
    for flags in [0x10, 0x8, 0x0800_0000] {
        let (h, _) = parent.make("file", true);
        parent.set_std([0, h, 0]);
        let mut started = crate::win32::spawn::prepare(
            &parent.ctx,
            b"C:\\STD1209.EXE",
            b"STD1209.EXE child",
            b"",
            LaunchOptions { inherit: true, creation_flags: flags, ..Default::default() },
            true,
        );
        let child = started.state();
        assert_eq!(child.borrow().std_handles, [0; 3], "{flags:#x}");
        let pid = child.borrow().pid;
        crate::win32::kobj::with(|k| k.close_all(pid));
        parent.set_std([0, 0, 0]);
        parent.close(h);
    }
    // With STARTF_USESTDHANDLES the given handle stays.
    for flags in [0x10, 0x8, 0x0800_0000] {
        let (h, _) = parent.make("file", true);
        let mut started = crate::win32::spawn::prepare(
            &parent.ctx,
            b"C:\\STD1209.EXE",
            b"STD1209.EXE child",
            b"",
            LaunchOptions { inherit: true, creation_flags: flags, std_handles: Some([0, h, 0]), ..Default::default() },
            true,
        );
        let child = started.state();
        assert_eq!(child.borrow().std_handles[1], h, "{flags:#x}");
        let pid = child.borrow().pid;
        crate::win32::kobj::with(|k| k.close_all(pid));
        parent.close(h);
    }
}
