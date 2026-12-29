//! `RegGetValueW` and `RegGetValueA` as `ea2694.c reg` calls them, against
//! what Windows printed (`testdata/ea2694-windows.txt`, #2694, and
//! `testdata/ea2694-2742-windows.txt`, #2742).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::testing::{drive, user, HKCU, HKLM};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::{High, Sparse}, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/ea2694-windows.txt");
const WINDOWS_ALL: &str = include_str!("../testdata/ea2694-2742-windows.txt");
const WINDOWS_FLAGS: &str = include_str!("../testdata/rgv2742-windows.txt");

const PATH: u32 = 0x4000;
const NAME: u32 = 0x4100;
const DATA: u32 = 0x4200;
const OUT: u32 = 0x4300;
const TYPE: u32 = 0x4310;
const SIZE: u32 = 0x4318;

const RRF_RT_REG_NONE: u64 = 0x0000_0001;
const RRF_RT_REG_SZ: u64 = 0x0000_0002;
const RRF_RT_REG_EXPAND_SZ: u64 = 0x0000_0004;
const RRF_RT_REG_BINARY: u64 = 0x0000_0008;
const RRF_RT_REG_DWORD: u64 = 0x0000_0010;
const RRF_RT_REG_MULTI_SZ: u64 = 0x0000_0020;
const RRF_RT_REG_QWORD: u64 = 0x0000_0040;
const RRF_RT_DWORD: u64 = 0x0000_0018;
const RRF_RT_QWORD: u64 = 0x0000_0048;
const RRF_RT_ANY: u64 = 0x0000_FFFF;
const RRF_SUBKEY_WOW6464KEY: u64 = 0x0001_0000;
const RRF_SUBKEY_WOW6432KEY: u64 = 0x0002_0000;
const RRF_NOEXPAND: u64 = 0x1000_0000;
const RRF_ZEROONFAILURE: u64 = 0x2000_0000;

struct Me {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Me {
    fn new(tag: &str, is_64: bool, elevated: bool) -> (std::path::PathBuf, Self) {
        let root = drive(&format!("{tag}-{is_64}"));
        let token = user(1000, elevated);
        super::set_current_user(&token.hkcu());
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = is_64;
            shared.needs_nt = true;
            shared.token = token;
        }
        (root, Self { ctx, m: Sparse::new(if is_64 { 8 } else { 4 }), wide: is_64 })
    }

    fn call_dll(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{dll}!{name}")).value
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call_dll("ADVAPI32.dll", name, args)
    }

    fn text_a(&mut self, at: u32, text: Option<&str>) -> u64 {
        let Some(text) = text else { return 0 };
        self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(at)
    }

    fn text_w(&mut self, at: u32, text: Option<&str>) -> u64 {
        let Some(text) = text else { return 0 };
        self.m.write_bytes(at, &wide(text)).unwrap();
        u64::from(at)
    }

    /// RegSetValueExW of the value `name` (`None` or `""`: the default one).
    fn set(&mut self, key: u64, name: &str, kind: u64, data: &[u8]) {
        self.m.write_bytes(NAME, &wide(name)).unwrap();
        self.m.write_bytes(DATA, data).unwrap();
        assert_eq!(self.call("RegSetValueExW", &[key, u64::from(NAME), 0, kind, u64::from(DATA), data.len() as u64]), 0);
    }

    /// `ea2694.c`'s `reg(...)` loop: runs `RegGetValueA` then `RegGetValueW`.
    fn reg_both(&mut self, out: &mut Vec<String>, case: &str, key: u64, sub: Option<&str>, name: Option<&str>, flags: u64, room: u32, with_data: bool) {
        for is_w in [false, true] {
            let (sub_at, name_at) = if is_w {
                (self.text_w(PATH, sub), self.text_w(NAME, name))
            } else {
                (self.text_a(PATH, sub), self.text_a(NAME, name))
            };
            self.m.write_bytes(DATA, &[0xCC; 128]).unwrap();
            self.m.write_u32(TYPE, 0xAA).unwrap();
            self.m.write_u32(SIZE, room).unwrap();
            let api = if is_w { "RegGetValueW" } else { "RegGetValueA" };
            let data_ptr = if with_data { u64::from(DATA) } else { 0 };
            let ret = self.call(api, &[key, sub_at, name_at, flags, u64::from(TYPE), data_ptr, u64::from(SIZE)]);
            let kind = self.m.read_u32(TYPE).unwrap();
            let size = self.m.read_u32(SIZE).unwrap();
            let hex: String = self.m.read_bytes(DATA, 40).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            let tag = if is_w { 'W' } else { 'A' };
            out.push(format!("reg{tag}-{case} ret={ret} type=0x{kind:x} size={size} data={hex}"));
        }
    }
}

/// UTF-16 with its end.
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// Normalize a `regA-` line where Windows converted UTF-16 to ANSI in place in
/// `pvData`, leaving UTF-16 tail bytes past `size` (only when a string was
/// written and not zeroed on failure). Every `regW-` line and every non-string,
/// size-only, too-small, failed or zeroed `regA-` line compares all 40 bytes
/// verbatim.
fn normalize_line(line: &str) -> String {
    let Some((head, data)) = line.split_once(" data=") else { return line.to_string() };
    if !head.starts_with("regA-") || data.chars().all(|c| c == '0' || c == 'c') {
        return line.to_string();
    }
    let ret: u32 = head.split_once(" ret=").unwrap().1.split_whitespace().next().unwrap().parse().unwrap();
    let kind = head.split_once(" type=").unwrap().1.split_whitespace().next().unwrap();
    let size: usize = head.rsplit_once("size=").unwrap().1.parse().unwrap();
    if matches!(ret, 0 | 1630) && matches!(kind, "0x1" | "0x2" | "0x7") {
        let kept = 2 * size.min(40);
        return format!("{head} data={}{}", &data[..kept], "c".repeat(80 - kept));
    }
    line.to_string()
}

#[test]
fn reg_get_value_a_reads_values_in_the_code_page_as_on_windows() {
    let expected: Vec<String> = WINDOWS.lines().filter(|l| l.starts_with("regA-")).map(normalize_line).collect();
    for is_64 in [false, true] {
        let (_root, mut me) = Me::new("get2694", is_64, false);
        let root = u64::from(HKCU);
        let path = me.text_a(PATH, Some("Software\\otw2694"));
        assert_eq!(me.call("RegCreateKeyExA", &[root, path, 0, 0, 0, 0xF_003F, 0, u64::from(OUT), 0]), 0);
        let key = u64::from(me.m.read_u32(OUT).unwrap());
        me.set(key, "", 1, &wide("dflt"));
        me.set(key, "s", 1, &wide("hello"));
        me.set(key, "o", 1, &wide("\u{e4}\u{416}"));
        me.set(key, "d", 4, &0x0102_0304u32.to_le_bytes());
        me.set(key, "b", 3, &[4, 3, 2]);
        let mut both = Vec::new();
        me.reg_both(&mut both, "string", root, Some("Software\\otw2694"), Some("s"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut both, "string-key", key, None, Some("s"), RRF_RT_REG_SZ, 128, true);
        me.reg_both(&mut both, "default", key, None, None, RRF_RT_ANY, 128, true);
        me.reg_both(&mut both, "other-letters", key, None, Some("o"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut both, "dword", key, None, Some("d"), RRF_RT_REG_DWORD, 128, true);
        me.reg_both(&mut both, "dword-small", key, None, Some("d"), RRF_RT_REG_DWORD, 2, true);
        me.reg_both(&mut both, "binary", key, None, Some("b"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut both, "missing-key", key, Some("nosuch"), Some("s"), RRF_RT_ANY, 128, true);
        let got: Vec<String> = both.into_iter().filter(|l| l.starts_with("regA-")).map(|l| normalize_line(&l)).collect();
        assert_eq!(got, expected, "64-bit {is_64}");
    }
}

/// Every `regA-` and `regW-` line of `ea2694.c reg` (#2742): type checks,
/// expansion, `RRF_NOEXPAND`, `RRF_ZEROONFAILURE`, unended strings, size-only
/// and too-small queries, missing key/value, and parameter checks.
#[test]
fn reg_get_value_replays_every_measured_windows_case() {
    let expected: Vec<String> = WINDOWS_ALL.lines().map(normalize_line).collect();
    assert_eq!(expected.len(), 50);
    for is_64 in [false, true] {
        let (_root, mut me) = Me::new("get2742", is_64, false);
        let root = u64::from(HKCU);
        let path = me.text_a(PATH, Some("Software\\otw2694"));
        assert_eq!(me.call("RegCreateKeyExA", &[root, path, 0, 0, 0, 0xF_003F, 0, u64::from(OUT), 0]), 0);
        let key = u64::from(me.m.read_u32(OUT).unwrap());
        me.set(key, "", 1, &wide("dflt"));
        me.set(key, "s", 1, &wide("hello"));
        me.set(key, "o", 1, &wide("\u{e4}\u{416}"));
        // `L"abc"` without terminator (6 bytes).
        me.set(key, "u", 1, b"a\0b\0c\0");
        me.set(key, "e", 2, &wide("%OTW2694%\\x"));
        me.set(key, "m", 7, &wide("a\0bc\0"));
        me.set(key, "d", 4, &0x0102_0304u32.to_le_bytes());
        me.set(key, "b", 3, &[4, 3, 2]);
        let (env_k, env_v) = (me.text_a(PATH, Some("OTW2694")), me.text_a(NAME, Some("expanded")));
        assert_eq!(me.call_dll("KERNEL32.dll", "SetEnvironmentVariableA", &[env_k, env_v]), 1);

        let mut lines = Vec::new();
        me.reg_both(&mut lines, "string", root, Some("Software\\otw2694"), Some("s"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "string-key", key, None, Some("s"), RRF_RT_REG_SZ, 128, true);
        me.reg_both(&mut lines, "default", key, None, None, RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "other-letters", key, None, Some("o"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "unended", key, None, Some("u"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "size-only", key, None, Some("s"), RRF_RT_ANY, 0, false);
        me.reg_both(&mut lines, "size-only-expand", key, None, Some("e"), RRF_RT_ANY, 0, false);
        me.reg_both(&mut lines, "small", key, None, Some("s"), RRF_RT_ANY, 3, true);
        me.reg_both(&mut lines, "small-zero", key, None, Some("s"), RRF_RT_ANY | RRF_ZEROONFAILURE, 3, true);
        me.reg_both(&mut lines, "expand", key, None, Some("e"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "expand-as-sz", key, None, Some("e"), RRF_RT_REG_SZ, 128, true);
        me.reg_both(&mut lines, "expand-as-expand", key, None, Some("e"), RRF_RT_REG_EXPAND_SZ, 128, true);
        me.reg_both(&mut lines, "expand-as-expand-noexpand", key, None, Some("e"), RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, 128, true);
        me.reg_both(&mut lines, "noexpand", key, None, Some("e"), RRF_RT_ANY | RRF_NOEXPAND, 128, true);
        me.reg_both(&mut lines, "multi", key, None, Some("m"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "dword", key, None, Some("d"), RRF_RT_REG_DWORD, 128, true);
        me.reg_both(&mut lines, "dword-small", key, None, Some("d"), RRF_RT_REG_DWORD, 2, true);
        me.reg_both(&mut lines, "dword-as-sz", key, None, Some("d"), RRF_RT_REG_SZ, 128, true);
        me.reg_both(&mut lines, "dword-as-sz-zero", key, None, Some("d"), RRF_RT_REG_SZ | RRF_ZEROONFAILURE, 128, true);
        me.reg_both(&mut lines, "binary", key, None, Some("b"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "binary-as-dword", key, None, Some("b"), RRF_RT_DWORD, 128, true);
        me.reg_both(&mut lines, "no-type", key, None, Some("s"), 0, 128, true);
        me.reg_both(&mut lines, "missing-value", key, None, Some("nosuch"), RRF_RT_ANY, 128, true);
        me.reg_both(&mut lines, "missing-key", key, Some("nosuch"), Some("s"), RRF_RT_ANY, 128, true);

        let s_name = me.text_a(NAME, Some("s"));
        me.m.write_u32(TYPE, 0xAA).unwrap();
        let ret = me.call("RegGetValueA", &[key, 0, s_name, RRF_RT_ANY, u64::from(TYPE), u64::from(DATA), 0]);
        lines.push(format!("regA-data-without-size ret={ret} type=0x{:x}", me.m.read_u32(TYPE).unwrap()));
        let ret = me.call("RegGetValueA", &[key, 0, s_name, RRF_RT_ANY, 0, 0, 0]);
        lines.push(format!("regA-nothing ret={ret}"));

        let got: Vec<String> = lines.into_iter().map(|l| normalize_line(&l)).collect();
        for (i, (g, e)) in got.iter().zip(&expected).enumerate() {
            assert_eq!(g, e, "line {i} (64-bit {is_64})");
        }
    }
}

/// All `RRF_RT_*` masks (`REG_NONE`, `REG_MULTI_SZ`, `REG_QWORD`,
/// `RRF_RT_DWORD` / `RRF_RT_QWORD` binary size limits, custom types), WOW64
/// subkey flags, invalid flag combinations, `RRF_ZEROONFAILURE` on every
/// failure path, and strings stored in the tree without terminators.
#[test]
fn reg_get_value_checks_remaining_types_wow64_flags_unended_strings_and_zeroing() {
    for is_64 in [false, true] {
        let (_root, mut me) = Me::new("get2742-more", is_64, true);
        let root = u64::from(HKCU);
        let path = me.text_a(PATH, Some("Software\\otw2742more"));
        assert_eq!(me.call("RegCreateKeyExA", &[root, path, 0, 0, 0, 0xF_003F, 0, u64::from(OUT), 0]), 0);
        let key = u64::from(me.m.read_u32(OUT).unwrap());

        me.set(key, "none", 0, &[1, 2]);
        me.set(key, "qw", 11, &0x0102_0304_0506_0708u64.to_le_bytes());
        me.set(key, "bin5", 3, &[1, 2, 3, 4, 5]);
        me.set(key, "bin8", 3, &[1, 2, 3, 4, 5, 6, 7, 8]);
        me.set(key, "bin9", 3, &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        me.set(key, "custom", 9, &[0x42]);
        me.set(key, "exp", 2, &wide("%OTW2742_VAR%\\tail"));
        let (ek, ev) = (me.text_a(PATH, Some("OTW2742_VAR")), me.text_a(NAME, Some("longvalue")));
        assert_eq!(me.call_dll("KERNEL32.dll", "SetEnvironmentVariableA", &[ek, ev]), 1);

        // Put raw unended strings directly in the registry tree (as REGEDIT4
        // `hex(1):...` / `hex(7):...` can load them).
        let mut hkcu_path = me.ctx.shared.borrow().token.hkcu();
        hkcu_path.extend(["Software", "otw2742more"].map(String::from));
        super::with(|r| {
            let k = r.root.find_mut(&hkcu_path).unwrap();
            k.set_value("raw_sz", 1, b"abc".to_vec());
            k.set_value("empty_sz", 1, Vec::new());
            k.set_value("raw_m0", 7, b"a\0bc".to_vec());
            k.set_value("raw_m1", 7, b"a\0bc\0".to_vec());
            k.set_value("empty_m", 7, Vec::new());
            r.changed(&hkcu_path);
        });

        let mut ask = |dll: &str, wide_call: bool, k: u64, sub: Option<&str>, val: &str, flags: u64, room: u32, with_data: bool| {
            let (s, v) = if wide_call { (me.text_w(PATH, sub), me.text_w(NAME, Some(val))) } else { (me.text_a(PATH, sub), me.text_a(NAME, Some(val))) };
            me.m.write_bytes(DATA, &[0xCC; 64]).unwrap();
            me.m.write_u32(TYPE, 0xAA).unwrap();
            me.m.write_u32(SIZE, room).unwrap();
            let api = if wide_call { "RegGetValueW" } else { "RegGetValueA" };
            let ret = me.call_dll(dll, api, &[k, s, v, flags, u64::from(TYPE), if with_data { u64::from(DATA) } else { 0 }, u64::from(SIZE)]);
            (ret, me.m.read_u32(TYPE).unwrap(), me.m.read_u32(SIZE).unwrap(), me.m.read_bytes(DATA, 24).unwrap())
        };

        // REG_NONE, REG_QWORD, RRF_RT_DWORD / RRF_RT_QWORD binary lengths, custom type 9.
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "none", RRF_RT_REG_NONE, 16, true).0, 0);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "none", RRF_RT_REG_SZ, 16, true).0, 1630);
        assert_eq!(ask("KERNELBASE.dll", true, key, None, "qw", RRF_RT_REG_QWORD, 16, true).0, 0);
        assert_eq!(ask("KERNEL32.dll", false, key, None, "qw", RRF_RT_QWORD, 16, true).0, 0);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "qw", RRF_RT_DWORD, 16, true).0, 1630);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "bin5", RRF_RT_DWORD, 16, true).0, 1629);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "bin5", RRF_RT_REG_BINARY, 16, true).0, 0);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "bin8", RRF_RT_QWORD, 16, true).0, 0);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "bin9", RRF_RT_QWORD, 16, true).0, 1629);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "custom", RRF_RT_ANY, 16, true).0, 0);
        assert_eq!(ask("ADVAPI32.dll", true, key, None, "custom", 0x7FFF, 16, true).0, 1630);
        assert_eq!(ask("ADVAPI32.dll", false, key, None, "raw_m0", RRF_RT_REG_MULTI_SZ, 16, true).0, 0);

        // Unended strings in both A and W: terminator added; exact room without
        // room for the added terminator fails with 234 and zeroes on RRF_ZEROONFAILURE.
        let (ret, kind, size, bytes) = ask("ADVAPI32.dll", false, key, None, "raw_sz", RRF_RT_REG_SZ, 16, true);
        assert_eq!((ret, kind, size, &bytes[..4]), (0, 1, 4, b"abc\0".as_slice()));
        let (ret, kind, size, bytes) = ask("ADVAPI32.dll", false, key, None, "raw_sz", RRF_RT_REG_SZ | RRF_ZEROONFAILURE, 3, true);
        assert_eq!((ret, kind, size, &bytes[..4]), (234, 1, 4, &[0, 0, 0, 0xCC][..]));
        let (ret, kind, size, bytes) = ask("ADVAPI32.dll", true, key, None, "raw_sz", RRF_RT_REG_SZ, 16, true);
        assert_eq!((ret, kind, size, &bytes[..8]), (0, 1, 8, b"a\0b\0c\0\0\0".as_slice()));
        let (ret, kind, size, bytes) = ask("ADVAPI32.dll", true, key, None, "raw_sz", RRF_RT_REG_SZ | RRF_ZEROONFAILURE, 6, true);
        assert_eq!((ret, kind, size, &bytes[..8]), (234, 1, 8, &[0, 0, 0, 0, 0, 0, 0xCC, 0xCC][..]));
        let (ret, _, size, bytes) = ask("ADVAPI32.dll", true, key, None, "empty_sz", RRF_RT_REG_SZ, 16, true);
        assert_eq!((ret, size, &bytes[..2]), (0, 2, &[0, 0][..]));
        for name in ["raw_m0", "raw_m1"] {
            let (ret, kind, size, bytes) = ask("ADVAPI32.dll", false, key, None, name, RRF_RT_REG_MULTI_SZ, 16, true);
            assert_eq!((ret, kind, size, &bytes[..6]), (0, 7, 6, b"a\0bc\0\0".as_slice()));
            let (ret, kind, size, bytes) = ask("ADVAPI32.dll", true, key, None, name, RRF_RT_REG_MULTI_SZ, 16, true);
            assert_eq!((ret, kind, size, &bytes[..12]), (0, 7, 12, &wide("a\0bc\0")[..]));
        }
        let (ret, _, size, bytes) = ask("ADVAPI32.dll", false, key, None, "empty_m", RRF_RT_REG_MULTI_SZ, 16, true);
        assert_eq!((ret, size, &bytes[..2]), (0, 2, &[0, 0][..]));
        let (ret, _, size, _) = ask("ADVAPI32.dll", true, key, None, "raw_m1", RRF_RT_REG_MULTI_SZ, 0, false);
        assert_eq!((ret, size), (0, 14));

        // Expanded REG_EXPAND_SZ with too-small buffer + RRF_ZEROONFAILURE.
        let (ret, kind, size, bytes) = ask("ADVAPI32.dll", false, key, None, "exp", RRF_RT_REG_SZ | RRF_ZEROONFAILURE, 4, true);
        assert_eq!((ret, kind, size, &bytes[..6]), (234, 1, 16, &[0, 0, 0, 0, 0xCC, 0xCC][..]));

        // RRF_ZEROONFAILURE on missing key, missing value, bad handle, and invalid flags.
        let (ret, kind, _, bytes) = ask("ADVAPI32.dll", true, key, Some("nosuch"), "none", RRF_RT_ANY | RRF_ZEROONFAILURE, 5, true);
        assert_eq!((ret, kind, &bytes[..6]), (2, 0xAA, &[0, 0, 0, 0, 0, 0xCC][..]));
        let (ret, kind, _, bytes) = ask("ADVAPI32.dll", true, key, None, "nosuch", RRF_RT_ANY | RRF_ZEROONFAILURE, 5, true);
        assert_eq!((ret, kind, &bytes[..6]), (2, 0, &[0, 0, 0, 0, 0, 0xCC][..]));
        let (ret, kind, _, bytes) = ask("ADVAPI32.dll", true, 0x1234, None, "none", RRF_RT_ANY | RRF_ZEROONFAILURE, 5, true);
        assert_eq!((ret, kind, &bytes[..6]), (6, 0, &[0, 0, 0, 0, 0, 0xCC][..]));
        let (ret, kind, _, bytes) = ask("ADVAPI32.dll", true, key, None, "none", RRF_ZEROONFAILURE, 5, true);
        assert_eq!((ret, kind, &bytes[..6]), (87, 0xAA, &[0, 0, 0, 0, 0, 0xCC][..]));

        // WOW64 subkey view flags across 64-bit and 32-bit views.
        super::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework\\Otw2742", "Arch", b"64");
        super::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\.NETFramework\\Otw2742", "Arch", b"32");
        let sub = "SOFTWARE\\Microsoft\\.NETFramework\\Otw2742";
        let (ret64, _, _, b64) = ask("ADVAPI32.dll", false, u64::from(HKLM), Some(sub), "Arch", RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY, 16, true);
        let (ret32, _, _, b32) = ask("ADVAPI32.dll", false, u64::from(HKLM), Some(sub), "Arch", RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY, 16, true);
        assert_eq!((ret64, &b64[..3]), (0, b"64\0".as_slice()), "64-bit {is_64}");
        assert_eq!((ret32, &b32[..3]), (0, b"32\0".as_slice()), "64-bit {is_64}");
    }
}

/// The kept lines of `rgv2742.c` (#2742): unknown flag bits, the WOW64
/// subkey flags with and without a subkey and both at once, REG_BINARY
/// values as RRF_RT_DWORD and RRF_RT_QWORD, and the type told before a
/// buffer too small; the A call gives the W one's result and type.
#[test]
fn reg_get_value_replays_the_flags_and_types_windows_was_asked_for() {
    let kept: Vec<&str> = WINDOWS_FLAGS.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(kept.len(), 70);
    // Two views, as OTW keeps them: of this key, not of any vendor's.
    let split = "SOFTWARE\\Microsoft\\.NETFramework\\otw2742rgv";
    let words = |text: &str| text.split('|').map(|w| match w {
        "SZ" => RRF_RT_REG_SZ,
        "EXPAND_SZ" => RRF_RT_REG_EXPAND_SZ,
        "MULTI_SZ" => RRF_RT_REG_MULTI_SZ,
        "BINARY" => RRF_RT_REG_BINARY,
        "REG_DWORD" => RRF_RT_REG_DWORD,
        "DWORD" => RRF_RT_DWORD,
        "QWORD" => RRF_RT_QWORD,
        "64" => RRF_SUBKEY_WOW6464KEY,
        "32" => RRF_SUBKEY_WOW6432KEY,
        "both" => RRF_SUBKEY_WOW6464KEY | RRF_SUBKEY_WOW6432KEY,
        hex => u64::from_str_radix(hex.strip_prefix("0x").unwrap(), 16).unwrap(),
    }).fold(0, |all, flag| all | flag);
    for is_64 in [false, true] {
        let (_root, mut me) = Me::new("rgv2742", is_64, true);
        let made = |me: &mut Me, root: u64, path: &str, view: u64| {
            let path = me.text_w(PATH, Some(path));
            assert_eq!(me.call("RegCreateKeyExW", &[root, path, 0, 0, 0, 0xF_003F | view, 0, u64::from(OUT), 0]), 0);
            u64::from(me.m.read_u32(OUT).unwrap())
        };
        let key = made(&mut me, u64::from(HKCU), "Software\\otw2742rgv", 0);
        let sub = made(&mut me, key, "sub", 0);
        me.set(sub, "s", 1, &wide("sub"));
        me.set(key, "s", 1, &wide("key"));
        me.set(key, "e", 2, &wide("%OTW2742%\\x"));
        me.set(key, "d", 4, &0x0102_0304u32.to_le_bytes());
        me.set(key, "m", 7, &wide("a\0bc\0"));
        for n in [0u8, 4, 5, 8, 9] {
            me.set(key, &format!("b{n}"), 3, &(1..=n).collect::<Vec<u8>>());
        }
        let (name, value) = (me.text_a(PATH, Some("OTW2742")), me.text_a(NAME, Some("expanded")));
        assert_eq!(me.call_dll("KERNEL32.dll", "SetEnvironmentVariableA", &[name, value]), 1);
        let views = [("64", 0x100), ("32", 0x200)].map(|(text, view)| {
            let key = made(&mut me, u64::from(HKLM), split, view);
            me.set(key, "v", 1, &wide(text));
            key
        });
        let plain = made(&mut me, u64::from(HKLM), split, 0);

        for line in &kept {
            // (A process's own view is a line for each width.)
            let (x86_line, line) = line.strip_prefix("x86 ").map_or((false, *line), |line| (true, line));
            let case = line[2..].split(' ').next().unwrap();
            if x86_line == is_64 && (x86_line || case.starts_with("view-plain-")) {
                continue;
            }
            let (at, under, value, flags, room) = match case.split('-').collect::<Vec<_>>()[..] {
                ["bit", "sub", bit] => (key, Some("sub"), "s", RRF_RT_ANY | words(bit), 64),
                ["bit", "zero", bit] => (key, None, "s", RRF_RT_ANY | RRF_ZEROONFAILURE | words(bit), 8),
                ["bit", "missing", bit] => (key, None, "nosuch", RRF_RT_ANY | words(bit), 64),
                ["bit", bit] => (key, None, "s", RRF_RT_ANY | words(bit), 64),
                ["wow", "badkey", flag] => (0x1234, (flag == "both").then_some("sub"), "s", RRF_RT_ANY | words(flag), 64),
                ["wow", under, flag, ref how @ ..] => {
                    let under = match under {
                        "null" => None,
                        "empty" => Some(""),
                        "there" => Some("sub"),
                        _ => Some("nosuch"),
                    };
                    let zero = how == ["zero"];
                    let flags = RRF_RT_ANY | words(flag) | if zero { RRF_ZEROONFAILURE } else { 0 };
                    (key, under, if how == ["novalue"] { "nosuch" } else { "s" }, flags, if zero { 8 } else { 64 })
                }
                ["view", "root", "sub", flag] => (u64::from(HKLM), Some(split), "v", RRF_RT_ANY | words(flag), 64),
                ["view", which, "nosub", flag] => {
                    let at = match which {
                        "plain" => plain,
                        "key64" => views[0],
                        _ => views[1],
                    };
                    (at, None, "v", RRF_RT_ANY | words(flag), 64)
                }
                ["type", value, takes, ..] => (key, None, value, words(takes), 64),
                [binary, takes, ..] => (key, None, &binary[2..], words(takes), 64),
                _ => panic!("{line}"),
            };
            let value = if case.starts_with("bin") { format!("b{}", value.trim_start_matches('n')) } else { value.to_string() };
            let room = if case.ends_with("-size") { 0 } else if case.ends_with("-small") { 2 } else { room };
            let mut got = Vec::new();
            me.reg_both(&mut got, case, at, under, Some(&value), flags, room, !case.ends_with("-size"));
            let whole = line.find("data=").unwrap() + 5 + 2 * 40;
            assert_eq!(got[1], format!("reg{line:c<whole$}"), "64-bit {is_64}");
            let told = |line: &str| line.split_once('-').unwrap().1.split(" size=").next().unwrap().to_string();
            assert_eq!(told(&got[0]), told(&got[1]), "64-bit {is_64}");
        }
    }
}

/// 64-bit `RegGetValueW` and `RegGetValueA` with subkey, value, type, buffer
/// and size pointers above 4 GiB (low 32-bit halves 0): expansion, type check
/// and `RRF_ZEROONFAILURE` never touch low 32-bit memory.
#[test]
fn reg_get_value_takes_64_bit_pointers_above_4_gib_whole() {
    const HEAP: u64 = 0x8_0000_0000;
    const STACK: u64 = 0x6_0000_0000;
    let _root = drive("get2742-high");
    let token = user(1000, false);
    super::set_current_user(&token.hkcu());
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.token = token;
    }
    crate::win32::env::set(&ctx, "OTW2742H", Some("high"));
    super::set("HKEY_CURRENT_USER\\Software\\Otw2742High", "Exp", 2, b"%OTW2742H%\\ok");
    let mut m = High::new();
    let call = |m: &mut High, name: &str, args: &[u64]| {
        SystemCalls::call(&ctx, m, "ADVAPI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap().value
    };
    unicode::write_wide_at(&mut m, HEAP + 0x100, &"Software\\Otw2742High".encode_utf16().collect::<Vec<_>>(), true);
    unicode::write_wide_at(&mut m, HEAP + 0x200, &"Exp".encode_utf16().collect::<Vec<_>>(), true);
    let _ = m.write_bytes_at(HEAP + 0x300, b"Software\\Otw2742High\0");
    let _ = m.write_bytes_at(HEAP + 0x400, b"Exp\0");

    let (kind, buf, size) = (STACK, HEAP, STACK + 0x10);
    let _ = m.write_u32_at(size, 64);
    assert_eq!(call(&mut m, "RegGetValueW", &[u64::from(HKCU), HEAP + 0x100, HEAP + 0x200, RRF_RT_REG_SZ, kind, buf, size]), 0);
    assert_eq!((m.read_u32_at(kind), m.read_u32_at(size)), (Some(1), Some(18)));
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, buf)), "high\\ok");

    let _ = m.write_u32_at(size, 64);
    assert_eq!(call(&mut m, "RegGetValueA", &[u64::from(HKCU), HEAP + 0x300, HEAP + 0x400, RRF_RT_REG_SZ, kind, buf, size]), 0);
    assert_eq!((m.read_u32_at(kind), m.read_u32_at(size)), (Some(1), Some(9)));
    assert_eq!(m.read_bytes_at(buf, 9).as_deref(), Some(b"high\\ok\0\0".as_slice()));

    // Too-small buffer and type mismatch with RRF_ZEROONFAILURE clear `buf` above 4 GiB.
    let _ = m.write_bytes_at(buf, &[0xCC; 16]);
    let _ = m.write_u32_at(size, 8);
    assert_eq!(call(&mut m, "RegGetValueA", &[u64::from(HKCU), HEAP + 0x300, HEAP + 0x400, RRF_RT_REG_SZ | RRF_ZEROONFAILURE, kind, buf, size]), 234);
    assert_eq!(m.read_bytes_at(buf, 10).as_deref(), Some(&[0, 0, 0, 0, 0, 0, 0, 0, 0xCC, 0xCC][..]));
    let _ = m.write_bytes_at(buf, &[0xCC; 16]);
    let _ = m.write_u32_at(size, 12);
    assert_eq!(call(&mut m, "RegGetValueA", &[u64::from(HKCU), HEAP + 0x300, HEAP + 0x400, RRF_RT_REG_DWORD | RRF_ZEROONFAILURE, kind, buf, size]), 1630);
    assert_eq!(m.read_bytes_at(buf, 14).as_deref(), Some(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xCC, 0xCC][..]));

    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
