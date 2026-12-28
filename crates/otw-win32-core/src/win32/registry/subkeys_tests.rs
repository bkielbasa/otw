//! Which calls delete a key with subkeys (#2279): RegDeleteKey,
//! RegDeleteKeyEx, RegDeleteKeyTransacted and NtDeleteKey refuse it and it
//! stays whole (`key2209.c`, `testdata/key2209-windows.txt`);
//! RegDeleteTree and SHDeleteKey take the tree. In a 64-bit and a 32-bit
//! process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::testing::{drive, user, HKCU};
use super::{key_exists, ACCESS_DENIED, NOT_FOUND, SUCCESS};
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/key2209-windows.txt");
const STATUS_CANNOT_DELETE: u32 = 0xC000_0121;
const TEXT: u32 = 0x1_0000;
const OUT: u32 = 0x2_0000;
/// The test user's key the tests work in, as stored.
const UNDER: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Otw2279";

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    /// A process of a program that needs Windows NT, or (`nt` false) one
    /// told it runs on Windows 95.
    fn new(wide: bool, nt: bool) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.needs_nt = nt;
            shared.x64 = wide;
            shared.token = user(1000, false);
            shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        }
        Self { ctx, m: Sparse::new(if wide { 8 } else { 4 }) }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let outcome = crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    fn adv(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("ADVAPI32.dll", name, args)
    }

    /// `text` as the function `name` (ending in A or W) takes it.
    fn text(&mut self, name: &str, text: &str) -> u32 {
        let bytes: Vec<u8> = if name.ends_with('W') {
            text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            text.bytes().chain([0]).collect()
        };
        self.m.write_bytes(TEXT, &bytes).unwrap();
        TEXT
    }

    fn create(&mut self, path: &str) -> u32 {
        let at = self.text("W", path);
        assert_eq!(self.adv("RegCreateKeyExW", &[HKCU, at, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
        self.m.read_u32(OUT).unwrap()
    }

    /// `Software\Otw2279\{name}` with a subkey that has a subkey.
    fn tree(&mut self, name: &str) {
        let key = self.create(&format!("Software\\Otw2279\\{name}\\sub\\deep"));
        self.adv("RegCloseKey", &[key]);
    }

    fn info(&mut self, key: u32) -> u32 {
        self.adv("RegQueryInfoKeyW", &[key, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    }

    fn nt_delete(&mut self, name: &str, key: u32) -> u32 {
        let outcome = crate::win32::ntkey::call(&self.ctx, &mut self.m, name, &[u64::from(key)]);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap() as u32
    }

    /// Delete `Software\Otw2279\{name}` with the function `function`.
    fn delete(&mut self, function: &str, name: &str) -> u32 {
        let path = format!("Software\\Otw2279\\{name}");
        if function.ends_with("DeleteKey") && (function.starts_with("Nt") || function.starts_with("Zw")) {
            let key = self.create_existing(&path);
            return self.nt_delete(function, key);
        }
        let at = self.text(function, &path);
        match function.trim_end_matches(['A', 'W']) {
            "RegDeleteKey" | "RegDeleteTree" => self.adv(function, &[HKCU, at]),
            "RegDeleteKeyEx" => self.adv(function, &[HKCU, at, 0, 0]),
            "SHDeleteKey" => self.call("SHLWAPI.dll", function, &[HKCU, at]),
            "RegDeleteKeyTransacted" => {
                let transaction = self.call("KTMW32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0]);
                let status = self.adv(function, &[HKCU, at, 0, 0, transaction, 0]);
                assert_eq!(self.call("KTMW32.dll", "CommitTransaction", &[transaction]), 1);
                self.call("KERNEL32.dll", "CloseHandle", &[transaction]);
                status
            }
            _ => panic!("{function}"),
        }
    }

    fn create_existing(&mut self, path: &str) -> u32 {
        let at = self.text("W", path);
        assert_eq!(self.adv("RegOpenKeyExW", &[HKCU, at, 0, 0xF003F, OUT]), SUCCESS, "{path}");
        self.m.read_u32(OUT).unwrap()
    }
}

const ONE_KEY: [&str; 8] = [
    "RegDeleteKeyA",
    "RegDeleteKeyW",
    "RegDeleteKeyExA",
    "RegDeleteKeyExW",
    "RegDeleteKeyTransactedA",
    "RegDeleteKeyTransactedW",
    "NtDeleteKey",
    "ZwDeleteKey",
];
const TREE: [&str; 4] = ["RegDeleteTreeA", "RegDeleteTreeW", "SHDeleteKeyA", "SHDeleteKeyW"];

fn on_a_drive(tag: &str, test: impl FnOnce()) {
    let root = drive(tag);
    test();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_key_with_subkeys_stays_whole() {
    on_a_drive("subkeys-stay", || {
        for wide in [false, true] {
            let mut p = Process::new(wide, true);
            for function in ONE_KEY {
                p.tree(function);
                let refused = if function.ends_with("DeleteKey") && !function.starts_with("Reg") { STATUS_CANNOT_DELETE } else { ACCESS_DENIED };
                assert_eq!(p.delete(function, function), refused, "{function} {wide}");
                assert!(key_exists(&format!("{UNDER}\\{function}\\sub\\deep")), "{function} {wide}");
            }
        }
    });
}

#[test]
fn an_empty_key_goes() {
    on_a_drive("subkeys-empty", || {
        for wide in [false, true] {
            let mut p = Process::new(wide, true);
            for function in ONE_KEY {
                let key = p.create(&format!("Software\\Otw2279\\{function}"));
                p.adv("RegCloseKey", &[key]);
                assert_eq!(p.delete(function, function), SUCCESS, "{function} {wide}");
                assert!(!key_exists(&format!("{UNDER}\\{function}")), "{function} {wide}");
            }
        }
    });
}

#[test]
fn the_tree_calls_take_what_is_under_the_key() {
    on_a_drive("subkeys-tree", || {
        for wide in [false, true] {
            let mut p = Process::new(wide, true);
            for function in TREE {
                p.tree(function);
                assert_eq!(p.delete(function, function), SUCCESS, "{function} {wide}");
                assert!(!key_exists(&format!("{UNDER}\\{function}")), "{function} {wide}");
                assert_eq!(p.delete(function, function), NOT_FOUND, "{function} {wide}");
            }
        }
    });
}

/// NSIS and Visual C++ 6 programs are subsystem 4.0: told they run on
/// Windows 95, and still refused.
#[test]
fn a_program_told_windows_95_is_refused_too() {
    on_a_drive("subkeys-95", || {
        let mut p = Process::new(false, false);
        for function in ["RegDeleteKeyA", "RegDeleteKeyExA"] {
            p.tree(function);
            assert_eq!(p.delete(function, function), ACCESS_DENIED, "{function}");
            assert!(key_exists(&format!("{UNDER}\\{function}\\sub\\deep")), "{function}");
        }
    });
}

/// The probe's lines of a key with a subkey.
#[test]
fn a_key_with_a_subkey_is_answered_as_windows_answers() {
    on_a_drive("subkeys-probe", || {
        for wide in [false, true] {
            let mut p = Process::new(wide, true);
            let base = p.create("Software\\OTW2279");
            let with_sub = p.create("Software\\OTW2279\\k3s");
            let sub = p.create("Software\\OTW2279\\k3s\\sub");
            p.adv("RegCloseKey", &[sub]);
            let status = p.nt_delete("NtDeleteKey", with_sub);
            let info = p.info(with_sub);
            let at = p.text("W", "k3s");
            let deleted = p.adv("RegDeleteKeyW", &[base, at]);
            for line in [
                format!("ntdll NtDeleteKey of a key with a subkey: {status:08x}"),
                format!("ntdll a key with a subkey RegQueryInfoKeyW: {info}"),
                format!("ntdll RegDeleteKeyW of a key with a subkey: {deleted}"),
            ] {
                assert!(WINDOWS.lines().any(|l| l == line), "{wide}: {line}");
            }
        }
    });
}
