//! A handle's low two bits are the program's, and values OTW never handed
//! out are no handle (#1383), replayed against what Windows printed for
//! `tag1383.c` (`testdata/tag1383-windows.txt`, the same on Server 2025
//! and 2022, 64-bit and 32-bit): an event's value with 1, 2 or 3 or'ed in
//! is the event to SetEvent, ResetEvent, the waits, Get/SetHandleInformation,
//! DuplicateHandle, CloseHandle and NtClose; a file's to ReadFile,
//! WriteFile, GetFileType, GetFileSize and FlushFileBuffers; the values
//! -3 to -9 and -13 are no handle (not -4 with tag bits), and nor are
//! 0x1234, 0x1235, the module and the heap. (-1, -2 and the standard
//! values are `handle_none_tests`', `pseudo_wait_tests`' and
//! `std_close_tests`'.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::refuse_tests::{with_probe, Probe, OUT, SENTINEL};

const WINDOWS: &str = include_str!("../testdata/tag1383-windows.txt");
const BUF: u32 = 0x6A00;
const COUNT: u32 = 0x6B00;
const PATH: u32 = 0x6C00;

struct Lines<'p, 'a> {
    p: &'p mut Probe<'a>,
    out: Vec<String>,
}

impl Lines<'_, '_> {
    fn line(&mut self, kind: &str, call: &str, (value, error): (u64, u32), more: &str) {
        self.out.push(format!("{kind} {call}: ret 0x{:X} err {error}{more}", value as u32));
    }

    fn flags(&mut self) -> u32 {
        self.p.m.read_u32(OUT).unwrap()
    }

    fn handle_information(&mut self, handle: u64) -> (u64, u32) {
        self.p.m.write_u32(OUT, 0xAAAA).unwrap();
        self.p.k32("GetHandleInformation", &[handle, u64::from(OUT)])
    }

    fn duplicate(&mut self, handle: u64) -> ((u64, u32), Option<u64>) {
        let me = self.p.value(-1);
        self.p.m.write_bytes(OUT, &0u64.to_le_bytes()).unwrap();
        let r = self.p.k32("DuplicateHandle", &[me, handle, me, u64::from(OUT), 0, 0, 2]);
        (r, (r.0 != 0).then(|| self.p.out_handle()))
    }

    fn events(&mut self) {
        for t in 0..4u64 {
            let kind = format!("event+{t}");
            let e = self.p.event(false);
            let h = e | t;
            let r = self.p.k32("SetEvent", &[h]);
            let state = self.p.k32("WaitForSingleObject", &[e, 0]).0;
            self.line(&kind, "setevent", r, &format!(" state 0x{state:X}"));
            let r = self.p.k32("ResetEvent", &[h]);
            let state = self.p.k32("WaitForSingleObject", &[e, 0]).0;
            self.line(&kind, "resetevent", r, &format!(" state 0x{state:X}"));
            self.p.k32("SetEvent", &[e]);
            let r = self.p.k32("WaitForSingleObject", &[h, 0]);
            self.line(&kind, "wfso", r, "");
            let at = self.p.handles(&[h, e]);
            let r = self.p.k32("WaitForMultipleObjects", &[2, at, 0, 0]);
            self.line(&kind, "wfmo", r, "");
            let r = self.handle_information(h);
            let flags = self.flags();
            self.line(&kind, "gethandleinfo", r, &format!(" flags 0x{flags:X}"));
            let r = self.p.k32("SetHandleInformation", &[h, 1, 1]);
            self.handle_information(e);
            let flags = self.flags();
            self.line(&kind, "sethandleinfo", r, &format!(" flags 0x{flags:X}"));
            self.p.k32("SetHandleInformation", &[e, 1, 0]);
            let (r, dup) = self.duplicate(h);
            let what = match dup {
                Some(dup) if self.p.k32("WaitForSingleObject", &[dup, 0]).0 == 0 => "waits",
                Some(_) => "other",
                None => "none",
            };
            self.line(&kind, "duplicate", r, &format!(" dup {what} low 0x{:X}", dup.unwrap_or(0) & 3));
            if let Some(dup) = dup {
                self.p.k32("CloseHandle", &[dup]);
            }
            let r = self.p.k32("CloseHandle", &[h]);
            let (after, error) = self.p.k32("WaitForSingleObject", &[e, 0]);
            self.line(&kind, "closehandle", r, &format!(" after 0x{:X} err {error}", after as u32));
            let e = self.p.event(false);
            let (status, error) = self.p.call("ntdll.dll", "NtClose", &[e | t]);
            let after = self.p.k32("WaitForSingleObject", &[e, 0]).0;
            self.line(&kind, "ntclose", (status, error), &format!(" after 0x{:X}", after as u32));
        }
        let e = self.p.event(true);
        self.p.k32("CloseHandle", &[e]);
        for t in 1..4u64 {
            let r = self.p.k32("WaitForSingleObject", &[e | t, 0]);
            self.line(&format!("closed+{t}"), "wfso", r, "");
        }
    }

    fn files(&mut self) {
        self.p.m.write_bytes(PATH, b"C:\\Tag1383Dir\\tag.data\0").unwrap();
        for t in 0..4u64 {
            let kind = format!("file+{t}");
            let f = self.p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 0, 0, 2, 0, 0]).0;
            assert_ne!(f as u32, u32::MAX, "CreateFileA");
            let h = f | t;
            self.p.m.write_bytes(BUF, b"abcd").unwrap();
            self.p.m.write_u32(COUNT, 0).unwrap();
            let r = self.p.k32("WriteFile", &[h, u64::from(BUF), 4, u64::from(COUNT), 0]);
            let n = self.p.m.read_u32(COUNT).unwrap();
            self.line(&kind, "writefile", r, &format!(" n {n}"));
            self.p.k32("SetFilePointer", &[f, 0, 0, 0]);
            self.p.m.write_bytes(BUF + 0x10, &[0; 8]).unwrap();
            self.p.m.write_u32(COUNT, 0).unwrap();
            let r = self.p.k32("ReadFile", &[h, u64::from(BUF + 0x10), 4, u64::from(COUNT), 0]);
            let n = self.p.m.read_u32(COUNT).unwrap();
            let text: Vec<u8> = self.p.m.read_bytes(BUF + 0x10, 4).unwrap();
            let text: String = text.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
            self.line(&kind, "readfile", r, &format!(" n {n} text {text}"));
            let r = self.p.k32("GetFileType", &[h]);
            self.line(&kind, "getfiletype", r, "");
            let r = self.p.k32("GetFileSize", &[h, 0]);
            self.line(&kind, "getfilesize", r, "");
            let r = self.p.k32("FlushFileBuffers", &[h]);
            self.line(&kind, "flush", r, "");
            self.p.k32("CloseHandle", &[f]);
        }
    }

    fn pseudo(&mut self) {
        for v in (-9..=-3).rev().chain([-13]) {
            let kind = format!("v{v}");
            let h = self.p.value(v);
            let r = self.p.k32("WaitForSingleObject", &[h, 0]);
            self.line(&kind, "wfso", r, "");
            let r = self.handle_information(h);
            let flags = self.flags();
            self.line(&kind, "gethandleinfo", r, &format!(" flags 0x{flags:X}"));
            let r = self.p.k32("GetFileType", &[h]);
            self.line(&kind, "getfiletype", r, "");
            let r = self.p.k32("GetProcessId", &[h]);
            self.line(&kind, "getprocessid", r, "");
            let (id, error) = self.p.k32("GetThreadId", &[h]);
            self.line(&kind, "getthreadid", (u64::from(id != 0), error), "");
            let (r, dup) = self.duplicate(h);
            self.line(&kind, "duplicate", r, "");
            if let Some(dup) = dup {
                self.p.k32("CloseHandle", &[dup]);
            }
        }
    }

    fn never(&mut self) {
        for (kind, value) in [("v1234", 0x1234), ("v1235", 0x1235), ("vdeadbeec", 0xDEAD_BEEC)] {
            let r = self.p.k32("CloseHandle", &[value]);
            self.line(kind, "closehandle", r, "");
        }
        let module = self.p.module();
        let r = self.handle_information(module);
        self.line("hmodule", "gethandleinfo", r, "");
        let heap = self.p.k32("GetProcessHeap", &[]).0;
        let r = self.handle_information(heap);
        self.line("heap", "gethandleinfo", r, "");
    }
}

/// Windows' lines but those of -1, -2 and the standard values.
fn windows() -> Vec<String> {
    let skip = ["v-1 ", "v-2 ", "v-10 ", "v-11 ", "v-12 "];
    WINDOWS.lines().filter(|l| !l.starts_with('#') && !skip.iter().any(|s| l.starts_with(s))).map(str::to_string).collect()
}

fn replay(wide: bool) {
    let drive = crate::win32::crt::TestDir::drive("tag1383");
    std::fs::create_dir_all(drive.join("Tag1383Dir")).unwrap();
    let ours = with_probe(wide, |p| {
        let mut lines = Lines { p, out: Vec::new() };
        lines.events();
        lines.files();
        lines.pseudo();
        lines.never();
        lines.out
    });
    let windows = windows();
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{}", differ.concat());
    assert_eq!(ours.len(), windows.len(), "{ours:#?}");
}

#[test]
fn a_64_bit_programs_handles_ignore_their_tag_bits_as_on_windows() {
    replay(true);
}

#[test]
fn a_32_bit_programs_handles_ignore_their_tag_bits_as_on_windows() {
    replay(false);
}

/// A stand-in OTW numbers one by one may have its low bits set: it is
/// itself, not the handle below it (#1383).
#[test]
fn an_odd_stand_in_is_not_taken_for_the_handle_below_it() {
    with_probe(true, |p| {
        let event = p.event(false);
        let stand_in = {
            let mut shared = p.ctx.shared.borrow_mut();
            shared.next_handle = event as u32;
            shared.stand_in("socket")
        };
        assert_eq!(u64::from(stand_in), event | 1);
        assert_eq!(p.k32("WaitForSingleObject", &[event, 0]).0, 0x102, "the event is not set");
        assert_eq!(p.k32("WaitForSingleObject", &[u64::from(stand_in), 0]), (0, SENTINEL), "the stand-in counts as signalled");
        assert_eq!(p.k32("CloseHandle", &[u64::from(stand_in)]).0, 1);
        assert_eq!(p.k32("WaitForSingleObject", &[event, 0]).0, 0x102, "the event is still open");
        // Closed, the value is the event's with a tag bit.
        assert_eq!(p.k32("SetEvent", &[u64::from(stand_in)]).0, 1);
        assert_eq!(p.k32("WaitForSingleObject", &[event, 0]).0, 0, "the event is set");
    });
}
