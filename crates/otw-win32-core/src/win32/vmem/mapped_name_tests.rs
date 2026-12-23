//! The names of what is mapped (#1410), replayed against what Windows
//! printed for `scripts/windows-oracle/view1409.c`'s `mapped1410` round
//! (`testdata/mapped1410-windows-x64.txt` and `-x86.txt`, the same on
//! Server 2022 and 2025): the probe's steps made here, each line OTW's
//! answer printed as the probe prints Windows'.
//!
//! Compared as the runner's paths are not OTW's: the program's drive
//! (the runner's D:, OTW's C:), a name's length (`w 77`) and a system
//! DLL's folder (`\Windows\System32\` there, what GetModuleFileName says
//! here) are said as their kind; a last part of a name up to case.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::GuestMemory as _;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::context::LoadedModule;
use crate::win32::gdi::dib_view_tests::Views as Memory;

const X64: &str = include_str!("../testdata/mapped1410-windows-x64.txt");
const X86: &str = include_str!("../testdata/mapped1410-windows-x86.txt");

const FILE: u32 = 0x500;
const CHILD_FILE: u32 = 0x504;
const BUFFER: u32 = 0x4000;
const OUT: u32 = 0x2100;
const NAME: u32 = 0x2200;
const NT: u32 = 0x8000;
const HEAP: u32 = 0x2800;
const STACK: u32 = 0x3000;
const IMAGE: u32 = 0x40_0000;
const IMAGE_SIZE: u32 = 0x2_5000;
const ENTRY: u32 = 0x1_2340;
const DATA: u32 = 0x2_1010;
const KERNEL32: u32 = 0x7000_0000;
const NTDLL: u32 = 0x7100_0000;
/// The probe's program, as each build is named.
fn program(wide: bool) -> &'static str {
    if wide { "C:\\view1409\\view1409-x64.exe" } else { "C:\\view1409\\view1409-x86.exe" }
}
const VIEWED: &str = "C:\\view1410\\view1410.bin";
const CHILD_VIEWED: &str = "C:\\view1410\\view1410c.bin";

struct Probe<'a> {
    ctx: &'a ApiContext,
    m: &'a mut Memory,
    wide: bool,
    line: String,
}

impl Probe<'_> {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        // (A 64-bit program's last error is its TEB's: set as the probe
        // sets it.)
        let reset = ImportName::ByName("SetLastError".into());
        let _ = SystemCalls::call(self.ctx, &mut *self.m, "kernel32.dll", &reset, &Args::from_wide(&[0], self.wide), 0);
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(self.ctx, &mut *self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
    }

    fn push(&mut self, text: &str) {
        self.line += text;
    }

    fn end(&mut self, out: &mut Vec<String>) {
        out.push(std::mem::take(&mut self.line));
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn head(&self) -> u32 {
        if self.wide { 16 } else { 8 }
    }

    fn ptr(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    fn put_ptr(&mut self, at: u32, value: u64) {
        let bytes = value.to_le_bytes();
        self.m.write_bytes(at, &bytes[..if self.wide { 8 } else { 4 }]).unwrap();
    }

    fn units(&mut self, at: u32, count: usize) -> Vec<u16> {
        self.m.read_bytes(at, 2 * count).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    }

    fn text(&mut self, at: u32, text: &str, wide: bool) {
        let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { [text.as_bytes(), &[0]].concat() };
        self.m.write_bytes(at, &bytes).unwrap();
    }

    /// The probe's `shape`: the device as the drive QueryDosDevice names
    /// it, then the rest against `win32`.
    fn shape(&mut self, name: &[u16], win32: Option<&str>) {
        let name = String::from_utf16_lossy(name);
        for letter in b'A'..=b'Z' {
            if crate::win32::crt::drive_letters() & 1 << (letter - b'A') == 0 {
                continue;
            }
            let asked: Vec<u16> = [letter, b':'].iter().map(|&b| u16::from(b)).collect();
            let Ok(device) = crate::win32::crt::dos_device(&asked) else { continue };
            let Some(rest) = name.strip_prefix(&device).filter(|rest| rest.is_empty() || rest.starts_with('\\')) else { continue };
            self.push(&format!(" <{}:>", letter as char));
            match win32 {
                Some(w) if w.as_bytes()[0].to_ascii_uppercase() == letter && &w[2..] == rest => self.push("=w32"),
                Some(w) if w.as_bytes()[0].to_ascii_uppercase() == letter && w[2..].eq_ignore_ascii_case(rest) => self.push("~w32"),
                Some(_) => self.push("other"),
                None => self.push(rest),
            }
            let tail = name.rsplit('\\').next().unwrap_or(&name).to_string();
            self.push(&format!(" tail {tail}"));
            return;
        }
        self.push(&format!(" no-drive {}", name.chars().take(8).collect::<String>()));
    }

    /// The probe's `names1410`: W, A and Nt for `at` in `process`.
    fn names(&mut self, label: &str, process: u64, at: u64, win32: Option<&str>) {
        self.m.write_bytes(BUFFER, &[0x2A, 0].repeat(600)).unwrap();
        let (n, error) = self.k32("K32GetMappedFileNameW", &[process, at, u64::from(BUFFER), 600]);
        self.push(&format!("; {label} w {n} err {error}"));
        let w = self.units(BUFFER, 600);
        if n != 0 {
            self.shape(&w[..n as usize], win32);
        }
        self.m.write_bytes(BUFFER + 0x1000, &[0x2A; 600]).unwrap();
        let (na, error) = self.k32("K32GetMappedFileNameA", &[process, at, u64::from(BUFFER + 0x1000), 600]);
        self.push(&format!(" a {na} err {error}"));
        if na != 0 && n != 0 {
            self.push(&format!(" same-length {}", u8::from(na == n)));
        }
        self.put_ptr(OUT, 0x5555);
        self.m.write_bytes(NT, &[0xCC; 0x1000]).unwrap();
        let status = self.call("ntdll.dll", "NtQueryVirtualMemory", &[process, at, 2, u64::from(NT), 0x1000, u64::from(OUT)]).0 as u32;
        self.push(&format!(" nt 0x{status:08X}"));
        let got = self.ptr(OUT);
        if status == 0 {
            let length = self.m.read_u32(NT).unwrap() as u16;
            let head = self.head();
            let text = self.units(NT + head, usize::from(length / 2));
            let same = n != 0 && u32::from(length) == 2 * n as u32 && text[..] == w[..n as usize];
            self.push(&format!(" same {}", u8::from(same)));
        } else if got == 0x5555 {
            self.push(" returned untouched");
        } else {
            self.push(&format!(" returned {got}"));
        }
    }

    /// The probe's `dosdevice` line.
    fn dos_devices(&mut self, out: &mut Vec<String>) {
        self.push("mapped1410 dosdevice:");
        for asked in ["C:", "c:", "C:\\", "C", "Q:"] {
            self.text(NAME, asked, true);
            self.m.write_bytes(BUFFER, &[0x2A, 0].repeat(300)).unwrap();
            let (n, error) = self.k32("QueryDosDeviceW", &[u64::from(NAME), u64::from(BUFFER), 300]);
            let w = self.units(BUFFER, 300);
            let length = w.iter().position(|&u| u == 0).unwrap_or(300);
            if n != 0 {
                self.push(&format!("; {asked} w len+{} err {error}", n as usize - length));
                let text = String::from_utf16_lossy(&w[..length]);
                let shaped = text.strip_prefix("\\Device\\HarddiskVolume").is_some_and(|digits| digits.bytes().next().is_some_and(|b| b.is_ascii_digit()));
                self.push(&format!(" {} second-nul {}", if shaped { "\\Device\\HarddiskVolume<N>" } else { "other" }, u8::from(w[length + 1] == 0)));
            } else {
                self.push(&format!("; {asked} w 0 err {error}"));
            }
            self.text(NAME, asked, false);
            self.m.write_bytes(BUFFER, &[0x2A; 300]).unwrap();
            let (n, error) = self.k32("QueryDosDeviceA", &[u64::from(NAME), u64::from(BUFFER), 300]);
            let a = self.m.read_bytes(BUFFER, 300).unwrap();
            let length = a.iter().position(|&b| b == 0).unwrap_or(300);
            if n != 0 {
                self.push(&format!(" a len+{} err {error}", n as usize - length));
            } else {
                self.push(&format!(" a 0 err {error}"));
            }
        }
        self.text(NAME, "C:", true);
        let full = self.k32("QueryDosDeviceW", &[u64::from(NAME), u64::from(BUFFER), 300]).0 as i64;
        for (index, size) in [0, 1, full - 2, full - 1, full].into_iter().enumerate() {
            self.m.write_bytes(BUFFER, &[0x2A, 0].repeat(300)).unwrap();
            let (n, error) = self.k32("QueryDosDeviceW", &[u64::from(NAME), u64::from(BUFFER), size as u64]);
            let written = self.units(BUFFER, 300).iter().position(|&u| u == 0x2A).unwrap_or(300) as i64;
            let (l, against) = if index < 2 { ("", 0) } else { ("full", full) };
            self.push(&format!("; C: size {l}{} w {n} err {error} written {l}{}", size - against, written - against));
        }
        self.end(out);
    }

    /// The probe's `sizes` line for `at`.
    fn sizes(&mut self, out: &mut Vec<String>, label: &str, at: u64) {
        let me = self.me();
        let length = self.k32("K32GetMappedFileNameW", &[me, at, u64::from(BUFFER), 600]).0 as i64;
        let whole = self.units(BUFFER, length as usize);
        self.push(&format!("sizes {label}: length L"));
        for (index, size) in [0, 1, 2, 3, length - 1, length, length + 1].into_iter().enumerate() {
            let (l, against) = if index < 4 { ("", 0) } else { ("L", length) };
            let relative = |n: i64| if n >= 4 { format!("L{:+}", n - length) } else { format!("{n:+}") };
            self.m.write_bytes(BUFFER, &[0x2A, 0].repeat(600)).unwrap();
            let (n, error) = self.k32("K32GetMappedFileNameW", &[me, at, u64::from(BUFFER), size as u64]);
            let w = self.units(BUFFER, 600);
            let written = w.iter().position(|&u| u == 0x2A).unwrap_or(600);
            let nul = w[..written].iter().position(|&u| u == 0).map_or("none".to_string(), |at| format!("{l}{:+}", at as i64 - against));
            self.push(&format!("; size {l}{:+} w {} err {error} written {l}{:+} nul {nul}", size - against, relative(n as i64), written as i64 - against));
            self.m.write_bytes(BUFFER, &[0x2A; 600]).unwrap();
            let (n, error) = self.k32("K32GetMappedFileNameA", &[me, at, u64::from(BUFFER), size as u64]);
            let a = self.m.read_bytes(BUFFER, 600).unwrap();
            let written = a.iter().position(|&b| b == 0x2A).unwrap_or(600);
            let nul = a[..written].iter().position(|&b| b == 0).map_or("none".to_string(), |at| format!("{l}{:+}", at as i64 - against));
            self.push(&format!(" a {} err {error} written {l}{:+} nul {nul}", relative(n as i64), written as i64 - against));
        }
        let head = i64::from(self.head());
        let needed = head + 2 * length + 2;
        for (index, size) in [head - 1, head, needed - 2, needed - 1, needed].into_iter().enumerate() {
            let (word, against) = if index < 2 { ("head", head) } else { ("needed", needed) };
            let (status, got, string) = self.nt(at, size);
            self.push(&format!("; nt {word}{} 0x{status:08X} returned ", sign(size - against, false)));
            self.push(&if got == 0x5555 { "untouched0".to_string() } else { format!("needed{}", sign(got as i64 - needed, false)) });
            if status == 0 || status == 0x8000_0005 {
                let (length_now, maximum, buffer) = string;
                let field = |v: u16| if v == 0xCCCC { -1 } else { i64::from(v) - 2 * length };
                self.push(&format!(" length {} max {} buffer-after-head {}", field(length_now), field(maximum), u8::from(buffer == NT as u64 + head as u64)));
            }
        }
        let shorts: Vec<(String, i64)> = [1, 2, 3, 4, 5, 8, 9].iter().map(|&k| (format!("head+{k}"), head + k)).chain([4, 3].iter().map(|&k| (format!("needed-{k}"), needed - k))).collect();
        for (index, (word, size)) in shorts.into_iter().enumerate() {
            let (status, _, (length_now, maximum, _)) = self.nt(at, size);
            self.push(&format!("; short {word} 0x{status:08X}"));
            if length_now == 0xCCCC {
                self.push(" untouched");
                continue;
            }
            let (same, zeros) = self.written(&whole, length_now);
            let (l, against) = if index < 7 { ("", 0) } else { ("2L", 2 * length) };
            self.push(&format!(
                " length {l}{:+} max {l}{:+} text-same {} zeros-after {zeros}",
                i64::from(length_now) - against,
                i64::from(maximum) - against,
                u8::from(same)
            ));
        }
        let slashes: Vec<usize> = whole.iter().enumerate().filter(|&(_, &u)| u == u16::from(b'\\')).map(|(at, _)| at).collect();
        let device = *slashes.get(2).unwrap_or(&whole.len()) as i64;
        for k in [-4i64, -2, -1, 0, 1, 2, 3, 4, 6, 8] {
            let (status, _, (length_now, maximum, _)) = self.nt(at, head + 2 * device + k);
            self.push(&format!("; device head+2D{k:+} 0x{status:08X}"));
            if length_now == 0xCCCC {
                self.push(" untouched");
                continue;
            }
            let (same, zeros) = self.written(&whole, length_now);
            self.push(&format!(
                " length 2D{:+} max 2D{:+} text-same {} zeros-after {zeros}",
                i64::from(length_now) - 2 * device,
                i64::from(maximum) - 2 * device,
                u8::from(same)
            ));
        }
        self.end(out);
    }

    /// NtQueryVirtualMemory's name of `at` into `size` bytes at NT: the
    /// status, the size returned, the UNICODE_STRING (length, maximum,
    /// buffer).
    fn nt(&mut self, at: u64, size: i64) -> (u32, u64, (u16, u16, u64)) {
        self.put_ptr(OUT, 0x5555);
        self.m.write_bytes(NT, &[0xCC; 0x1000]).unwrap();
        let me = self.me();
        let status = self.call("ntdll.dll", "NtQueryVirtualMemory", &[me, at, 2, u64::from(NT), size as u64, u64::from(OUT)]).0 as u32;
        let got = self.ptr(OUT);
        let word = self.m.read_u32(NT).unwrap();
        let half = self.head() / 2;
        let buffer = self.ptr(NT + half);
        (status, got, (word as u16, (word >> 16) as u16, buffer))
    }

    /// Whether the text written is the name's start, and how many zero
    /// bytes follow it.
    fn written(&mut self, whole: &[u16], length: u16) -> (bool, usize) {
        let head = self.head();
        let text = self.units(NT + head, usize::from(length / 2));
        let after = self.m.read_bytes(NT + head + u32::from(length), 16).unwrap();
        (text[..] == whole[..text.len()], after.iter().take_while(|&&b| b == 0).count())
    }
}

/// `value` with its sign; `+0` as `0` where the probe's `%ld` prints it
/// so (`full0`), unless `always`.
fn sign(value: i64, always: bool) -> String {
    if value == 0 && !always { "0".into() } else { format!("{value:+}") }
}

/// A process of `wide` bits: its program at IMAGE (`program`), kernel32
/// and ntdll loaded.
fn process(wide: bool, pid: u32) -> (ApiContext, Memory) {
    let mut ctx = ApiContext::default();
    ctx.image_base = IMAGE;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
        shared.program_path = program(wide).as_bytes().to_vec();
    }
    for (name, base) in [("view1409.exe", IMAGE), ("KERNEL32.dll", KERNEL32), ("ntdll.dll", NTDLL)] {
        let size = if base == IMAGE { IMAGE_SIZE } else { 0x10_0000 };
        ctx.modules.borrow_mut().push(LoadedModule { name: name.into(), image_base: base, size, ..LoadedModule::default() });
    }
    (ctx, Memory::new(if wide { 8 } else { 4 }))
}

/// A file of `size` bytes at `guest` (in the test's drive C:), open as
/// `handle` in `ctx`.
fn open(ctx: &ApiContext, drive: &::std::path::Path, guest: &str, handle: u32, size: usize) {
    let host = drive.join(guest[3..].replace('\\', "/"));
    ::std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    ::std::fs::write(&host, vec![0u8; size]).unwrap();
    let file = ::std::fs::OpenOptions::new().read(true).write(true).open(&host).unwrap();
    let mut shared = ctx.shared.borrow_mut();
    shared.files.insert(handle, file.into());
    shared.file_paths.insert(handle, guest.as_bytes().to_vec());
}

/// What the child (another process of the same program) has: a view of
/// its file, private memory, a view of the paging file.
struct Child {
    pid: u32,
    file_view: u64,
    private: u64,
    paging_view: u64,
}

/// The probe's lines, in its order, of OTW's answers.
fn lines(wide: bool) -> Vec<String> {
    use ::std::sync::atomic::{AtomicBool, Ordering};
    use ::std::sync::{mpsc, Arc};
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let (ctx, mut memory) = process(wide, pid);
    let drive = crate::win32::crt::TestDir::drive(&format!("mapped1410-{pid}-{wide}")).kept();
    open(&ctx, &drive, VIEWED, FILE, 0x30000);
    let mut out = Vec::new();
    let mut p = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
    let me = p.me();
    p.dos_devices(&mut out);

    p.push("mapped1410 image:");
    let base = u64::from(IMAGE);
    p.names("base", me, base, Some(program(wide)));
    p.names("code", me, base + u64::from(ENTRY), Some(program(wide)));
    p.names("data", me, base + u64::from(DATA), Some(program(wide)));
    p.names("last", me, base + u64::from(IMAGE_SIZE) - 1, Some(program(wide)));
    p.names("past", me, base + u64::from(IMAGE_SIZE), Some(program(wide)));
    p.names("kernel32", me, u64::from(KERNEL32), None);
    p.names("kernel32 code", me, u64::from(KERNEL32) + 0x1_5A20, None);
    p.names("ntdll", me, u64::from(NTDLL), None);
    p.push("; w32 kernel32 ");
    p.end(&mut out);

    let file = u64::from(FILE);
    let mapping = p.k32("CreateFileMappingA", &[file, 0, 4, 0, 0, 0]).0;
    let v = p.k32("MapViewOfFile", &[mapping, 4, 0, 0, 0]).0;
    let at_offset = p.k32("MapViewOfFile", &[mapping, 4, 0, 0x1_0000, 0x1_0000]).0;
    let paging = p.k32("CreateFileMappingA", &[me, 0, 4, 0, 0x1_0000, 0]).0;
    let pv = p.k32("MapViewOfFile", &[paging, 4, 0, 0, 0]).0;
    p.text(NAME, "Local\\view1410named", true);
    let named = p.k32("CreateFileMappingW", &[me, 0, 4, 0, 0x1_0000, u64::from(NAME)]).0;
    let nv = p.k32("MapViewOfFile", &[named, 4, 0, 0, 0]).0;
    let private = p.k32("VirtualAlloc", &[0, 0x1000, 0x3000, 4]).0;
    let reserved = p.k32("VirtualAlloc", &[0, 0x1_0000, 0x2000, 1]).0;
    let free_at = p.k32("VirtualAlloc", &[0, 0x1_0000, 0x2000, 1]).0;
    p.k32("VirtualFree", &[free_at, 0, 0x8000]);
    assert!(v != 0 && at_offset != 0 && pv != 0 && nv != 0 && private != 0 && reserved != 0, "the probe's memory");
    p.push("mapped1410 views:");
    p.names("file base", me, v, Some(VIEWED));
    p.names("file mid", me, v + 0x8010, Some(VIEWED));
    p.names("file last", me, v + 0x2_FFFF, Some(VIEWED));
    p.names("file offset", me, at_offset, Some(VIEWED));
    p.names("file offset mid", me, at_offset + 0x1234, Some(VIEWED));
    p.names("paging", me, pv, None);
    p.names("named paging", me, nv, None);
    p.names("private", me, private, None);
    p.names("reserved", me, reserved, None);
    p.names("heap", me, u64::from(HEAP), None);
    p.names("stack", me, u64::from(STACK), None);
    p.names("free", me, free_at, None);
    p.names("null", me, 0, None);
    let top = if wide { u64::MAX - 0xFFFF } else { u64::from(u32::MAX - 0xFFFF) };
    p.names("top", me, top, None);
    p.names("invalid handle", 0, v, Some(VIEWED));
    p.names("bad handle", 0x1234, v, Some(VIEWED));
    p.end(&mut out);
    p.sizes(&mut out, "file", v);
    p.sizes(&mut out, "image", base);

    // Another process of the program: a thread of its own, serving what
    // this one asks of it (as a running process does between its calls).
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let child_thread = {
        let stop = stop.clone();
        let drive = drive.clone();
        ::std::thread::spawn(move || {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(drive.clone()));
            let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
            let (ctx, mut memory) = process(wide, pid);
            open(&ctx, &drive, CHILD_VIEWED, CHILD_FILE, 0x2_0000);
            let mut c = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
            let me = c.me();
            let mapping = c.k32("CreateFileMappingA", &[u64::from(CHILD_FILE), 0, 2, 0, 0, 0]).0;
            let file_view = c.k32("MapViewOfFile", &[mapping, 4, 0, 0, 0]).0;
            let private = c.k32("VirtualAlloc", &[0, 0x1000, 0x3000, 4]).0;
            let paging = c.k32("CreateFileMappingA", &[me, 0, 4, 0, 0x1_0000, 0]).0;
            let paging_view = c.k32("MapViewOfFile", &[paging, 4, 0, 0, 0]).0;
            crate::win32::remote::open(pid);
            tx.send(Child { pid, file_view, private, paging_view }).unwrap();
            while !stop.load(Ordering::SeqCst) {
                crate::win32::remote::serve(&ctx, &mut memory);
                ::std::thread::sleep(::std::time::Duration::from_millis(1));
            }
            crate::win32::remote::close(pid);
        })
    };
    let child = rx.recv().unwrap();
    let handle = u64::from(crate::win32::sync::open_process(&ctx, child.pid));
    p.push(&format!("mapped1410 other: same-image-base {}", u8::from(true)));
    p.names("image", handle, base, Some(program(wide)));
    p.names("image code", handle, base + u64::from(ENTRY), Some(program(wide)));
    p.names("kernel32", handle, u64::from(KERNEL32), None);
    p.names("file", handle, child.file_view, Some(CHILD_VIEWED));
    p.names("file mid", handle, child.file_view + 0x8010, Some(CHILD_VIEWED));
    p.names("paging", handle, child.paging_view, None);
    p.names("private", handle, child.private, None);
    p.names("free", handle, free_at, None);
    for (label, rights) in [("limited", 0x1000), ("query", 0x400), ("vm-read", 0x10), ("query+vm-read", 0x410), ("synchronize", 0x10_0000)] {
        let h = p.k32("OpenProcess", &[rights, 0, u64::from(child.pid)]).0;
        assert_ne!(h, 0, "OpenProcess {label}");
        p.names(&format!("{label} image"), h, base, Some(program(wide)));
        p.names(&format!("{label} file"), h, child.file_view, Some(CHILD_VIEWED));
        p.k32("CloseHandle", &[h]);
    }
    stop.store(true, Ordering::SeqCst);
    child_thread.join().unwrap();
    p.names("exited image", handle, base, Some(program(wide)));
    p.push("; child exit 0");
    p.end(&mut out);
    out
}

/// A line as compared: the program's drive as C:, a name's length as
/// LEN, a system DLL's folder left out, a last part in lower case.
fn compared(line: &str) -> String {
    let mut words: Vec<String> = line.replace("<D:>", "<C:>").split(' ').map(str::to_string).collect();
    for index in 0..words.len() {
        let next_is_ok = words.get(index + 2).is_some_and(|w| w == "0" || w.starts_with("0;")) && words.get(index + 1).is_some_and(|w| w == "err");
        if index > 0 && (words[index - 1] == "w" || words[index - 1] == "a") && next_is_ok && words[index] != "0" && !words[index].starts_with("len") {
            words[index] = "LEN".into();
        }
        if words[index].starts_with("<C:>\\") {
            words[index] = "<C:>\\SYSTEM".into();
        }
        if index > 0 && words[index - 1] == "tail" {
            words[index] = words[index].to_ascii_lowercase();
        }
    }
    words.join(" ")
}

/// Each of OTW's lines against Windows', every difference told part by
/// part.
fn replay(wide: bool, windows: &str) {
    let ours = lines(wide);
    let windows: Vec<&str> = windows.lines().collect();
    assert_eq!(ours.len(), windows.len(), "the lines");
    let mut differ = Vec::new();
    for (o, w) in ours.iter().zip(&windows) {
        let (o, w) = (compared(o), compared(w));
        let (op, wp): (Vec<&str>, Vec<&str>) = (o.split("; ").collect(), w.split("; ").collect());
        for index in 0..op.len().max(wp.len()) {
            let (a, b) = (op.get(index).copied().unwrap_or("(none)"), wp.get(index).copied().unwrap_or("(none)"));
            if a != b {
                differ.push(format!("\n ours: {a}\n Windows: {b}"));
            }
        }
    }
    assert!(differ.is_empty(), "{} parts differ:{}", differ.len(), differ.concat());
}

#[test]
fn a_64_bit_programs_mapped_names_are_as_on_windows() {
    replay(true, X64);
}

#[test]
fn a_32_bit_programs_mapped_names_are_as_on_windows() {
    replay(false, X86);
}

/// The names start with the device QueryDosDevice gives their drive, so
/// a program translating a name back gets the drive's path.
#[test]
fn a_mapped_name_translates_back_through_query_dos_device() {
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let (ctx, mut memory) = process(true, pid);
    let name = here(&ctx, &mut memory, u64::from(IMAGE) + 0x10).unwrap();
    let device = crate::win32::crt::dos_device(&"C:".encode_utf16().collect::<Vec<_>>()).unwrap();
    assert_eq!(device, "\\Device\\HarddiskVolume1");
    assert_eq!(format!("C:{}", name.strip_prefix(&device).unwrap()), program(true));
    // kernel32 by the path GetModuleFileName gives it.
    let kernel32 = String::from_utf8(crate::win32::kernel32::module_path(&ctx, KERNEL32)).unwrap();
    assert_eq!(here(&ctx, &mut memory, u64::from(KERNEL32) + 0x1000).unwrap(), crate::win32::procs::api::device_path(&kernel32));
}

/// A 64-bit buffer too short for the name: nothing short of the device's
/// part and its NUL, the device alone STATUS_OBJECT_PATH_INVALID, more
/// as much as fits with a NUL; a 32-bit one untouched.
#[test]
fn a_short_buffer_gets_the_name_cut_from_the_device_on() {
    let text: Vec<u16> = "\\Device\\HarddiskVolume1\\a\\b.bin".encode_utf16().collect();
    assert_eq!(cut(&text, 2 * 23 + 1), None);
    assert_eq!(cut(&text, 2 * 23 + 2), Some((23, 23)));
    assert_eq!(cut(&text, 2 * 23 + 3), Some((23, 23)));
    assert_eq!(cut(&text, 2 * 23 + 4), Some((24, 23)));
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let name = String::from_utf16_lossy(&text);
    assert_eq!(information(&mut memory, Ok(name.clone()), 0x1000, 16 + 2 * 23 + 2, 0), STATUS_OBJECT_PATH_INVALID);
    assert_eq!(memory.read_u32(0x1000), Some(46 | 48 << 16));
    assert_eq!(information(&mut memory, Ok(name.clone()), 0x1000, 16 + 2 * 25, 0), STATUS_BUFFER_OVERFLOW);
    assert_eq!(memory.read_u32(0x1000), Some(48 | 50 << 16));
    let mut narrow = crate::win32::nt6::testing::Sparse::new(4);
    let _ = narrow.write_u32(0x1000, 0xCCCC_CCCC);
    assert_eq!(information(&mut narrow, Ok(name), 0x1000, 8 + 2 * 25, 0), STATUS_BUFFER_OVERFLOW);
    assert_eq!(narrow.read_u32(0x1000), Some(0xCCCC_CCCC));
}
