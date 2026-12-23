//! File mapping handles keep their access (#1368), replayed against what
//! Windows printed for `map1368.c` (`testdata/map1368-windows.txt`, the
//! same on Server 2025 and 2022, 64-bit and 32-bit): each handle's granted
//! mask (NtQueryObject), what MapViewOfFile answers for each desired
//! access, CreateDIBSection, and NtMapViewOfSection for each protection.
//!
//! A view's protection is what VirtualQuery says of it, as the probe asks
//! (#1378). One thing is not replayed: a file's mapping has no name in OTW
//! (`xp`), so the probe's OpenFileMapping lines of the file's mappings are
//! left out (#1379).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::access::{file_map_open, may_map, on_create_mapping, on_duplicate, on_open, view_protect, Kind};
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::ApiContext;

const WINDOWS: &str = include_str!("../testdata/map1368-windows.txt");
const BMI: u32 = 0x1000;
const OUT: u32 = 0x2000;
const BASE: u32 = 0x2100;
const OFFSET: u32 = 0x2200;
const VIEW_SIZE: u32 = 0x2300;
const INFO: u32 = 0x2400;
const MBI: u32 = 0x2500;
const NAME: u32 = 0x3000;
const SIZE: u32 = 0x1_0000;
const FILE: u32 = 0x500;

const RIGHTS: &[(&str, u32)] = &[
    ("none", 0),
    ("read", 4),
    ("write", 2),
    ("query", 1),
    ("execute", 8),
    ("execute|read", 0x24),
    ("explicit execute", 0x20),
    ("read|write", 6),
    ("copy|read", 5),
    ("all", 0x000F_001F),
    ("generic read", 0x8000_0000),
    ("generic write", 0x4000_0000),
    ("generic execute", 0x2000_0000),
    ("generic all", 0x1000_0000),
    ("maximum allowed", 0x0200_0000),
];

const VIEWS: &[(&str, u32)] = &[
    ("read", 4),
    ("write", 2),
    ("read|write", 6),
    ("copy", 1),
    ("execute|read", 0x24),
    ("execute", 0x20),
    ("read|copy", 5),
    ("write|copy", 3),
    ("execute|copy", 0x21),
    ("execute|write", 0x22),
    ("execute|read|write", 0x26),
    ("all", 0x000F_001F),
    ("none", 0),
];

const PROTECTS: &[(&str, u32)] =
    &[("readwrite", 4), ("readonly", 2), ("writecopy", 8), ("execute_readwrite", 0x40), ("execute_read", 0x20), ("execute_writecopy", 0x80)];

const NT_PROTECTS: &[u32] = &[0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];

struct Probe<'a> {
    ctx: &'a ApiContext,
    m: &'a mut Views,
    wide: bool,
    out: Vec<String>,
}

impl Probe<'_> {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(self.ctx, &mut *self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn ptr(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    fn name(&mut self, name: Option<&str>) -> u64 {
        name.map_or(0, |name| {
            let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
            self.m.write_bytes(NAME, &wide).unwrap();
            u64::from(NAME)
        })
    }

    /// VirtualQuery's Protect of the view at `view` (#1378).
    fn protect_of(&mut self, view: u64) -> u32 {
        self.m.write_bytes(MBI, &[0; 48]).unwrap();
        let (size, _) = self.call("kernel32.dll", "VirtualQuery", &[view, u64::from(MBI), 48]);
        assert_ne!(size, 0, "VirtualQuery of the view at {view:#x}");
        self.m.read_u32(MBI + if self.wide { 36 } else { 20 }).unwrap()
    }

    /// The probe's line of `handle`.
    fn line(&mut self, mapping: &str, what: &str, handle: u64, open_error: u32) {
        let head = format!("{mapping} | {what}: ");
        if handle == 0 {
            self.out.push(format!("{head}open err {open_error}"));
            return;
        }
        let (status, _) = self.call("ntdll.dll", "NtQueryObject", &[handle, 0, u64::from(INFO), 56, u64::from(OUT + 0x40)]);
        let granted = self.m.read_u32(INFO + 4).unwrap();
        let mut line = if status == 0 { format!("{head}open ok, granted 0x{granted:08X}") } else { format!("{head}open ok, granted ? 0x{status:08X}") };
        for &(name, desired) in VIEWS {
            let (view, error) = self.call("kernel32.dll", "MapViewOfFile", &[handle, u64::from(desired), 0, 0, 0]);
            if view != 0 {
                let protect = self.protect_of(view);
                line += &format!("; {name} ok 0x{protect:X}");
                self.call("kernel32.dll", "UnmapViewOfFile", &[view]);
            } else {
                line += &format!("; {name} err {error}");
            }
        }
        let (bitmap, error) = self.call("GDI32.dll", "CreateDIBSection", &[0, u64::from(BMI), 0, u64::from(OUT), handle, 0]);
        if bitmap != 0 {
            line += "; dib ok";
            self.call("GDI32.dll", "DeleteObject", &[bitmap]);
        } else {
            line += &format!("; dib err {error}");
        }
        for &protect in NT_PROTECTS {
            self.m.write_bytes(BASE, &[0; 8]).unwrap();
            self.m.write_bytes(OFFSET, &[0; 8]).unwrap();
            self.m.write_bytes(VIEW_SIZE, &[0; 8]).unwrap();
            let me = self.me();
            let args = [handle, me, u64::from(BASE), 0, 0, u64::from(OFFSET), u64::from(VIEW_SIZE), 2, 0, u64::from(protect)];
            let status = self.call("ntdll.dll", "NtMapViewOfSection", &args).0 as u32;
            let base = self.ptr(BASE);
            if status == 0 && base != 0 {
                let given = self.protect_of(base);
                line += &format!("; n{protect:02X} ok 0x{given:X}");
                self.call("ntdll.dll", "NtUnmapViewOfSection", &[me, base]);
            } else {
                line += &format!("; n{protect:02X} 0x{status:08X}");
            }
        }
        self.out.push(line);
    }

    fn dup(&mut self, from: u64, access: u32, options: u32) -> (u64, u32) {
        let me = self.me();
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.call("kernel32.dll", "DuplicateHandle", &[me, from, me, u64::from(OUT), u64::from(access), 0, u64::from(options)]);
        if done == 0 {
            return (0, error);
        }
        (self.ptr(OUT), 0)
    }

    fn close(&mut self, handle: u64) {
        if handle != 0 {
            self.call("kernel32.dll", "CloseHandle", &[handle]);
        }
    }

    /// The probe's `mapping`: a mapping of `file` (INVALID_HANDLE_VALUE: the
    /// paging file) with `protect`, named `name` if given, and its handles.
    fn mapping(&mut self, kind: &str, file: u64, name: Option<&str>, protect: u32, protect_name: &str) {
        let label = format!("{kind} {protect_name}");
        let name_at = self.name(name);
        let (created, error) = self.call("kernel32.dll", "CreateFileMappingW", &[file, 0, u64::from(protect), 0, u64::from(SIZE), name_at]);
        self.line(&label, "create", created, error);
        if created == 0 {
            return;
        }
        // (A file's mapping has no name in OTW, #1379: not opened.)
        if name.is_some() && kind != "file named" {
            for &(what, rights) in RIGHTS {
                let name_at = self.name(name);
                let (handle, error) = self.call("kernel32.dll", "OpenFileMappingW", &[u64::from(rights), 0, name_at]);
                self.line(&label, &format!("open {what}"), handle, error);
                self.close(handle);
            }
        }
        for &(what, rights) in RIGHTS {
            let (handle, error) = self.dup(created, rights, 0);
            self.line(&label, &format!("dup {what}"), handle, error);
            self.close(handle);
        }
        let (handle, error) = self.dup(created, 0, 2);
        self.line(&label, "dup same", handle, error);
        self.close(handle);
        let (read, _) = self.dup(created, 4, 0);
        let (handle, error) = self.dup(read, 0, 2);
        self.line(&label, "dup read, then same", handle, error);
        self.close(handle);
        let (handle, error) = self.dup(read, 0x000F_001F, 0);
        self.line(&label, "dup read, then all", handle, error);
        self.close(handle);
        self.close(read);
        self.close(created);
    }
}

/// The probe's lines, in its order, of OTW's answers, for a 64-bit or a
/// 32-bit program.
fn lines(wide: bool) -> Vec<String> {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
    }
    let mut memory = Views::new(if wide { 8 } else { 4 });
    // A top-down 16x16 32 bpp BITMAPINFOHEADER.
    let header: Vec<u8> = [40u32, 16, (-16i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(BMI, &header).unwrap();
    let path = crate::win32::crt::TestDir::new(&format!("map1368-{pid}-{wide}")).kept().join("map1368.bin");
    ::std::fs::write(&path, vec![0u8; SIZE as usize]).unwrap();
    let file = ::std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
    ctx.shared.borrow_mut().files.insert(FILE, file.into());
    let mut p = Probe { ctx: &ctx, m: &mut memory, wide, out: Vec::new() };
    let paging = p.me();
    for (index, &(protect_name, protect)) in PROTECTS.iter().enumerate() {
        p.mapping("paging", paging, None, protect, protect_name);
        let name = format!("map1368-{pid}-{wide}-{index}");
        p.mapping("paging named", paging, Some(&name), protect, protect_name);
    }
    for (index, &(protect_name, protect)) in PROTECTS.iter().enumerate() {
        let name = format!("map1368-file-{pid}-{wide}-{index}");
        p.mapping("file named", u64::from(FILE), Some(&name), protect, protect_name);
    }
    p.out
}

/// Each of `ours` against Windows' line of the same place, every
/// difference told (Windows' OpenFileMapping lines of a file's mappings
/// left out, #1379).
fn replay(ours: &[String]) {
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !(line.starts_with("file named") && line.contains(" | open "))).collect();
    assert_eq!(WINDOWS.lines().count() - windows.len(), PROTECTS.len() * RIGHTS.len(), "the file mappings' open lines");
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_file_mapping_handles_keep_their_access_as_on_windows() {
    replay(&lines(true));
}

#[test]
fn a_32_bit_programs_file_mapping_handles_keep_their_access_as_on_windows() {
    replay(&lines(false));
}

/// The grants alone, of the probe's masks (its `granted` column).
#[test]
fn create_open_and_duplicate_grant_a_section_the_rights_windows_does() {
    assert_eq!(on_create_mapping(4), Some(0x000F_0007));
    assert_eq!(on_create_mapping(2), Some(0x000F_0005));
    assert_eq!(on_create_mapping(8), Some(0x000F_0005));
    assert_eq!(on_create_mapping(0x40), Some(0x000F_000F));
    assert_eq!(on_create_mapping(0x20), Some(0x000F_000D));
    assert_eq!(on_create_mapping(0x80), Some(0x000F_000D));
    // (SEC_ flags above the protection change nothing.)
    assert_eq!(on_create_mapping(0x0400_0040), Some(0x000F_000F));
    assert_eq!(on_open(Kind::Section, file_map_open(0)), None);
    assert_eq!(on_open(Kind::Section, file_map_open(1)), Some(4), "FILE_MAP_COPY alone opens for reading");
    assert_eq!(on_open(Kind::Section, file_map_open(5)), Some(5));
    assert_eq!(on_open(Kind::Section, file_map_open(0x24)), Some(0xC), "FILE_MAP_EXECUTE is SECTION_MAP_EXECUTE");
    assert_eq!(on_open(Kind::Section, file_map_open(0x8000_0000)), Some(0x0002_0005));
    assert_eq!(on_open(Kind::Section, file_map_open(0x4000_0000)), Some(0x0002_0002));
    assert_eq!(on_open(Kind::Section, file_map_open(0x2000_0000)), Some(0x0002_0008));
    assert_eq!(on_open(Kind::Section, file_map_open(0x0200_0000)), Some(0x000F_001F));
    assert_eq!(on_duplicate(Kind::Section, 0x000F_0007, 0x24, 0), 4, "0x20 is no right of a section");
    assert_eq!(on_duplicate(Kind::Section, 0x000F_0007, 0x0200_0000, 0), 0);
    assert_eq!(on_duplicate(Kind::Section, 4, 0x000F_001F, 0), 0x000F_001F, "more than the source had");
    assert_eq!(on_duplicate(Kind::Section, 4, 0, 2), 4);
}

/// What a view asks of the handle and of the mapping, of the probe's
/// MapViewOfFile and NtMapViewOfSection columns.
#[test]
fn a_view_needs_the_rights_first_and_a_mapping_that_allows_it_then() {
    const DENIED: u32 = 0xC000_0022;
    const PROTECTION: u32 = 0xC000_004E;
    // MapViewOfFile's protection for its desired access.
    for (desired, protect) in [(4, 2), (2, 4), (6, 4), (1, 8), (0x24, 0x20), (0x20, 1), (5, 2), (3, 4), (0x21, 0x80), (0x22, 0x40), (0x26, 0x40), (0xF_001F, 4), (0, 1)] {
        assert_eq!(view_protect(desired), protect, "desired {desired:#x}");
    }
    // PAGE_NOACCESS, PAGE_READONLY and PAGE_WRITECOPY need SECTION_MAP_READ;
    // PAGE_READWRITE SECTION_MAP_WRITE alone.
    assert_eq!(may_map(2, 4, 1), Err(DENIED));
    assert_eq!(may_map(2, 4, 4), Ok(()));
    assert_eq!(may_map(4, 4, 8), Ok(()));
    assert_eq!(may_map(4, 4, 4), Err(DENIED));
    // The executable ones SECTION_MAP_EXECUTE as well.
    assert_eq!(may_map(8, 0x40, 0x10), Ok(()));
    assert_eq!(may_map(8, 0x40, 0x20), Err(DENIED));
    assert_eq!(may_map(0xC, 0x40, 0x80), Ok(()));
    assert_eq!(may_map(0xC, 0x40, 0x40), Err(DENIED));
    // The rights first, then the mapping's protection.
    assert_eq!(may_map(4, 2, 4), Err(DENIED));
    assert_eq!(may_map(2, 2, 4), Err(PROTECTION));
    assert_eq!(may_map(8, 4, 0x10), Err(PROTECTION));
    // A read-only mapping gives copy-on-write views; an executable one
    // that is not writable no writable views.
    assert_eq!(may_map(0xF_001F, 2, 8), Ok(()));
    assert_eq!(may_map(0xF_001F, 0x20, 0x80), Ok(()));
    assert_eq!(may_map(0xF_001F, 0x80, 0x40), Err(PROTECTION));
}

/// The bug of #1368: a handle duplicated with FILE_MAP_READ alone no
/// longer maps writable views nor makes a DIB section.
#[test]
fn a_read_only_duplicate_maps_no_writable_view_and_makes_no_dib_section() {
    let lines = lines(true);
    let line = lines.iter().find(|line| line.starts_with("paging readwrite | dup read:")).unwrap();
    assert!(line.contains("; write err 5;"), "{line}");
    assert!(line.contains("; dib err 87;"), "{line}");
    assert!(line.contains("; n04 0xC0000022;"), "{line}");
}
