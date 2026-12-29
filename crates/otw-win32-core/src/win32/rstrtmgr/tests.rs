//! `rm1866.c`'s calls made again and compared line for line with what
//! Windows printed (`testdata/rm1866-windows.txt`), by a 32-bit program
//! and by a 64-bit one with every pointer above 4 GiB. The other programs
//! are pretend ones: a window procedure that logs what it is told.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::security::{Sid, Token};
use crate::win32::shares::{uses, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
use crate::win32::GuestWindow;

const WINDOWS: &str = include_str!("../testdata/rm1866-windows.txt");
/// The status callback's address, and the pretend windows' procedure's.
const STATUS: u64 = 0x7000;
const PROC: u32 = 0x0040_1000;
/// Offsets in the caller's memory.
const OUT: u64 = 0;
const NEEDED: u64 = 0x10;
const COUNT: u64 = 0x18;
const WHY: u64 = 0x20;
const KEY: u64 = 0x100;
const OTHER_KEY: u64 = 0x200;
const NAMES: u64 = 0x300;
const TEXT: u64 = 0x400;
const INFOS: u64 = 0x1000;

/// The part of the kept lines under `title`.
fn part(title: &str) -> Vec<&'static str> {
    WINDOWS.lines().skip_while(|line| *line != format!("== {title}")).skip(1).take_while(|line| !line.starts_with("== ")).collect()
}

fn user() -> Token {
    Token::user("ann", Sid::new(5, &[21, 1, 2, 1866, 1001]), false, "C:\\Users\\ann", false)
}

/// Another program: its windows' procedure answers and logs, and it ends
/// when its window is closed.
struct Child {
    ctx: ApiContext,
    m: Sparse,
    pid: u32,
    hwnd: u32,
    refuses: bool,
    log: Vec<String>,
}

impl GuestMemory for Child {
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
        4
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn call_guest_ex(&mut self, _func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let (name, answer) = match args[1] {
            0x0011 => ("WM_QUERYENDSESSION", u32::from(!self.refuses)),
            0x0016 => ("WM_ENDSESSION", 0),
            0x0010 => ("WM_CLOSE", 0),
            _ => return Some(0),
        };
        self.log.push(format!("  main {name} wp={} lp={:#x} sent=0x1", args[2], args[3]));
        if args[1] == 0x0010 {
            kobj::with(|k| k.end(self.pid, 3));
        }
        Some(answer)
    }
}

impl Child {
    /// `window`: None for none, else whether it shows.
    fn new(path: &str, gui: bool, window: Option<bool>, refuses: bool) -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        kobj::with(|k| k.processes.get_mut(&pid).unwrap().gui = Some(gui));
        let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = pid;
            shared.main_thread = 1;
            shared.program_path = path.as_bytes().to_vec();
            shared.token = user();
            if let Some(visible) = window {
                shared.gui.unicode_procs.insert(PROC);
                shared.gui.windows.push(GuestWindow { hwnd, thread: 1, visible, wndproc: PROC, ..GuestWindow::default() });
            }
        }
        if window.is_some() {
            kobj::with(|k| {
                k.add_window(hwnd, pid);
                k.add_top_level(kobj::TopLevel { hwnd, pid, ..kobj::TopLevel::default() });
            });
        }
        let mut child = Self { ctx, m: Sparse::new(4), pid, hwnd, refuses, log: Vec::new() };
        let ctx = child.ctx.clone();
        procs::publish(&ctx, &mut child);
        child
    }

    fn holds(&self, file: &str) {
        shares::with(|s| s.open(file, (self.pid, 0x10), uses(0x8000_0000), FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)).unwrap();
    }

    /// Its thread looks for messages.
    fn looks(&mut self) {
        let ctx = self.ctx.clone();
        crate::win32::user::deliver_sent(&ctx, self);
    }

    fn ended(&self) {
        kobj::with(|k| k.end(self.pid, 0));
        procs::forget(self.pid);
        shares::release(self.pid, None);
        assert_ne!(self.hwnd, 0);
    }
}

/// The caller's memory: what its status callback is told, and a child that
/// runs whenever the caller waits.
struct Memory {
    m: Box<dyn GuestMemory>,
    told: Vec<u64>,
    child: Option<RefCell<Child>>,
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn stopping(&self) -> bool {
        if let Some(child) = &self.child {
            child.borrow_mut().looks();
        }
        false
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func, STATUS);
        self.told.extend(args);
        Some(0)
    }
}

struct Caller {
    ctx: ApiContext,
    m: Memory,
    base: u64,
    pid: u32,
    out: Vec<String>,
}

impl Caller {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = pid;
            shared.x64 = x64;
            shared.program_path = b"C:\\rm1866.exe".to_vec();
            shared.token = user();
        }
        let (m, base): (Box<dyn GuestMemory>, u64) = if x64 { (Box::new(High::new()), 0x8_0000_0000) } else { (Box::new(Sparse::new(4)), 0x1_0000) };
        Self { ctx, m: Memory { m, told: Vec::new(), child: None }, base, pid, out: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.base >> 32 != 0 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        SystemCalls::call(&self.ctx, &mut self.m, "RstrtMgr.DLL", &import, &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn at(&self, offset: u64) -> u64 {
        self.base + offset
    }

    fn dword(&mut self, offset: u64) -> u32 {
        self.m.read_u32_at(self.base + offset).unwrap()
    }

    fn start(&mut self, key: u64) -> (u32, u32) {
        let status = self.call("RmStartSession", &[self.at(OUT), 0, self.at(key)]);
        (status, self.dword(OUT))
    }

    fn end(&mut self, session: u32) -> u32 {
        self.call("RmEndSession", &[u64::from(session)])
    }

    /// One file by `name` (None: a NULL name).
    fn register(&mut self, session: u32, name: Option<&str>) -> u32 {
        let (names, text) = (self.at(NAMES), self.at(TEXT));
        crate::win32::nt6::write_text_at(&mut self.m, text, name.unwrap_or(""), true);
        self.m.write_ptr_at(names, if name.is_some() { text } else { 0 }).unwrap();
        self.call("RmRegisterResources", &[u64::from(session), 1, names, 0, 0, 0, 0])
    }

    fn told(&mut self) {
        let mut line = "  told:".to_string();
        for percent in core::mem::take(&mut self.m.told) {
            write!(line, " {percent}").unwrap();
        }
        self.out.push(line);
    }

    /// The probe's `list` (`who`: what it calls the process it knows).
    fn list(&mut self, label: &str, session: u32, known: Option<(&str, u32)>) {
        for (offset, value) in [(NEEDED, 0xDEAD), (COUNT, 64), (WHY, 0xDEAD)] {
            self.m.write_u32_at(self.base + offset, value).unwrap();
        }
        let status = self.call("RmGetList", &[u64::from(session), self.at(NEEDED), self.at(COUNT), self.at(INFOS), self.at(WHY)]);
        let (needed, count, why) = (self.dword(NEEDED), self.dword(COUNT), self.dword(WHY));
        self.out.push(format!("RmGetList {label}: {status} needed={needed} n={count} why={why:#x}"));
        if status != 0 {
            return;
        }
        for i in 0..u64::from(count) {
            let info = self.m.read_bytes_at(self.base + INFOS + i * 668, 668).unwrap();
            let word = |at: usize| u32::from_le_bytes(info[at..at + 4].try_into().unwrap());
            let text = |at: usize| -> String {
                let units: Vec<u16> = info[at..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                String::from_utf16_lossy(&units)
            };
            let (who, pid) = known.unwrap_or(("itself", self.pid));
            assert_eq!(word(0), pid);
            let created = kobj::with(|k| k.processes.get(&pid).map(|p| p.started)).unwrap();
            let start = u64::from(word(8)) << 32 | u64::from(word(4));
            // (GetProcessTimes' creation time, to the second here: a
            // pretend process tells of itself later than it is made.)
            let time = start.abs_diff(crate::win32::clock::filetime_of_us(created)) < 100_000_000;
            self.out.push(format!(
                "  {who} time={} app=\"{}\" service=\"{}\" type={} status={:#x} session={} restartable={}",
                u8::from(time),
                text(12),
                text(524),
                word(652),
                word(656),
                if word(660) == kobj::SESSION { "own" } else { "other" },
                word(664),
            ));
        }
    }

    fn ended(self) {
        kobj::with(|k| k.end(self.pid, 0));
        procs::forget(self.pid);
        shares::release(self.pid, None);
    }
}

const WIDTHS: [bool; 2] = [false, true];

#[test]
fn sessions_and_their_errors() {
    let drive = crate::win32::crt::TestDir::drive("rm1866-sessions");
    std::fs::write(drive.join("held.txt"), b"x").unwrap();
    for x64 in WIDTHS {
        let mut c = Caller::new(x64);
        c.m.write_bytes_at(c.at(KEY), &[0xCC; 128]).unwrap();
        let (st, s) = c.start(KEY);
        let key: Vec<u16> = c.m.read_bytes_at(c.at(KEY), 68).unwrap().chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        let bad = key[..32].iter().filter(|&&u| !char::from_u32(u.into()).is_some_and(|c| matches!(c, '0'..='9' | 'a'..='f'))).count();
        c.out.push(format!("RmStartSession {st} handle={s} key: {bad} not lower hex, [32]={:#x} [33]={:#x}", key[32], key[33]));
        let (st, s2) = c.start(OTHER_KEY);
        let same = c.m.read_bytes_at(c.at(KEY), 64) == c.m.read_bytes_at(c.at(OTHER_KEY), 64);
        c.out.push(format!("RmStartSession again {st} handle={s2} same key={}", u8::from(same)));
        let st = c.end(s);
        c.out.push(format!("RmEndSession first {st}"));
        let (st, s) = c.start(KEY);
        c.out.push(format!("RmStartSession third {st} handle={s}"));
        // (The probe's flags=1 session was the one before the joined one:
        // its handle 3 was RmJoinSession's all the same.)
        let (out, key, other) = (c.at(OUT), c.at(KEY), c.at(OTHER_KEY));
        let st = c.call("RmStartSession", &[0, 0, other]);
        let line = format!("RmStartSession no handle {st}");
        let st = c.call("RmStartSession", &[out, 0, 0]);
        c.out.extend([line, format!("RmStartSession no key {st}")]);
        let st = c.call("RmJoinSession", &[out, key]);
        let joined = c.dword(OUT);
        c.out.push(format!("RmJoinSession own key {st} handle={joined}"));
        for (label, text) in [("unknown", "0123456789abcdef0123456789abcdef"), ("short", "012")] {
            let at = c.at(TEXT);
            crate::win32::nt6::write_text_at(&mut c.m, at, text, true);
            let st = c.call("RmJoinSession", &[out, at]);
            c.out.push(format!("RmJoinSession {label} key {st}"));
        }
        let st = c.call("RmJoinSession", &[out, 0]);
        c.out.push(format!("RmJoinSession no key {st}"));
        let (needed, count, infos, why) = (c.at(NEEDED), c.at(COUNT), c.at(INFOS), c.at(WHY));
        let list = |s: u32| [u64::from(s), needed, count, infos, why];
        c.m.write_u32_at(count, 1).unwrap();
        let st = [
            c.register(joined, Some("C:\\held.txt")),
            c.call("RmGetList", &list(joined)),
            c.call("RmShutdown", &[u64::from(joined), 0, 0]),
            c.end(joined),
        ];
        for (name, st) in ["RmRegisterResources", "RmGetList", "RmShutdown", "RmEndSession"].iter().zip(st) {
            c.out.push(format!("joined {name} {st}"));
        }
        let mut more = Vec::new();
        let st = loop {
            match c.start(OTHER_KEY) {
                (0, handle) => more.push(handle),
                (st, _) => break st,
            }
        };
        c.out.push(format!("RmStartSession fails after {} more: {st}", more.len()));
        for handle in more {
            assert_eq!(c.end(handle), 0);
        }

        let session = u64::from(s);
        for (label, args) in [
            ("nothing", [session, 0, 0, 0, 0, 0, 0]),
            ("1 file at NULL", [session, 1, 0, 0, 0, 0, 0]),
            ("1 process at NULL", [session, 0, 0, 1, 0, 0, 0]),
            ("1 service at NULL", [session, 0, 0, 0, 0, 1, 0]),
        ] {
            let st = c.call("RmRegisterResources", &args);
            c.out.push(format!("RmRegisterResources {label} {st}"));
        }
        for (label, listed, name) in [
            ("a NULL name", "nothing registered", None),
            ("an empty name", "an empty name", Some("")),
            ("a file not there", "a file not there", Some("C:\\no such folder 1866\\x.dll")),
            ("a bad name", "a bad name", Some("C:\\bad|name?.txt")),
        ] {
            let st = c.register(s, name);
            c.out.push(format!("RmRegisterResources {label} {st}"));
            c.list(listed, s, None);
        }
        let st = c.call("RmRestart", &[session, 0, 0]);
        c.out.push(format!("RmRestart before a shutdown {st}"));
        let st = c.call("RmShutdown", &[session, 0, STATUS]);
        c.out.push(format!("RmShutdown nothing held {st}"));
        c.told();
        let st = c.call("RmRestart", &[session, 0, STATUS]);
        c.out.push(format!("RmRestart after it {st}"));
        c.told();
        let st = c.call("RmRestart", &[session, 1, 0]);
        c.out.push(format!("RmRestart flags=1 {st}"));
        let st = c.call("RmShutdown", &[session, 0x80, 0]);
        c.out.push(format!("RmShutdown flags=0x80 {st}"));
        let st = c.call("RmCancelCurrentTask", &[session]);
        c.out.push(format!("RmCancelCurrentTask {st}"));

        c.m.write_bytes_at(c.at(NAMES), &[0; 12]).unwrap();
        let st = c.call("RmRegisterResources", &[session, 0, 0, 1, c.at(NAMES), 0, 0]);
        c.out.push(format!("RmRegisterResources itself {st}"));
        c.list("itself", s, None);
        for (label, room, args) in [
            ("n=0", 0, [session, needed, count, 0, why]),
            ("no needed", 0, [session, 0, count, 0, why]),
            ("no n", 0, [session, needed, 0, 0, why]),
            ("n=1 no array", 1, [session, needed, count, 0, why]),
            ("no reasons", 1, [session, needed, count, infos, 0]),
        ] {
            c.m.write_u32_at(count, room).unwrap();
            let st = c.call("RmGetList", &args);
            let mut line = format!("RmGetList {label} {st}");
            if st == 0 {
                write!(line, " needed={} n={} why={:#x}", c.dword(NEEDED), c.dword(COUNT), c.dword(WHY)).unwrap();
            }
            c.out.push(line);
        }
        let ends = (c.end(s), c.end(s));
        c.out.push(format!("RmEndSession {} twice {}", ends.0, ends.1));
        c.m.write_u32_at(count, 1).unwrap();
        let st = [
            c.register(s, Some("C:\\held.txt")),
            c.call("RmGetList", &list(s)),
            c.call("RmShutdown", &[session, 0, 0]),
            c.call("RmRestart", &[session, 0, 0]),
            c.call("RmCancelCurrentTask", &[session]),
        ];
        for (name, st) in ["RmRegisterResources", "RmGetList", "RmShutdown", "RmRestart", "RmCancelCurrentTask"].iter().zip(st) {
            c.out.push(format!("ended: {name} {st}"));
        }
        let st = c.end(u32::MAX);
        c.out.push(format!("no session: RmEndSession 0xFFFFFFFF {st}"));

        // (Its flags are not looked at; made apart, for the handles.)
        let windows: Vec<&str> = part("sessions").into_iter().filter(|line| *line != "RmStartSession flags=1 0").collect();
        let ours: Vec<String> = c.out.iter().map(|line| line.replace("own key 0 handle=3", "own key 0 handle=JOINED")).collect();
        let windows: Vec<String> = windows.iter().map(|line| line.replace("own key 0 handle=3", "own key 0 handle=JOINED")).collect();
        assert_eq!(ours, windows, "64-bit: {x64}");
        let st = c.call("RmStartSession", &[out, 1, other]);
        assert_eq!(st, 0);
        c.ended();
    }
}

#[test]
fn the_programs_that_have_a_file_are_listed_and_stay_listed() {
    let drive = crate::win32::crt::TestDir::drive("rm1866-lists");
    let file = drive.join("HELD.TXT");
    std::fs::write(&file, b"x").unwrap();
    std::fs::create_dir(drive.join("FOLDER")).unwrap();
    let host = file.to_string_lossy().into_owned();
    for x64 in WIDTHS {
        let mut c = Caller::new(x64);
        let (_, s) = c.start(KEY);
        c.register(s, Some("C:\\folder"));
        c.list("a folder", s, None);
        c.list("a folder again", s, None);
        c.register(s, Some("C:\\held.txt"));
        c.list("nobody yet", s, None);
        let later = Child::new("C:\\rm1866.exe", false, None, false);
        later.holds(&host);
        c.list("one holds it later", s, Some(("later", later.pid)));
        later.ended();
        c.list("it has ended", s, Some(("later", later.pid)));
        c.end(s);

        let (_, s) = c.start(KEY);
        c.register(s, Some("C:\\HELD.txt"));
        let me = c.pid;
        shares::with(|s| s.open(&host, (me, 0x10), uses(0x8000_0000), 7)).unwrap();
        c.list("this process has it", s, None);
        shares::release(me, None);
        c.list("and no more", s, None);
        c.end(s);

        let two = [Child::new("C:\\a.exe", false, None, false), Child::new("C:\\b.exe", false, None, false)];
        two.iter().for_each(|child| child.holds(&host));
        let (_, s) = c.start(KEY);
        c.register(s, Some("C:\\held.txt"));
        c.m.write_u32_at(c.at(COUNT), 1).unwrap();
        let st = c.call("RmGetList", &[u64::from(s), c.at(NEEDED), c.at(COUNT), c.at(INFOS), c.at(WHY)]);
        let line = format!("RmGetList room for one {st} needed={} n={} why={:#x}", c.dword(NEEDED), c.dword(COUNT), c.dword(WHY));
        c.out.push(line);
        c.end(s);
        two.iter().for_each(Child::ended);

        for (label, window) in [("windowed, shows a window", Some(true)), ("windowed, hidden window", Some(false)), ("windowed, no window", None)] {
            let child = Child::new("C:\\rm1866w.exe", true, window, false);
            child.holds(&host);
            let (_, s) = c.start(KEY);
            c.register(s, Some("C:\\held.txt"));
            c.list(label, s, Some((label, child.pid)));
            c.end(s);
            child.ended();
        }
        assert_eq!(c.out, part("lists"), "64-bit: {x64}");
        c.ended();
    }
}

#[test]
fn programs_are_asked_before_they_are_closed_and_ended_only_when_forced() {
    let drive = crate::win32::crt::TestDir::drive("rm1866-shutdowns");
    let file = drive.join("HELD.TXT");
    std::fs::write(&file, b"x").unwrap();
    let host = file.to_string_lossy().into_owned();
    for x64 in WIDTHS {
        let mut c = Caller::new(x64);
        for (name, gui, window, refuses, flags) in [
            ("windowed, shows a window", true, Some(true), false, 0u32),
            ("window that refuses", false, Some(true), true, 0),
            ("window that agrees, only those registered", false, Some(true), false, 0x10),
            ("neither window nor console", false, None, false, 0),
            ("neither window nor console", false, None, false, 1),
            ("windowed, no window", true, None, false, 0),
        ] {
            c.out.push(format!("-- shutdown {name} flags={flags:#x}"));
            let child = Child::new(if gui { "C:\\rm1866w.exe" } else { "C:\\rm1866.exe" }, gui, window, refuses);
            child.holds(&host);
            let pid = child.pid;
            c.m.child = Some(RefCell::new(child));
            let (_, s) = c.start(KEY);
            c.register(s, Some("C:\\held.txt"));
            let st = c.call("RmShutdown", &[u64::from(s), u64::from(flags), STATUS]);
            c.out.push(format!("RmShutdown {st} after about 0 s"));
            c.told();
            let child = c.m.child.take().unwrap().into_inner();
            c.out.extend(child.log.iter().cloned());
            c.list("after", s, Some((name, pid)));
            // Nobody is left with a question that nobody waits for.
            assert!(!kobj::with(|k| k.inbox.get(&pid).is_some_and(|inbox| !inbox.is_empty())));
            c.end(s);
            child.ended();
        }
        assert_eq!(c.out, part("shutdowns"), "64-bit: {x64}");
        c.ended();
    }
}

#[test]
fn a_program_never_shuts_itself_down() {
    let drive = crate::win32::crt::TestDir::drive("rm1866-itself");
    let file = drive.join("OWN.TXT");
    std::fs::write(&file, b"x").unwrap();
    let mut c = Caller::new(false);
    let me = c.pid;
    shares::with(|s| s.open(&file.to_string_lossy(), (me, 0x10), uses(0x8000_0000), 7)).unwrap();
    let (_, s) = c.start(KEY);
    c.register(s, Some("C:\\own.txt"));
    c.list("itself before", s, None);
    let st = c.call("RmShutdown", &[u64::from(s), 0, STATUS]);
    c.out.push(format!("RmShutdown itself {st}"));
    c.told();
    c.list("itself after", s, None);
    assert_eq!(c.out, part("itself"));
    // Forced neither.
    assert_eq!(c.call("RmShutdown", &[u64::from(s), 1, 0]), 350);
    assert!(kobj::with(|k| k.running(me)));
    c.ended();
}

/// The system's processes, and another user's, are named and never closed,
/// forced or not.
#[test]
fn the_systems_and_other_users_programs_are_left_alone() {
    let drive = crate::win32::crt::TestDir::drive("rm1866-others");
    let file = drive.join("HELD.TXT");
    std::fs::write(&file, b"x").unwrap();
    let host = file.to_string_lossy().into_owned();
    let bob = Token::user("bob", Sid::new(5, &[21, 1, 2, 1866, 1002]), false, "C:\\Users\\bob", false);
    let system = Token::user("SYSTEM", Sid::new(5, &[18]), true, "C:\\", true);
    for (token, why, kind) in [(bob, 1, 1), (system, 4, 1000)] {
        let mut c = Caller::new(false);
        let mut child = Child::new("C:\\other.exe", true, Some(true), false);
        child.ctx.shared.borrow_mut().token = token;
        let ctx = child.ctx.clone();
        procs::publish(&ctx, &mut child);
        child.holds(&host);
        let (_, s) = c.start(KEY);
        c.register(s, Some("C:\\held.txt"));
        c.list("another's", s, Some(("theirs", child.pid)));
        assert_eq!(c.out[0], format!("RmGetList another's: 0 needed=1 n=1 why={why:#x}"));
        assert!(c.out[1].contains(&format!(" type={kind} status=0x1 ")), "{}", c.out[1]);
        for flags in [0, 1] {
            assert_eq!(c.call("RmShutdown", &[u64::from(s), flags, 0]), 350);
        }
        child.looks();
        assert!(child.log.is_empty(), "not even asked");
        assert!(kobj::with(|k| k.running(child.pid)));
        child.ended();
        c.ended();
    }
}

/// calibre asks by the process: RM_UNIQUE_PROCESS, 12 bytes each.
#[test]
fn processes_are_registered_by_their_id_and_start() {
    for x64 in WIDTHS {
        let mut c = Caller::new(x64);
        let child = Child::new("C:\\calibre-parallel.exe", false, None, false);
        let started = procs::find(child.pid).unwrap().created;
        let start = crate::win32::clock::filetime_of_us(started);
        let (_, s) = c.start(KEY);
        let at = c.at(NAMES);
        // It, and one that had its id an hour before.
        for (i, (pid, start)) in [(child.pid, start), (child.pid + 0x10_0000, start)].into_iter().enumerate() {
            c.m.write_u32_at(at + 12 * i as u64, pid).unwrap();
            c.m.write_bytes_at(at + 12 * i as u64 + 4, &start.to_le_bytes()).unwrap();
        }
        assert_eq!(c.call("RmRegisterResources", &[u64::from(s), 0, 0, 2, at, 0, 0]), 0);
        c.m.write_u32_at(c.at(COUNT), 4).unwrap();
        assert_eq!(c.call("RmGetList", &[u64::from(s), c.at(NEEDED), c.at(COUNT), c.at(INFOS), c.at(WHY)]), 0);
        assert_eq!(c.dword(COUNT), 2);
        assert_eq!(c.dword(INFOS), child.pid);
        assert_eq!((c.dword(INFOS + 652), c.dword(INFOS + 656)), (5, 1));
        // The one that is not there: no kind, ended, in no session.
        let gone = INFOS + 668;
        assert_eq!((c.dword(gone + 652), c.dword(gone + 656), c.dword(gone + 660), c.dword(gone + 664)), (0, 4, u32::MAX, 0));
        child.ended();
        c.ended();
    }
}

#[test]
fn a_program_goes_by_its_description_else_its_file_name() {
    use crate::win32::security::elevation::Program;
    let program = |description: &str| Program { file_name: "app.exe".into(), version: vec![("FileDescription".into(), description.into())], ..Program::default() };
    assert_eq!(apps::called("C:\\App\\app.exe", Some(program("The probe's description"))), "The probe's description");
    assert_eq!(apps::called("C:\\App\\app.exe", Some(program(" "))), "app");
    assert_eq!(apps::called("C:\\App\\app.exe", None), "app");
    assert_eq!(apps::called("C:\\App\\TOOL.EXE", None), "TOOL");
    assert_eq!(apps::called("C:\\App\\setup.tmp", None), "setup.tmp");
}

/// An installer finds it by name, as Inno Setup's do (LoadLibrary, then
/// GetProcAddress).
#[test]
fn the_dll_is_one_a_program_can_load() {
    assert_eq!(crate::win32::kernel32::system_module_name(crate::win32::kernel32::system_module_handle("rstrtmgr").unwrap()), Some("RstrtMgr.DLL"));
    for name in ["RmStartSession", "RmRegisterResources", "RmGetList", "RmShutdown", "RmRestart", "RmEndSession", "RmJoinSession", "RmCancelCurrentTask"] {
        assert!(crate::win32::has_implementation("rstrtmgr.dll", &crate::win32::ImportName::ByName(name.into())), "{name}");
    }
}
