//! Views as VirtualQuery describes them (#1378), replayed against what
//! Windows printed for `scripts/windows-oracle/vq1378.c`
//! (`testdata/vq1378-windows-x64.txt` and `-x86.txt`, the same on Server
//! 2025 and 2022): the probe's steps made here, each line OTW's answer
//! printed as the probe prints Windows'.
//!
//! Left out, on both sides: what follows a write to a view in the `copy`
//! lines (OTW neither faults on a write to a read-only view nor turns a
//! written copy-on-write page PAGE_READWRITE: its page tables do not
//! carry a view's protection), and the `image` parts of the `names` line
//! (the program's own module is no view). Path lengths differ: a size the
//! probe printed that is the file's NT path's (`returned 152`) is compared
//! as that.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::GuestMemory as _;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views as Memory;

const X64: &str = include_str!("../testdata/vq1378-windows-x64.txt");
const X86: &str = include_str!("../testdata/vq1378-windows-x86.txt");

const SIZE: u32 = 0x1_0000;
const FILE: u32 = 0x500;
const IMAGE_FILE: u32 = 0x504;
const MBI: u32 = 0x2000;
const OUT: u32 = 0x2100;
const BASE_AT: u32 = 0x2200;
const SIZE_AT: u32 = 0x2300;
const OFFSET_AT: u32 = 0x2400;
/// What the probe's `malloc` gave: memory that is no view.
const HEAP: u32 = 0x2800;
const BUFFER: u32 = 0x4000;

const PAGE_READONLY: u32 = 2;
const PAGE_READWRITE: u32 = 4;
const PAGE_WRITECOPY: u32 = 8;
const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;
const FILE_MAP_COPY: u32 = 1;
const FILE_MAP_WRITE: u32 = 2;
const FILE_MAP_READ: u32 = 4;
const FILE_MAP_EXECUTE: u32 = 0x20;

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

const NEW_PROTECTS: &[u32] = &[0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x104, 0x204, 0x404, 0];

struct Probe<'a> {
    ctx: &'a ApiContext,
    m: &'a mut Memory,
    wide: bool,
    line: String,
}

impl Probe<'_> {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(self.ctx, &mut *self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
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

    fn push(&mut self, text: &str) {
        self.line += text;
    }

    fn end(&mut self, out: &mut Vec<String>) {
        out.push(std::mem::take(&mut self.line));
    }

    /// MEMORY_BASIC_INFORMATION at MBI: base, allocation base, allocation
    /// protection, size, state, protection, type.
    fn read_mbi(&mut self) -> [u64; 7] {
        let (w, r32) = (self.wide, |m: &mut Memory, at: u32| u64::from(m.read_u32(MBI + at).unwrap()));
        if w {
            [self.ptr(MBI), self.ptr(MBI + 8), r32(self.m, 16), self.ptr(MBI + 24), r32(self.m, 32), r32(self.m, 36), r32(self.m, 40)]
        } else {
            [0, 4, 8, 12, 16, 20, 24].map(|at| r32(self.m, at))
        }
    }

    fn put(&mut self, label: &str, view: u64, m: [u64; 7]) {
        let ab = if m[1] == 0 { "0" } else if m[1] == view { "view" } else { "other" };
        let off = m[0] as i64 - view as i64;
        let sign = if off < 0 { "-" } else { "+" };
        self.push(&format!("; {label} b{sign}0x{:X} a={ab}", off.unsigned_abs()));
        if m[4] == 0x1_0000 {
            self.push(&format!(" free prot 0x{:X} type 0x{:X}", m[5], m[6]));
        } else {
            self.push(&format!(" ap 0x{:X} size 0x{:X} state 0x{:X} prot 0x{:X} type 0x{:X}", m[2], m[3], m[4], m[5], m[6]));
        }
    }

    fn mbi_size(&self) -> u64 {
        if self.wide { 48 } else { 28 }
    }

    fn q(&mut self, label: &str, view: u64, at: u64) {
        self.m.write_bytes(MBI, &[0; 48]).unwrap();
        let size = self.mbi_size();
        let (got, error) = self.k32("VirtualQuery", &[at, u64::from(MBI), size]);
        if got == 0 {
            self.push(&format!("; {label} err {error}"));
            return;
        }
        let m = self.read_mbi();
        self.put(label, view, m);
    }

    fn make(&mut self, file: u64, protect: u32, size: u32) -> u64 {
        self.k32("CreateFileMappingW", &[file, 0, u64::from(protect), 0, u64::from(size), 0]).0
    }

    fn map(&mut self, h: u64, desired: u32, offset: u32, length: u32) -> (u64, u32) {
        self.k32("MapViewOfFile", &[h, u64::from(desired), 0, u64::from(offset), u64::from(length)])
    }

    fn unmap(&mut self, view: u64) {
        self.k32("UnmapViewOfFile", &[view]);
    }

    fn close(&mut self, h: u64) {
        self.k32("CloseHandle", &[h]);
    }

    fn nt_map(&mut self, h: u64, protect: u32) -> (u64, u32) {
        for at in [BASE_AT, SIZE_AT, OFFSET_AT] {
            self.m.write_bytes(at, &[0; 8]).unwrap();
        }
        let me = self.me();
        let args = [h, me, u64::from(BASE_AT), 0, 0, u64::from(OFFSET_AT), u64::from(SIZE_AT), 2, 0, u64::from(protect)];
        let status = self.call("ntdll.dll", "NtMapViewOfSection", &args).0 as u32;
        (self.ptr(BASE_AT), status)
    }

    fn virtual_protect(&mut self, at: u64, size: u32, new: u32) -> Result<u32, u32> {
        self.m.write_u32(OUT, 0).unwrap();
        let (done, error) = self.k32("VirtualProtect", &[at, u64::from(size), u64::from(new), u64::from(OUT)]);
        if done != 0 { Ok(self.m.read_u32(OUT).unwrap()) } else { Err(error) }
    }

    fn matrix(&mut self, out: &mut Vec<String>, kind: &str, file: u64) {
        for &(protect_name, protect) in PROTECTS {
            let h = self.make(file, protect, SIZE);
            self.push(&format!("matrix {kind} {protect_name}:"));
            for &(name, desired) in VIEWS {
                let (v, error) = self.map(h, desired, 0, 0);
                if v == 0 {
                    self.push(&format!("; {name} err {error}"));
                    continue;
                }
                self.push(&format!("; {name} ok"));
                self.q("base", v, v);
                self.q("mid", v, v + 0x8010);
                self.unmap(v);
            }
            for &protect in NT_PROTECTS {
                let (v, status) = self.nt_map(h, protect);
                if status != 0 || v == 0 {
                    self.push(&format!("; n{protect:02X} 0x{status:08X}"));
                    continue;
                }
                self.push(&format!("; n{protect:02X} ok"));
                self.q("base", v, v);
                let me = self.me();
                self.call("ntdll.dll", "NtUnmapViewOfSection", &[me, v]);
            }
            self.end(out);
            self.close(h);
        }
    }

    fn ok_err(&mut self, v: u64) -> &'static str {
        if v != 0 { "ok" } else { "err" }
    }

    fn parts(&mut self, out: &mut Vec<String>, kind: &str, file: u64) {
        let h = self.make(file, PAGE_READWRITE, 0x30000);
        let (v, _) = self.map(h, FILE_MAP_WRITE, 0x10000, 0x10000);
        let word = self.ok_err(v);
        self.push(&format!("offset {kind}: {word}"));
        if v != 0 {
            self.q("base", v, v);
            self.q("mid", v, v + 0x8000);
            self.q("last", v, v + 0xF000);
            self.unmap(v);
        }
        let (v, _) = self.map(h, FILE_MAP_READ, 0x20000, 0);
        let word = self.ok_err(v);
        self.push(&format!("; to the end {word}"));
        if v != 0 {
            self.q("base", v, v);
            self.unmap(v);
        }
        let (v, _) = self.map(h, FILE_MAP_WRITE, 0, 0x1234);
        let word = self.ok_err(v);
        self.push(&format!("; short view {word}"));
        if v != 0 {
            self.q("base", v, v);
            self.q("last byte", v, v + 0x1FFF);
            self.q("end", v, v + 0x2000);
            self.unmap(v);
        }
        self.end(out);
        self.close(h);
        let h = self.make(file, PAGE_READWRITE, 0x1234);
        let v = if h != 0 { self.map(h, FILE_MAP_WRITE, 0, 0).0 } else { 0 };
        let word = self.ok_err(v);
        self.push(&format!("short mapping {kind}: {word}"));
        if v != 0 {
            self.q("base", v, v);
            self.q("end", v, v + 0x2000);
            self.unmap(v);
        }
        self.end(out);
        if h != 0 {
            self.close(h);
        }
    }

    fn alloc(&mut self, label: &str, view: u64, at: u64, size: u32, kind: u32, protect: u32) {
        let (got, error) = self.k32("VirtualAlloc", &[at, u64::from(size), u64::from(kind), u64::from(protect)]);
        if got != 0 {
            self.push(&format!("; {label} ok b+0x{:X}", got - view));
        } else {
            self.push(&format!("; {label} err {error}"));
        }
    }

    fn vfree(&mut self, label: &str, at: u64, size: u32, kind: u32) {
        let (done, error) = self.k32("VirtualFree", &[at, u64::from(size), u64::from(kind)]);
        if done != 0 {
            self.push(&format!("; {label} ok"));
        } else {
            self.push(&format!("; {label} err {error}"));
        }
    }

    fn reserve(&mut self, out: &mut Vec<String>) {
        const COMMIT: u32 = 0x1000;
        const RESERVE: u32 = 0x2000;
        let paging = self.me();
        let h = self.make(paging, PAGE_READWRITE | 0x0400_0000, 0x40000);
        let (v, _) = self.map(h, FILE_MAP_WRITE, 0, 0);
        let word = self.ok_err(v);
        self.push(&format!("reserve write view: {word}"));
        if v != 0 {
            self.q("base", v, v);
            self.q("in", v, v + 0x10000);
            self.alloc("commit rw", v, v + 0x10000, 0x2000, COMMIT, PAGE_READWRITE);
            self.q("base", v, v);
            self.q("committed", v, v + 0x10000);
            self.q("after", v, v + 0x12000);
            self.alloc("commit ro", v, v + 0x20000, 0x1000, COMMIT, PAGE_READONLY);
            self.q("ro", v, v + 0x20000);
            self.alloc("commit erw", v, v + 0x30000, 0x1000, COMMIT, PAGE_EXECUTE_READWRITE);
            self.alloc("commit wc", v, v + 0x31000, 0x1000, COMMIT, PAGE_WRITECOPY);
            self.alloc("commit|reserve", v, v + 0x32000, 0x1000, COMMIT | RESERVE, PAGE_READWRITE);
            self.alloc("reserve", v, v + 0x33000, 0x1000, RESERVE, PAGE_READWRITE);
            self.alloc("commit unaligned", v, v + 0x34010, 0x10, COMMIT, PAGE_READWRITE);
            self.q("unaligned", v, v + 0x34000);
            self.alloc("commit past end", v, v + 0x3F000, 0x2000, COMMIT, PAGE_READWRITE);
            self.vfree("decommit", v + 0x10000, 0x1000, 0x4000);
            self.q("decommitted", v, v + 0x10000);
            self.q("still", v, v + 0x11000);
            self.vfree("release", v, 0, 0x8000);
            self.unmap(v);
        }
        self.end(out);
        let (v, _) = self.map(h, FILE_MAP_READ, 0, 0);
        let word = self.ok_err(v);
        self.push(&format!("reserve read view: {word}"));
        if v != 0 {
            self.q("base", v, v);
            self.q("committed before", v, v + 0x11000);
            self.alloc("commit rw", v, v + 0x30000, 0x1000, COMMIT, PAGE_READWRITE);
            self.alloc("commit ro", v, v + 0x30000, 0x1000, COMMIT, PAGE_READONLY);
            self.q("ro", v, v + 0x30000);
            self.unmap(v);
        }
        self.end(out);
        self.close(h);
        let h = self.make(paging, PAGE_READWRITE, SIZE);
        let (v, _) = self.map(h, FILE_MAP_WRITE, 0, 0);
        let word = self.ok_err(v);
        self.push(&format!("commit write view: {word}"));
        if v != 0 {
            self.alloc("commit ro", v, v + 0x1000, 0x1000, COMMIT, PAGE_READONLY);
            self.q("page", v, v + 0x1000);
            self.alloc("commit rw", v, v, 0x1000, COMMIT, PAGE_READWRITE);
            self.vfree("decommit", v, 0x1000, 0x4000);
            self.vfree("release", v, 0, 0x8000);
            self.q("base", v, v);
            self.unmap(v);
            self.q("unmapped", v, v);
        }
        self.end(out);
        self.close(h);
    }

    fn copy(&mut self, out: &mut Vec<String>, kind: &str, file: u64, protect: u32, desired: u32) {
        let h = self.make(file, protect, SIZE);
        let v = if h != 0 { self.map(h, desired, 0, 0).0 } else { 0 };
        let word = self.ok_err(v);
        self.push(&format!("copy {kind} 0x{protect:X} 0x{desired:X}: {word}"));
        if v != 0 {
            self.q("before", v, v);
            // (What follows a write is not replayed: see the top.)
            self.push("; write");
            self.unmap(v);
        }
        self.end(out);
        if h != 0 {
            self.close(h);
        }
    }

    fn split(&mut self, out: &mut Vec<String>) {
        let paging = self.me();
        let h = self.make(paging, PAGE_READWRITE, SIZE);
        let (v, _) = self.map(h, FILE_MAP_WRITE, 0, 0);
        self.push("split:");
        match self.virtual_protect(v + 0x1000, 0x2000, PAGE_READONLY) {
            Ok(old) => self.push(&format!(" protect ok old 0x{old:X}")),
            Err(error) => self.push(&format!(" protect err {error}")),
        }
        self.q("base", v, v);
        self.q("protected", v, v + 0x1000);
        self.q("rest", v, v + 0x3000);
        let steps: [(&str, u64, u32, u32, &[(&str, u64)]); 3] = [
            ("part", 0x1800, 0x10, 0x01, &[("part", 0x1000), ("next", 0x2000)]),
            ("across", 0x800, 0x3000, PAGE_READWRITE, &[("base", 0)]),
            ("past end", 0xF000, 0x2000, PAGE_READONLY, &[("last", 0xF000)]),
        ];
        for (label, at, size, new, queries) in steps {
            match self.virtual_protect(v + at, size, new) {
                Ok(old) => self.push(&format!("; {label} ok old 0x{old:X}")),
                Err(error) => self.push(&format!("; {label} err {error}")),
            }
            for &(query, offset) in queries {
                self.q(query, v, v + offset);
            }
        }
        self.unmap(v);
        self.end(out);
        self.close(h);
    }

    fn protect_matrix(&mut self, out: &mut Vec<String>, kind: &str, file: u64, protect: u32, views: &[(&str, u32)]) {
        let h = self.make(file, protect, SIZE);
        for &(name, desired) in views {
            self.push(&format!("protect {kind} 0x{protect:X} {name}:"));
            for &new in NEW_PROTECTS {
                let (v, error) = self.map(h, desired, 0, 0);
                if v == 0 {
                    self.push(&format!(" map err {error}"));
                    break;
                }
                match self.virtual_protect(v, 0x1000, new) {
                    Ok(old) => {
                        self.m.write_bytes(MBI, &[0; 48]).unwrap();
                        let size = self.mbi_size();
                        self.k32("VirtualQuery", &[v, u64::from(MBI), size]);
                        let m = self.read_mbi();
                        self.push(&format!("; 0x{new:X} ok old 0x{old:X} now 0x{:X} ap 0x{:X}", m[5], m[2]));
                    }
                    Err(error) => {
                        self.put_ptr(BASE_AT, v);
                        self.put_ptr(SIZE_AT, 0x1000);
                        let me = self.me();
                        let args = [me, u64::from(BASE_AT), u64::from(SIZE_AT), u64::from(new), u64::from(OUT)];
                        let status = self.call("ntdll.dll", "NtProtectVirtualMemory", &args).0 as u32;
                        self.push(&format!("; 0x{new:X} err {error} nt 0x{status:08X}"));
                    }
                }
                self.unmap(v);
            }
            self.end(out);
        }
        self.close(h);
    }

    /// The last part of a path of `units` (cut at a NUL).
    fn tail(units: &[u16]) -> String {
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        text.rsplit('\\').next().unwrap_or("").to_string()
    }

    fn wide_at(&mut self, at: u32, count: usize) -> Vec<u16> {
        self.m.read_bytes(at, 2 * count).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    }

    fn name_of(&mut self, label: &str, at: u64, length: u32) {
        self.m.write_bytes(BUFFER, &[0xCC; 0x1000]).unwrap();
        self.put_ptr(OUT, 0x5555);
        let me = self.me();
        let status = self.call("ntdll.dll", "NtQueryVirtualMemory", &[me, at, 2, u64::from(BUFFER), u64::from(length), u64::from(OUT)]).0 as u32;
        let got = self.ptr(OUT);
        self.push(&format!("; {label} 0x{status:08X}"));
        let head = self.head();
        let buffer = self.ptr(BUFFER + head / 2);
        if status == 0 && buffer == u64::from(BUFFER + head) {
            let word = self.m.read_u32(BUFFER).unwrap();
            let (length, maximum) = (word as u16, (word >> 16) as u16);
            let units = self.wide_at(BUFFER + head, ((0x1000 - head) / 2) as usize);
            let device = String::from_utf16_lossy(&units[..8]) == "\\Device\\";
            let name = Self::tail(&units[..usize::from(length / 2)]);
            let nul = units.iter().position(|&u| u == 0) == Some(usize::from(length / 2));
            self.push(&format!(
                " device {} name {name} nul {} max-length {} returned-head-max {}",
                u8::from(device),
                u8::from(nul),
                i32::from(maximum) - i32::from(length),
                got as i64 - i64::from(head) - i64::from(maximum)
            ));
        } else if status == 0 {
            self.push(" buffer elsewhere");
        } else if got == 0x5555 {
            self.push(" returned untouched");
        } else {
            self.push(&format!(" returned {got}"));
        }
    }

    fn mapped(&mut self, label: &str, at: u64, chars: u32) {
        let stars: Vec<u8> = [0x2A, 0].repeat(512);
        self.m.write_bytes(BUFFER, &stars).unwrap();
        let me = self.me();
        let (n, error) = self.k32("K32GetMappedFileNameW", &[me, at, u64::from(BUFFER), u64::from(chars)]);
        self.push(&format!("; {label} {n} err {error}"));
        if n != 0 {
            let units = self.wide_at(BUFFER, 512);
            let name = Self::tail(&units[..(n as usize).min(511)]);
            let nul = (n as usize) < 512 && units[n as usize] == 0;
            self.push(&format!(" name {name} nul {}", u8::from(nul)));
        }
    }

    fn names(&mut self, out: &mut Vec<String>, file: u64) {
        let h = self.make(file, PAGE_READWRITE, SIZE);
        let (v, _) = self.map(h, FILE_MAP_READ, 0, 0);
        let paging = self.me();
        let p = self.make(paging, PAGE_READWRITE, SIZE);
        let (pv, _) = self.map(p, FILE_MAP_READ, 0, 0);
        let head = self.head();
        self.push("names:");
        self.name_of("file base", v, 0x1000);
        self.name_of("file mid", v + 0x8010, 0x1000);
        self.name_of("file head only", v, head);
        self.name_of("file short", v, head + 8);
        self.name_of("file none", v, 0);
        self.name_of("paging", pv, 0x1000);
        self.name_of("heap", u64::from(HEAP), 0x1000);
        self.mapped("mapped file", v, 512);
        self.mapped("mapped file short", v, 5);
        self.mapped("mapped paging", pv, 512);
        self.mapped("mapped heap", u64::from(HEAP), 512);
        self.unmap(pv);
        self.name_of("unmapped", pv, 0x1000);
        self.unmap(v);
        self.end(out);
        self.close(h);
        self.close(p);
    }

    fn others(&mut self, out: &mut Vec<String>) {
        let paging = self.me();
        let h = self.make(paging, PAGE_READWRITE, SIZE);
        let (v, _) = self.map(h, FILE_MAP_READ, 0, 0);
        let size = self.mbi_size();
        self.push("others:");
        self.m.write_bytes(MBI, &[0; 48]).unwrap();
        let me = self.me();
        let (got, error) = self.k32("VirtualQueryEx", &[me, v + 0x10, u64::from(MBI), size]);
        if got != 0 {
            let m = self.read_mbi();
            self.put("ex", v, m);
        } else {
            self.push(&format!("; ex err {error}"));
        }
        self.m.write_bytes(MBI, &[0; 48]).unwrap();
        self.put_ptr(OUT, 0);
        let status = self.call("ntdll.dll", "NtQueryVirtualMemory", &[me, v + 0x10, 0, u64::from(MBI), size, u64::from(OUT)]).0 as u32;
        let returned = self.ptr(OUT);
        self.push(&format!("; nt 0x{status:08X} returned-size {}", returned as i64 - size as i64));
        let m = self.read_mbi();
        self.put("nt", v, m);
        self.unmap(v);
        self.end(out);
        self.close(h);
    }

    /// The probe's SEC_IMAGE view of its own program, here of a program
    /// with the sections Windows' line names (`image_file`).
    fn image(&mut self, out: &mut Vec<String>, sections: &[Section], size_of_image: u32) {
        let h = self.make(u64::from(IMAGE_FILE), PAGE_READONLY | 0x0100_0000, 0);
        let v = if h != 0 { self.map(h, FILE_MAP_READ, 0, 0).0 } else { 0 };
        let word = self.ok_err(v);
        self.push(&format!("image: {word}"));
        assert_ne!(v, 0, "the image's view");
        self.q("headers", v, v);
        for section in sections {
            let label = format!("section {} 0x{:08X} pages 0x{:X}", section.name, section.flags, section.pages);
            self.q(&label, v, v + u64::from(section.rva));
        }
        self.q("end", v, v + u64::from(size_of_image));
        let text = v + u64::from(sections[0].rva);
        for (label, new) in [("protect rw", PAGE_READWRITE), ("protect erw", PAGE_EXECUTE_READWRITE)] {
            match self.virtual_protect(text, 0x1000, new) {
                Ok(old) => self.push(&format!("; {label} ok old 0x{old:X}")),
                Err(error) => self.push(&format!("; {label} err {error}")),
            }
            self.q("protected", v, text);
        }
        self.unmap(v);
        self.q("unmapped", v, v);
        self.end(out);
        self.close(h);
    }
}

/// A section of the probe's program, as its `image` line names it.
struct Section {
    name: String,
    flags: u32,
    pages: u32,
    rva: u32,
}

/// The sections Windows' `image` line names, and the image's size.
fn sections_of(windows: &str) -> (Vec<Section>, u32) {
    let line = windows.lines().find(|l| l.starts_with("image:")).expect("the image line");
    let hex = |text: &str| u32::from_str_radix(text.trim_start_matches("0x").trim_start_matches("b+0x"), 16).unwrap();
    let mut sections = Vec::new();
    let mut size = 0;
    for part in line.split("; ") {
        let words: Vec<&str> = part.split(' ').collect();
        if words[0] == "section" {
            sections.push(Section { name: words[1].to_string(), flags: hex(words[2]), pages: hex(words[4]), rva: hex(words[5]) });
        } else if words[0] == "end" {
            size = hex(words[1]);
        }
    }
    (sections, size)
}

/// A program of `sections` (no code, no data: their pages only).
fn image_file(wide: bool, sections: &[Section], size_of_image: u32) -> Vec<u8> {
    let mut file = vec![0u8; 0x400];
    let put16 = |file: &mut Vec<u8>, at: usize, value: u16| file[at..at + 2].copy_from_slice(&value.to_le_bytes());
    let put32 = |file: &mut Vec<u8>, at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    file[0..2].copy_from_slice(b"MZ");
    put32(&mut file, 0x3C, 0x80);
    file[0x80..0x84].copy_from_slice(b"PE\0\0");
    let optional_size = if wide { 0xF0 } else { 0xE0 };
    put16(&mut file, 0x84, if wide { 0x8664 } else { 0x14C });
    put16(&mut file, 0x86, sections.len() as u16);
    put16(&mut file, 0x94, optional_size);
    put16(&mut file, 0x96, if wide { 0x22 } else { 0x102 });
    let optional = 0x98;
    put16(&mut file, optional, if wide { 0x20B } else { 0x10B });
    put32(&mut file, optional + if wide { 24 } else { 28 }, 0x40_0000);
    put32(&mut file, optional + 32, 0x1000);
    put32(&mut file, optional + 36, 0x200);
    put32(&mut file, optional + 56, size_of_image);
    put32(&mut file, optional + 60, 0x400);
    put16(&mut file, optional + 68, 3);
    put32(&mut file, optional + if wide { 108 } else { 92 }, 16);
    for (index, section) in sections.iter().enumerate() {
        let at = optional + optional_size as usize + index * 40;
        let name = section.name.as_bytes();
        file[at..at + name.len().min(8)].copy_from_slice(&name[..name.len().min(8)]);
        put32(&mut file, at + 8, section.pages);
        put32(&mut file, at + 12, section.rva);
        put32(&mut file, at + 36, section.flags);
    }
    file
}

/// The probe's lines, in its order, of OTW's answers, for a 64-bit or a
/// 32-bit program; `windows` the lines it is replayed against (for the
/// program's sections).
fn lines(wide: bool, windows: &str) -> Vec<String> {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
    }
    let mut memory = Memory::new(if wide { 8 } else { 4 });
    let dir = crate::win32::crt::TestDir::new(&format!("vq1378-{pid}-{wide}")).kept();
    let path = dir.join("vq1378.bin");
    ::std::fs::write(&path, vec![0u8; 0x30000]).unwrap();
    let file = ::std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
    let (sections, size_of_image) = sections_of(windows);
    let program = dir.join("vq1378.exe");
    ::std::fs::write(&program, image_file(wide, &sections, size_of_image)).unwrap();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.files.insert(FILE, file);
        shared.file_paths.insert(FILE, b"C:\\vq1378\\vq1378.bin".to_vec());
        shared.files.insert(IMAGE_FILE, ::std::fs::File::open(&program).unwrap());
        shared.file_paths.insert(IMAGE_FILE, b"C:\\vq1378\\vq1378.exe".to_vec());
    }
    let mut out = Vec::new();
    let mut p = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
    let paging = p.me();
    let file = u64::from(FILE);
    p.matrix(&mut out, "paging", paging);
    p.matrix(&mut out, "file", file);
    p.parts(&mut out, "paging", paging);
    p.parts(&mut out, "file", file);
    p.reserve(&mut out);
    p.copy(&mut out, "paging", paging, PAGE_READWRITE, FILE_MAP_COPY);
    p.copy(&mut out, "paging", paging, PAGE_EXECUTE_READWRITE, FILE_MAP_COPY | FILE_MAP_EXECUTE);
    p.copy(&mut out, "paging", paging, PAGE_READONLY, FILE_MAP_READ);
    p.copy(&mut out, "file", file, PAGE_READWRITE, FILE_MAP_COPY);
    p.copy(&mut out, "file", file, PAGE_WRITECOPY, FILE_MAP_COPY);
    p.split(&mut out);
    let rw_views = [("read", FILE_MAP_READ), ("write", FILE_MAP_WRITE), ("copy", FILE_MAP_COPY), ("none", 0)];
    let erw_views = [
        ("execute|read", FILE_MAP_EXECUTE | FILE_MAP_READ),
        ("execute|write", FILE_MAP_EXECUTE | FILE_MAP_WRITE),
        ("execute|copy", FILE_MAP_EXECUTE | FILE_MAP_COPY),
        ("read", FILE_MAP_READ),
    ];
    let ro_views = [("read", FILE_MAP_READ), ("copy", FILE_MAP_COPY), ("execute|read", FILE_MAP_EXECUTE | FILE_MAP_READ)];
    p.protect_matrix(&mut out, "paging", paging, PAGE_READWRITE, &rw_views);
    p.protect_matrix(&mut out, "paging", paging, PAGE_EXECUTE_READWRITE, &erw_views);
    p.protect_matrix(&mut out, "file", file, PAGE_READONLY, &ro_views[..2]);
    p.protect_matrix(&mut out, "file", file, PAGE_EXECUTE_READ, &ro_views);
    p.names(&mut out, file);
    p.others(&mut out);
    p.image(&mut out, &sections, size_of_image);
    out
}

/// A line as compared: a `copy` line up to its write, the `names` line
/// without the program's own module and with the sizes its file's NT
/// path's length gives (`head` bytes of UNICODE_STRING, then the path and a
/// NUL) said as that.
fn compared(line: &str, head: i64) -> String {
    if line.starts_with("copy ") {
        return line.find("; write").map_or(line, |end| &line[..end + "; write".len()]).to_string();
    }
    if !line.starts_with("names:") {
        return line.to_string();
    }
    let parts: Vec<&str> = line.split("; ").filter(|part| !part.starts_with("image ") && !part.starts_with("mapped image ")).collect();
    let length: i64 = parts.iter().find_map(|part| part.strip_prefix("mapped file ")?.split(' ').next()?.parse().ok()).expect("the file's name's length");
    let needed = format!("returned {}", head + 2 * length + 2);
    parts.iter().map(|part| part.replace(&needed, "returned NEEDED").replace(&format!("mapped file {length} "), "mapped file LENGTH ")).collect::<Vec<_>>().join("; ")
}

/// Each of OTW's lines against Windows' of the same place, every
/// difference told.
fn replay(wide: bool, windows: &str) {
    let ours = lines(wide, windows);
    let head = if wide { 16 } else { 8 };
    let windows: Vec<&str> = windows.lines().collect();
    let differ: Vec<String> = ours
        .iter()
        .zip(&windows)
        .map(|(o, w)| (compared(o, head), compared(w, head)))
        .filter(|(o, w)| o != w)
        .map(|(o, w)| format!("\n ours: {o}\n Windows: {w}"))
        .collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_views_are_described_and_protected_as_on_windows() {
    replay(true, X64);
}

#[test]
fn a_32_bit_programs_views_are_described_and_protected_as_on_windows() {
    replay(false, X86);
}

/// Which protections a view takes, by its own (the probe's `protect`
/// lines): writable ones a writable view, executable ones an executable
/// view, any but PAGE_NOACCESS a view that is not PAGE_NOACCESS.
#[test]
fn a_view_takes_only_the_protections_its_own_allows() {
    let refused = |status| Err(Refused { error: 87, status: Some(status) });
    assert_eq!(allows(PAGE_READONLY, PAGE_WRITECOPY), Ok(()));
    assert_eq!(allows(PAGE_READONLY, PAGE_READWRITE), refused(STATUS_SECTION_PROTECTION));
    assert_eq!(allows(PAGE_READONLY, PAGE_EXECUTE_READ), refused(STATUS_SECTION_PROTECTION));
    assert_eq!(allows(PAGE_WRITECOPY, PAGE_READWRITE), refused(STATUS_SECTION_PROTECTION));
    assert_eq!(allows(PAGE_READWRITE, 0x104), Ok(()), "PAGE_GUARD may be added");
    assert_eq!(allows(PAGE_READWRITE, 0x204), refused(STATUS_INVALID_PARAMETER_4));
    assert_eq!(allows(PAGE_READWRITE, 0), refused(STATUS_INVALID_PAGE_PROTECTION));
    assert_eq!(allows(1, PAGE_READONLY), refused(STATUS_SECTION_PROTECTION));
    assert_eq!(allows(1, 1), Ok(()));
    assert_eq!(allows(PAGE_EXECUTE_READ, 0x10), Ok(()));
    assert_eq!(allows(PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE), refused(STATUS_SECTION_PROTECTION));
    assert_eq!(allows(PAGE_EXECUTE_WRITECOPY, PAGE_EXECUTE_WRITECOPY), Ok(()));
    assert_eq!(allows(PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_READWRITE), Ok(()));
}

/// The bug of #1378: a view said PAGE_EXECUTE_READWRITE and MEM_PRIVATE,
/// whatever it was mapped with.
#[test]
fn a_read_only_view_is_said_read_only_and_mapped() {
    let lines = lines(true, X64);
    let line = lines.iter().find(|line| line.starts_with("matrix paging readwrite:")).unwrap();
    assert!(line.starts_with("matrix paging readwrite:; read ok; base b+0x0 a=view ap 0x2 size 0x10000 state 0x1000 prot 0x2 type 0x40000;"), "{line}");
}
