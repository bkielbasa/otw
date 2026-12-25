//! `vsc2197.c ntdel`'s NtDeleteKey calls made again in a 32-bit and a
//! 64-bit process and compared with what Windows printed
//! (`nt6/testdata/vsc2197-windows.txt`, run 51809591962; Server 2025 and
//! 2022, x86 and x64 the same). Not replayed: a handle opened without
//! DELETE access (OTW's open keys do not keep their access), the
//! HKLM lines (the probe's own set-up) and ADVAPI32's answers for a
//! deleted key's handles (#2209).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("nt6/testdata/vsc2197-windows.txt");

const PATH: u32 = 0x1_0000;
const CHILD: u32 = 0x1_0100;
const VALUE: u32 = 0x1_0200;
const DATA: u32 = 0x1_0280;
const OUT: u32 = 0x1_0300;
const COUNT: u32 = 0x1_0310;
const HKCU: u32 = 0x8000_0001;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
}

impl Probe {
    fn api(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn text(&mut self, at: u32, text: &str) -> u32 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        at
    }

    fn create(&mut self, parent: u32, name: u32) -> (u32, u32) {
        let r = self.api("ADVAPI32.dll", "RegCreateKeyExW", &[parent, name, 0, 0, 0, 0xF003F, 0, OUT, 0]);
        (r, self.m.read_u32(OUT).unwrap())
    }

    fn open(&mut self, parent: u32, name: u32) -> (u32, u32) {
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.api("ADVAPI32.dll", "RegOpenKeyExW", &[parent, name, 0, 0x2_0019, OUT]);
        (r, self.m.read_u32(OUT).unwrap())
    }

    fn delete(&mut self, key: u32) -> String {
        let status = call(&self.ctx, &mut self.m, "NtDeleteKey", &[u64::from(key)]).unwrap().wide.unwrap() as u32;
        if status == 0 { "status 0".into() } else { format!("status {status:#x}") }
    }

    /// RegQueryInfoKeyW's answer and the subkeys it counts.
    fn subkeys(&mut self, key: u32) -> (u32, u32) {
        self.m.write_u32(COUNT, 99).unwrap();
        let r = self.api("ADVAPI32.dll", "RegQueryInfoKeyW", &[key, 0, 0, 0, COUNT, 0, 0, 0, 0, 0, 0, 0]);
        (r, self.m.read_u32(COUNT).unwrap())
    }

    fn set(&mut self, key: u32) -> u32 {
        self.m.write_u32(DATA, 1).unwrap();
        self.api("ADVAPI32.dll", "RegSetValueExW", &[key, VALUE, 0, 4, DATA, 4])
    }
}

fn windows(bits: &str, case: &str) -> String {
    let prefix = format!("2025 {bits} ntdel {case}: ");
    let line = WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string();
    for version in ["2022"] {
        let other = format!("{version} {bits} ntdel {case}: ");
        let theirs = WINDOWS.lines().find_map(|l| l.strip_prefix(other.as_str()));
        assert_eq!(theirs, Some(line.as_str()), "Server {version} the same");
    }
    line
}

fn replay(wide: bool) {
    let bits = if wide { "x64" } else { "x86" };
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = wide;
    let mut p = Probe { ctx, m: Sparse::new(if wide { 8 } else { 4 }) };
    // (Each test its own key: the registry is the whole run's, and the
    // two tests run side by side.)
    let path = p.text(PATH, &format!("Software\\otw-vsc2197-unit-{bits}"));
    let child = p.text(CHILD, "child");
    p.text(VALUE, "v");
    let (_, k) = p.create(HKCU, path);
    let (_, sub) = p.create(k, child);
    assert_eq!(p.set(k), 0);
    assert_eq!(p.delete(k), windows(bits, "with-subkey"));
    assert_eq!(p.delete(sub), windows(bits, "subkey"));
    // (Windows' ADVAPI32 answers ERROR_KEY_DELETED for a deleted key's
    // handles, its query, set and create under it; OTW's says
    // ERROR_INVALID_HANDLE there, #2209. Not replayed.)
    assert_eq!(p.delete(sub), windows(bits, "subkey-again"));
    assert_eq!(format!("ret {}", p.open(k, child).0), windows(bits, "open-deleted-by-name"));
    // Made again; one handle deletes it.
    let _ = p.create(k, child);
    let (_, other) = p.open(k, child);
    assert_eq!(p.delete(other), windows(bits, "delete-access-only"));
    let (r, n) = p.subkeys(k);
    assert_eq!(format!("ret {r} subkeys {n}"), windows(bits, "parent-subkeys"));
    assert_eq!(p.delete(k), windows(bits, "parent-with-value"));
    assert_eq!(p.delete(0), windows(bits, "null"));
    assert_eq!(p.delete(HKCU), windows(bits, "predefined-hkcu"));
    let event = p.api("KERNEL32.dll", "CreateEventW", &[0, 0, 0, 0]);
    assert_eq!(p.delete(event), windows(bits, "event"));
}

#[test]
fn nt_delete_key_deletes_a_key_without_subkeys_as_on_windows_in_a_32_bit_process() {
    replay(false);
}

#[test]
fn nt_delete_key_deletes_a_key_without_subkeys_as_on_windows_in_a_64_bit_process() {
    replay(true);
}
