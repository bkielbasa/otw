//! GetMenuInfo, SetMenuInfo and GetVolumeInformationByHandleW (#1914,
//! Sublime Text) as `api1914.c` printed them (`testdata/api1914-windows.txt`,
//! Server 2025 and 2022, x64 and x86 alike but for the width of
//! `dwMenuData`), in a 32-bit and a 64-bit process. OTW's drive C: is a
//! FAT32 one labelled OTW where the runner's is NTFS labelled Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::fmt::Write;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/api1914-windows.txt");
const MI: u32 = 0x2000;
const TEXT: u32 = 0x3000;
const FILE: u32 = 0x3100;
const DIR: u32 = 0x3200;
const NAME: u32 = 0x4000;
const FS: u32 = 0x4100;
const NUMBERS: u32 = 0x4200;
const RNAME: u32 = 0x4300;
const RFS: u32 = 0x4400;
const ALL: u32 = 0x1F;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
    gray: u64,
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

impl Process {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        // SetLastError(0xdead): a 64-bit thread's is in its TEB.
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        if self.x64 {
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0xdead).unwrap();
        }
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn size(&self) -> u32 {
        if self.x64 { 40 } else { 28 }
    }

    fn ptr(&mut self, at: u32) -> u64 {
        if self.x64 { u64::from_le_bytes(self.m.read_bytes(at, 8).unwrap().try_into().unwrap()) } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    fn show(&mut self, label: &str, menu: u64, mask: u32, size: u32) {
        let total = self.size();
        self.m.write_bytes(MI, &vec![0xAB; total as usize]).unwrap();
        self.m.write_u32(MI, size).unwrap();
        self.m.write_u32(MI + 4, mask).unwrap();
        let (r, e) = self.call("USER32.dll", "GetMenuInfo", &[menu, u64::from(MI)]);
        let (brush_at, help_at, data_at) = if self.x64 { (16, 24, 32) } else { (16, 20, 24) };
        let brush = self.ptr(MI + brush_at);
        let untouched = if self.x64 { 0xABAB_ABAB_ABAB_ABAB } else { 0xABAB_ABAB };
        let brush = if brush == 0 { "0" } else if brush == untouched { "untouched" } else if brush == self.gray { "gray" } else { "other" };
        let (style, cymax, help) = (self.m.read_u32(MI + 8).unwrap(), self.m.read_u32(MI + 12).unwrap(), self.m.read_u32(MI + help_at).unwrap());
        let data = self.ptr(MI + data_at);
        writeln!(self.out, "{label} ret={r} gle={e} style={} cymax={cymax} brush={brush} help={help} data={}", hex(u64::from(style)), hex(data)).unwrap();
    }

    fn set(&mut self, label: &str, menu: u64, mask: u32, size: u32) {
        let total = self.size();
        let (brush_at, help_at, data_at) = if self.x64 { (16, 24, 32) } else { (16, 20, 24) };
        self.m.write_bytes(MI, &vec![0; total as usize]).unwrap();
        self.m.write_u32(MI, size).unwrap();
        self.m.write_u32(MI + 4, mask).unwrap();
        self.m.write_u32(MI + 8, 0x8000_0000 | 0x0800_0000).unwrap();
        self.m.write_u32(MI + 12, 200).unwrap();
        self.m.write_u32(MI + brush_at, self.gray as u32).unwrap();
        self.m.write_u32(MI + help_at, 77).unwrap();
        self.m.write_u32(MI + data_at, 0x1234).unwrap();
        let (r, e) = self.call("USER32.dll", "SetMenuInfo", &[menu, u64::from(MI)]);
        writeln!(self.out, "{label} ret={r} gle={e}").unwrap();
    }

    fn text_at(&mut self, at: u32) -> String {
        let bytes = self.m.read_bytes(at, 128).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    }

    fn vol(&mut self, label: &str, h: u64, name_size: u32, fs_size: u32, nulls: bool) {
        self.m.write_bytes(NAME, &wide("untouched")).unwrap();
        self.m.write_bytes(FS, &wide("untouched")).unwrap();
        for n in 0..3 {
            self.m.write_u32(NUMBERS + 4 * n, 0xAAAA).unwrap();
        }
        let args = if nulls {
            vec![h, 0, 0, 0, 0, 0, 0, 0]
        } else {
            vec![h, u64::from(NAME), u64::from(name_size), u64::from(NUMBERS), u64::from(NUMBERS + 4), u64::from(NUMBERS + 8), u64::from(FS), u64::from(fs_size)]
        };
        let (r, e) = self.call("KERNEL32.dll", "GetVolumeInformationByHandleW", &args);
        let (name, fs, maxlen) = (self.text_at(NAME), self.text_at(FS), self.m.read_u32(NUMBERS + 4).unwrap());
        writeln!(self.out, "{label} ret={r} gle={e} name={name} fs={fs} maxlen={maxlen}").unwrap();
    }
}

/// %#lx: 0 bare, else 0x-prefixed.
fn hex(value: u64) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

fn api1914(p: &mut Process) -> String {
    p.gray = p.call("GDI32.dll", "GetStockObject", &[2]).0;
    let menu = p.call("USER32.dll", "CreateMenu", &[]).0;
    let popup = p.call("USER32.dll", "CreatePopupMenu", &[]).0;
    let sub = p.call("USER32.dll", "CreatePopupMenu", &[]).0;
    p.m.write_bytes(TEXT, &wide("sub")).unwrap();
    p.call("USER32.dll", "AppendMenuW", &[popup, 0x10, sub, u64::from(TEXT)]);
    let size = p.size();
    p.show("mi-new-menu", menu, ALL, size);
    p.show("mi-new-popup", popup, ALL, size);
    p.show("mi-new-nomask", popup, 0, size);
    p.set("mi-set-style", popup, 0x10, size);
    p.show("mi-get-all", popup, ALL, size);
    p.set("mi-set-rest", popup, 0xF, size);
    p.show("mi-get-all2", popup, ALL, size);
    p.show("mi-get-style-only", popup, 0x10, size);
    p.show("mi-get-help-only", popup, 0x4, size);
    p.show("mi-sub-before", sub, 0x12, size);
    p.set("mi-set-apply", popup, 0x8000_0012, size);
    p.show("mi-sub-after", sub, 0x16, size);
    p.set("mi-set-size0", popup, 0x10, 0);
    p.set("mi-set-size-big", popup, 0x10, size + 4);
    p.set("mi-set-size-small", popup, 0x10, size - 4);
    p.show("mi-get-size0", popup, 0x10, 0);
    p.show("mi-get-size-big", popup, 0x10, size + 4);
    p.set("mi-set-badmenu", 0x1234, 0x10, size);
    p.show("mi-get-badmenu", 0x1234, 0x10, size);
    p.set("mi-set-badmask", popup, 0x40, size);
    let (r, e) = p.call("USER32.dll", "SetMenuInfo", &[popup, 0]);
    writeln!(p.out, "mi-set-null ret={r} gle={e}").unwrap();
    let (r, e) = p.call("USER32.dll", "GetMenuInfo", &[popup, 0]);
    writeln!(p.out, "mi-get-null ret={r} gle={e}").unwrap();

    p.m.write_bytes(FILE, &wide("C:\\api1914.txt")).unwrap();
    p.m.write_bytes(DIR, &wide("C:\\")).unwrap();
    let h = p.call("KERNEL32.dll", "CreateFileW", &[u64::from(FILE), 0xC000_0000, 7, 0, 2, 0, 0]).0;
    let folder = p.call("KERNEL32.dll", "CreateFileW", &[u64::from(DIR), 0x8000_0000, 7, 0, 3, 0x0200_0000, 0]).0;
    let event = p.call("KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0]).0;
    p.call("KERNEL32.dll", "GetVolumeInformationW", &[u64::from(DIR), u64::from(RNAME), 64, u64::from(NUMBERS + 0x10), u64::from(NUMBERS + 0x14), u64::from(NUMBERS + 0x18), u64::from(RFS), 64]);
    let (r, e) = p.call("KERNEL32.dll", "GetVolumeInformationByHandleW", &[h, u64::from(NAME), 64, u64::from(NUMBERS), u64::from(NUMBERS + 4), u64::from(NUMBERS + 8), u64::from(FS), 64]);
    let same = |p: &mut Process, a: u32, b: u32| u32::from(p.m.read_u32(a).unwrap() == p.m.read_u32(b).unwrap());
    let (name, fs) = (u32::from(p.text_at(NAME) == p.text_at(RNAME)), u32::from(p.text_at(FS) == p.text_at(RFS)));
    let (serial, max, flags) = (same(p, NUMBERS, NUMBERS + 0x10), same(p, NUMBERS + 4, NUMBERS + 0x14), same(p, NUMBERS + 8, NUMBERS + 0x18));
    writeln!(p.out, "vol-file-same ret={r} gle={e} name={name} serial={serial} max={max} flags={flags} fs={fs}").unwrap();
    let fs_len = p.text_at(RFS).encode_utf16().count() as u32;
    p.vol("vol-file", h, 64, 64, false);
    p.vol("vol-folder", folder, 64, 64, false);
    p.vol("vol-file-nulls", h, 0, 0, true);
    p.vol("vol-file-fs-small", h, 64, 2, false);
    p.vol("vol-file-fs-exact", h, 64, fs_len, false);
    p.vol("vol-file-fs-fit", h, 64, fs_len + 1, false);
    p.vol("vol-event", event, 64, 64, false);
    let invalid = if p.x64 { u64::MAX } else { u64::from(u32::MAX) };
    p.vol("vol-invalid", invalid, 64, 64, false);
    p.vol("vol-null", 0, 64, 64, false);
    p.call("KERNEL32.dll", "CloseHandle", &[h]);
    core::mem::take(&mut p.out)
}

/// Windows' line as OTW prints it: its drive's label and file system,
/// a 32-bit process's dwMenuData.
fn expected(line: &str, x64: bool) -> String {
    let line = line.replace("name=Windows", "name=OTW").replace("fs=NTFS", "fs=FAT32");
    if x64 { line } else { line.replace("data=0xabababababababab", "data=0xabababab") }
}

fn replay(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "api1914-64" } else { "api1914-32" });
    let (ctx, m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
    let mut p = Process { ctx, m, x64, out: String::new(), gray: 0 };
    let out = api1914(&mut p);
    let differ: Vec<String> = out.lines().zip(WINDOWS.lines()).filter(|(o, w)| *o != expected(w, x64)).map(|(o, w)| format!("OTW {o} / Windows {w}")).collect();
    assert!(differ.is_empty(), "{}", differ.join("\n"));
    assert_eq!(out.lines().count(), WINDOWS.lines().count());
}

/// Sublime Text's other import OTW lacked: SHAddToRecentDocs, a void
/// call OTW answers (and keeps no list for), in both widths.
#[test]
fn sublime_texts_add_to_recent_docs_is_answered() {
    for x64 in [false, true] {
        let (ctx, m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
        let mut p = Process { ctx, m, x64, out: String::new(), gray: 0 };
        p.m.write_bytes(TEXT, &wide("C:\\a.txt")).unwrap();
        // SHARD_PATHW
        assert_eq!(p.call("SHELL32.dll", "SHAddToRecentDocs", &[3, u64::from(TEXT)]).0, 0);
    }
}

#[test]
fn menu_info_and_volume_by_handle_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn menu_info_and_volume_by_handle_in_a_64_bit_process_as_on_windows() {
    replay(true);
}
