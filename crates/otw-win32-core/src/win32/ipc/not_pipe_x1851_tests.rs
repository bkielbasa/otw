//! `pipe1518.c` round x1851 (#1851) replayed in a 32-bit and a 64-bit
//! process, line for line against what Windows printed
//! (`testdata/pipe1518-x1851-windows.txt`, the same on Server 2025 and
//! 2022, x64 and x86): PeekNamedPipe, GetNamedPipeInfo,
//! GetNamedPipeHandleState, SetNamedPipeHandleState, ConnectNamedPipe,
//! DisconnectNamedPipe and TransactNamedPipe, then CancelIo and
//! CancelIoEx, of handles that are no pipe: INVALID_HANDLE_VALUE, NULL, a
//! closed handle, a file opened to write and one to read, folders, an
//! event, the console's input and output, the thread's pseudo handle.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipe1518-x1851-windows.txt");

const NAME: u32 = 0x1_0000;
const OUT: [u32; 4] = [0x2100, 0x2104, 0x2108, 0x210c];
const MODE: u32 = 0x2200;
const OV: u32 = 0x2300;
const BUF: u32 = 0x3000;
const IN: u32 = 0x3100;
const UNSET: u32 = 0xcdcd_cdcd;
const INVALID: u32 = u32::MAX;
const THREAD: u32 = 0xFFFF_FFFE;

/// The lines OTW answers otherwise, and why: a folder CreateFile opened
/// for writing is opened for reading on the host (no host opens a
/// directory to write), so OTW cannot tell it from one opened to read.
const APART: &[&str] = &["nb-dirw-setstate", "nb-dirw-transact"];

struct Round {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
}

impl Round {
    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        let import = crate::win32::ImportName::ByName(name.into());
        let widen = |a: u32| if a >= THREAD { u64::from(a) | 0xFFFF_FFFF_0000_0000 } else { u64::from(a) };
        let args = if self.x64 { Args::new(args.iter().map(|&a| widen(a)).collect(), true) } else { Args::narrow(args) };
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        // (A 64-bit thread's last error is its TEB's.)
        let teb = self.m.current_tib();
        let _ = self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0xdead);
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        let value = outcome.wide.map_or(outcome.value, |w| w as u32);
        (value, self.ctx.shared.borrow().last_error)
    }

    fn res(&mut self, label: &str, (ret, gle): (u32, u32)) {
        let ok = ret != 0;
        write!(self.out, "{label} ret={} gle={}", u32::from(ok), if ok { 0 } else { gle }).unwrap();
    }

    fn outs(&mut self, names: &[&str]) {
        for (i, name) in names.iter().enumerate() {
            let v = self.m.read_u32(OUT[i]).unwrap();
            if v == UNSET {
                write!(self.out, " {name}=cd").unwrap();
            } else {
                write!(self.out, " {name}={v}").unwrap();
            }
        }
    }

    fn preset(&mut self) {
        for at in OUT {
            self.m.write_u32(at, UNSET).unwrap();
        }
        self.m.write_bytes(BUF, &[b'.'; 16]).unwrap();
    }

    fn buf(&mut self) -> &'static str {
        if self.m.read_bytes(BUF, 1).unwrap()[0] == b'.' { "untouched" } else { "written" }
    }

    fn calls(&mut self, kind: &str, h: u32, queries: bool) {
        self.preset();
        let r = self.call("PeekNamedPipe", &[h, BUF, 8, OUT[0], OUT[1], OUT[2]]);
        self.res(&format!("nb-{kind}-peek"), r);
        self.outs(&["read", "avail", "left"]);
        let b = self.buf();
        writeln!(self.out, " buf={b}").unwrap();

        self.preset();
        let r = self.call("PeekNamedPipe", &[h, 0, 0, 0, OUT[0], 0]);
        self.res(&format!("nb-{kind}-peekavail"), r);
        self.outs(&["avail"]);
        self.out.push('\n');

        if queries {
            self.preset();
            let r = self.call("GetNamedPipeInfo", &[h, OUT[0], OUT[1], OUT[2], OUT[3]]);
            self.res(&format!("nb-{kind}-info"), r);
            self.outs(&["flags", "out", "in", "max"]);
            self.out.push('\n');
            for (call, label) in [("GetNamedPipeHandleStateW", "statew"), ("GetNamedPipeHandleStateA", "statea")] {
                self.preset();
                let r = self.call(call, &[h, OUT[0], OUT[1], 0, 0, 0, 0]);
                self.res(&format!("nb-{kind}-{label}"), r);
                self.outs(&["state", "instances"]);
                self.out.push('\n');
            }
            self.m.write_u32(MODE, 0).unwrap();
            let r = self.call("SetNamedPipeHandleState", &[h, MODE, 0, 0]);
            self.res(&format!("nb-{kind}-setstate"), r);
            self.out.push('\n');
        }

        let r = self.call("ConnectNamedPipe", &[h, 0]);
        self.res(&format!("nb-{kind}-connect"), r);
        self.out.push('\n');
        let r = self.call("DisconnectNamedPipe", &[h]);
        self.res(&format!("nb-{kind}-disconnect"), r);
        self.out.push('\n');

        self.preset();
        self.m.write_bytes(IN, b"hi").unwrap();
        let r = self.call("TransactNamedPipe", &[h, IN, 2, BUF, 8, OUT[0], 0]);
        self.res(&format!("nb-{kind}-transact"), r);
        self.outs(&["n"]);
        let b = self.buf();
        writeln!(self.out, " buf={b}").unwrap();
    }

    fn cancels(&mut self, kind: &str, h: u32) {
        self.m.write_bytes(OV, &[0; 32]).unwrap();
        for (label, call, args) in [("cancelio", "CancelIo", vec![h]), ("cancelioex", "CancelIoEx", vec![h, 0]), ("cancelioex-ov", "CancelIoEx", vec![h, OV])] {
            let (ret, gle) = self.call(call, &args);
            writeln!(self.out, "nb3-{kind}-{label} ret={} gle={gle}", u32::from(ret != 0)).unwrap();
        }
    }

    fn open(&mut self, label: &str, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u32 {
        let mut bytes = path.as_bytes().to_vec();
        bytes.push(0);
        self.m.write_bytes(NAME, &bytes).unwrap();
        let h = self.call("CreateFileA", &[NAME, access, share, 0, disposition, flags, 0]).0;
        writeln!(self.out, "nb-open-{label} {}", if h == INVALID { "failed" } else { "ok" }).unwrap();
        h
    }
}

fn round(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "x1851w" } else { "x1851n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    // (A process with a console, as the probe's.)
    crate::win32::console::with(|s| {
        let id = s.create(if x64 { "x1851w" } else { "x1851n" });
        s.attach(pid, id);
    });
    let mut r = Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() };
    const READ: u32 = 0x8000_0000;
    const RW: u32 = 0xC000_0000;
    const BACKUP: u32 = 0x0200_0000;
    let file = r.open("file", "C:\\nb1851.txt", RW, 1, 2, 0x0400_0000);
    let filer = r.open("filer", "C:\\nb1851.txt", READ, 7, 3, 0);
    r.m.write_bytes(NAME, b"C:\\nb1851d\0").unwrap();
    r.call("CreateDirectoryA", &[NAME, 0]);
    let dir = r.open("dir", "C:\\nb1851d", READ, 3, 3, BACKUP);
    let dirw = r.open("dirw", "C:\\nb1851d", RW, 3, 3, BACKUP);
    let event = r.call("CreateEventA", &[0, 1, 0, 0]).0;
    let conin = r.open("conin", "CONIN$", RW, 3, 3, 0);
    let conout = r.open("conout", "CONOUT$", RW, 3, 3, 0);
    let closed = r.call("CreateEventA", &[0, 1, 0, 0]).0;
    r.call("CloseHandle", &[closed]);
    for (kind, h, queries) in [
        ("invalid", INVALID, false),
        ("null", 0, false),
        ("closed", closed, true),
        ("file", file, false),
        ("filer", filer, true),
        ("dir", dir, true),
        ("dirw", dirw, true),
        ("event", event, false),
        ("conin", conin, true),
        ("conout", conout, true),
        ("thread", THREAD, true),
    ] {
        r.calls(kind, h, queries);
    }
    for (kind, h) in [("invalid", INVALID), ("null", 0), ("closed", closed), ("file", file), ("filer", filer), ("dir", dir), ("event", event), ("conin", conin), ("thread", THREAD)] {
        r.cancels(kind, h);
    }
    r.out.push_str("nb-done\n");

    let windows: Vec<&str> = WINDOWS.lines().collect();
    let ours: Vec<&str> = r.out.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        let label = w.split(' ').next().unwrap_or("");
        if APART.contains(&label) {
            assert_ne!(o, w, "line {} ({}) is answered as Windows does now: take it off APART", i + 1, if x64 { "x64" } else { "x86" });
            continue;
        }
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn pipe_calls_of_handles_that_are_no_pipe_fail_as_windows_says_32() {
    round(false);
}

#[test]
fn pipe_calls_of_handles_that_are_no_pipe_fail_as_windows_says_64() {
    round(true);
}
