//! bcdboot.exe (#2741): the file in System32 with its version, none in
//! SysWOW64 (`bcdboot2741.c`, testdata/bcdboot2741-windows.txt), and what
//! running it does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::PeImage;
use crate::win32::crt::{self, TestDir};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{guest_string, Sparse};

const WINDOWS: &str = include_str!("testdata/bcdboot2741-windows.txt");
const OUT: u32 = 0x2C00;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// `dll`'s `name` with the string `text` (if not empty) first, then
    /// `rest`: its value and last error.
    fn call(&mut self, dll: &str, name: &str, text: &str, rest: &[u64]) -> (u64, u32) {
        let mut args = Vec::new();
        if !text.is_empty() {
            let at = 0x0001_0000u32;
            self.m.write_bytes(at, &guest_string(name, text)).unwrap();
            args.push(u64::from(at));
        }
        args.extend_from_slice(rest);
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(&args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        (u64::from(outcome.value), self.ctx.shared.borrow().last_error)
    }
}

fn drive(tag: &str) -> TestDir {
    let drive = TestDir::drive(tag);
    crt::prepare_drive();
    drive
}

/// GetFileVersionInfoSizeW's answer and last error.
fn version_size(p: &mut Process, path: &str) -> (u64, u32) {
    p.call("VERSION.dll", "GetFileVersionInfoSizeW", path, &[u64::from(OUT)])
}

#[test]
fn system32_has_it_with_a_version_and_syswow64_has_none() {
    assert!(WINDOWS.contains("syswow64 bcdboot.exe: absent, error 2"));
    assert!(WINDOWS.contains("os 0x40004, type 1"));
    let drive = drive("bcdboot2741-files");
    let host = crt::drive_file(&drive, "WINDOWS/SYSTEM/bcdboot.exe");
    let bytes = std::fs::read(&host).expect("the file");
    assert!(system_files::is_own(&bytes));
    assert!(!crt::drive_file(&drive, "WINDOWS/SysWOW64/bcdboot.exe").exists());
    let pe = PeImage::parse(bytes.clone()).expect("a PE");
    assert!(pe.is64);
    assert!(pe.export_directory.is_none(), "a program, no exports");
    assert_eq!(u16::from_le_bytes([bytes[0x96], bytes[0x97]]) & 0x2000, 0, "not a DLL");
    let version = crate::kernel::resources::find(&pe, 16, Some(1)).expect("its version");
    // VS_FIXEDFILEINFO: VOS_NT_WINDOWS32, VFT_APP, as Windows'.
    let fixed = version.windows(4).position(|w| w == 0xFEEF_04BDu32.to_le_bytes()).expect("fixed info");
    let word = |at: usize| u32::from_le_bytes(version[fixed + at..fixed + at + 4].try_into().unwrap());
    assert_eq!((word(32), word(36)), (0x0004_0004, 1));
    assert_eq!(crate::win32::version::file_version_of(&bytes), Some([10, 0, 19045, 0]));
    // A 64-bit program's GetFileVersionInfoSize, by both folder names.
    let mut p = Process::new(true);
    for path in ["C:\\WINDOWS\\SYSTEM\\bcdboot.exe", "C:\\Windows\\System32\\bcdboot.exe"] {
        let (size, error) = version_size(&mut p, path);
        assert_eq!((size > 0, error), (true, 0), "{path}");
    }
}

#[test]
fn a_32_bit_program_under_wow64_finds_none() {
    let _drive = drive("bcdboot2741-wow64");
    let mut p = Process::new(false);
    p.ctx.shared.borrow_mut().needs_nt = true;
    assert_eq!(version_size(&mut p, "C:\\Windows\\SysWOW64\\bcdboot.exe"), (0, 2));
}

#[test]
fn a_program_may_not_change_it() {
    let _drive = drive("bcdboot2741-protected");
    assert!(system_files::protected(b"C:\\WINDOWS\\SYSTEM\\bcdboot.exe"));
    assert!(!system_files::protected(b"C:\\Docs\\bcdboot.exe"));
}

#[test]
fn a_drives_own_bcdboot_stays() {
    let drive = TestDir::drive("bcdboot2741-kept");
    let folder = crt::drive_file(&drive, "WINDOWS/SYSTEM");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("bcdboot.exe"), b"MZ another").unwrap();
    crt::prepare_drive();
    assert_eq!(std::fs::read(folder.join("bcdboot.exe")).unwrap(), b"MZ another");
}

#[test]
fn run_it_says_so_on_standard_error_and_fails() {
    let drive = drive("bcdboot2741-run");
    assert_eq!(crate::win32::spawn::builtin_program("BCDBOOT.EXE").map(|b| b.starts_with(b"MZ")), Some(true));
    let mut p = Process::new(false);
    // Its standard output and error: a file each.
    for (which, name) in [(-11i32, "C:\\out.txt"), (-12, "C:\\err.txt")] {
        let (handle, error) = p.call("KERNEL32.dll", "CreateFileA", name, &[0x4000_0000, 3, 0, 2, 0, 0]);
        assert_eq!(error, 0, "{name}");
        assert_eq!(p.call("KERNEL32.dll", "SetStdHandle", "", &[u64::from(which as u32), handle]).0, 1);
    }
    let outcome = dispatch(&p.ctx, &mut p.m, BCDBOOT, &[]).expect("its entry");
    assert_eq!(outcome.exit_code, Some(EXIT_CODE));
    assert_ne!(EXIT_CODE, 0);
    assert_eq!(std::fs::read(drive.join("err.txt")).unwrap(), REFUSAL.as_bytes());
    assert_eq!(std::fs::read(drive.join("out.txt")).unwrap(), b"");
    assert_eq!(REFUSAL.lines().count(), 1);
}
