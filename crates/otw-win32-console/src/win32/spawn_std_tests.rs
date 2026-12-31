//! The standard handles a child gets (`std1209.c`, #1209, #1224), against
//! what Windows did (`testdata/std1209-windows.txt`): a file, a pipe or NUL
//! as its standard output, inheritable or not, bInheritHandles TRUE or
//! FALSE, with STARTF_USESTDHANDLES or as the parent's own; a handle list;
//! CREATE_NEW_CONSOLE, DETACHED_PROCESS, CREATE_NO_WINDOW; a console
//! program and a window program; AllocConsole and AttachConsole after
//! NULL standard handles. A NULL standard handle is none (#1224): every
//! call on it is replayed. (The console's own handles as the output are
//! not replayed; nor, but for GetStdHandle's value, a console program
//! whose parent has none: OTW's headless runner gives it no console.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, LaunchOptions};

const WINDOWS: &str = include_str!("../../../otw-win32-core/src/win32/testdata/std1209-windows.txt");
const OUT: &str = "C:\\Std1209Dir\\out.data";
const OTHER: &str = "C:\\Std1209Dir\\other.data";
const SA: u32 = 0x2E00;
const SCRATCH: u32 = 0x2C00;
/// The standard values: GetStdHandle's and SetStdHandle's -10, -11, -12.
const STD: [u32; 3] = [-10i32 as u32, -11i32 as u32, -12i32 as u32];
const DETACHED_PROCESS: u32 = 0x8;
const CREATE_NEW_CONSOLE: u32 = 0x10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The lines of `section`, each with its newline.
fn windows(section: &str) -> String {
    let lines = WINDOWS.lines().skip_while(|l| *l != format!("== {section}")).skip(1);
    let found: String = lines.take_while(|l| !l.is_empty()).map(|l| format!("{l}\n")).collect();
    assert!(!found.is_empty(), "no `{section}`");
    found
}

/// `out` is what Windows printed for `section` (a value that is no
/// handle fails every call as there, #1223).
fn same_as_windows(out: &str, section: &str) {
    assert_eq!(out, windows(section), "{section}");
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn new() -> Self {
        Self { ctx: ApiContext::default(), m: Sparse::new(4) }
    }

    /// `std1209.c`'s parent: a console of its own (AllocConsole).
    fn parent() -> Self {
        let mut parent = Self::new();
        assert_eq!(parent.call("AllocConsole", &[], &[]).0, 1);
        parent
    }

    /// KERNEL32's `name` with `strings` first (each written out), then
    /// `rest`: its value and last error.
    fn call(&mut self, name: &str, strings: &[&str], rest: &[u32]) -> (u32, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            self.m.write_bytes(at, &crate::win32::nt6::testing::guest_string(name, text)).unwrap();
            args.push(at);
        }
        args.extend_from_slice(rest);
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = crate::kernel::pe::ImportName::ByName(name.into());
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

    /// `std1209.c`'s describe of standard handle `index`, given `given`.
    fn describe(&mut self, name: &str, index: usize, given: u32) -> String {
        let h = self.call("GetStdHandle", &[], &[STD[index]]).0;
        let value = match h {
            0 => "null",
            u32::MAX => "-1",
            h if h == given => "same",
            _ => "other",
        };
        let mut out = format!("  {name}: {value}");
        let (kind, code) = self.call("GetFileType", &[], &[h]);
        let kind = ["unknown", "disk", "char", "pipe"].get(kind as usize).copied().unwrap_or("unknown");
        write!(out, ", type {kind}").unwrap();
        if code != 0 {
            write!(out, " (err {code})").unwrap();
        }
        match self.call("GetHandleInformation", &[], &[h, SCRATCH]) {
            (0, code) => write!(out, ", information err {code}").unwrap(),
            _ => out += if self.m.read_u32(SCRATCH).unwrap() & 1 != 0 { ", inheritable" } else { ", not inheritable" },
        }
        out += &self.err_or("console mode", "GetConsoleMode", &[h, SCRATCH]);
        if index > 0 {
            self.m.write_bytes(SCRATCH + 0x10, b"x").unwrap();
            out += &self.err_or("write", "WriteFile", &[h, SCRATCH + 0x10, 1, SCRATCH, 0]);
        }
        out.push('\n');
        out
    }

    /// The child CreateProcess starts with `options`, a console program or
    /// a window one, as it is when it starts to run.
    fn start(&self, options: LaunchOptions, console: bool) -> Process {
        let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\STD1209.EXE", b"STD1209.EXE child", b"", options, true);
        let child = Process { ctx: ApiContext { shared: started.state(), ..Default::default() }, m: Sparse::new(4) };
        crate::win32::console::process_starting(&child.ctx, console, if console { "STD1209.EXE" } else { "STD1209W.EXE" });
        child
    }

    /// The child started with `options` (a window program unless
    /// `console`), and its report: `std1209.c`'s child, first doing
    /// `action` ("alloc", "attach"), given `given`.
    fn run(&self, options: LaunchOptions, console: bool, given: [u32; 3], action: Option<&str>) -> String {
        let mut child = self.start(options, console);
        let mut out = String::new();
        match action {
            Some("alloc") => {
                let made = child.call("AllocConsole", &[], &[]).0 != 0;
                writeln!(out, "  AllocConsole {}", if made { "ok" } else { "failed" }).unwrap();
            }
            Some("attach") => {
                let attached = child.call("AttachConsole", &[], &[u32::MAX]).0 != 0;
                writeln!(out, "  AttachConsole {}", if attached { "ok" } else { "failed" }).unwrap();
            }
            _ => {}
        }
        for (index, name) in ["input", "output", "error"].into_iter().enumerate() {
            out += &child.describe(name, index, given[index]);
        }
        child.end();
        out
    }

    /// The child's end: its handles and console let go.
    fn end(&self) {
        let pid = self.ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.close_all(pid));
        crate::win32::console::process_ended(pid);
    }

    /// SetStdHandle of all three.
    fn set_std(&mut self, handles: [u32; 3]) {
        for (index, handle) in handles.into_iter().enumerate() {
            assert_eq!(self.call("SetStdHandle", &[], &[STD[index], handle]).0, 1);
        }
    }

    /// GetStdHandle of all three.
    fn get_std(&mut self) -> [u32; 3] {
        STD.map(|which| self.call("GetStdHandle", &[], &[which]).0)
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

fn how(usestd: bool) -> &'static str {
    if usestd { "STARTF_USESTDHANDLES" } else { "no STARTF_USESTDHANDLES (the parent's output)" }
}

/// One case: the parent's output `kind`, given with STARTF_USESTDHANDLES
/// (`usestd`; input and error NULL) or as its own (SetStdHandle; input
/// and error NULL); started with `options`, a console program or not,
/// doing `action` first. Its report and what arrived.
fn case(parent: &mut Process, kind: &str, inheritable: bool, usestd: bool, options: LaunchOptions, console: bool, list_other: Option<bool>, action: Option<&str>) -> String {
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
        parent.get_std()
    };
    let mut out = parent.run(options, console, given, action);
    // (Its console's again, as `std1209.c` puts its own back.)
    parent.set_std(STD);
    out += &parent.arrived(kind, h, read);
    parent.close(h);
    parent.close(read);
    if let Some(other) = other {
        parent.close(other);
    }
    out
}

fn options(inherit: bool, flags: u32) -> LaunchOptions {
    // (A console of its own gets no window here.)
    LaunchOptions { inherit, creation_flags: flags, hidden: true, ..Default::default() }
}

#[test]
fn standard_handles_given_with_startf_usestdhandles_are_the_childs_only_when_inherited_and_null_is_none_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::parent();
    for kind in ["file", "pipe", "NUL"] {
        for inheritable in [true, false] {
            for inherit in [true, false] {
                let section = format!("STARTF_USESTDHANDLES, output {kind}, {}, bInheritHandles {}", inheritable_name(inheritable), yes(inherit));
                let out = case(&mut parent, kind, inheritable, true, options(inherit, 0), true, None, None);
                same_as_windows(&out, &section);
            }
        }
    }
    parent.end();
}

#[test]
fn a_console_program_that_inherits_nothing_gets_its_parents_standard_handles_duplicated_and_null_stays_null_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::parent();
    for kind in ["file", "pipe", "NUL"] {
        for inheritable in [true, false] {
            for inherit in [true, false] {
                let section =
                    format!("no STARTF_USESTDHANDLES, the parent's output {kind}, {}, bInheritHandles {}", inheritable_name(inheritable), yes(inherit));
                let out = case(&mut parent, kind, inheritable, false, options(inherit, 0), true, None, None);
                same_as_windows(&out, &section);
            }
        }
    }
    parent.end();
}

#[test]
fn a_standard_handle_a_handle_list_leaves_out_is_not_the_childs_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::parent();
    for kind in ["file", "pipe"] {
        for other_only in [false, true] {
            let which = if other_only { "naming another file only" } else { "naming it" };
            let section = format!("a handle list {which}, output {kind}, inheritable, bInheritHandles TRUE");
            let out = case(&mut parent, kind, true, true, options(true, 0), true, Some(other_only), None);
            same_as_windows(&out, &section);
        }
    }
    parent.end();
}

#[test]
fn a_window_program_gets_no_duplicated_standard_handles_and_no_console_ones_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::parent();
    for kind in ["file", "pipe"] {
        for usestd in [true, false] {
            for inheritable in [true, false] {
                for inherit in [true, false] {
                    let section =
                        format!("window program, {}, output {kind}, {}, bInheritHandles {}", how(usestd), inheritable_name(inheritable), yes(inherit));
                    let out = case(&mut parent, kind, inheritable, usestd, options(inherit, 0), false, None, None);
                    same_as_windows(&out, &section);
                }
            }
        }
    }
    for (flags, name) in [(CREATE_NEW_CONSOLE, "CREATE_NEW_CONSOLE"), (DETACHED_PROCESS, "DETACHED_PROCESS"), (CREATE_NO_WINDOW, "CREATE_NO_WINDOW")] {
        let section = format!("window program, {name}, {}, output file, inheritable, bInheritHandles TRUE", how(false));
        let out = case(&mut parent, "file", true, false, options(true, flags), false, None, None);
        same_as_windows(&out, &section);
    }
    parent.end();
}

#[test]
fn a_child_in_a_console_of_its_own_has_its_null_standard_handles_from_it_and_a_detached_one_none_as_on_windows() {
    // CREATE_NEW_CONSOLE, DETACHED_PROCESS, CREATE_NO_WINDOW: what
    // STARTF_USESTDHANDLES gives stays; without it none of the parent's.
    // A console of its own fills the NULL ones; none for DETACHED_PROCESS.
    let _drive = drive();
    let mut parent = Process::parent();
    for (flags, name) in [(CREATE_NEW_CONSOLE, "CREATE_NEW_CONSOLE"), (DETACHED_PROCESS, "DETACHED_PROCESS"), (CREATE_NO_WINDOW, "CREATE_NO_WINDOW")] {
        for usestd in [true, false] {
            let section = format!("{name}, {}, output file, inheritable, bInheritHandles TRUE", how(usestd));
            let out = case(&mut parent, "file", true, usestd, options(true, flags), true, None, None);
            same_as_windows(&out, &section);
        }
    }
    parent.end();
}

#[test]
fn alloc_console_and_attach_console_make_the_null_standard_handles_the_consoles_and_keep_the_given_ones_as_on_windows() {
    let _drive = drive();
    let mut parent = Process::parent();
    for (action, call) in [("alloc", "AllocConsole"), ("attach", "AttachConsole")] {
        for console in [true, false] {
            for usestd in [true, false] {
                // A window program that inherits nothing has none; a
                // console program DETACHED_PROCESS none but what
                // STARTF_USESTDHANDLES gives.
                let inherit = console || usestd;
                let who = if console { "DETACHED_PROCESS" } else { "window program" };
                let section = format!("{call}, {who}, {}, output file, inheritable, bInheritHandles {}", how(usestd), yes(inherit));
                let flags = if console { DETACHED_PROCESS } else { 0 };
                let out = case(&mut parent, "file", true, usestd, options(inherit, flags), console, None, Some(action));
                same_as_windows(&out, &section);
            }
        }
    }
    parent.end();
}

#[test]
fn a_console_program_whose_parent_has_no_console_has_its_null_standard_handles_from_its_own_as_on_windows() {
    // (OTW's headless runner gives it no console: GetStdHandle's value is
    // replayed, the console's for the NULL ones, the file given stays.)
    let _drive = drive();
    let mut parent = Process::parent();
    for usestd in [true, false] {
        let section = format!("a parent without a console, {}, output file, inheritable, bInheritHandles TRUE", how(usestd));
        let (h, _) = parent.make("file", true);
        assert_eq!(parent.call("FreeConsole", &[], &[]).0, 1);
        let mut options = options(true, 0);
        if usestd {
            options.std_handles = Some([0, h, 0]);
        } else {
            parent.set_std([0, h, 0]);
        }
        let mut child = parent.start(options, true);
        let mut out = String::new();
        for (index, name) in ["input", "output", "error"].into_iter().enumerate() {
            let line = child.describe(name, index, if index == 1 { h } else { 0 });
            out += &line[..line.find(',').unwrap()];
        }
        child.end();
        parent.set_std(STD);
        assert_eq!(parent.call("AllocConsole", &[], &[]).0, 1);
        parent.close(h);
        let wanted: String =
            windows(&section).lines().filter(|l| !l.contains("arrived") && !l.contains("AllocConsole")).map(|l| &l[..l.find(',').unwrap()]).collect();
        assert_eq!(out, wanted, "{section}");
    }
    parent.end();
}

#[test]
fn set_std_handle_gives_a_child_with_none_a_standard_handle_and_null_takes_it_away_again() {
    let _drive = drive();
    let mut parent = Process::parent();
    let mut child = parent.start(LaunchOptions { creation_flags: DETACHED_PROCESS, ..Default::default() }, true);
    assert_eq!(child.get_std(), [0; 3], "DETACHED_PROCESS: none");
    let (h, _) = child.make("file", true);
    assert_eq!(child.call("SetStdHandle", &[], &[STD[1], h]).0, 1);
    assert_eq!(child.get_std(), [0, h, 0]);
    child.m.write_bytes(SCRATCH + 0x10, b"x").unwrap();
    assert_eq!(child.call("WriteFile", &[], &[STD[1], SCRATCH + 0x10, 1, SCRATCH, 0]).0, 1, "the value is the file now");
    assert_eq!(child.call("SetStdHandle", &[], &[STD[1], 0]).0, 1);
    assert_eq!(child.get_std(), [0; 3]);
    assert_eq!(child.call("WriteFile", &[], &[STD[1], SCRATCH + 0x10, 1, SCRATCH, 0]), (0, 6), "no handle");
    child.close(h);
    child.end();
    // A parent's NULL is its child's too, its console's the console's.
    parent.set_std([0, STD[1], 0]);
    let mut child = parent.start(options(true, 0), true);
    let got = child.get_std();
    assert_eq!((got[0], got[2]), (0, 0));
    assert_eq!(got[1], crate::win32::console::STD_HANDLES[1], "its parent's console's output");
    child.end();
    parent.set_std(STD);
    parent.end();
}

#[test]
fn the_first_program_has_no_standard_handles_when_a_window_program_and_its_consoles_when_a_console_one() {
    // OTW starts it as Explorer would: a window program with none, a
    // console program with a console's (OTW's output in place of one
    // without a window).
    let window = Process::new();
    crate::win32::console::process_starting(&window.ctx, false, "WINDOW.EXE");
    let mut window = window;
    assert_eq!(window.get_std(), [0; 3]);
    assert_eq!(window.ctx.shared.borrow().crt_no_std, [true; 3], "the C runtime's too");
    window.end();
    let console = Process::new();
    crate::win32::console::process_starting(&console.ctx, true, "CONSOLE.EXE");
    let mut console = console;
    assert!(console.get_std().iter().all(|&h| h != 0));
    assert_eq!(console.ctx.shared.borrow().crt_no_std, [false; 3]);
    console.end();
}
