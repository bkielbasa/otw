//! `scripts/windows-oracle/key2209.c`'s calls made again in a 64-bit and a
//! 32-bit process, its lines printed as the probe prints them and compared
//! with what Windows printed (`testdata/key2209-windows.txt`, Server 2025
//! 64-bit; 32-bit and Server 2022 the same). Left out, as OTW does not
//! have them: NtDeleteKey (the `ntdll` section, and the lines of `itself`
//! that call it), NtDeleteValueKey, NtFlushKey, NtQueryObject of a key and
//! NtQueryKey's class 8.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{user, HKCU};
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/key2209-windows.txt");
const HKCR: u32 = 0x8000_0000;
const BASE: &str = "Software\\OTW2209Probe";
const CLS: &str = "Software\\Classes\\OTW2209.cls";
const CLS2: &str = "Software\\Classes\\OTW2209.cls2";
const CLSID_KEY: &str = "Software\\Classes\\CLSID\\{02209AAA-0000-4000-8000-0000000022F9}";
const CLSID_KEY32: &str = "Software\\Classes\\WOW6432Node\\CLSID\\{02209AAA-0000-4000-8000-0000000022F9}";
const ALL: u32 = 0xF003F;
const READ: u32 = 0x20019;
const WOW64_64: u32 = 0x100;
const WOW64_32: u32 = 0x200;
const NAMES: u32 = 1;
const LAST_SET: u32 = 4;

/// Where the calls' strings, buffers and outs go.
const TEXT: u32 = 0x1_0000;
const TEXT2: u32 = 0x1_0400;
const BUF: u32 = 0x2_0000;
const SIZE: u32 = 0x2_1000;
const KIND: u32 = 0x2_1010;
const OUT: u32 = 0x2_1020;
const DATA: u32 = 0x2_1040;
const USTR: u32 = 0x2_2000;
const OATTR: u32 = 0x2_3000;

/// What OTW does not have.
fn left_out(line: &str) -> bool {
    line.starts_with("ntdll ")
        || line.starts_with("pointer size")
        || ["NtDeleteKey", "NtDeleteValueKey", "NtFlushKey", "NtQueryObject", "NtQueryKey 8"].iter().any(|name| line.contains(name))
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
    lines: Vec<String>,
}

impl Process {
    fn new(wide: bool) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.needs_nt = true;
            shared.x64 = wide;
            shared.token = user(1000, false);
            shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        }
        Self { ctx, m: Sparse::new(if wide { 8 } else { 4 }), lines: Vec::new() }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let outcome = crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    fn adv(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("ADVAPI32.dll", name, args)
    }

    fn nt(&mut self, name: &str, args: &[u32]) -> u32 {
        let whole: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = crate::win32::ntkey::call(&self.ctx, &mut self.m, name, &whole).or_else(|| crate::win32::ntnative::call(&self.ctx, &mut self.m, name, &whole));
        outcome.unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap() as u32
    }

    fn text_at(&mut self, at: u32, text: &str) -> u32 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        at
    }

    fn text(&mut self, text: &str) -> u32 {
        self.text_at(TEXT, text)
    }

    /// The probe's `W`: a Win32 error.
    fn w(&mut self, s: &str, what: &str, r: u32) {
        self.lines.push(format!("{s} {what}: {r}"));
    }

    /// The probe's `N`: an NTSTATUS.
    fn n(&mut self, s: &str, what: &str, status: u32) {
        self.lines.push(format!("{s} {what}: {status:08x}"));
    }

    fn event(&mut self) -> u32 {
        self.call("KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0])
    }

    fn state(&mut self, event: u32) -> &'static str {
        crate::win32::registry::notify::drain();
        if self.call("KERNEL32.dll", "WaitForSingleObject", &[event, 0]) == 0 { "set" } else { "unset" }
    }

    fn out(&mut self) -> u32 {
        self.m.read_u32(OUT).unwrap()
    }

    fn create(&mut self, parent: u32, name: &str, access: u32) -> (u32, u32) {
        let at = self.text(name);
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.adv("RegCreateKeyExW", &[parent, at, 0, 0, 0, access, 0, OUT, KIND]);
        (r, self.out())
    }

    fn open(&mut self, parent: u32, name: &str, access: u32) -> (u32, u32) {
        let at = self.text(name);
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.adv("RegOpenKeyExW", &[parent, at, 0, access, OUT]);
        (r, self.out())
    }

    fn set(&mut self, key: u32, name: &str, value: u32) -> u32 {
        let at = self.text(name);
        self.m.write_u32(DATA, value).unwrap();
        self.adv("RegSetValueExW", &[key, at, 0, 4, DATA, 4])
    }

    fn close(&mut self, key: u32) -> u32 {
        self.adv("RegCloseKey", &[key])
    }

    fn delete(&mut self, parent: u32, name: &str) -> u32 {
        let at = self.text(name);
        self.adv("RegDeleteKeyW", &[parent, at])
    }

    fn delete_tree(&mut self, parent: u32, name: Option<&str>) -> u32 {
        let at = name.map_or(0, |name| self.text(name));
        self.adv("RegDeleteTreeW", &[parent, at])
    }

    fn query(&mut self, key: u32, name: &str) -> u32 {
        let at = self.text(name);
        self.m.write_u32(SIZE, 64).unwrap();
        self.adv("RegQueryValueExW", &[key, at, 0, KIND, BUF, SIZE])
    }

    /// The probe's `make`.
    fn make(&mut self, name: &str, sub: bool) -> u32 {
        let (_, key) = self.create(HKCU, &format!("{BASE}\\{name}"), ALL);
        self.set(key, "v", 1);
        if sub {
            let (_, child) = self.create(key, "sub", ALL);
            self.set(child, "v", 1);
            let (_, deep) = self.create(child, "deep", ALL);
            self.close(deep);
            self.close(child);
        }
        key
    }

    fn open_base(&mut self) -> u32 {
        self.create(HKCU, BASE, ALL).1
    }

    /// The probe's `info`.
    fn info(&mut self, key: u32) -> u32 {
        self.adv("RegQueryInfoKeyW", &[key, 0, 0, 0, OUT, 0, 0, KIND, 0, 0, 0, 0])
    }

    fn notify(&mut self, key: u32, subtree: bool, filter: u32, event: u32) -> u32 {
        self.adv("RegNotifyChangeKeyValue", &[key, u32::from(subtree), filter, event, 1])
    }

    /// The probe's `reads`.
    fn reads(&mut self, s: &str, h: u32) {
        let e = self.event();
        let r = self.query(h, "v");
        self.w(s, "RegQueryValueExW v", r);
        let r = self.query(h, "nope");
        self.w(s, "RegQueryValueExW missing", r);
        let v = self.text("v");
        self.m.write_u32(SIZE, 0).unwrap();
        let r = self.adv("RegQueryValueExW", &[h, v, 0, 0, 0, SIZE]);
        self.w(s, "RegQueryValueExW size only", r);
        let r = self.adv("RegQueryValueExW", &[h, v, 0, 0, 0, 0]);
        self.w(s, "RegQueryValueExW nothing asked", r);
        // RegGetValueW(key, subkey, value, RRF_RT_ANY, &type, data, &size).
        self.m.write_u32(SIZE, 64).unwrap();
        let r = self.adv("RegGetValueW", &[h, 0, v, 0xFFFF, 0, BUF, SIZE]);
        self.w(s, "RegGetValueW v", r);
        let sub = self.text_at(TEXT2, "sub");
        self.m.write_u32(SIZE, 64).unwrap();
        let r = self.adv("RegGetValueW", &[h, sub, v, 0xFFFF, 0, BUF, SIZE]);
        self.w(s, "RegGetValueW sub v", r);
        self.m.write_u32(SIZE, 64).unwrap();
        let r = self.adv("RegQueryValueW", &[h, 0, BUF, SIZE]);
        self.w(s, "RegQueryValueW", r);
        self.m.write_u32(SIZE, 64).unwrap();
        let r = self.adv("RegQueryValueW", &[h, sub, BUF, SIZE]);
        self.w(s, "RegQueryValueW sub", r);
        for index in [0, 9] {
            self.m.write_u32(SIZE, 64).unwrap();
            let r = self.adv("RegEnumValueW", &[h, index, BUF, SIZE, 0, 0, 0, 0]);
            self.w(s, &format!("RegEnumValueW {index}"), r);
        }
        for index in [0, 9] {
            self.m.write_u32(SIZE, 64).unwrap();
            let r = self.adv("RegEnumKeyExW", &[h, index, BUF, SIZE, 0, 0, 0, 0]);
            self.w(s, &format!("RegEnumKeyExW {index}"), r);
        }
        let r = self.adv("RegEnumKeyW", &[h, 0, BUF, 64]);
        self.w(s, "RegEnumKeyW 0", r);
        let r = self.info(h);
        self.w(s, "RegQueryInfoKeyW", r);
        let r = self.adv("RegQueryInfoKeyW", &[h, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.w(s, "RegQueryInfoKeyW nothing asked", r);
        for (what, name) in [("sub", Some("sub")), ("missing", Some("nope")), ("empty name", Some("")), ("no name", None)] {
            let at = name.map_or(0, |name| self.text(name));
            self.m.write_u32(OUT, 0).unwrap();
            let r = self.adv("RegOpenKeyExW", &[h, at, 0, READ, OUT]);
            self.w(s, &format!("RegOpenKeyExW {what}"), r);
            let k = self.out();
            if k != 0 && k != h {
                self.close(k);
            }
        }
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.adv("RegOpenKeyW", &[h, 0, OUT]);
        let k = self.out();
        self.lines.push(format!("{s} RegOpenKeyW no name: {r} {}", if k == h { "the same handle" } else if k != 0 { "another handle" } else { "none" }));
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.adv("RegOpenKeyW", &[h, sub, OUT]);
        self.w(s, "RegOpenKeyW sub", r);
        let k = self.out();
        if k != 0 {
            self.close(k);
        }
        self.m.write_u32(SIZE, 0).unwrap();
        let r = self.adv("RegGetKeySecurity", &[h, 1, 0, SIZE]);
        self.w(s, "RegGetKeySecurity size", r);
        let r = self.adv("RegFlushKey", &[h]);
        self.w(s, "RegFlushKey", r);
        let r = self.notify(h, false, 0x100, e);
        self.w(s, "RegNotifyChangeKeyValue bad filter", r);
        let r = self.notify(h, false, NAMES, 0);
        self.w(s, "RegNotifyChangeKeyValue no event", r);
        let r = self.notify(h, false, NAMES | LAST_SET, e);
        self.w(s, "RegNotifyChangeKeyValue", r);
        let state = self.state(e);
        self.lines.push(format!("{s} RegNotifyChangeKeyValue event: {state}"));
    }

    /// A UNICODE_STRING of `name` at `at`.
    fn ustr(&mut self, at: u32, name: &str) -> u32 {
        let ptr = self.m.ptr_size();
        let units = name.encode_utf16().count() as u16 * 2;
        let text = self.text_at(at + 0x40, name);
        self.m.write_bytes(at, &[units.to_le_bytes(), (units + 2).to_le_bytes()].concat()).unwrap();
        self.m.write_bytes(at + ptr, &u64::from(text).to_le_bytes()[..ptr as usize]).unwrap();
        at
    }

    /// OBJECT_ATTRIBUTES of `name` under `root`.
    fn attributes(&mut self, root: u32, name: &str) -> u32 {
        let ptr = self.m.ptr_size();
        let name = self.ustr(USTR + 0x200, name);
        self.m.write_bytes(OATTR, &[0; 48]).unwrap();
        self.m.write_u32(OATTR, 6 * ptr).unwrap();
        self.m.write_u32(OATTR + ptr, root).unwrap();
        self.m.write_u32(OATTR + 2 * ptr, name).unwrap();
        self.m.write_u32(OATTR + 3 * ptr, 0x40).unwrap();
        OATTR
    }

    /// The probe's `natives`, without what OTW does not have.
    fn natives(&mut self, s: &str, h: u32) {
        for class in [0, 1, 2, 3, 4, 5, 6, 7, 9] {
            let status = self.nt("NtQueryKey", &[h, class, BUF, 1024, SIZE]);
            self.n(s, &format!("NtQueryKey {class}"), status);
        }
        let status = self.nt("NtQueryKey", &[h, 0, BUF, 0, SIZE]);
        self.n(s, "NtQueryKey 0 no room", status);
        let status = self.nt("NtEnumerateKey", &[h, 0, 0, BUF, 1024, SIZE]);
        self.n(s, "NtEnumerateKey 0", status);
        let status = self.nt("NtEnumerateValueKey", &[h, 0, 0, BUF, 1024, SIZE]);
        self.n(s, "NtEnumerateValueKey 0", status);
        for (what, name) in [("v", "v"), ("missing", "nope")] {
            let name = self.ustr(USTR, name);
            let status = self.nt("NtQueryValueKey", &[h, name, 2, BUF, 1024, SIZE]);
            self.n(s, &format!("NtQueryValueKey {what}"), status);
        }
        for (what, name) in [("sub", "sub"), ("missing", "nope"), ("empty name", "")] {
            let attributes = self.attributes(h, name);
            self.m.write_bytes(OUT, &[0; 8]).unwrap();
            let status = self.nt("NtOpenKey", &[OUT, READ, attributes]);
            self.n(s, &format!("NtOpenKey {what}"), status);
            let k = self.out();
            if k != 0 {
                self.close(k);
            }
        }
        let e = self.event();
        let status = self.nt("NtNotifyChangeKey", &[h, e, 0, 0, BUF, NAMES, 0, 0, 0, 1]);
        self.n(s, "NtNotifyChangeKey", status);
        let state = self.state(e);
        self.lines.push(format!("{s} NtNotifyChangeKey event: {state}"));
        let name = self.ustr(USTR, "w");
        self.m.write_u32(DATA, 1).unwrap();
        let status = self.nt("NtSetValueKey", &[h, name, 0, 4, DATA, 4]);
        self.n(s, "NtSetValueKey w", status);
        let attributes = self.attributes(h, "made2");
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let status = self.nt("NtCreateKey", &[OUT, ALL, attributes, 0, 0, 0, KIND]);
        self.n(s, "NtCreateKey made2", status);
        let k = self.out();
        if k != 0 {
            self.close(k);
        }
    }

    /// The probe's `writes`.
    fn writes(&mut self, s: &str, h: u32) {
        let r = self.set(h, "w", 1);
        self.w(s, "RegSetValueExW w", r);
        let x = self.text_at(TEXT2, "x");
        let r = self.adv("RegSetValueW", &[h, 0, 1, x, 2]);
        self.w(s, "RegSetValueW", r);
        let name = self.text("sub3");
        let r = self.adv("RegSetValueW", &[h, name, 1, x, 2]);
        self.w(s, "RegSetValueW sub3", r);
        let value = self.text_at(TEXT2, "w");
        self.m.write_u32(DATA, 1).unwrap();
        let r = self.adv("RegSetKeyValueW", &[h, 0, value, 4, DATA, 4]);
        self.w(s, "RegSetKeyValueW own", r);
        let name = self.text("sub2");
        let r = self.adv("RegSetKeyValueW", &[h, name, value, 4, DATA, 4]);
        self.w(s, "RegSetKeyValueW sub2", r);
        let nope = self.text("nope");
        let r = self.adv("RegDeleteValueW", &[h, nope]);
        self.w(s, "RegDeleteValueW missing", r);
        let r = self.adv("RegDeleteValueW", &[h, value]);
        self.w(s, "RegDeleteValueW w", r);
        let r = self.adv("RegDeleteKeyValueW", &[h, 0, nope]);
        self.w(s, "RegDeleteKeyValueW missing", r);
        let (r, k) = self.create(h, "made", ALL);
        self.w(s, "RegCreateKeyExW made", r);
        if k != 0 {
            self.close(k);
        }
        let (r, k) = self.create(h, "", ALL);
        self.w(s, "RegCreateKeyExW empty name", r);
        if k != 0 && k != h {
            self.close(k);
        }
        let name = self.text("made");
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.adv("RegCreateKeyW", &[h, name, OUT]);
        self.w(s, "RegCreateKeyW made", r);
        let k = self.out();
        if k != 0 {
            self.close(k);
        }
        let r = self.delete(h, "nope");
        self.w(s, "RegDeleteKeyW missing", r);
        let nope = self.text("nope");
        let r = self.adv("RegDeleteKeyExW", &[h, nope, 0, 0]);
        self.w(s, "RegDeleteKeyExW missing", r);
        let r = self.delete_tree(h, Some("nope"));
        self.w(s, "RegDeleteTreeW missing", r);
        let r = self.adv("RegSetKeySecurity", &[h, 4, 0]);
        self.w(s, "RegSetKeySecurity", r);
        let (ok, copy) = self.duplicate(h);
        let error = self.ctx.shared.borrow().last_error;
        self.lines.push(format!("{s} DuplicateHandle: {ok} err {error}"));
        if ok != 0 {
            let r = self.info(copy);
            self.w(s, "duplicate RegQueryInfoKeyW", r);
            let r = self.close(copy);
            self.w(s, "duplicate RegCloseKey", r);
        }
    }

    fn duplicate(&mut self, h: u32) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let ok = self.call("KERNEL32.dll", "DuplicateHandle", &[u32::MAX, h, u32::MAX, OUT, 0, 0, 2]);
        (ok, self.out())
    }

    fn all(&mut self, s: &str, h: u32) {
        self.reads(s, h);
        self.natives(s, h);
        self.writes(s, h);
    }

    fn cleanup(&mut self) {
        for key in [BASE, CLS, CLS2] {
            self.delete_tree(HKCU, Some(key));
        }
        for (key, view) in [(CLSID_KEY, WOW64_64), (CLSID_KEY, WOW64_32), (CLSID_KEY32, WOW64_64)] {
            let at = self.text(key);
            self.adv("RegDeleteKeyExW", &[HKCU, at, view, 0]);
        }
    }

    fn through_parent(&mut self) {
        let s = "parent";
        let (base, base2, base3) = (self.open_base(), self.open_base(), self.open_base());
        let h = self.make("k1", false);
        let top = self.open(HKCU, "Software", READ).1;
        let other = self.open(base, "k1", ALL).1;
        let copy = self.duplicate(h).1;
        let (on_key, on_parent, on_parent_values, on_tree) = (self.event(), self.event(), self.event(), self.event());
        let r = self.notify(other, false, NAMES | LAST_SET, on_key);
        self.w(s, "notify on the key", r);
        let r = self.notify(base2, false, NAMES, on_parent);
        self.w(s, "notify on its parent, names", r);
        let r = self.notify(base3, false, LAST_SET, on_parent_values);
        self.w(s, "notify on its parent, values", r);
        let r = self.notify(top, true, NAMES, on_tree);
        self.w(s, "notify above with the subtree, names", r);
        let r = self.delete(base, "k1");
        self.w(s, "RegDeleteKeyW k1", r);
        let states = [self.state(on_key), self.state(on_parent), self.state(on_parent_values), self.state(on_tree)];
        self.lines.push(format!("{s} after the delete: the key's event {}, its parent's names {}, its parent's values {}, the subtree's {}", states[0], states[1], states[2], states[3]));
        let r = self.delete(base, "k1");
        self.w(s, "RegDeleteKeyW k1 again", r);
        let r = self.open(base, "k1", READ).0;
        self.w(s, "RegOpenKeyExW k1 by name", r);
        self.all(s, h);
        let r = self.info(other);
        self.w(s, "the other handle RegQueryInfoKeyW", r);
        self.call("KERNEL32.dll", "ResetEvent", &[on_key]);
        let r = self.notify(other, false, NAMES, on_key);
        self.w(s, "the other handle notify again", r);
        let state = self.state(on_key);
        self.lines.push(format!("{s} the other handle notify again event: {state}"));
        let r = self.info(copy);
        self.w(s, "the duplicate made before RegQueryInfoKeyW", r);
        // The key made again under the same name.
        let (r, again) = self.create(base, "k1", ALL);
        self.w(s, "RegCreateKeyExW k1 made again", r);
        let disposition = self.m.read_u32(KIND).unwrap();
        self.lines.push(format!("{s} made again disposition: {disposition}"));
        let r = self.set(again, "v2", 2);
        self.w(s, "new handle RegSetValueExW v2", r);
        let r = self.query(h, "v2");
        self.w(s, "old handle RegQueryValueExW v2", r);
        let r = self.info(h);
        self.w(s, "old handle RegQueryInfoKeyW", r);
        let r = self.set(h, "w", 2);
        self.w(s, "old handle RegSetValueExW", r);
        let r = self.info(copy);
        self.w(s, "the duplicate RegQueryInfoKeyW", r);
        let r = self.query(again, "v2");
        self.w(s, "new handle RegQueryValueExW v2", r);
        let r = self.query(again, "w");
        self.w(s, "new handle RegQueryValueExW w", r);
        let r = self.close(h);
        self.w(s, "old handle RegCloseKey", r);
        let r = self.close(h);
        self.w(s, "old handle RegCloseKey again", r);
        let r = self.close(other);
        self.w(s, "the other handle RegCloseKey", r);
        let r = self.close(copy);
        self.w(s, "the duplicate RegCloseKey", r);
        let r = self.info(again);
        self.w(s, "new handle RegQueryInfoKeyW", r);
        self.close(again);
        self.delete(base, "k1");
        for key in [base, base2, base3, top] {
            self.close(key);
        }
    }

    /// Without the lines that call NtDeleteKey.
    fn through_itself(&mut self) {
        let s = "itself";
        let base = self.open_base();
        let h = self.make("k2", false);
        let other = self.open(base, "k2", ALL).1;
        let r = self.delete(h, "");
        self.w(s, "RegDeleteKeyW empty name", r);
        let r = self.info(h);
        self.w(s, "RegQueryInfoKeyW", r);
        let r = self.info(other);
        self.w(s, "the other handle RegQueryInfoKeyW", r);
        let r = self.delete(h, "");
        self.w(s, "RegDeleteKeyW empty name again", r);
        let empty = self.text("");
        let r = self.adv("RegDeleteKeyExW", &[h, empty, 0, 0]);
        self.w(s, "RegDeleteKeyExW empty name again", r);
        let r = self.delete_tree(h, None);
        self.w(s, "RegDeleteTreeW no name", r);
        let r = self.delete(base, "k2");
        self.w(s, "RegDeleteKeyW k2 through its parent", r);
        let r = self.close(h);
        self.w(s, "RegCloseKey", r);
        self.close(other);
        self.close(base);
    }

    fn by_tree(&mut self) {
        let s = "tree";
        let base = self.open_base();
        let h = self.make("k4", true);
        let sub = self.open(h, "sub", ALL).1;
        let deep = self.open(h, "sub\\deep", ALL).1;
        let r = self.delete_tree(base, Some("k4"));
        self.w(s, "RegDeleteTreeW k4", r);
        let r = self.info(h);
        self.w(s, "the key RegQueryInfoKeyW", r);
        let r = self.info(sub);
        self.w(s, "its subkey RegQueryInfoKeyW", r);
        let r = self.info(deep);
        self.w(s, "the key under that RegQueryInfoKeyW", r);
        let r = self.query(sub, "v");
        self.w(s, "its subkey RegQueryValueExW v", r);
        let r = self.open(h, "sub", READ).0;
        self.w(s, "RegOpenKeyExW sub under the key", r);
        for key in [h, sub, deep] {
            self.close(key);
        }
        // Without a name: what is under the key goes, the key stays.
        let h = self.make("k4b", true);
        let sub = self.open(h, "sub", ALL).1;
        let deep = self.open(h, "sub\\deep", ALL).1;
        let r = self.delete_tree(h, None);
        self.w(s, "RegDeleteTreeW no name", r);
        let r = self.info(h);
        self.w(s, "cleared: the key RegQueryInfoKeyW", r);
        let r = self.query(h, "v");
        self.w(s, "cleared: the key RegQueryValueExW v", r);
        let r = self.info(sub);
        self.w(s, "cleared: its subkey RegQueryInfoKeyW", r);
        let r = self.info(deep);
        self.w(s, "cleared: the key under that RegQueryInfoKeyW", r);
        let (r, again) = self.create(h, "sub", ALL);
        self.w(s, "cleared: RegCreateKeyExW sub again", r);
        let r = self.info(sub);
        self.w(s, "cleared: the old subkey handle RegQueryInfoKeyW", r);
        let r = self.info(again);
        self.w(s, "cleared: the new subkey handle RegQueryInfoKeyW", r);
        for key in [again, sub, deep, h] {
            self.close(key);
        }
        self.delete_tree(base, Some("k4b"));
        self.close(base);
    }

    fn transaction(&mut self) -> u32 {
        self.call("KTMW32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0])
    }

    fn open_in(&mut self, parent: u32, name: &str, access: u32, transaction: u32) -> (u32, u32) {
        let at = self.text(name);
        self.m.write_u32(OUT, 0).unwrap();
        let r = self.adv("RegOpenKeyTransactedW", &[parent, at, 0, access, OUT, transaction, 0]);
        (r, self.out())
    }

    fn delete_in(&mut self, parent: u32, name: &str, transaction: u32) -> u32 {
        let at = self.text(name);
        self.adv("RegDeleteKeyTransactedW", &[parent, at, 0, 0, transaction, 0])
    }

    fn end(&mut self, s: &str, name: &str, transaction: u32) {
        let r = self.call("KTMW32.dll", name, &[transaction]);
        self.lines.push(format!("{s} {name}: {r}"));
    }

    fn by_transaction(&mut self) {
        let s = "transaction";
        let base = self.open_base();
        // Committed: a handle from outside the transaction.
        let h = self.make("k5", false);
        let t = self.transaction();
        self.lines.push(format!("{s} CreateTransaction: {}", if t != u32::MAX && t != 0 { "made" } else { "none" }));
        let r = self.delete_in(base, "k5", t);
        self.w(s, "RegDeleteKeyTransactedW k5", r);
        let r = self.info(h);
        self.w(s, "before the commit: outside handle RegQueryInfoKeyW", r);
        let (r, k) = self.open(base, "k5", READ);
        self.w(s, "before the commit: RegOpenKeyExW by name", r);
        self.close(k);
        let r = self.open_in(base, "k5", READ, t).0;
        self.w(s, "before the commit: RegOpenKeyTransactedW by name", r);
        self.end(s, "CommitTransaction", t);
        let r = self.info(h);
        self.w(s, "after the commit: outside handle RegQueryInfoKeyW", r);
        let r = self.open(base, "k5", READ).0;
        self.w(s, "after the commit: RegOpenKeyExW by name", r);
        let r = self.close(h);
        self.w(s, "after the commit: outside handle RegCloseKey", r);
        self.call("KERNEL32.dll", "CloseHandle", &[t]);
        // Committed: a handle opened in the transaction.
        let h = self.make("k6", false);
        self.close(h);
        let t = self.transaction();
        let (r, inside) = self.open_in(base, "k6", ALL, t);
        self.w(s, "RegOpenKeyTransactedW k6", r);
        let r = self.delete_in(base, "k6", t);
        self.w(s, "RegDeleteKeyTransactedW k6", r);
        let r = self.info(inside);
        self.w(s, "before the commit: inside handle RegQueryInfoKeyW", r);
        self.end(s, "CommitTransaction", t);
        let r = self.info(inside);
        self.w(s, "after the commit: inside handle RegQueryInfoKeyW", r);
        let r = self.close(inside);
        self.w(s, "after the commit: inside handle RegCloseKey", r);
        self.call("KERNEL32.dll", "CloseHandle", &[t]);
        // Rolled back.
        let h = self.make("k7", false);
        let t = self.transaction();
        let r = self.delete_in(base, "k7", t);
        self.w(s, "RegDeleteKeyTransactedW k7", r);
        self.end(s, "RollbackTransaction", t);
        let r = self.info(h);
        self.w(s, "after the rollback: outside handle RegQueryInfoKeyW", r);
        let (r, k) = self.open(base, "k7", READ);
        self.w(s, "after the rollback: RegOpenKeyExW by name", r);
        self.close(k);
        self.close(h);
        self.call("KERNEL32.dll", "CloseHandle", &[t]);
        self.delete(base, "k7");
        // Deleted outside while a transaction has it open.
        let h = self.make("k8", false);
        self.close(h);
        let t = self.transaction();
        let (r, inside) = self.open_in(base, "k8", ALL, t);
        self.w(s, "RegOpenKeyTransactedW k8", r);
        let r = self.delete(base, "k8");
        self.w(s, "RegDeleteKeyW k8 outside", r);
        let r = self.info(inside);
        self.w(s, "deleted outside: inside handle RegQueryInfoKeyW", r);
        self.end(s, "RollbackTransaction", t);
        let r = self.info(inside);
        self.w(s, "deleted outside, rolled back: inside handle RegQueryInfoKeyW", r);
        self.close(inside);
        self.call("KERNEL32.dll", "CloseHandle", &[t]);
        self.delete(base, "k8");
        self.close(base);
    }

    /// Another process (`there`): a key handle is the same in both, as an
    /// inherited one is.
    fn by_process(&mut self, there: &mut Process) {
        let s = "process";
        let base = self.open_base();
        let h = self.make("k9", false);
        let r = self.delete(base, "k9");
        self.w(s, "RegDeleteKeyW k9", r);
        let r = there.info(h);
        self.w(s, "inherited: RegQueryInfoKeyW there", r);
        let r = there.set(h, "w", 1);
        self.w(s, "inherited: RegSetValueExW there", r);
        // (The child's own handle on Windows: this process's stays open.)
        let (_, copy) = there.duplicate(h);
        let r = there.close(copy);
        self.w(s, "inherited: RegCloseKey there", r);
        let r = self.info(h);
        self.w(s, "here RegQueryInfoKeyW", r);
        self.close(h);
        let h = self.make("k10", false);
        let r = there.delete(HKCU, &format!("{BASE}\\k10"));
        self.w(s, "deleted there: RegDeleteKeyW k10", r);
        let r = self.info(h);
        self.w(s, "deleted there: RegQueryInfoKeyW here", r);
        let r = self.set(h, "w", 1);
        self.w(s, "deleted there: RegSetValueExW here", r);
        let r = self.close(h);
        self.w(s, "deleted there: RegCloseKey here", r);
        self.close(base);
    }

    fn by_classes(&mut self) {
        let s = "classes";
        let user = self.create(HKCU, CLS, ALL).1;
        self.set(user, "v", 1);
        let (r, merged) = self.open(HKCR, "OTW2209.cls", READ);
        self.w(s, "RegOpenKeyExW through HKEY_CLASSES_ROOT", r);
        let r = self.delete(HKCU, CLS);
        self.w(s, "RegDeleteKeyW the user's", r);
        self.reads("classes merged", merged);
        let r = self.close(merged);
        self.w(s, "merged RegCloseKey", r);
        let r = self.info(user);
        self.w(s, "the user's handle RegQueryInfoKeyW", r);
        self.close(user);
        // Deleted through HKEY_CLASSES_ROOT: the user's handle.
        let user2 = self.create(HKCU, CLS2, ALL).1;
        let merged2 = self.open(HKCR, "OTW2209.cls2", READ).1;
        let r = self.delete(HKCR, "OTW2209.cls2");
        self.w(s, "RegDeleteKeyW through HKEY_CLASSES_ROOT", r);
        let r = self.info(user2);
        self.w(s, "deleted through the root: the user's handle RegQueryInfoKeyW", r);
        let r = self.info(merged2);
        self.w(s, "deleted through the root: merged RegQueryInfoKeyW", r);
        let r = self.open(HKCU, CLS2, READ).0;
        self.w(s, "deleted through the root: gone from the user's", r);
        self.close(user2);
        self.close(merged2);
    }

    fn by_view(&mut self) {
        let s = "views";
        let (r, k64) = self.create(HKCU, CLSID_KEY, ALL | WOW64_64);
        self.w(s, "RegCreateKeyExW 64-bit view", r);
        let d64 = self.m.read_u32(KIND).unwrap();
        let (r, k32) = self.create(HKCU, CLSID_KEY, ALL | WOW64_32);
        self.w(s, "RegCreateKeyExW 32-bit view", r);
        let d32 = self.m.read_u32(KIND).unwrap();
        self.lines.push(format!("{s} dispositions: 64-bit {d64}, 32-bit {d32}"));
        self.set(k32, "v", 1);
        let (r, direct) = self.open(HKCU, CLSID_KEY32, READ | WOW64_64);
        self.w(s, "the 32-bit view's key under WOW6432Node", r);
        let at = self.text(CLSID_KEY);
        let r = self.adv("RegDeleteKeyExW", &[HKCU, at, WOW64_32, 0]);
        self.w(s, "RegDeleteKeyExW 32-bit view", r);
        let r = self.info(k32);
        self.w(s, "32-bit view's handle RegQueryInfoKeyW", r);
        let r = self.info(k64);
        self.w(s, "64-bit view's handle RegQueryInfoKeyW", r);
        let r = self.info(direct);
        self.w(s, "the handle through WOW6432Node RegQueryInfoKeyW", r);
        let at = self.text(CLSID_KEY);
        let r = self.adv("RegDeleteKeyExW", &[HKCU, at, WOW64_64, 0]);
        self.w(s, "RegDeleteKeyExW 64-bit view", r);
        let r = self.info(k64);
        self.w(s, "64-bit view's handle RegQueryInfoKeyW after", r);
        let r = self.set(k32, "w", 1);
        self.w(s, "32-bit view's handle RegSetValueExW", r);
        let r = self.close(k32);
        self.w(s, "32-bit view's handle RegCloseKey", r);
        self.close(k64);
        self.close(direct);
    }
}

/// The probe's `main`.
fn probe(wide: bool) -> Vec<String> {
    let mut p = Process::new(wide);
    let mut there = Process::new(wide);
    p.cleanup();
    let live = p.make("live", true);
    p.all("live", live);
    p.close(live);
    let none = 0x12344;
    p.reads("no handle", none);
    let r = p.set(none, "w", 1);
    p.w("no handle", "RegSetValueExW w", r);
    let r = p.close(none);
    p.w("no handle", "RegCloseKey", r);
    p.through_parent();
    p.through_itself();
    p.by_tree();
    p.by_transaction();
    p.by_process(&mut there);
    p.by_classes();
    p.by_view();
    p.cleanup();
    let r = p.open(HKCU, BASE, READ).0;
    p.w("cleanup", "the probe's key is gone", r);
    p.lines.push("done".into());
    p.lines
}

fn replay(wide: bool) {
    let drive = crate::win32::crt::TestDir::drive(if wide { "key2209w" } else { "key2209n" });
    ::std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    let ours = probe(wide);
    let theirs: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#') && !left_out(line)).collect();
    for (index, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(ours, theirs, "line {index}, {}-bit", if wide { 64 } else { 32 });
    }
    assert_eq!(ours.len(), theirs.len());
}

#[test]
fn a_deleted_keys_handles_answer_a_64_bit_program_as_on_windows() {
    replay(true);
}

#[test]
fn a_deleted_keys_handles_answer_a_32_bit_program_as_on_windows() {
    replay(false);
}

/// A handle whose key went without its handles being marked (the tree
/// read anew) still answers that its key is deleted, not that it is none.
/// Tests on other drives let this drive's tree go at any time (`KEPT`), so
/// it is let go here before and after the key goes, and the key's going is
/// marked for the file as any change is: unmarked, a tree saved before it
/// came back from the file with the key (#2409).
#[test]
fn a_key_that_went_some_other_way_is_deleted_too() {
    let drive = crate::win32::crt::TestDir::drive("key2209lazy");
    ::std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    let let_go = |round: &str| {
        let mut registries = super::REGISTRIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for i in 0..super::KEPT {
            super::take_registry(&mut registries, drive.join(format!("{round}{i}/REGISTRY.REG")), super::Registry::load);
        }
    };
    let mut p = Process::new(true);
    let h = p.make("lazy", false);
    let_go("before");
    super::with(|r| {
        let path = r.handles.get(&h).cloned().unwrap();
        let (last, parent) = path.split_last().unwrap();
        r.root.find_mut(parent).unwrap().subkeys.retain(|k| !super::same_name(&k.name, last));
        r.dirty = true;
    });
    let_go("after");
    assert_eq!(p.info(h), 1018);
    assert_eq!(p.set(h, "w", 1), 1018);
    assert_eq!(p.close(h), 0);
}
