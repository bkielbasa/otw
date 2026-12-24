//! `api1852.c`'s PathIsRoot and file code page lines (#1852) replayed in
//! a 32-bit and a 64-bit process against what Windows printed
//! (`testdata/api1852-windows.txt`, Server 2025; x86 the same):
//! PathIsRootA and PathIsRootW of each case, and SetFileApisToOEM,
//! SetFileApisToANSI and AreFileApisANSI with the A file functions:
//! the paths they are given read in the OEM code page, the ones they
//! give back still in the ANSI one. (Server 2022 read them in the ANSI
//! code page all the same; OTW is the newer Windows.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/api1852-windows.txt");

// (Above the heap OTW's W calls take their A copies from.)
const TEXT: u32 = 0x8_2000;
const WIDE: u32 = 0x8_2400;
const FIND: u32 = 0x8_3000;
const BACK: u32 = 0x8_3400;
const INVALID: u32 = u32::MAX;

struct Round {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
}

impl Round {
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    fn k(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("KERNEL32.dll", name, args)
    }

    /// Code-page bytes at TEXT.
    fn bytes(&mut self, bytes: &[u8]) -> u32 {
        self.m.write_bytes(TEXT, &[bytes, &[0]].concat()).unwrap();
        TEXT
    }

    fn wide(&mut self, text: &str) -> u32 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(WIDE, &units).unwrap();
        WIDE
    }

    fn ansi(&mut self) -> u32 {
        self.k("AreFileApisANSI", &[])
    }

    /// FindFirstFileW's cFileName as UTF-16 units.
    fn found_wide(&mut self, pattern: &str) -> Vec<u16> {
        let p = self.wide(pattern);
        let h = self.k("FindFirstFileW", &[p, FIND]);
        assert_ne!(h, INVALID, "{pattern} (error {}) after:\n{}", self.ctx.shared.borrow().last_error, self.out);
        self.k("FindClose", &[h]);
        let bytes = self.m.read_bytes(FIND + 44, 520).unwrap();
        bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect()
    }

    /// FindFirstFileA's cFileName.
    fn found(&mut self, pattern: &[u8]) -> Vec<u8> {
        let p = self.bytes(pattern);
        let h = self.k("FindFirstFileA", &[p, FIND]);
        assert_ne!(h, INVALID);
        self.k("FindClose", &[h]);
        crate::win32::read_cstr(&mut self.m, FIND + 44)
    }

    fn units(&mut self, label: &str, units: &[u16]) {
        write!(self.out, "{label} units=").unwrap();
        units.iter().for_each(|u| write!(self.out, "{u:04x} ").unwrap());
        self.out.push('\n');
    }

    fn hex(&mut self, label: &str, bytes: &[u8]) {
        write!(self.out, "{label} bytes=").unwrap();
        bytes.iter().for_each(|b| write!(self.out, "{b:02x} ").unwrap());
        self.out.push('\n');
    }

    fn attributes_ok(&mut self, path: &[u8]) -> u32 {
        let p = self.bytes(path);
        u32::from(self.k("GetFileAttributesA", &[p]) != INVALID)
    }
}

fn new_round(x64: bool, drive: &str) -> (crate::win32::crt::TestDir, Round) {
    let dir = crate::win32::crt::TestDir::drive(drive);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    (dir, Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() })
}

fn windows(prefixes: &[&str]) -> Vec<&'static str> {
    WINDOWS.lines().filter(|l| prefixes.iter().any(|p| l.starts_with(p))).collect()
}

fn same(ours: &str, windows: &[&str], x64: bool) {
    let ours: Vec<&str> = ours.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len());
}

fn roots(x64: bool) {
    let (_dir, mut r) = new_round(x64, if x64 { "root1852w" } else { "root1852n" });
    let cases = windows(&["root ["]);
    for line in &cases {
        let case = &line["root [".len()..line.rfind("] a=").unwrap()];
        let a = r.bytes(case.as_bytes());
        let a = r.call("SHLWAPI.dll", "PathIsRootA", &[a]);
        let w = r.wide(case);
        let w = r.call("SHLWAPI.dll", "PathIsRootW", &[w]);
        writeln!(r.out, "root [{case}] a={} w={}", u32::from(a != 0), u32::from(w != 0)).unwrap();
    }
    let (a, w) = (r.call("SHLWAPI.dll", "PathIsRootA", &[0]), r.call("SHLWAPI.dll", "PathIsRootW", &[0]));
    writeln!(r.out, "root null a={a} w={w}").unwrap();
    same(&r.out, &windows(&["root "]), x64);
}

#[test]
fn path_is_root_is_as_windows_says_32() {
    roots(false);
}

#[test]
fn path_is_root_is_as_windows_says_64() {
    roots(true);
}

fn file_apis(x64: bool) {
    let (_dir, mut r) = new_round(x64, if x64 { "oem1852w" } else { "oem1852n" });
    let dir = b"C:\\oem1852".to_vec();
    let acp = r.k("GetACP", &[]);
    let oemcp = r.k("GetOEMCP", &[]);
    let ansi = r.ansi();
    writeln!(r.out, "oem-start ansi={ansi} acp={acp} oemcp={oemcp}").unwrap();
    let p = r.bytes(&dir);
    r.k("CreateDirectoryA", &[p, 0]);
    r.k("SetFileApisToOEM", &[]);
    let ansi = r.ansi();
    writeln!(r.out, "oem-set ansi={ansi}").unwrap();
    // (The process's: another thread's answer is the same.)
    let ansi = r.ansi();
    writeln!(r.out, "oem-other-thread ansi={ansi}").unwrap();
    let a81 = [&dir[..], b"\\a\x81.txt"].concat();
    let p = r.bytes(&a81);
    let h = r.k("CreateFileA", &[p, 0x4000_0000, 0, 0, 2, 0, 0]);
    writeln!(r.out, "oem-createfilea {}", if h == INVALID { "failed" } else { "ok" }).unwrap();
    r.k("CloseHandle", &[h]);
    let name = r.found_wide("C:\\oem1852\\a*.txt");
    r.units("oem-created-name", &name);
    let ok = r.attributes_ok(&a81);
    writeln!(r.out, "oem-getfileattributesa ok={ok}").unwrap();
    let p = r.bytes(&a81);
    let deleted = r.k("DeleteFileA", &[p]);
    writeln!(r.out, "oem-deletefilea ret={deleted}").unwrap();
    let w = r.wide("C:\\oem1852\\b\u{e9}.txt");
    let h = r.k("CreateFileW", &[w, 0x4000_0000, 0, 0, 2, 0, 0]);
    r.k("CloseHandle", &[h]);
    let name = r.found(&[&dir[..], b"\\b*.txt"].concat());
    r.hex("oem-findfirsta-name", &name);
    let b82 = [&dir[..], b"\\b\x82.txt"].concat();
    let p = r.bytes(&b82);
    let n = r.k("GetFullPathNameA", &[p, 260, BACK, 0]);
    let back = crate::win32::read_cstr(&mut r.m, BACK);
    // (The count is the runner's temporary folder's: the line is replayed
    // with OTW's.)
    writeln!(r.out, "oem-getfullpathnamea n={n} same={}", u32::from(back == b82)).unwrap();
    let ok = r.attributes_ok(&b82);
    writeln!(r.out, "oem-open-by-oem-byte ok={ok}").unwrap();
    let (name, value) = (r.wide("X1852"), WIDE + 0x40);
    let units: Vec<u8> = "\u{e9}".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    r.m.write_bytes(value, &units).unwrap();
    r.k("SetEnvironmentVariableW", &[name, value]);
    let p = r.bytes(b"X1852");
    r.k("GetEnvironmentVariableA", &[p, BACK, 260]);
    let got = crate::win32::read_cstr(&mut r.m, BACK);
    r.hex("oem-getenvironmentvariablea", &got);
    let w = r.wide("C:\\oem1852\\d\u{e9}");
    r.k("CreateDirectoryW", &[w, 0]);
    let w = r.wide("C:\\oem1852\\d\u{e9}");
    r.k("SetCurrentDirectoryW", &[w]);
    let n = r.k("GetCurrentDirectoryA", &[260, BACK]);
    let got = crate::win32::read_cstr(&mut r.m, BACK);
    r.hex("oem-r2-getcurrentdirectorya-last", &got[n as usize - 2..]);
    let p = r.bytes(b"x");
    let n = r.k("GetFullPathNameA", &[p, 260, BACK, 0]);
    let got = crate::win32::read_cstr(&mut r.m, BACK);
    r.hex("oem-r2-getfullpathnamea-relative-last", &got[n as usize - 4..]);
    let p = r.bytes(&[&dir[..], b"\\d\x82"].concat());
    let set = r.k("SetCurrentDirectoryA", &[p]);
    writeln!(r.out, "oem-r2-setcurrentdirectorya-oem ret={set}").unwrap();
    let p = r.bytes(&[&dir[..], b"\\d\xe9"].concat());
    let set = r.k("SetCurrentDirectoryA", &[p]);
    writeln!(r.out, "oem-r2-setcurrentdirectorya-ansi ret={set}").unwrap();
    let p = r.bytes(&dir);
    r.k("SetCurrentDirectoryA", &[p]);
    r.k("SetFileApisToANSI", &[]);
    let ansi = r.ansi();
    writeln!(r.out, "ansi-set ansi={ansi}").unwrap();
    let ok = r.attributes_ok(&b82);
    writeln!(r.out, "ansi-open-by-oem-byte ok={ok}").unwrap();
    let name = r.found(&[&dir[..], b"\\b*.txt"].concat());
    r.hex("ansi-findfirsta-name", &name);

    // SetFileApisToOEM first thing in a new process.
    let (_first, mut f) = new_round(x64, if x64 { "first1852w" } else { "first1852n" });
    f.k("SetFileApisToOEM", &[]);
    let p = f.bytes(b"C:\\f\x81.txt");
    let h = f.k("CreateFileA", &[p, 0x4000_0000, 0, 0, 2, 0x0400_0000, 0]);
    writeln!(r.out, "first-createfilea {}", if h == INVALID { "failed" } else { "ok" }).unwrap();
    let name = f.found_wide("C:\\f*.txt");
    r.units("first-created-name", &name);
    f.k("CloseHandle", &[h]);

    let mut expected: Vec<String> = windows(&["oem-", "ansi-", "first-"]).into_iter().map(String::from).collect();
    let ours_n = r.out.lines().find(|l| l.starts_with("oem-getfullpathnamea")).and_then(|l| l.split(' ').nth(1)).unwrap().to_string();
    for line in &mut expected {
        if line.starts_with("oem-getfullpathnamea") {
            *line = line.replacen(line.split(' ').nth(1).unwrap(), &ours_n, 1);
        }
    }
    same(&r.out, &expected.iter().map(String::as_str).collect::<Vec<_>>(), x64);
}

#[test]
fn file_apis_in_the_oem_code_page_read_paths_so_and_give_them_in_ansi_32() {
    file_apis(false);
}

#[test]
fn file_apis_in_the_oem_code_page_read_paths_so_and_give_them_in_ansi_64() {
    file_apis(true);
}
