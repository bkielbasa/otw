//! HID.DLL's functions for handles that are no HID device's, replayed in a
//! 32-bit and a 64-bit process against what Windows printed
//! (testdata/hid2946-windows.txt, `hid2946.c`), and the empty list of HID
//! devices PPSSPP looks through (#2946).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::{end, End, HID_INTERFACE_CLASS};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/hid2946-windows.txt");
const NAME: u32 = 0x0001_0000;
const BUFFER: u32 = 0x0002_0000;
const OUT: u32 = 0x0003_0000;
const ZEROS: u32 = 0x0004_0000;
const NOISE: u32 = 0x0005_0000;
const SENTINEL: u32 = 0x1234;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        m.write_bytes(ZEROS, &[0; 64]).unwrap();
        m.write_bytes(NOISE, &[0x5A; 64]).unwrap();
        Self { ctx, m, x64 }
    }

    /// `dll!name`: what it gave and the last error it left.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = SENTINEL;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, SENTINEL).unwrap();
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("KERNEL32.dll", name, args).0
    }

    fn open(&mut self, path: &str, access: u64, disposition: u64, flags: u64) -> u64 {
        self.m.write_bytes(NAME, &guest_string("W", path)).unwrap();
        let handle = self.kernel("CreateFileW", &[u64::from(NAME), access, 3, 0, disposition, flags, 0]);
        assert_ne!(handle as u32, u32::MAX, "{path}");
        handle
    }

    fn handle(&mut self, what: &str) -> u64 {
        let minus = |n: u64| if self.x64 { n.wrapping_neg() } else { u64::from((n as u32).wrapping_neg()) };
        let (invalid, thread) = (minus(1), minus(2));
        let file = "C:\\hid2946\\file";
        match what {
            "null" => 0,
            "invalid" => invalid,
            "nonsense" => 0x1234_5678,
            "closed" => {
                let event = self.kernel("CreateEventW", &[0, 1, 0, 0]);
                self.kernel("CloseHandle", &[event]);
                event
            }
            "event" => self.kernel("CreateEventW", &[0, 1, 0, 0]),
            "mutex" => self.kernel("CreateMutexW", &[0, 0, 0]),
            "mapping" => self.kernel("CreateFileMappingW", &[invalid, 0, 4, 0, 4096, 0]),
            "thread" => thread,
            "file read write" => self.open(file, 0xC000_0000, 2, 0),
            "file read" => self.open(file, 0x8000_0000, 3, 0),
            "file write" => self.open(file, 0x4000_0000, 3, 0),
            "file no access" => self.open(file, 0, 3, 0),
            "file overlapped" => self.open(file, 0xC000_0000, 3, 0x4000_0000),
            "directory" => self.open("C:\\hid2946", 0x8000_0000, 3, 0x0200_0000),
            "nul" => self.open("NUL", 0xC000_0000, 3, 0),
            "pipe read" | "pipe write" => {
                assert_eq!(self.kernel("CreatePipe", &[u64::from(OUT), u64::from(OUT + 8), 0, 0]), 1);
                let at = if what == "pipe read" { OUT } else { OUT + 8 };
                u64::from(self.m.read_u32(at).unwrap())
            }
            other => panic!("no handle {other}"),
        }
    }

    /// A call of HID.DLL's that takes `handle`, as the probe prints it.
    fn ask(&mut self, handle: u64, what: &str) -> String {
        let data = u64::from(BUFFER);
        let (kind, rest) = what.split_once(' ').unwrap_or((what, ""));
        let null = rest == "null";
        self.m.write_bytes(BUFFER, &[0xCC; 16]).unwrap();
        self.m.write_u32(OUT, 0x77).unwrap();
        self.m.write_u32(OUT + 4, 0).unwrap();
        let (name, args) = match kind {
            "attributes" => ("HidD_GetAttributes", vec![handle, if null { 0 } else { data }]),
            "preparsed" => ("HidD_GetPreparsedData", vec![handle, if null { 0 } else { u64::from(OUT) }]),
            _ => {
                let (buffer, length) = match rest {
                    "8" => (data, 8),
                    "0" => (data, 0),
                    "null 0" => (0, 0),
                    _ => (0, 8),
                };
                ("HidD_SetOutputReport", vec![handle, buffer, length])
            }
        };
        let (value, error) = self.call("HID.DLL", name, &args);
        let mut line = format!("  {what}: r {value} error {error}");
        if !null && kind == "attributes" {
            assert_eq!(self.m.read_bytes(BUFFER, 16).unwrap(), [0xCC; 16]);
            line += " out unwritten";
        }
        if !null && kind == "preparsed" {
            assert_eq!(self.m.read_u32(OUT), Some(0x77));
            line += " out unwritten";
        }
        line
    }
}

fn replay(x64: bool) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "hid2946w" } else { "hid2946n" });
    std::fs::create_dir_all(drive.join("hid2946")).unwrap();
    std::fs::write(drive.join("hid2946/file"), b"abc").unwrap();
    let mut p = Process::new(x64);
    let mut handle = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let mut said = String::new();
        if let Some(what) = line.strip_prefix("handle ") {
            handle = p.handle(what);
            continue;
        } else if let Some(case) = line.strip_prefix("  ") {
            said = p.ask(handle, case.split_once(':').unwrap().0);
        } else if let Some(case) = line.strip_prefix("free ") {
            let what = case.split_once(':').unwrap().0;
            let at = match what {
                "null" => 0,
                "nowhere" => 0x77,
                "noise" => NOISE,
                _ => ZEROS,
            };
            if line.contains("raised") {
                assert_eq!(end(&p.ctx, &mut p.m, "HidD_FreePreparsedData", &[u64::from(at)]), Some(End::Faults(0, u64::from(at))), "{line}");
                continue;
            }
            let (value, error) = p.call("HID.DLL", "HidD_FreePreparsedData", &[u64::from(at)]);
            write!(said, "free {what}: r {value} error {error}").unwrap();
        } else if let Some(case) = line.strip_prefix("caps ") {
            let what = case.split_once(':').unwrap().0;
            let (data, null_out) = what.strip_suffix(" null out").map_or((what, false), |data| (data, true));
            let at = u64::from(match data {
                "null" => 0,
                "nowhere" => 0x77,
                "noise" => NOISE,
                _ => ZEROS,
            });
            if line.contains("raised") {
                assert_eq!(end(&p.ctx, &mut p.m, "HidP_GetCaps", &[at, u64::from(BUFFER)]), Some(End::Faults(0, at)), "{line}");
                continue;
            }
            p.m.write_bytes(BUFFER, &[0xCC; 72]).unwrap();
            let (status, error) = p.call("HID.DLL", "HidP_GetCaps", &[at, if null_out { 0 } else { u64::from(BUFFER) }]);
            write!(said, "caps {what}: status {status:08x} error {error}").unwrap();
            if !null_out {
                assert_eq!(p.m.read_bytes(BUFFER, 72).unwrap(), [0xCC; 72]);
                said += " out unwritten";
            }
        } else {
            continue;
        }
        assert_eq!(said, line, "x64 {x64}, handle {handle:#x}");
    }
}

#[test]
fn every_call_answers_a_32_bit_program_as_windows_does() {
    replay(false);
}

#[test]
fn every_call_answers_a_64_bit_program_as_windows_does() {
    replay(true);
}

#[test]
fn the_class_is_given_and_a_null_pointer_is_an_access_violation() {
    assert!(WINDOWS.contains("guid 4d1e55b2-f16f-11cf-88cb-001111000030 error 4660\nguid null: raised c0000005\n"));
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        let (_, error) = p.call("HID.DLL", "HidD_GetHidGuid", &[u64::from(BUFFER)]);
        assert_eq!(error, SENTINEL);
        assert_eq!(p.m.read_bytes(BUFFER, 16).unwrap(), [0xB2, 0x55, 0x1E, 0x4D, 0x6F, 0xF1, 0xCF, 0x11, 0x88, 0xCB, 0, 0x11, 0x11, 0, 0, 0x30]);
        assert_eq!(end(&p.ctx, &mut p.m, "HidD_GetHidGuid", &[0]), Some(End::Faults(1, 0)));
    }
}

#[test]
fn there_is_no_hid_device_to_open() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        p.m.write_bytes(NAME, &HID_INTERFACE_CLASS).unwrap();
        // DIGCF_PRESENT | DIGCF_DEVICEINTERFACE, as PPSSPP asks.
        let (set, error) = p.call("SETUPAPI.dll", "SetupDiGetClassDevsW", &[u64::from(NAME), 0, 0, 0x12]);
        assert_eq!((set as u32 != u32::MAX, error), (true, 0));
        p.m.write_u32(BUFFER, if x64 { 32 } else { 28 }).unwrap();
        let (found, error) = p.call("SETUPAPI.dll", "SetupDiEnumDeviceInterfaces", &[set, 0, u64::from(NAME), 0, u64::from(BUFFER)]);
        assert_eq!((found, error), (0, 259), "ERROR_NO_MORE_ITEMS");
        assert_eq!(p.call("SETUPAPI.dll", "SetupDiDestroyDeviceInfoList", &[set]).0, 1);
    }
}
