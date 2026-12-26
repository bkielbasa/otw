//! Object directories and links by their handles (#2334): what
//! `ntdir2334.c` did on Windows, done by a 32-bit and a 64-bit process of
//! the test's own and printed the same way, against the lines it printed
//! there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// `scripts/windows-oracle/ntdir2334.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("testdata/ntdir2334-windows.txt");

/// The lines OTW does not follow (see the module's documentation): an
/// object in a directory whose last handle closed is still found by its
/// path.
const NOT_FOLLOWED: &[&str] = &["dir with an object, closed list ", "object by path, dir closed ", "object by path, dir anew ", "dir anew list "];
/// The lines about the probe's child process itself.
const THE_PROBES: &[&str] = &["child made ", "child ended 0x"];

const OUT: u32 = 0x1000;
const ATTRIBUTES: u32 = 0x1100;
const NAME: u32 = 0x1200;
const TEXT: u32 = 0x1300;
const TARGET: u32 = 0x1600;
const TARGET_TEXT: u32 = 0x1700;
const CONTEXT: u32 = 0x1800;
const RET: u32 = 0x1900;
const INFO: u32 = 0x1A00;
const BUFFER: u32 = 0x4000;
const ROOM: u32 = 8192;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    ptr: u32,
    lines: Vec<String>,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.needs_nt = true;
            shared.pid = crate::win32::tid::next_id();
        }
        Self { ctx, m: Sparse::new(ptr), ptr, lines: Vec::new() }
    }

    /// This process's directory (the tests run side by side).
    fn base(&self) -> String {
        format!("\\BaseNamedObjects\\otw-ntdir2334-{}", self.ptr * 8)
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        use crate::kernel::syscall::{Args, SystemCalls};
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.ptr == 8), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ntdll.dll", name, args)
    }

    fn unicode_string(&mut self, at: u32, text_at: u32, text: &str) {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(text_at, &units).unwrap();
        self.m.write_bytes(at, &vec![0; 2 * self.ptr as usize]).unwrap();
        self.m.write_bytes(at, &(units.len() as u16 - 2).to_le_bytes()).unwrap();
        self.m.write_bytes(at + 2, &(units.len() as u16).to_le_bytes()).unwrap();
        self.m.write_ptr(at + self.ptr, u64::from(text_at)).unwrap();
    }

    /// The probe's `attr_flags`.
    fn attr_flags(&mut self, root: u64, name: Option<&str>, flags: u32) -> u64 {
        self.m.write_bytes(ATTRIBUTES, &vec![0; 6 * self.ptr as usize]).unwrap();
        self.m.write_u32(ATTRIBUTES, 6 * self.ptr).unwrap();
        self.m.write_ptr(ATTRIBUTES + self.ptr, root).unwrap();
        if let Some(name) = name {
            self.unicode_string(NAME, TEXT, name);
            self.m.write_ptr(ATTRIBUTES + 2 * self.ptr, u64::from(NAME)).unwrap();
        }
        self.m.write_u32(ATTRIBUTES + 3 * self.ptr, flags).unwrap();
        u64::from(ATTRIBUTES)
    }

    /// (OBJ_CASE_INSENSITIVE, as the runtime asks.)
    fn attr(&mut self, root: u64, name: &str) -> u64 {
        self.attr_flags(root, Some(name), 0x40)
    }

    /// A call that gives a handle: its status and the handle.
    fn handle_of(&mut self, name: &str, args: &[u64]) -> (u32, u64) {
        self.m.write_ptr(OUT, 0).unwrap();
        let mut all = vec![u64::from(OUT)];
        all.extend_from_slice(args);
        let status = self.nt(name, &all);
        (status, self.m.read_ptr(OUT).unwrap())
    }

    fn make_dir(&mut self, attributes: u64) -> (u32, u64) {
        self.handle_of("NtCreateDirectoryObject", &[0xF000F, attributes])
    }

    fn open_dir(&mut self, access: u64, attributes: u64) -> (u32, u64) {
        self.handle_of("NtOpenDirectoryObject", &[access, attributes])
    }

    fn make_event(&mut self, attributes: u64) -> (u32, u64) {
        self.handle_of("NtCreateEvent", &[0x1F0003, attributes, 0, 0])
    }

    fn open_event(&mut self, attributes: u64) -> (u32, u64) {
        self.handle_of("NtOpenEvent", &[0x1F0003, attributes])
    }

    fn open_link(&mut self, attributes: u64) -> (u32, u64) {
        self.handle_of("NtOpenSymbolicLinkObject", &[1, attributes])
    }

    fn make_link(&mut self, attributes: u64, to: &str) -> (u32, u64) {
        self.unicode_string(TARGET, TARGET_TEXT, to);
        self.handle_of("NtCreateSymbolicLinkObject", &[0xF0001, attributes, u64::from(TARGET)])
    }

    fn shut(&mut self, handle: u64) {
        if handle != 0 {
            self.nt("NtClose", &[handle]);
        }
    }

    fn say(&mut self, label: &str, status: u32) {
        self.lines.push(format!("{label} {status:#010x}"));
    }

    /// The probe's `opened`.
    fn opened(&mut self, label: &str, access: u64, attributes: u64) {
        let (status, handle) = self.open_dir(access, attributes);
        let mut line = format!("{label} status={status:#010x}");
        if status == 0 {
            self.m.write_bytes(INFO, &[0; 64]).unwrap();
            self.nt("NtQueryObject", &[handle, 0, INFO.into(), 56, RET.into()]);
            line += &format!(" granted={:#07x}", self.m.read_u32(INFO + 4).unwrap());
            self.shut(handle);
        }
        self.lines.push(line);
    }

    fn text_at(&mut self, string: u32) -> String {
        let length = self.m.read_bytes(string, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let at = self.m.read_ptr(string + self.ptr).unwrap() as u32;
        let bytes = self.m.read_bytes(at, usize::from(length)).unwrap();
        String::from_utf16_lossy(&bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect::<Vec<_>>())
    }

    /// The probe's `list`.
    fn list(&mut self, label: &str, directory: u64) {
        self.m.write_bytes(BUFFER, &vec![0; ROOM as usize]).unwrap();
        self.m.write_u32(CONTEXT, 0).unwrap();
        let status = self.nt("NtQueryDirectoryObject", &[directory, BUFFER.into(), ROOM.into(), 0, 1, CONTEXT.into(), RET.into()]);
        let mut line = format!("{label} list status={status:#010x}:");
        if status == 0 {
            let mut found = Vec::new();
            let mut entry = BUFFER;
            while self.m.read_bytes(entry, 2).is_some_and(|b| b != [0, 0]) {
                found.push(format!("{}:{}", self.text_at(entry), self.text_at(entry + 2 * self.ptr)));
                entry += 4 * self.ptr;
            }
            found.sort();
            for name in found {
                line += &format!(" {name}");
            }
        }
        self.lines.push(line);
    }
}

/// The probe's `main`.
fn probe(ptr: u32) -> Vec<String> {
    let mut me = Process::new(ptr);
    let base = me.base();
    let below = |name: &str| format!("{base}\\{name}");
    let a = me.attr(0, &base);
    let (status, dir) = me.make_dir(a);
    me.say("create", status);

    // Made twice.
    let a = me.attr(0, &base);
    let (status, h) = me.make_dir(a);
    me.say("create again", status);
    me.shut(h);
    let a = me.attr_flags(0, Some(&base), 0xC0);
    let (status, h) = me.make_dir(a);
    me.say("create again openif", status);
    me.shut(h);
    let a = me.attr(0, &below("none\\below"));
    let (status, h) = me.make_dir(a);
    me.say("create below missing", status);
    me.shut(h);
    let a = me.attr_flags(0, None, 0x40);
    let (status, h) = me.make_dir(a);
    me.say("create no name", status);
    me.shut(h);
    let a = me.attr(0, "otw-ntdir2334-rel");
    let (status, h) = me.make_dir(a);
    me.say("create relative no root", status);
    me.shut(h);

    // Opened.
    for access in [0u64, 1, 2, 3, 4, 8, 0xF, 0xF000F, 0x20000, 0x8000_0000, 0x4000_0000, 0x2000_0000, 0x1000_0000, 0x0200_0000, 0x0010_0000, 0x10] {
        let a = me.attr(0, &base);
        me.opened(&format!("open access {access:#010x}"), access, a);
    }
    let a = me.attr(dir, "Inner");
    let (status, inner) = me.make_dir(a);
    me.say("inner", status);
    let a = me.attr(dir, "An.Event");
    let (status, event) = me.make_event(a);
    me.say("event", status);
    let upper = base.to_ascii_uppercase();
    let a = me.attr(0, &upper);
    me.opened("open other case", 1, a);
    let a = me.attr_flags(0, Some(&upper), 0);
    me.opened("open other case sensitive", 1, a);
    let a = me.attr_flags(0, Some(&base), 0);
    me.opened("open same case sensitive", 1, a);
    let a = me.attr(dir, "Inner");
    me.opened("open by root", 1, a);
    let a = me.attr(dir, "inner");
    me.opened("open by root other case", 1, a);
    let a = me.attr(dir, "\\Inner");
    me.opened("open by root absolute", 1, a);
    let a = me.attr_flags(dir, None, 0x40);
    me.opened("open by root no name", 1, a);
    let a = me.attr(dir, "");
    me.opened("open by root empty name", 1, a);
    let a = me.attr(0, &below("Inner"));
    me.opened("open by path below", 1, a);
    let a = me.attr(0, &format!("{base}\\"));
    me.opened("open trailing backslash", 1, a);
    let a = me.attr(0, &format!("{base}-none"));
    me.opened("open missing", 1, a);
    let a = me.attr(0, &below("none\\below"));
    me.opened("open below missing", 1, a);
    let a = me.attr(dir, "none");
    me.opened("open by root missing", 1, a);
    let a = me.attr(dir, "An.Event");
    me.opened("open an event", 1, a);
    let a = me.attr(dir, "An.Event\\below");
    me.opened("open below an event", 1, a);
    let a = me.attr(event, "x");
    me.opened("open by event root", 1, a);
    let a = me.attr(0x7FF8, "x");
    me.opened("open by bad root", 1, a);
    let a = me.attr_flags(0, None, 0x40);
    me.opened("open no name", 1, a);
    let a = me.attr(0, "");
    me.opened("open empty name", 1, a);
    let a = me.attr(0, "BaseNamedObjects");
    me.opened("open relative no root", 1, a);
    let status = me.nt("NtOpenDirectoryObject", &[OUT.into(), 1, 0]);
    me.lines.push(format!("open no attributes status={status:#010x}"));
    // The system's.
    let session = crate::win32::kobj::SESSION;
    let system: [(&str, String, u64); 21] = [
        ("\\", "\\".into(), 1),
        ("\\BaseNamedObjects", "\\BaseNamedObjects".into(), 1),
        ("\\BaseNamedObjects max", "\\BaseNamedObjects".into(), 0x0200_0000),
        ("\\BaseNamedObjects\\Restricted", "\\BaseNamedObjects\\Restricted".into(), 1),
        ("\\Sessions\\N\\BaseNamedObjects", format!("\\Sessions\\{session}\\BaseNamedObjects"), 1),
        ("\\Sessions\\N", format!("\\Sessions\\{session}"), 1),
        ("\\Sessions", "\\Sessions".into(), 1),
        ("\\Sessions\\BNOLINKS", "\\Sessions\\BNOLINKS".into(), 1),
        ("\\Device", "\\Device".into(), 1),
        ("\\Device\\Null", "\\Device\\Null".into(), 1),
        ("\\Device\\NamedPipe", "\\Device\\NamedPipe".into(), 1),
        ("\\Device\\None", "\\Device\\None".into(), 1),
        ("\\??", "\\??".into(), 1),
        ("\\GLOBAL??", "\\GLOBAL??".into(), 1),
        ("\\DosDevices", "\\DosDevices".into(), 1),
        ("\\??\\C:", "\\??\\C:".into(), 1),
        ("\\KnownDlls", "\\KnownDlls".into(), 1),
        ("\\Windows", "\\Windows".into(), 1),
        ("\\RPC Control", "\\RPC Control".into(), 1),
        ("\\ObjectTypes", "\\ObjectTypes".into(), 1),
        ("\\Driver", "\\Driver".into(), 1),
    ];
    for (label, path, access) in system {
        let a = me.attr(0, &path);
        me.opened(&format!("open {label}"), access, a);
    }
    let a = me.attr(0, "\\SystemRoot");
    me.opened("open \\SystemRoot", 1, a);
    let a = me.attr(0, "\\None");
    me.opened("open \\None", 1, a);

    // An empty directory is in the listing.
    me.list("with empty inner", dir);
    let a = me.attr(inner, "below");
    let (status, h) = me.make_event(a);
    me.say("below", status);
    me.list("with inner holding", dir);
    me.list("inner", inner);
    me.shut(h);
    me.list("inner emptied", inner);

    // A link: there while a handle is.
    let a = me.attr(dir, "a.link");
    let (status, link) = me.make_link(a, "An.Event");
    me.say("link", status);
    let a = me.attr(dir, "a.link");
    let (status, h) = me.make_link(a, "other");
    me.say("link again", status);
    me.shut(h);
    let a = me.attr_flags(dir, Some("a.link"), 0xC0);
    let (status, h) = me.make_link(a, "other");
    me.say("link openif", status);
    me.shut(h);
    let a = me.attr(dir, "a.link");
    let (status, h2) = me.open_link(a);
    me.say("link second handle", status);
    me.shut(link);
    let a = me.attr(dir, "a.link");
    let (status, h) = me.open_link(a);
    me.say("link, first closed", status);
    me.shut(h);
    me.list("link, first closed", dir);
    me.shut(h2);
    let a = me.attr(dir, "a.link");
    let (status, h) = me.open_link(a);
    me.say("link, both closed", status);
    me.shut(h);
    me.list("link, both closed", dir);
    let a = me.attr(dir, "a.link");
    let (status, link) = me.make_link(a, "An.Event");
    me.say("link made anew", status);
    me.m.write_ptr(OUT, 0).unwrap();
    assert_ne!(me.call("KERNEL32.dll", "DuplicateHandle", &[u64::MAX, link, u64::MAX, OUT.into(), 0, 0, 2]), 0);
    let h2 = me.m.read_ptr(OUT).unwrap();
    me.shut(link);
    let a = me.attr(dir, "a.link");
    let (status, h) = me.open_link(a);
    me.say("link, a duplicate left", status);
    me.shut(h);
    me.shut(h2);
    let a = me.attr(dir, "a.link");
    let (status, h) = me.open_link(a);
    me.say("link, duplicate closed", status);
    me.shut(h);
    // A permanent one (OBJ_PERMANENT 0x10).
    let a = me.attr_flags(dir, Some("kept.link"), 0x50);
    let (status, h) = me.make_link(a, "An.Event");
    me.say("permanent link", status);
    me.shut(h);
    // An unnamed link.
    let a = me.attr_flags(0, None, 0x40);
    let (status, h) = me.make_link(a, "An.Event");
    me.say("link no name", status);
    me.shut(h);

    // A directory: there while a handle is, whatever is in it.
    let a = me.attr(dir, "gone");
    let (status, h) = me.make_dir(a);
    me.say("dir", status);
    me.shut(h);
    let a = me.attr(dir, "gone");
    me.opened("dir, closed", 1, a);
    me.list("dir, closed", dir);
    let a = me.attr(dir, "held");
    let (status, h) = me.make_dir(a);
    me.say("dir", status);
    let a = me.attr(dir, "held");
    let (status, h2) = me.open_dir(1, a);
    me.say("dir second handle", status);
    me.shut(h);
    let a = me.attr(dir, "held");
    me.opened("dir, first closed", 1, a);
    me.shut(h2);
    let a = me.attr(dir, "held");
    me.opened("dir, both closed", 1, a);
    let a = me.attr(dir, "kept");
    let (status, h) = me.make_dir(a);
    me.say("dir", status);
    let a = me.attr(h, "inside");
    let (status, h2) = me.make_event(a);
    me.say("dir event", status);
    me.shut(h);
    let a = me.attr(dir, "kept");
    me.opened("dir with an object, closed", 1, a);
    me.list("dir with an object, closed", dir);
    let a = me.attr(dir, "kept\\inside");
    let (status, again) = me.open_event(a);
    me.say("object by path, dir closed", status);
    me.shut(again);
    let a = me.attr(dir, "kept");
    let (status, h) = me.make_dir(a);
    me.say("dir made anew", status);
    let a = me.attr(dir, "kept\\inside");
    let (status, again) = me.open_event(a);
    me.say("object by path, dir anew", status);
    me.shut(again);
    me.list("dir anew", h);
    me.shut(h);
    me.shut(h2);
    // An object in a directory by its path, and after the object's
    // handle closed.
    let a = me.attr(0, &below("An.Event"));
    let (status, h) = me.open_event(a);
    me.say("object by path", status);
    me.shut(h);
    me.shut(event);
    let a = me.attr(0, &below("An.Event"));
    let (status, h) = me.open_event(a);
    me.say("object by path, closed", status);
    me.shut(h);

    // A child's link: there while it runs, gone when it ended.
    {
        let mut child = Process::new(ptr);
        let a = child.attr(0, &below("child.link"));
        let (status, _link) = child.make_link(a, "target");
        assert_eq!(status, 0);
        let a = me.attr(dir, "child.link");
        let (status, h) = me.open_link(a);
        me.say("child's link, running", status);
        me.list("child running", dir);
        crate::kernel::syscall::SystemCalls::ended(&child.ctx);
        let a = me.attr(dir, "child.link");
        let (status, h2) = me.open_link(a);
        me.say("child's link, ended, a handle here", status);
        me.shut(h2);
        me.shut(h);
        let a = me.attr(dir, "child.link");
        let (status, h) = me.open_link(a);
        me.say("child's link, ended", status);
        me.shut(h);
        me.list("child ended", dir);
    }
    me.shut(inner);
    me.list("at the end", dir);
    me.shut(dir);
    let a = me.attr(0, &base);
    me.opened("own directory, closed", 1, a);
    me.lines
}

fn replay(ptr: u32) {
    let skipped = |line: &&str| !line.starts_with('#') && !THE_PROBES.iter().chain(NOT_FOLLOWED).any(|label| line.starts_with(label));
    let windows: Vec<&str> = WINDOWS.lines().filter(skipped).collect();
    let otw = probe(ptr);
    let otw: Vec<&str> = otw.iter().map(String::as_str).filter(skipped).collect();
    let wrong: Vec<String> = windows.iter().zip(&otw).filter(|(windows, otw)| windows != otw).map(|(windows, otw)| format!("{otw} (Windows: {windows})")).collect();
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(otw.len(), windows.len());
}

#[test]
fn directories_and_links_in_a_32_bit_process_as_on_windows() {
    replay(4);
}

#[test]
fn directories_and_links_in_a_64_bit_process_as_on_windows() {
    replay(8);
}

#[test]
fn a_directorys_access() {
    assert_eq!(access("\\x", 0), None);
    assert_eq!(access("\\x", 0x0010_0000), None, "SYNCHRONIZE is none of its rights");
    assert_eq!(access("\\x", 0x8000_0000), Some(0x0002_0003));
    assert_eq!(access("\\x", 0x4000_0000), Some(0x0002_000C));
    assert_eq!(access("\\x", 0x0200_0000), Some(0x000F_000F));
    assert_eq!(access("\\basenamedobjects", 0x0200_0000), Some(0x0006_000F));
}

#[test]
fn what_is_at_a_path() {
    assert_eq!(at("\\Device"), At::Directory("\\Device".into()));
    assert_eq!(at("\\Device\\Null"), At::Other);
    assert_eq!(at("\\Device\\None"), At::Missing);
    assert_eq!(at("\\otw-ntnames-none\\below"), At::NoPath);
    assert_eq!(at(&format!("\\Sessions\\{}\\BaseNamedObjects", crate::win32::kobj::SESSION)), At::Directory(format!("\\Sessions\\{}\\BaseNamedObjects", crate::win32::kobj::SESSION)));
}
