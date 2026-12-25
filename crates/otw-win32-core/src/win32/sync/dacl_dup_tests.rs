//! DuplicateHandle of a section made with an empty DACL, a NULL DACL or
//! the default security (#2045), replayed against what Windows printed
//! for `dacl2045.c` (`testdata/dacl2045-windows.txt`, the same on Server
//! 2025 and 2022, 64-bit and 32-bit).
//!
//! Chromium (VS Code's child processes) makes its shared memory with an
//! empty DACL and takes a read-only region only when DuplicateHandle of
//! it to FILE_MAP_WRITE fails; OTW gave the copy, and every child process
//! stopped at that CHECK. What a copy may have beyond its source's rights
//! is what the section's DACL grants (its owner READ_CONTROL and
//! WRITE_DAC whatever it says); within them, no check.
//!
//! Not replayed: OpenFileMapping of a named section with an empty DACL
//! asking for READ_CONTROL, WRITE_DAC or MAXIMUM_ALLOWED (Windows grants
//! its owner those): their lines are left out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::access::checked_on_duplicate;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, ApiContext, LaunchOptions};

const WINDOWS: &str = include_str!("../testdata/dacl2045-windows.txt");
const OUT: u32 = 0x2000;
const INFO: u32 = 0x2400;
const ACL: u32 = 0x3000;
const DESCRIPTOR: u32 = 0x3100;
const ATTRIBUTES: u32 = 0x3200;
const NAME: u32 = 0x3400;

const RIGHTS: &[(&str, u32, u32)] = &[
    ("write", 2, 0),
    ("read", 4, 0),
    ("read|write", 6, 0),
    ("query", 1, 0),
    ("read|query", 5, 0),
    ("execute", 8, 0),
    ("extend", 0x10, 0),
    ("read_control", 0x0002_0000, 0),
    ("write_dac", 0x0004_0000, 0),
    ("write_owner", 0x0008_0000, 0),
    ("delete", 0x0001_0000, 0),
    ("synchronize", 0x0010_0000, 0),
    ("all", 0x000F_001F, 0),
    ("generic read", 0x8000_0000, 0),
    ("generic write", 0x4000_0000, 0),
    ("generic all", 0x1000_0000, 0),
    ("maximum allowed", 0x0200_0000, 0),
    ("none", 0, 0),
    ("same access", 0, 2),
];

const SECURITIES: &[&str] = &["empty", "null", "default"];

struct Proc {
    ctx: ApiContext,
    m: Views,
    wide: bool,
}

impl Proc {
    fn new(ctx: ApiContext, wide: bool) -> Proc {
        ctx.shared.borrow_mut().x64 = wide;
        Proc { ctx, m: Views::new(if wide { 8 } else { 4 }), wide }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn kernel32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn dup(&mut self, to: u64, handle: u64, access: u32, options: u32) -> Result<u64, u32> {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let me = self.me();
        let (done, error) = self.kernel32("DuplicateHandle", &[me, handle, to, u64::from(OUT), u64::from(access), 0, u64::from(options)]);
        if done == 0 {
            return Err(error);
        }
        Ok(if self.wide { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) })
    }

    /// The probe's `show`: NtQueryObject's GrantedAccess, or the error.
    fn show(&mut self, prefix: &str, made: Result<u64, u32>) -> String {
        match made {
            Ok(handle) => {
                self.m.write_bytes(INFO, &[0; 56]).unwrap();
                self.call("ntdll.dll", "NtQueryObject", &[handle, 0, u64::from(INFO), 56, 0]);
                format!("{prefix}: ok 0x{:x}", self.m.read_u32(INFO + 4).unwrap())
            }
            Err(error) => format!("{prefix}: err {error}"),
        }
    }

    /// The probe's `dups`: a copy of `source` within this process with each
    /// right.
    fn dups(&mut self, out: &mut Vec<String>, prefix: &str, name: &str, source: u64) {
        let me = self.me();
        for &(right, mask, options) in RIGHTS {
            let copy = self.dup(me, source, mask, options);
            out.push(self.show(&format!("{prefix} dup {name} {right}"), copy));
            if let Ok(copy) = copy {
                self.kernel32("CloseHandle", &[copy]);
            }
        }
    }

    /// The probe's `attributes`: 0 for the default security.
    fn attributes(&mut self, security: usize) -> u64 {
        if security == 2 {
            return 0;
        }
        self.call("ADVAPI32.dll", "InitializeAcl", &[u64::from(ACL), 8, 2]);
        self.call("ADVAPI32.dll", "InitializeSecurityDescriptor", &[u64::from(DESCRIPTOR), 1]);
        let dacl = if security == 0 { u64::from(ACL) } else { 0 };
        self.call("ADVAPI32.dll", "SetSecurityDescriptorDacl", &[u64::from(DESCRIPTOR), 1, dacl, 0]);
        // SECURITY_ATTRIBUTES: nLength, lpSecurityDescriptor, bInheritHandle.
        let ptr = if self.wide { 8 } else { 4 };
        self.m.write_bytes(ATTRIBUTES, &[0; 24]).unwrap();
        self.m.write_u32(ATTRIBUTES, if self.wide { 24 } else { 12 }).unwrap();
        if self.wide {
            self.m.write_u64(ATTRIBUTES + ptr, u64::from(DESCRIPTOR)).unwrap();
        } else {
            self.m.write_u32(ATTRIBUTES + ptr, DESCRIPTOR).unwrap();
        }
        u64::from(ATTRIBUTES)
    }

    /// The probe's `make`: Chromium's "rw" and "ro" handles of a new
    /// section, and the lines of each handle made.
    fn make(&mut self, security: usize, name: Option<&str>, prefix: &str) -> (Vec<String>, u64, u64) {
        let attributes = self.attributes(security);
        let name = name.map_or(0, |name| {
            let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
            self.m.write_bytes(NAME, &wide).unwrap();
            u64::from(NAME)
        });
        let me = self.me();
        let (made, error) = self.kernel32("CreateFileMappingW", &[me, attributes, 4, 0, 0x1_0000, name]);
        let mut out = vec![self.show(&format!("{prefix} create"), if made != 0 { Ok(made) } else { Err(error) })];
        let rw = self.dup(me, made, 0x0002_0007, 0);
        out.push(self.show(&format!("{prefix} rw"), rw));
        self.kernel32("CloseHandle", &[made]);
        let ro = self.dup(me, rw.unwrap(), 5, 0);
        out.push(self.show(&format!("{prefix} ro"), ro));
        (out, rw.unwrap(), ro.unwrap())
    }
}

/// The lines Windows printed but OTW is not asked to match (see the top).
fn left_out(line: &str) -> bool {
    line.starts_with("empty named open read_control")
        || line.starts_with("empty named open write_dac")
        || line.starts_with("empty named open maximum allowed")
}

/// The probe's lines, of OTW's answers.
fn lines(wide: bool) -> Vec<String> {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let mut parent = Proc::new(ctx, wide);
    let mut out = Vec::new();
    for (security, &label) in SECURITIES.iter().enumerate() {
        for named in [false, true] {
            let name = format!("dacl2045_{security}_{pid}_{wide}");
            let prefix = format!("{label} {}", if named { "named" } else { "unnamed" });
            let (made, rw, ro) = parent.make(security, named.then_some(name.as_str()), &prefix);
            out.extend(made);
            parent.dups(&mut out, &prefix, "rw", rw);
            parent.dups(&mut out, &prefix, "ro", ro);
            if named {
                for &(right, mask, options) in RIGHTS {
                    if options != 0 {
                        continue;
                    }
                    let wide_name: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
                    parent.m.write_bytes(NAME, &wide_name).unwrap();
                    let (opened, error) = parent.kernel32("OpenFileMappingW", &[u64::from(mask), 0, u64::from(NAME)]);
                    out.push(parent.show(&format!("{prefix} open {right}"), if opened != 0 { Ok(opened) } else { Err(error) }));
                    if opened != 0 {
                        parent.kernel32("CloseHandle", &[opened]);
                    }
                }
            }
            parent.kernel32("CloseHandle", &[rw]);
            parent.kernel32("CloseHandle", &[ro]);
        }
    }
    for (security, &label) in SECURITIES.iter().enumerate() {
        for how in ["inherited", "put"] {
            let (_, rw, ro) = parent.make(security, None, "");
            let inherited = how == "inherited";
            if inherited {
                parent.kernel32("SetHandleInformation", &[ro, 1, 1]);
            }
            let options = LaunchOptions { inherit: inherited, handles: inherited.then(|| vec![ro as u32]), ..Default::default() };
            let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\DACL2045.EXE", b"DACL2045.EXE child", b"", options, true);
            let mut child = Proc::new(ApiContext { shared: started.state(), ..Default::default() }, wide);
            let child_pid = child.pid();
            let mut value = ro;
            if !inherited {
                let process = parent.kernel32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child_pid)]).0;
                let put = parent.dup(process, ro, 2, 0);
                out.push(match put {
                    Ok(_) => format!("put {label} write: ok 0"),
                    Err(error) => format!("put {label} write: err {error}"),
                });
                value = parent.dup(process, ro, 0, 2).unwrap();
                parent.kernel32("CloseHandle", &[process]);
            }
            let prefix = format!("child {label} {how}");
            out.push(child.show(&format!("{prefix} ro"), Ok(value)));
            child.dups(&mut out, &prefix, "ro", value);
            kobj::with(|k| k.close_all(child_pid));
            parent.kernel32("CloseHandle", &[rw]);
            parent.kernel32("CloseHandle", &[ro]);
        }
    }
    kobj::with(|k| {
        k.end(pid, 0);
        k.close_all(pid);
    });
    out
}

fn replay(wide: bool) {
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !left_out(line)).collect();
    let ours: Vec<String> = lines(wide).into_iter().filter(|line| !left_out(line)).collect();
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != *w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_sections_are_duplicated_as_their_dacl_grants_as_on_windows() {
    replay(true);
}

#[test]
fn a_32_bit_programs_sections_are_duplicated_as_their_dacl_grants_as_on_windows() {
    replay(false);
}

/// What DuplicateHandle checks against the DACL: nothing for
/// DUPLICATE_SAME_ACCESS or rights within the source's; else the whole
/// mask asked for (mapped), less its owner's READ_CONTROL and WRITE_DAC.
#[test]
fn a_section_copys_rights_beyond_its_source_are_checked_whole() {
    // Chromium's read-only handle (FILE_MAP_READ | SECTION_QUERY) asked
    // for FILE_MAP_WRITE: checked.
    assert_eq!(checked_on_duplicate(5, 2, 0), Some(2));
    // Within the source's: no check.
    assert_eq!(checked_on_duplicate(0x0002_0007, 0x8000_0000, 0), None);
    assert_eq!(checked_on_duplicate(5, 4, 0), None);
    assert_eq!(checked_on_duplicate(5, 0, 2), None);
    assert_eq!(checked_on_duplicate(5, 0x0200_0000, 0), None);
    // GENERIC_READ from the read-only one: all of 0x20005, less
    // READ_CONTROL, its owner's.
    assert_eq!(checked_on_duplicate(5, 0x8000_0000, 0), Some(5));
    // READ_CONTROL alone: nothing left to check.
    assert_eq!(checked_on_duplicate(5, 0x0002_0000, 0), Some(0));
}
