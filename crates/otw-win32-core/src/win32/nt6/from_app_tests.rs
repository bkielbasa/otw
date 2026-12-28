//! The functions for apps against what Windows printed for `kern2260 app`
//! (`testdata/kern2260-windows.txt`, #2260), in a 64-bit and a 32-bit
//! process with memory of their own.

use super::*;
use crate::win32::gdi::dib_view_tests::Views;

const WINDOWS: &str = include_str!("../testdata/kern2260-windows.txt");
const NONE: u64 = 0xFFFF_FFFF;
const OLD: u64 = 0x3000;
const NAME: u64 = 0x3100;
const PARAMETER: u64 = 0x3200;
const COMMIT: u64 = 0x3000;

struct Process {
    ctx: ApiContext,
    memory: Views,
    x64: bool,
}

impl Process {
    fn all() -> [Process; 2] {
        [true, false].map(|x64| {
            let ctx = ApiContext::default();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.x64 = x64;
                shared.needs_nt = !x64;
                shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
            }
            Process { ctx, memory: Views::new(if x64 { 8 } else { 4 }), x64 }
        })
    }

    /// `name` as the program calls it: a 32-bit one pushes a ULONG64 as
    /// two.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.ctx.set_thread_error(&mut self.memory, self.x64, 0xBEEF);
        let args = if self.x64 {
            Args::new(args.to_vec(), true)
        } else {
            let slots: Vec<u32> = args.iter().enumerate().flat_map(|(i, &a)| [a as u32, (a >> 32) as u32].into_iter().take(if joined(name).contains(&i) { 2 } else { 1 })).collect();
            assert_eq!(SystemCalls::arg_count(&self.ctx, "KERNELBASE.dll", &ImportName::ByName(name.into())), Some(slots.len()), "{name}");
            Args::narrow(&slots)
        };
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "KERNELBASE.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// The call's answer as the probe prints it, and what it gave.
    fn tried(&mut self, name: &str, args: &[u64]) -> (String, u64) {
        let value = self.call(name, args);
        (format!("{} error {}", u32::from(value != 0), self.ctx.shared.borrow().last_error), value)
    }

    fn name(&mut self, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(NAME as u32, &bytes).unwrap();
        NAME
    }
}

fn windows(case: &str) -> &'static str {
    let start = format!("app {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("{case}"))
}

fn cases(of: &str) -> Vec<(u64, &'static str)> {
    let start = format!("app {of} ");
    let split = |line: &'static str| line.strip_prefix(start.as_str())?.split_once(": ");
    WINDOWS.lines().filter_map(split).filter_map(|(value, answer)| Some((u64::from_str_radix(value, 16).ok()?, answer))).collect()
}

#[test]
fn each_protection_is_taken_or_refused_as_on_windows() {
    for mut p in Process::all() {
        for (protection, wanted) in cases("create") {
            let (one, _) = p.tried("CreateFileMappingFromApp", &[NONE, 0, protection, 0x2000, 0]);
            let (two, _) = p.tried("CreateFileMapping2", &[NONE, 0, 0xF_001F, protection & 0xFFF, 0x800_0000, 0x2000, 0, 0, 0]);
            let (alloc, _) = p.tried("VirtualAllocFromApp", &[0, 0x1000, COMMIT, protection]);
            let at = p.call("VirtualAllocFromApp", &[0, 0x1000, COMMIT, 4]);
            p.memory.write_u32(OLD as u32, 0xBEEF).unwrap();
            let (protect, done) = p.tried("VirtualProtectFromApp", &[at, 0x1000, protection, OLD]);
            let old = p.memory.read_u32(OLD as u32).unwrap();
            // (What a failed VirtualProtect leaves in the old protection
            // is the plain function's matter.)
            let (wanted, wanted_old) = wanted.rsplit_once(" old ").unwrap();
            let (create, rest) = wanted.split_once(" plain ").unwrap();
            assert_eq!(one, create, "{protection:x}");
            assert_eq!(format!("two {two} alloc {alloc} protect {protect}"), rest[rest.find("two").unwrap()..], "{protection:x} x64 {}", p.x64);
            if done != 0 {
                assert_eq!(format!("{old:X}"), wanted_old);
            }
        }
    }
}

#[test]
fn a_view_is_not_written_and_executed() {
    for mut p in Process::all() {
        let name = p.name("kern2260-map");
        let plain = p.call("CreateFileMappingFromApp", &[NONE, 0, 4, 0x2_0000, name]);
        let executable = p.call("CreateFileMappingFromApp", &[NONE, 0, 0x40, 0x2_0000, 0]);
        for (access, wanted) in cases("map") {
            let (one, _) = p.tried("MapViewOfFileFromApp", &[plain, access, 0x1_0000, 0x1000]);
            let (two, _) = p.tried("MapViewOfFileFromApp", &[executable, access, 0, 0]);
            let (open, _) = p.tried("OpenFileMappingFromApp", &[access, 0, name]);
            assert_eq!(format!("{one} executable {two} open {open}"), wanted, "{access:x} x64 {}", p.x64);
        }
        assert_eq!(p.tried("MapViewOfFileFromApp", &[plain, 4, 0x1000, 0x1000]).0, windows("map offset 1000"));
        assert_eq!(p.tried("MapViewOfFileFromApp", &[plain, 4, 0x1_0000_0000, 0x1000]).0, windows("map offset 4G"), "the offset's high half");
        assert_eq!(p.tried("MapViewOfFileFromApp", &[0, 4, 0, 0]).0, windows("map null"));
        assert_eq!(p.tried("CreateFileMappingFromApp", &[NONE, 0, 4, 0, 0]).0, windows("create size 0"));
        assert_eq!(p.tried("CreateFileMappingFromApp", &[NONE, 0, 4, 0x1000, name]).0, windows("create again"));
        assert_eq!(p.tried("OpenFileMappingFromApp", &[4, 0, 0]).0, windows("open noname"));
        let none = p.name("kern2260-none");
        assert_eq!(p.tried("OpenFileMappingFromApp", &[4, 0, none]).0, windows("open none"));
    }
}

#[test]
fn create_file_mapping_2_gives_the_access_asked_for() {
    for mut p in Process::all() {
        for (case, access) in [("noaccess", 0), ("readaccess", 4)] {
            let (made, section) = p.tried("CreateFileMapping2", &[NONE, 0, access, 4, 0, 0x1000, 0, 0, 0]);
            let (maps, _) = p.tried("MapViewOfFile", &[section, 2, 0, 0, 0]);
            assert_eq!(format!("{made} maps {maps}"), windows(&format!("two {case}")), "{case}");
        }
        for kind in [1u64, 0] {
            p.memory.write_u64(PARAMETER as u32, 1).unwrap();
            let last = if kind == 1 { [PARAMETER, 1] } else { [PARAMETER, 0] };
            let case = if kind == 1 { "two parameter 1" } else { "two parameter count 0" };
            assert_eq!(p.tried("CreateFileMapping2", &[NONE, 0, 0xF_001F, 4, 0, 0x1000, 0, last[0], last[1]]).0, windows(case));
        }
        assert_eq!(p.tried("CreateFileMapping2", &[NONE, 0, 0xF_001F, 4, 0, 0x1000, 0, 0, 1]).0, windows("two no parameter count 1"));
        assert_eq!(p.tried("CreateFileMapping2", &[NONE, 0, 0xF_001F, 4, 4, 0x1000, 0, 0, 0]).0, windows("two attributes 4"));
        // A NUMA node: not done, and not passed over.
        p.memory.write_u64(PARAMETER as u32, 2).unwrap();
        assert_eq!(p.tried("CreateFileMapping2", &[NONE, 0, 0xF_001F, 4, 0, 0x1000, 0, PARAMETER, 1]).0, "0 error 50");
    }
}

#[test]
fn only_what_kernel32_has_is_found_there() {
    for name in ["OpenFileMappingFromApp", "VirtualAllocFromApp", "VirtualProtectFromApp", "CreateFileMapping2"] {
        assert!(crate::win32::kernel32::exports("KERNELBASE.dll", name), "{name}");
        assert!(!crate::win32::kernel32::exports("KERNEL32.dll", name), "{name}");
    }
    for name in ["CreateFileMappingFromApp", "MapViewOfFileFromApp"] {
        assert!(crate::win32::kernel32::exports("KERNEL32.dll", name), "{name}");
    }
}
