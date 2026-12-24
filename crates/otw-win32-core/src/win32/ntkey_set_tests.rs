//! `netapi1988.c`'s NtSetValueKey calls made again in a 32-bit and a
//! 64-bit process and compared with what Windows printed
//! (`testdata/ntset1988-windows.txt`, run 51639852008, Server 2025; x86
//! and x64 the same). Not replayed: a string set without its terminator
//! or of an odd size (OTW keeps strings with their terminator) and a
//! key opened for reading only (OTW's open keys do not keep their
//! access).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/ntset1988-windows.txt");
const NOT_REPLAYED: [&str; 3] = ["sz-no-nul", "sz-odd", "read-only-handle"];

const USTR: u32 = 0x1_0000;
const NAME: u32 = 0x1_0100;
const DATA: u32 = 0x1_0200;
const OUT: u32 = 0x1_0300;
const KIND: u32 = 0x1_0310;
const SIZE: u32 = 0x1_0320;
const BACK: u32 = 0x1_0400;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    lines: Vec<String>,
}

impl Probe {
    fn advapi(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, "ADVAPI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn text(&mut self, at: u32, text: &str) -> u32 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        at
    }

    /// The probe's `set`: NtSetValueKey of a UNICODE_STRING of `length`
    /// bytes of `name` (None: no UNICODE_STRING), then the value read
    /// back with RegQueryValueExW.
    #[allow(clippy::too_many_arguments)]
    fn set(&mut self, label: &str, key: u32, name: Option<&str>, length: u16, title: u32, kind: u32, data: Option<&[u8]>, size: u32) {
        let ptr = self.m.ptr_size();
        let mut ustr = 0;
        if let Some(name) = name {
            self.text(NAME, name);
            self.m.write_bytes(USTR, &[length.to_le_bytes(), length.to_le_bytes()].concat()).unwrap();
            self.m.write_bytes(USTR + ptr, &u64::from(NAME).to_le_bytes()[..ptr as usize]).unwrap();
            ustr = USTR;
        }
        let mut at = 0;
        if let Some(data) = data {
            self.m.write_bytes(DATA, data).unwrap();
            at = DATA;
        }
        let args = [key, ustr, title, kind, at, size].map(u64::from);
        let status = call(&self.ctx, &mut self.m, "NtSetValueKey", &args).unwrap().wide.unwrap() as u32;
        let mut line = format!("NtSetValueKey {label} st=0x{status:08X}");
        if status == 0 && name.is_some() && key != 0 && key != 0x8000_0001 {
            let units: Vec<u16> = name.unwrap().encode_utf16().take(usize::from(length / 2)).collect();
            self.text(NAME, &String::from_utf16_lossy(&units));
            self.m.write_bytes(BACK, &[0xCC; 64]).unwrap();
            self.m.write_u32(KIND, 0xDEAD).unwrap();
            self.m.write_u32(SIZE, 64).unwrap();
            let query = self.advapi("RegQueryValueExW", &[key, NAME, 0, KIND, BACK, SIZE]);
            let (kind, got) = (self.m.read_u32(KIND).unwrap(), self.m.read_u32(SIZE).unwrap());
            let back: String = self.m.read_bytes(BACK, got as usize).unwrap().iter().map(|b| format!("{b:02X}")).collect();
            line += &format!(" query={query} type={kind:#x} size={got} data={back}");
        }
        self.lines.push(line);
    }
}

fn run(wide: bool) -> Vec<String> {
    let _drive = crate::win32::crt::TestDir::drive(&format!("ntset1988{}", if wide { "w" } else { "n" }));
    ::std::fs::create_dir_all(_drive.join("WINDOWS")).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().needs_nt = true;
    let mut p = Probe { ctx, m: Sparse::new(if wide { 8 } else { 4 }), lines: Vec::new() };
    let path = p.text(NAME, "Software\\OtwProbe1988");
    assert_eq!(p.advapi("RegCreateKeyExW", &[0x8000_0001, path, 0, 0, 0, 0xF003F, 0, OUT, 0]), 0);
    let key = p.m.read_u32(OUT).unwrap();
    let hi: Vec<u8> = "hi\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let four = 4u32.to_le_bytes();
    p.set("sz-with-nul", key, Some("a"), 2, 0, 1, Some(&hi), 6);
    p.set("dword", key, Some("d"), 2, 0, 4, Some(&four), 4);
    p.set("dword-short", key, Some("e"), 2, 0, 4, Some(&four), 2);
    p.set("odd-type", key, Some("f"), 2, 0, 0x12345, Some(&four), 4);
    p.set("title-index", key, Some("g"), 2, 7, 3, Some(&four), 4);
    p.set("empty-data-null", key, Some("h"), 2, 0, 3, None, 0);
    p.set("null-data-size4", key, Some("i"), 2, 0, 3, None, 4);
    p.set("default", key, Some(""), 0, 0, 1, Some(&hi), 6);
    p.set("name-odd-length", key, Some("jk"), 3, 0, 4, Some(&four), 4);
    p.set("name-backslash", key, Some("l\\m"), 6, 0, 4, Some(&four), 4);
    p.set("name-not-terminated", key, Some("nopq"), 2, 0, 4, Some(&four), 4);
    p.set("replace-kind", key, Some("a"), 2, 0, 4, Some(&four), 4);
    p.set("null-name", key, None, 0, 0, 4, Some(&four), 4);
    p.set("null-handle", 0, Some("a"), 2, 0, 4, Some(&four), 4);
    p.set("hkcu", 0x8000_0001, Some("a"), 2, 0, 4, Some(&four), 4);
    // (The probe's "b" and "c" are not replayed: their values stand in.)
    p.set("-", key, Some("b"), 2, 0, 4, Some(&four), 4);
    p.set("-", key, Some("c"), 2, 0, 4, Some(&four), 4);
    p.lines.pop();
    p.lines.pop();
    p.m.write_u32(OUT, 0xDEAD).unwrap();
    assert_eq!(p.advapi("RegQueryInfoKeyW", &[key, 0, 0, 0, 0, 0, 0, OUT, 0, 0, 0, 0]), 0);
    let values = p.m.read_u32(OUT).unwrap();
    p.lines.push(format!("values={values}"));
    p.lines
}

fn compare(wide: bool) {
    let ours = run(wide);
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| !NOT_REPLAYED.iter().any(|n| l.starts_with(&format!("NtSetValueKey {n} ")))).collect();
    for (at, (o, w)) in ours.iter().zip(&windows).enumerate() {
        assert_eq!(o, w, "line {} ({}-bit)", at + 1, if wide { 64 } else { 32 });
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn nt_set_value_key_sets_as_on_windows_in_a_64_bit_process() {
    compare(true);
}

#[test]
fn nt_set_value_key_sets_as_on_windows_in_a_32_bit_process() {
    compare(false);
}
