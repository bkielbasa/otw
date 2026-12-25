//! `api1884.c` round `ms-*` (#1853) replayed in a 32-bit and a 64-bit
//! process, line for line against what Windows printed
//! (`testdata/api1884-windows.txt`, Server 2025 x64; x86 the same):
//! CreateMailslotW/A, opening a mailslot to write, GetMailslotInfo,
//! SetMailslotInfo, messages written and read (one too big, a buffer too
//! small, an empty one), the read timeouts, the calls a handle of the
//! wrong end or no mailslot fails. (`ms-open star`, `\\*\` broadcast, is
//! left out: Server 2025 and 2022 answer it differently.) Round `r2-ms`
//! and `r2-file` (a read-only handle, a file's) below it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::super::pipe_info::tests::{compare, windows_lines, Round};
use super::waited;
use crate::win32::GuestMemory;

const BUF: u32 = 0x3000;
const OUT: [u32; 4] = [0x2200, 0x2204, 0x2208, 0x220c];
const N: u32 = 0x2300;
const ENDS: u32 = 0x2400;
const INVALID: u32 = u32::MAX;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FOREVER: u32 = u32::MAX;

fn flag(ret: u32) -> u32 {
    u32::from(ret != 0 && ret != INVALID)
}

impl Round {
    fn ms_info(&mut self, label: &str, h: u32) {
        for at in OUT {
            self.m.write_u32(at, 0xcccc_cccc).unwrap();
        }
        let (r, e) = self.call("GetMailslotInfo", &[h, OUT[0], OUT[1], OUT[2], OUT[3]]);
        let v: Vec<u32> = OUT.iter().map(|&at| self.m.read_u32(at).unwrap()).collect();
        writeln!(
            self.out,
            "ms-info {label} ret={} gle={} max={:#x} next={:#x} count={:#x} timeout={:#x}",
            flag(r),
            if r != 0 { 0 } else { e },
            v[0],
            v[1],
            v[2],
            v[3]
        )
        .unwrap();
    }

    fn ms_read(&mut self, label: &str, h: u32, size: u32) {
        self.m.write_bytes(BUF, &[0; 256]).unwrap();
        self.m.write_u32(N, 0xcccc_cccc).unwrap();
        // (Whether it waited is whether it began a wait, not how long the
        // host took: kept off the CPU 40 ms under load, a read that
        // answered at once showed as one that waited, #2017.)
        let (before, t0) = (waited(), self.ctx.shared.borrow().ticks());
        let (r, e) = self.call("ReadFile", &[h, BUF, size, N, 0]);
        let waited = waited() != before;
        if waited {
            assert!(self.ctx.shared.borrow().ticks() - t0 >= 40, "{label}: it waited its timeout");
        }
        let n = self.m.read_u32(N).unwrap();
        let data = self.m.read_bytes(BUF, if n < 256 { n as usize } else { 0 }).unwrap();
        writeln!(
            self.out,
            "ms-read {label} ret={} gle={} n={n:#x} data={} waited={}",
            flag(r),
            if r != 0 { 0 } else { e },
            String::from_utf8_lossy(&data),
            if waited { "yes" } else { "no" }
        )
        .unwrap();
    }

    fn ms_write(&mut self, label: &str, h: u32, text: &str) {
        self.m.write_bytes(BUF, text.as_bytes()).unwrap();
        self.m.write_u32(N, 0xcccc_cccc).unwrap();
        let (r, e) = self.call("WriteFile", &[h, BUF, text.len() as u32, N, 0]);
        let n = self.m.read_u32(N).unwrap();
        writeln!(self.out, "ms-write {label} ret={} gle={} n={n:#x}", flag(r), if r != 0 { 0 } else { e }).unwrap();
    }

    fn ms_set(&mut self, label: &str, h: u32, timeout: u32) {
        let (r, e) = self.call("SetMailslotInfo", &[h, timeout]);
        writeln!(self.out, "ms-set {label} ret={} gle={}", flag(r), if r != 0 { 0 } else { e }).unwrap();
    }

    fn ms_make(&mut self, label: &str, name: Option<&str>, max: u32, timeout: u32) -> u32 {
        let at = name.map_or(0, |n| self.wide(n));
        let (h, e) = self.call("CreateMailslotW", &[at, max, timeout, 0]);
        writeln!(self.out, "ms-make {label} ok={} gle={e}", u32::from(h != INVALID)).unwrap();
        h
    }

    fn ms_open(&mut self, label: &str, name: &str, access: u32, share: u32) -> u32 {
        let at = self.wide(name);
        let (h, e) = self.call("CreateFileW", &[at, access, share, 0, 3, 0, 0]);
        writeln!(self.out, "ms-open {label} ok={} gle={}", u32::from(h != INVALID), if h != INVALID { 0 } else { e }).unwrap();
        h
    }
}

fn round(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "ms1853w" } else { "ms1853n" });
    let mut r = Round::new(x64);
    let slot = r.ms_make("w", Some("\\\\.\\mailslot\\otw1884"), 0, FOREVER);
    let kind = r.call("GetFileType", &[slot]).0;
    writeln!(r.out, "ms-type slot {kind}").unwrap();
    r.ms_info("fresh", slot);
    for (label, name) in [
        ("again", Some("\\\\.\\mailslot\\otw1884")),
        ("again-upper", Some("\\\\.\\MAILSLOT\\OTW1884")),
        ("no-prefix", Some("otw1884")),
        ("pipe-prefix", Some("\\\\.\\pipe\\otw1884ms")),
        ("bare-prefix", Some("\\\\.\\mailslot\\")),
        ("nested", Some("\\\\.\\mailslot\\otw1884\\sub")),
        ("null", None),
    ] {
        let h = r.ms_make(label, name, 0, 0);
        if h != INVALID {
            r.call("CloseHandle", &[h]);
        }
    }
    r.m.write_bytes(0x1_0000, b"\\\\.\\mailslot\\otw1884a\0").unwrap();
    let (a, e) = r.call("CreateMailslotA", &[0x1_0000, 16, 0, 0]);
    writeln!(r.out, "ms-make A ok={} gle={e}", u32::from(a != INVALID)).unwrap();
    r.ms_info("A", a);

    let writer = r.ms_open("writer", "\\\\.\\mailslot\\otw1884", GENERIC_WRITE, 1);
    let kind = r.call("GetFileType", &[writer]).0;
    writeln!(r.out, "ms-type writer {kind}").unwrap();
    // (The probe leaves these open.)
    let extra = [
        r.ms_open("writer-noshare", "\\\\.\\mailslot\\otw1884", GENERIC_WRITE, 0),
        r.ms_open("writer-upper", "\\\\.\\MAILSLOT\\OTW1884", GENERIC_WRITE, 1),
        r.ms_open("reader", "\\\\.\\mailslot\\otw1884", GENERIC_READ, 1),
        r.ms_open("missing", "\\\\.\\mailslot\\otw1884-none", GENERIC_WRITE, 1),
    ];
    r.ms_info("writer", writer);
    r.ms_write("hello", writer, "hello");
    r.ms_info("one", slot);
    r.ms_write("ab", writer, "ab");
    r.ms_write("empty", writer, "");
    r.ms_info("three", slot);
    r.ms_read("small", slot, 3);
    r.ms_info("after-small", slot);
    r.ms_read("first", slot, 100);
    r.ms_read("second", slot, 100);
    r.ms_info("one-left", slot);
    r.ms_read("third", slot, 100);
    r.ms_info("empty", slot);
    r.ms_set("zero", slot, 0);
    r.ms_info("timeout0", slot);
    r.ms_read("none-0", slot, 100);
    r.ms_set("fifty", slot, 50);
    r.ms_read("none-50", slot, 100);
    r.ms_set("writer", writer, 0);
    r.ms_read("writer", writer, 100);
    r.ms_write("to-slot", slot, "x");
    r.m.write_u32(N, 0xcccc_cccc).unwrap();
    let (ok, e) = r.call("PeekNamedPipe", &[slot, 0, 0, 0, N, 0]);
    writeln!(r.out, "ms-peek slot ret={} gle={}", flag(ok), if ok != 0 { 0 } else { e }).unwrap();
    r.ms_info("null-outs", slot);
    let (ok, e) = r.call("GetMailslotInfo", &[slot, 0, 0, 0, 0]);
    writeln!(r.out, "ms-info all-null ret={} gle={}", flag(ok), if ok != 0 { 0 } else { e }).unwrap();

    let tiny = r.ms_make("max4", Some("\\\\.\\mailslot\\otw1884-small"), 4, 0);
    let sw = r.ms_open("max4-writer", "\\\\.\\mailslot\\otw1884-small", GENERIC_WRITE, 1);
    r.ms_write("max4-4", sw, "abcd");
    r.ms_write("max4-5", sw, "abcde");
    r.ms_info("max4", tiny);
    r.call("CloseHandle", &[tiny]);
    r.ms_write("after-close", sw, "x");
    r.call("CloseHandle", &[sw]);
    r.ms_open("after-close", "\\\\.\\mailslot\\otw1884-small", GENERIC_WRITE, 1);

    let event = r.call("CreateEventW", &[0, 1, 0, 0]).0;
    r.ms_info("event", event);
    r.ms_set("event", event, 0);
    assert_eq!(r.call("CreatePipe", &[ENDS, ENDS + 8, 0, 0]).0, 1);
    let (read, write) = (r.ptr_at(ENDS), r.ptr_at(ENDS + 8));
    r.ms_info("pipe", read);
    r.ms_set("pipe", read, 0);
    r.ms_info("invalid", INVALID);
    r.ms_set("invalid", INVALID, 0);
    r.ms_info("nullh", 0);
    r.ms_set("nullh", 0, 0);
    for h in [event, read, write, a, writer, slot].into_iter().chain(extra.into_iter().filter(|&h| h != INVALID)) {
        r.call("CloseHandle", &[h]);
    }
    let windows: Vec<&str> = windows_lines(&["ms-"], &[]).into_iter().filter(|l| !l.starts_with("ms-open star")).collect();
    compare(&r.out, &windows, x64);
}

/// (The widths one after the other: the mailslots have Windows' names, in
/// the one kernel the tests share.)
#[test]
fn mailslots_are_made_written_and_read_as_on_windows() {
    round(false);
    round(true);
}

/// `r2-ms`, `r2-file`: a handle opened to read a mailslot is no writer
/// (WriteFile ERROR_ACCESS_DENIED) but tells the mailslot's information;
/// the pipe calls of a mailslot ERROR_INVALID_PARAMETER; of a file the
/// mailslot calls ERROR_INVALID_PARAMETER, the pipe ones
/// ERROR_INVALID_FUNCTION, GetPriorityClass ERROR_INVALID_HANDLE.
#[test]
fn a_read_handle_of_a_mailslot_and_a_files_handle_fail_as_in_round_r2() {
    for x64 in [false, true] {
        let _drive = crate::win32::crt::TestDir::drive(if x64 { "ms1853r2w" } else { "ms1853r2n" });
        let mut r = Round::new(x64);
        let name = if x64 { "\\\\.\\mailslot\\otw1884r2w" } else { "\\\\.\\mailslot\\otw1884r2n" };
        let at = r.wide(name);
        let slot = r.call("CreateMailslotW", &[at, 0, 0, 0]).0;
        assert_ne!(slot, INVALID);
        let reader = r.call("CreateFileW", &[at, GENERIC_READ, 3, 0, 3, 0, 0]).0;
        assert_ne!(reader, INVALID);
        r.m.write_bytes(BUF, b"abc").unwrap();
        assert_eq!(r.call("WriteFile", &[reader, BUF, 3, N, 0]), (0, 5));
        assert_eq!(r.call("GetMailslotInfo", &[reader, OUT[0], OUT[1], OUT[2], OUT[3]]).0, 1);
        let v: Vec<u32> = OUT.iter().map(|&at| r.m.read_u32(at).unwrap()).collect();
        assert_eq!(v, [0, u32::MAX, 0, 0]);
        assert_eq!(r.call("GetNamedPipeClientProcessId", &[slot, N]), (0, 87));
        r.call("CloseHandle", &[reader]);
        r.call("CloseHandle", &[slot]);

        let path = r.wide("C:\\api1884r2.tmp");
        let file = r.call("CreateFileW", &[path, 0xC000_0000, 0, 0, 2, 0x0400_0000, 0]).0;
        assert_ne!(file, INVALID);
        assert_eq!(r.call("GetNamedPipeClientProcessId", &[file, N]), (0, 1));
        assert_eq!(r.call("GetNamedPipeServerSessionId", &[file, N]), (0, 1));
        assert_eq!(r.call("GetMailslotInfo", &[file, OUT[0], OUT[1], OUT[2], OUT[3]]), (0, 87));
        assert_eq!(r.call("SetMailslotInfo", &[file, 0]), (0, 87));
        assert_eq!(r.call("GetPriorityClass", &[file]), (0, 6));
        r.call("CloseHandle", &[file]);
    }
}
