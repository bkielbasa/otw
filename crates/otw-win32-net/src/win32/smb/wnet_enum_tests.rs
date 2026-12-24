//! MPR's enumeration and user calls replayed against what Windows answered
//! (`testdata/mpr1903-*.txt`, `scripts/windows-oracle/mpr1903.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const X86: &str = include_str!("testdata/mpr1903-x86.txt");
const X64: &str = include_str!("testdata/mpr1903-x64.txt");

const HANDLE: u32 = 0x1000;
const COUNT: u32 = 0x1010;
const SIZE: u32 = 0x1020;
const START: u32 = 0x1100;
const TEXT: u32 = 0x1200;
const BUFFER: u32 = 0x10000;

struct Probe {
    ctx: ApiContext,
    memory: Sparse,
    output: &'static str,
    x64: bool,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        // The runner's user name is 11 characters long.
        ctx.shared.borrow_mut().token.user.name = "runneradmin".into();
        Probe { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), output: if x64 { X64 } else { X86 }, x64 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let args: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        super::super::wnet::call(&self.ctx, &mut self.memory, name, &args).unwrap_or_else(|| panic!("{name}")) as u32
    }

    /// Windows' line that starts with `prefix`.
    fn windows(&self, prefix: &str) -> &'static str {
        self.output.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("no line {prefix:?} (x64 {})", self.x64))
    }

    /// Windows' value of `key=` in the line that starts with `prefix`.
    fn value(&self, prefix: &str, key: &str) -> u32 {
        let line = self.windows(prefix);
        let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
        line[at..].split(' ').next().unwrap().parse().unwrap()
    }

    /// Windows' result in the line that starts with `prefix`.
    fn result(&self, prefix: &str) -> u32 {
        let line = self.windows(prefix);
        line.split("-> ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()
    }

    fn pointer(&mut self, at: u32) -> u32 {
        if self.x64 { self.memory.read_u64(at).unwrap() as u32 } else { self.memory.read_u32(at).unwrap() }
    }

    fn open(&mut self, w: bool, scope: u32, kind: u32, usage: u32, start: u32) -> (u32, u32) {
        let _ = self.memory.write_u32(HANDLE, 0);
        let _ = self.memory.write_u32(HANDLE + 4, 0);
        let r = self.call(if w { "WNetOpenEnumW" } else { "WNetOpenEnumA" }, &[scope, kind, usage, start, HANDLE]);
        let handle = self.pointer(HANDLE);
        (r, handle)
    }

    fn next(&mut self, w: bool, handle: u32, count: u32, size: u32) -> (u32, u32, u32) {
        let _ = self.memory.write_u32(COUNT, count);
        let _ = self.memory.write_u32(SIZE, size);
        let r = self.call(if w { "WNetEnumResourceW" } else { "WNetEnumResourceA" }, &[handle, COUNT, BUFFER, SIZE]);
        (r, self.memory.read_u32(COUNT).unwrap(), self.memory.read_u32(SIZE).unwrap())
    }

    /// Entry `i` of the buffer as the probe prints it.
    fn entry(&mut self, w: bool, i: u32, size: u32) -> String {
        let ptr = if self.x64 { 8 } else { 4 };
        let at = BUFFER + i * (16 + 4 * ptr);
        let fields: Vec<u32> = (0..4).map(|k| self.memory.read_u32(at + 4 * k).unwrap()).collect();
        let mut line = format!("scope={} type={} display={} usage={:#x}", fields[0], fields[1], fields[2], fields[3]);
        for (k, name) in ["local", "remote", "comment", "provider"].into_iter().enumerate() {
            let p = self.pointer(at + 16 + ptr * k as u32);
            if p == 0 {
                line += &format!(" {name}=NULL @NULL");
            } else {
                let text = crate::win32::nt6::read_text(&mut self.memory, p, w);
                line += &format!(" {name}={text:?} @{}", p - BUFFER - (0x10000 - size));
            }
        }
        line
    }
}

#[test]
fn enumerations_open_as_on_windows() {
    for x64 in [false, true] {
        let mut probe = Probe::new(x64);
        for (tag, scope, kind, usage) in [
            ("connected", 1, 0, 0),
            ("connected-disk", 1, 1, 0),
            ("connected-print", 1, 2, 0),
            ("connected-usage", 1, 0, 1),
            ("remembered", 3, 0, 0),
            ("globalnet", 2, 0, 0),
            ("globalnet-all", 2, 0, 0x13),
            ("context", 5, 0, 0),
            ("recent", 4, 0, 0),
            ("scope0", 0, 0, 0),
            ("scope9", 9, 0, 0),
            ("type9", 1, 9, 0),
            ("usage-bad", 2, 0, 0x100),
        ] {
            let prefix = format!("open-{tag}-w ");
            let (r, handle) = probe.open(true, scope, kind, usage, 0);
            assert_eq!(r, probe.result(&prefix), "{tag} x64 {x64}");
            let line = probe.windows(&prefix);
            assert_eq!(handle != 0, line.ends_with("handle=nonzero"), "{tag} x64 {x64}");
            if r == 0 {
                assert_eq!(probe.call("WNetCloseEnum", &[handle]), probe.result(&format!("close-{tag}-w ")));
            }
        }
        assert_eq!(probe.call("WNetOpenEnumW", &[1, 0, 0, 0, 0]), probe.result("open-nullhandle "));
    }
}

#[test]
fn enumerations_below_a_container_are_windows() {
    for x64 in [false, true] {
        let mut probe = Probe::new(x64);
        let ptr = if x64 { 8 } else { 4 };
        for (tag, remote, provider) in
            [("globalnet-localhost", Some("\\\\localhost"), None), ("globalnet-nosuch", Some("\\\\nosuchhost1903"), None), ("globalnet-provider", None, Some(super::PROVIDER))]
        {
            let _ = probe.memory.write_bytes(START, &[0; 48]);
            for (k, text) in [(1, remote), (3, provider)] {
                if let Some(text) = text {
                    let at = TEXT + 0x80 * k;
                    crate::win32::nt6::write_text(&mut probe.memory, at, text, true);
                    let _ = if x64 { probe.memory.write_u64(START + 16 + ptr * k, u64::from(at)) } else { probe.memory.write_u32(START + 16 + ptr * k, at) };
                }
            }
            let (r, handle) = probe.open(true, 2, 1, 0, START);
            assert_eq!(r, probe.result(&format!("open-{tag}-w ")), "{tag} x64 {x64}");
            if r == 0 {
                let (q, count, _) = probe.next(true, handle, u32::MAX, 0x10000);
                assert_eq!((q, count), (probe.result(&format!("enum-{tag}-w round=0 ")), 0));
            }
        }
    }
}

#[test]
fn the_lists_have_windows_entries() {
    for x64 in [false, true] {
        for w in [true, false] {
            let mut probe = Probe::new(x64);
            let form = if w { "w" } else { "a" };
            // Nothing connected or remembered.
            for (tag, scope) in [("connected", 1), ("remembered", 3)] {
                let (_, handle) = probe.open(w, scope, 0, 0, 0);
                let (q, count, size) = probe.next(w, handle, u32::MAX, 0x10000);
                let prefix = format!("enum-{tag}-{form} round=0 ");
                assert_eq!((q, count, size), (probe.result(&prefix), probe.value(&prefix, "count"), probe.value(&prefix, "size")));
                probe.call("WNetCloseEnum", &[handle]);
            }
            // The context's root, then no more.
            let (_, handle) = probe.open(w, 5, 0, 0, 0);
            let (q, count, size) = probe.next(w, handle, u32::MAX, 0x10000);
            let prefix = format!("enum-context-{form} round=0 ");
            assert_eq!((q, count, size), (probe.result(&prefix), probe.value(&prefix, "count"), probe.value(&prefix, "size")));
            let entry = probe.entry(w, 0, 0x10000);
            assert_eq!(probe.windows(&format!("enum-entry-{form}[0] scope=2 type=0 display=7")), format!("enum-entry-{form}[0] {entry}"));
            let (q, count, _) = probe.next(w, handle, u32::MAX, 0x10000);
            assert_eq!((q, count), (probe.result(&format!("enum-context-{form} round=1 ")), 0));
            probe.call("WNetCloseEnum", &[handle]);
            // The global network's Windows network provider, at the top
            // of the buffer (Windows lists other providers before it).
            let (_, handle) = probe.open(w, 2, 0, 0, 0);
            let (q, count, _) = probe.next(w, handle, u32::MAX, 0x10000);
            assert_eq!((q, count), (0, 1));
            let entry = probe.entry(w, 0, 0x10000);
            let windows = probe.windows(&format!("enum-entry-{form}[0] "));
            assert_eq!(entry, windows.split_once("] ").unwrap().1.replace("Plan 9 Network Provider", super::PROVIDER).replace("65488", "65484").replace("65440", "65432"));
            probe.call("WNetCloseEnum", &[handle]);
        }
    }
}

#[test]
fn small_buffers_counts_and_handles_are_windows() {
    for x64 in [false, true] {
        let mut probe = Probe::new(x64);
        let (_, handle) = probe.open(true, 5, 0, 0, 0);
        let (q, count, size) = probe.next(true, handle, u32::MAX, 8);
        let prefix = "enum-small size8 ";
        assert_eq!((q, count, size), (probe.result(prefix), probe.value(prefix, "count"), probe.value(prefix, "size")), "x64 {x64}");
        let (q, count, size) = probe.next(true, handle, 0, 64);
        let prefix = "enum-small count0 ";
        assert_eq!((q, count, size), (probe.result(prefix), probe.value(prefix, "count"), probe.value(prefix, "size")));
        assert_eq!(probe.call("WNetEnumResourceW", &[handle, COUNT, 0, SIZE]), probe.result("enum-small nullbuf "));
        assert_eq!(probe.call("WNetEnumResourceW", &[handle, 0, BUFFER, SIZE]), probe.result("enum-small nullcount "));
        assert_eq!(probe.call("WNetEnumResourceW", &[handle, COUNT, BUFFER, 0]), probe.result("enum-small nullsize "));
        let (q, count, _) = probe.next(true, handle, 1, 0x10000);
        assert_eq!((q, count), (probe.result("enum-small count1 "), 1));
        assert_eq!(probe.call("WNetCloseEnum", &[handle]), probe.result("close-once "));
        let (q, _, _) = probe.next(true, handle, u32::MAX, 0x10000);
        assert_eq!(q, probe.result("enum-closed "));
        assert_eq!(probe.call("WNetCloseEnum", &[0]), probe.result("close-null "));
        assert_eq!(probe.next(true, 0, u32::MAX, 64).0, probe.result("enum-null "));
        assert_eq!(probe.ctx.shared.borrow().last_error, probe.value("enum-null ", "le"));
    }
}

#[test]
fn wnet_get_user_is_windows() {
    for x64 in [false, true] {
        let mut probe = Probe::new(x64);
        for (label, name) in [("NULL", None), ("empty", Some("")), ("C:", Some("C:")), ("Z:", Some("Z:")), ("unc", Some("\\\\localhost\\nosuch")), ("nonsense", Some("nonsense"))] {
            let at = match name {
                Some(text) => {
                    crate::win32::nt6::write_text(&mut probe.memory, TEXT, text, true);
                    TEXT
                }
                None => 0,
            };
            for (case, room, buffer) in [("len256", 256, BUFFER), ("len1", 1, BUFFER), ("nullbuf", 0, 0)] {
                let _ = probe.memory.write_u32(SIZE, room);
                let r = probe.call("WNetGetUserW", &[at, buffer, SIZE]);
                let prefix = format!("user-w {label} {case} ");
                let length = probe.memory.read_u32(SIZE).unwrap();
                assert_eq!((r, length), (probe.result(&prefix), probe.value(&prefix, "length")), "{prefix} x64 {x64}");
                if r == 0 {
                    assert_eq!(crate::win32::nt6::read_text(&mut probe.memory, BUFFER, true), "runneradmin");
                }
            }
        }
        let _ = probe.memory.write_u32(SIZE, 2);
        let r = probe.call("WNetGetUserA", &[0, BUFFER, SIZE]);
        assert_eq!((r, probe.memory.read_u32(SIZE).unwrap()), (probe.result("user-a NULL len2 "), probe.value("user-a NULL len2 ", "length")));
        let _ = probe.memory.write_u32(SIZE, 256);
        assert_eq!(probe.call("WNetGetUserA", &[0, BUFFER, SIZE]), probe.result("user-a NULL len256 "));
        assert_eq!(crate::win32::nt6::read_text(&mut probe.memory, BUFFER, false), "runneradmin");
        assert_eq!(probe.call("WNetGetUserW", &[0, BUFFER, 0]), probe.result("user-w nulllength "));
        for kind in [0, 9, 2] {
            assert_eq!(probe.call("WNetDisconnectDialog", &[0, kind]), probe.result(&format!("dlg type={kind} ")));
        }
    }
}
