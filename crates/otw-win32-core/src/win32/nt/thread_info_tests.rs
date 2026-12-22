//! GetProcessId, GetThreadId, GetProcessIdOfThread and
//! NtQueryInformationThread of each kind of handle in a process of its
//! own (#1327), replayed against what Windows printed for `tid1327.c`
//! (`testdata/tid1327-windows-x64.txt` and `-x86.txt`, the same on Server
//! 2025 and 2022). `spawn_thread_tests` replays the child's lines.
//!
//! Not replayed: the priority (6 and 7 on the runner, 8 in
//! OTW: see `thread_info`), and the bytes WOW64 leaves in the buffer of a
//! failed 32-bit call (`written` there).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{Calls, Sparse};
use crate::win32::{ApiContext, GuestMemory, ImportName};

pub(crate) const X64: &str = include_str!("../testdata/tid1327-windows-x64.txt");
pub(crate) const X86: &str = include_str!("../testdata/tid1327-windows-x86.txt");

const PEB: u32 = 0x5000;
const IMAGE: u32 = 0x40_0000;
const ENTRY: u32 = 0x1234;
const WORKER: u32 = 0x40_2000;
const BUFFER: u32 = 0x6000;
const RETURNED: u32 = 0x6100;
const OUT: u32 = 0x6200;

/// What Windows printed, its priorities and WOW64's leftovers masked.
pub(crate) fn mask(line: &str) -> String {
    let line = line.replace(", written", ", untouched");
    match line.find("priority ") {
        Some(at) => {
            let end = line[at + 9..].find(',').map_or(line.len(), |e| at + 9 + e);
            format!("{}priority _{}", &line[..at], &line[end..])
        }
        None => line,
    }
}

/// `ours` against the first unused Windows line of the same head (the
/// text before `:`), in order.
pub(crate) fn replay(windows: &str, ours: &[String]) {
    let mut lines: Vec<Option<&str>> = windows.lines().map(Some).collect();
    for line in ours {
        let head = &line[..line.find(':').unwrap()];
        let found = lines.iter_mut().find(|l| l.is_some_and(|l| l.starts_with(&format!("{head}:"))));
        let theirs = found.and_then(Option::take).unwrap_or_else(|| panic!("Windows printed no `{head}`"));
        assert_eq!(mask(line), mask(theirs));
    }
}

/// A program's image in `m` as the PEB names it, its entry point at
/// `IMAGE + ENTRY` (what the first thread's start address is).
pub(crate) fn image(m: &mut dyn GuestMemory) {
    let teb = m.current_tib();
    if m.ptr_size() == 8 {
        m.write_bytes(teb + 0x60, &u64::from(PEB).to_le_bytes()).unwrap();
        m.write_bytes(PEB + 0x10, &u64::from(IMAGE).to_le_bytes()).unwrap();
    } else {
        m.write_u32(teb + 0x30, PEB).unwrap();
        m.write_u32(PEB + 8, IMAGE).unwrap();
    }
    m.write_u32(IMAGE + 0x3C, 0x80).unwrap();
    m.write_u32(IMAGE + 0x80 + 0x28, ENTRY).unwrap();
}

/// `tid1327.c`'s lines, of OTW's answers: a process's context and memory,
/// and the ids it names (`self.pid` and `self.tid` from the start).
pub(crate) struct Probe<'a> {
    pub(crate) ctx: &'a ApiContext,
    pub(crate) m: &'a mut dyn GuestMemory,
    wide: bool,
    pub(crate) names: Vec<(u64, &'static str)>,
}

impl<'a> Probe<'a> {
    pub(crate) fn new(ctx: &'a ApiContext, m: &'a mut dyn GuestMemory) -> Self {
        let wide = m.ptr_size() == 8;
        let names = vec![(u64::from(ctx.shared.borrow().pid), "self.pid"), (u64::from(m.current_thread()), "self.tid")];
        Self { ctx, m, wide, names }
    }

    pub(crate) fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(self.ctx, &mut *self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn handle(&self, value: i64) -> u64 {
        if self.wide { value as u64 } else { u64::from(value as u32) }
    }

    fn name(&self, value: u64) -> &'static str {
        if value == 0 {
            return "0";
        }
        self.names.iter().find(|(id, _)| *id == value).map_or("other", |(_, name)| name)
    }

    fn ptr(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    /// The probe's `ids` line.
    pub(crate) fn ids(&mut self, what: &str, handle: u64) -> String {
        let mut out = format!("{what}:");
        for (index, name) in ["GetProcessId", "GetThreadId", "GetProcessIdOfThread"].into_iter().enumerate() {
            let (value, error) = self.call("KERNEL32.dll", name, &[handle]);
            let end = if index == 2 { "" } else { ";" };
            out += &format!(" {name} ret {} err {error}{end}", self.name(value));
        }
        out
    }

    /// The probe's `query` line.
    pub(crate) fn query(&mut self, what: &str, handle: u64, class: u32, length: u32, no_length: bool) -> String {
        self.m.write_bytes(BUFFER, &[0xCC; 64]).unwrap();
        self.m.write_u32(RETURNED, 0xDEAD_BEEF).unwrap();
        let buffer = if length != 0 { BUFFER } else { 0 };
        let returned = if no_length { 0 } else { RETURNED };
        let (status, _) = self.call("ntdll.dll", "NtQueryInformationThread", &[handle, u64::from(class), u64::from(buffer), u64::from(length), u64::from(returned)]);
        let told = self.m.read_u32(RETURNED).unwrap();
        let mut out = format!("{what} class {class} len {length}: status 0x{status:08X}, returned ");
        out += &if no_length { "-".to_string() } else if told == 0xDEAD_BEEF { "unset".to_string() } else { told.to_string() };
        let bytes = self.m.read_bytes(BUFFER, 64).unwrap();
        let untouched = |from: usize, to: usize| bytes[from..to].iter().all(|&b| b == 0xCC);
        if untouched(0, 64) {
            return out + ", untouched";
        }
        if status as u32 >= 0x8000_0000 {
            return out + ", written";
        }
        let width = if self.wide { 8 } else { 4 };
        let size = if self.wide { 48 } else { 28 };
        match class {
            0 => {
                let (_, _) = self.call("KERNEL32.dll", "GetProcessAffinityMask", &[self.handle(-1), u64::from(OUT), u64::from(OUT + 8)]);
                let process = self.ptr(OUT);
                let exit = self.m.read_u32(BUFFER).unwrap();
                let teb = self.ptr(BUFFER + width);
                let (pid, tid) = (self.ptr(BUFFER + 2 * width), self.ptr(BUFFER + 3 * width));
                let affinity = self.ptr(BUFFER + 4 * width);
                let priority = self.m.read_u32(BUFFER + 5 * width).unwrap() as i32;
                let base = self.m.read_u32(BUFFER + 5 * width + 4).unwrap() as i32;
                out += &format!(
                    ", exit 0x{exit:X}, teb {}, client {} {}, affinity {}, priority {priority}, base {base}",
                    if teb != 0 { "set" } else { "0" },
                    self.name(pid),
                    self.name(tid),
                    if affinity == process { "process" } else { "other" }
                );
                if length > size {
                    out += if untouched(size as usize, length as usize) { ", past end untouched" } else { ", past end written" };
                }
            }
            9 => {
                let start = self.ptr(BUFFER);
                let entry = u64::from(IMAGE + ENTRY);
                out += &format!(", start {}", if start == entry { "exe.entry" } else if start == u64::from(WORKER) { "worker.entry" } else if start == 0 { "0" } else { "other" });
            }
            16 => out += &format!(", pending {}", self.m.read_u32(BUFFER).unwrap()),
            _ => out += ", written",
        }
        out
    }

    /// The probe's `classes` lines.
    pub(crate) fn classes(&mut self, what: &str, handle: u64) -> Vec<String> {
        let (basic, ptr) = if self.wide { (48, 8) } else { (28, 4) };
        let mut out = Vec::new();
        let line = format!("{what} basic");
        for (length, no_length) in [(basic, false), (basic - 1, false), (basic + 8, false), (basic, true), (0, false)] {
            out.push(self.query(&line, handle, 0, length, no_length));
        }
        let line = format!("{what} start");
        for length in [ptr, ptr - 1, ptr * 2] {
            out.push(self.query(&line, handle, 9, length, false));
        }
        let line = format!("{what} io pending");
        for length in [4, 3, 8] {
            out.push(self.query(&line, handle, 16, length, false));
        }
        out.push(self.query(&format!("{what} unknown"), handle, 200, 16, false));
        out
    }

    pub(crate) fn process_basic(&mut self, what: &str, handle: u64) -> String {
        let width = if self.wide { 8 } else { 4 };
        self.m.write_u32(RETURNED, 0).unwrap();
        let (status, _) = self.call("ntdll.dll", "NtQueryInformationProcess", &[handle, 0, u64::from(BUFFER), u64::from(6 * width), u64::from(RETURNED)]);
        let told = self.m.read_u32(RETURNED).unwrap();
        let pid = self.ptr(BUFFER + 4 * width);
        let exit = self.m.read_u32(BUFFER).unwrap();
        format!("{what} process basic: status 0x{status:08X}, returned {told}, pid {}, exit 0x{exit:X}", self.name(pid))
    }
}

fn drive() -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive("tid1327");
    std::fs::create_dir_all(drive.join("Tid1327Dir")).unwrap();
    drive
}

/// The parent's own lines: the pseudo handles, NULL, a thread it made
/// (running, then ended with 5), an event, a file and a closed handle.
fn own_lines(wide: bool) -> Vec<String> {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    }
    let mut memory = Calls::new(Sparse::new(if wide { 8 } else { 4 }));
    image(&mut memory);
    let mut p = Probe::new(&ctx, &mut memory);
    let size = if wide { 48 } else { 28 };
    let ptr = if wide { 8 } else { 4 };
    let (process, thread) = (p.handle(-1), p.handle(-2));
    let mut out = vec![p.ids("current process", process), p.ids("current thread", thread), p.ids("null", 0)];
    out.extend(p.classes("current thread", thread));
    out.push(p.query("current process basic", process, 0, size, false));
    out.push(p.query("null basic", 0, 0, size, false));
    out.push(p.process_basic("current process", process));
    // Its own thread and process opened with the query right, and with
    // SYNCHRONIZE only (#1336).
    let (me, tid) = (u64::from(ctx.shared.borrow().pid), u64::from(p.m.current_thread()));
    for (what, rights) in [("limited", 0x800), ("synchronize", 0x0010_0000)] {
        let (own, _) = p.call("KERNEL32.dll", "OpenThread", &[rights, 0, tid]);
        out.push(p.ids(&format!("own thread {what}"), own));
        out.push(p.query(&format!("own thread {what} basic"), own, 0, size, false));
    }
    for (what, rights) in [("limited", 0x1000), ("synchronize", 0x0010_0000)] {
        let (own, _) = p.call("KERNEL32.dll", "OpenProcess", &[rights, 0, me]);
        out.push(p.ids(&format!("own process {what}"), own));
    }
    // A thread it made (running: Windows' was suspended, which tells the
    // same), its TEB as the kernel keeps it; then ended with 5.
    let (worker, _) = p.call("KERNEL32.dll", "CreateThread", &[0, 0, u64::from(WORKER), 0, 0, u64::from(OUT)]);
    let id = p.m.read_u32(OUT).unwrap();
    p.names.push((u64::from(id), "worker.tid"));
    ctx.shared.borrow_mut().sync.tebs.insert(id, 0x7FFD_0000);
    out.push(p.ids("worker", worker));
    out.push(p.query("worker suspended basic", worker, 0, size, false));
    out.push(p.query("worker suspended start", worker, 9, ptr, false));
    crate::win32::sync::thread_exited(&ctx, id, 5);
    out.push(p.ids("worker exited", worker));
    out.push(p.query("worker exited basic", worker, 0, size, false));
    out.push(p.query("worker exited start", worker, 9, ptr, false));
    let (event, _) = p.call("KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]);
    out.push(p.ids("event", event));
    out.push(p.query("event basic", event, 0, size, false));
    p.m.write_bytes(0x7000, b"C:\\Tid1327Dir\\tid1327.data\0").unwrap();
    let (file, _) = p.call("KERNEL32.dll", "CreateFileA", &[0x7000, 0xC000_0000, 0, 0, 2, 0, 0]);
    assert_ne!(file, p.handle(-1), "the file is made");
    out.push(p.ids("file", file));
    out.push(p.query("file basic", file, 0, size, false));
    assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[file]).0, 1);
    out.push(p.ids("closed", file));
    out.push(p.query("closed basic", file, 0, size, false));
    out
}

#[test]
fn a_64_bit_programs_ids_and_thread_information_are_windows_for_each_handle() {
    let _drive = drive();
    let ours = own_lines(true);
    replay(X64, &ours);
}

#[test]
fn a_32_bit_programs_ids_and_thread_information_are_wow64s_for_each_handle() {
    let _drive = drive();
    let mut ours = own_lines(false);
    // Through WOW64 a thread of the process's own that ended still has a
    // TEB (`teb set`; another process's has none); OTW's has none.
    ours.retain(|line| !line.starts_with("worker exited basic"));
    replay(X86, &ours);
}

#[test]
fn the_masking_leaves_all_but_the_priority_and_wow64s_leftovers() {
    assert_eq!(mask("a: status 0x0, priority 7, base 0"), "a: status 0x0, priority _, base 0");
    assert_eq!(mask("a: status 0xC0000022, returned 28, written"), "a: status 0xC0000022, returned 28, untouched");
    assert_eq!(mask("a: priority 6"), "a: priority _");
}
