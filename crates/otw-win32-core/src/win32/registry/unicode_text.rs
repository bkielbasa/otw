//! Registry text is Unicode end to end (#728), for 32- and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, unicode};

const HKCU: u32 = 0x8000_0001;
const PATH: &str = "C:\\Programy\\Zażółć 漢字 🐢";
const NAME: u32 = 0x0001_0000;
const DATA: u32 = 0x0001_4000;
const OUT: u32 = 0x0002_0000;
const SIZE: u32 = 0x0002_8000;
const KIND: u32 = 0x0002_8010;
const KEY: u32 = 0x0002_8020;

struct Program {
    ctx: ApiContext,
    memory: Sparse,
    x64: bool,
}

impl Program {
    fn new(tag: &str, x64: bool) -> Self {
        let root = crate::win32::crt::TestDir::drive(&format!("regtext-{tag}-{}", if x64 { 64 } else { 32 })).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    fn advapi(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, "ADVAPI32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn wide(&mut self, va: u32, text: &str) -> u32 {
        unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        va
    }

    fn narrow(&mut self, va: u32, bytes: &[u8]) -> u32 {
        let _ = self.memory.write_bytes(va, &[bytes, &[0]].concat());
        va
    }

    /// HKCU\Software\`name` made with RegCreateKeyExW: its handle.
    fn key_w(&mut self, name: &str) -> u32 {
        let sub = self.wide(NAME, name);
        assert_eq!(self.advapi("RegCreateKeyExW", &[HKCU, sub, 0, 0, 0, 0xF003F, 0, KEY, 0]), 0);
        self.memory.read_u32(KEY).unwrap()
    }

    fn set_w(&mut self, key: u32, value: &str, kind: u32, units: &[u16]) -> u32 {
        let name = self.wide(NAME, value);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let _ = self.memory.write_bytes(DATA, &bytes);
        self.advapi("RegSetValueExW", &[key, name, 0, kind, DATA, bytes.len() as u32])
    }

    /// RegQueryValueExW: the type and the data's UTF-16 units.
    fn query_w(&mut self, key: u32, value: &str) -> (u32, Vec<u16>) {
        let name = self.wide(NAME, value);
        let _ = self.memory.write_u32(SIZE, 0x1000);
        assert_eq!(self.advapi("RegQueryValueExW", &[key, name, 0, KIND, OUT, SIZE]), 0, "RegQueryValueExW {value}");
        let size = self.memory.read_u32(SIZE).unwrap();
        let bytes = self.memory.read_bytes(OUT, size as usize).unwrap();
        (self.memory.read_u32(KIND).unwrap(), bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }

    /// RegQueryValueExA (the name in the code page): the data's bytes.
    fn query_a(&mut self, key: u32, value: &[u8]) -> Vec<u8> {
        let name = self.narrow(NAME, value);
        let _ = self.memory.write_u32(SIZE, 0x1000);
        assert_eq!(self.advapi("RegQueryValueExA", &[key, name, 0, KIND, OUT, SIZE]), 0, "RegQueryValueExA");
        let size = self.memory.read_u32(SIZE).unwrap();
        self.memory.read_bytes(OUT, size as usize).unwrap()
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn both(test: impl Fn(Program)) {
    for x64 in [false, true] {
        test(Program::new("t", x64));
    }
}

#[test]
fn strings_set_with_the_w_functions_come_back_whole() {
    both(|mut p| {
        let key = p.key_w("Software\\Żółw 漢字");
        // REG_SZ, REG_EXPAND_SZ and REG_MULTI_SZ, under a Unicode name.
        assert_eq!(p.set_w(key, "InstallLocation", REG_SZ, &units(PATH)), 0);
        assert_eq!(p.set_w(key, "Ścieżka", REG_EXPAND_SZ, &units("%ProgramFiles%\\Żółw")), 0);
        let multi: Vec<u16> = "Żółw\0漢字\0🐢\0\0".encode_utf16().collect();
        assert_eq!(p.set_w(key, "Lista", REG_MULTI_SZ, &multi), 0);
        assert_eq!(p.query_w(key, "InstallLocation"), (REG_SZ, units(PATH)));
        assert_eq!(p.query_w(key, "ŚCIEŻKA"), (REG_EXPAND_SZ, units("%ProgramFiles%\\Żółw")), "a name in any case");
        assert_eq!(p.query_w(key, "Lista"), (REG_MULTI_SZ, multi.clone()));
        // The subsystem's own lookups see UTF-8.
        let hkcu = crate::win32::security::handles::effective(&p.ctx).hkcu().join("\\");
        assert_eq!(query(&format!("{hkcu}\\Software\\Żółw 漢字"), "InstallLocation"), Some((REG_SZ, PATH.as_bytes().to_vec())));
        // The A function: the code page, a best fit or '?' for what it
        // lacks (#707): ż ó ł ć as z ó l c.
        assert_eq!(p.query_a(key, b"InstallLocation"), [unicode::string_to_cp(PATH), vec![0]].concat());
        assert!(p.query_a(key, b"InstallLocation").starts_with(b"C:\\Programy\\Zaz\xF3lc ?"));
        // RegEnumValueW: the name whole, its length in UTF-16 units.
        let mut values = Vec::new();
        for index in 0..3 {
            let _ = p.memory.write_u32(SIZE, 260);
            let _ = p.memory.write_u32(SIZE + 4, 0x1000);
            assert_eq!(p.advapi("RegEnumValueW", &[key, index, OUT + 0x2000, SIZE, 0, KIND, OUT, SIZE + 4]), 0);
            values.push((String::from_utf16_lossy(&unicode::read_wstr(&mut p.memory, OUT + 0x2000)), p.memory.read_u32(SIZE).unwrap()));
        }
        assert!(values.contains(&("Ścieżka".to_string(), 7)), "{values:?}");
        // RegEnumKeyExW under Software: the key's name whole.
        let software = p.wide(NAME, "Software");
        assert_eq!(p.advapi("RegOpenKeyExW", &[HKCU, software, 0, 0x2_0019, KEY]), 0);
        let parent = p.memory.read_u32(KEY).unwrap();
        let mut names = Vec::new();
        for index in 0.. {
            let _ = p.memory.write_u32(SIZE, 260);
            if p.advapi("RegEnumKeyExW", &[parent, index, OUT, SIZE, 0, 0, 0, 0]) != 0 {
                break;
            }
            names.push(String::from_utf16_lossy(&unicode::read_wstr(&mut p.memory, OUT)));
        }
        assert!(names.contains(&"Żółw 漢字".to_string()), "{names:?}");
        // RegOpenKeyExW by the name in other capitals.
        let upper = p.wide(NAME, "Software\\ŻÓŁW 漢字");
        assert_eq!(p.advapi("RegOpenKeyExW", &[HKCU, upper, 0, 0x2_0019, KEY]), 0);
    });
}

#[test]
fn strings_set_with_the_a_functions_are_in_the_code_page() {
    both(|mut p| {
        let key = p.key_w("Software\\Kawiarnia");
        // "Café" in Windows-1252; a W reader sees it whole.
        let (name, data) = (p.narrow(NAME, b"Caf\xe9"), p.narrow(DATA, b"C:\\Caf\xe9\\na\xefve"));
        assert_eq!(p.advapi("RegSetValueExA", &[key, name, 0, REG_SZ, data, 14]), 0);
        assert_eq!(p.query_w(key, "Café"), (REG_SZ, units("C:\\Café\\naïve")));
        assert_eq!(p.query_a(key, b"Caf\xe9"), b"C:\\Caf\xe9\\na\xefve\0");
    });
}

#[test]
fn otw_s_own_a_calls_take_and_give_utf8() {
    // The shell, a W function: an A function OTW's code calls has its
    // strings in UTF-8, whole.
    let mut p = Program::new("own", false);
    let key = p.key_w("Software\\Own");
    let (name, data) = (p.narrow(NAME, b"Path"), p.narrow(DATA, PATH.as_bytes()));
    let set = crate::win32::dispatch_with_memory(&p.ctx, &mut p.memory, "ADVAPI32.dll", &ImportName::ByName("RegSetValueExA".into()), &[key, name, 0, REG_SZ, data, PATH.len() as u32 + 1], 0).unwrap().value;
    assert_eq!(set, 0);
    assert_eq!(p.query_w(key, "Path"), (REG_SZ, units(PATH)));
}

#[test]
fn query_info_counts_in_the_callers_characters() {
    both(|mut p| {
        let key = p.key_w("Software\\Info");
        assert_eq!(p.set_w(key, "Żółw", REG_SZ, &units("漢字🐢")), 0);
        let out = |i: u32| OUT + 4 * i;
        assert_eq!(p.advapi("RegQueryInfoKeyW", &[key, 0, 0, 0, out(0), out(1), out(2), out(3), out(4), out(5), 0, 0]), 0);
        // The longest name: 4 characters; the longest data: 5 UTF-16
        // units with the NUL, 10 bytes (at least).
        assert_eq!(p.memory.read_u32(out(4)).unwrap(), 4);
        assert!(p.memory.read_u32(out(5)).unwrap() >= 10);
    });
}

#[test]
fn files_keep_text_whole_and_ones_from_before_read_as_they_did() {
    // A file written now: names and data whole, read back the same.
    let mut root = Key::default();
    let path = split("HKEY_USERS\\.DEFAULT\\Software\\Żółw 漢字");
    root.create(&path);
    let key = root.find_mut(&path).unwrap();
    key.set_value("Ścieżka", REG_SZ, sz(PATH.as_bytes()));
    key.set_value("Lista", REG_MULTI_SZ, "Żółw\0🐢\0\0".as_bytes().to_vec());
    key.set_value("Quote \"x\"", REG_SZ, sz(b"a\\b \"c\""));
    let text = format(&root);
    assert!(text.contains(UTF8_TEXT), "{text}");
    assert!(text.contains(&format!("\"Ścieżka\"=\"{}\"", PATH.replace('\\', "\\\\"))), "{text}");
    let again = parse(&text);
    assert_eq!(again.find(&path), root.find(&path));
    // A file from before: its string data in the code page, one
    // character per byte (é is 0xE9); names as they were written. What
    // the subsystem wrote in UTF-8 itself stays UTF-8.
    let old = "REGEDIT4\r\n\r\n[HKEY_USERS\\.DEFAULT\\Software\\Caf\u{e9}]\r\n\"Caf\u{c3}\u{a9}\"=\"C:\\\\Caf\u{e9}\"\r\n\"Own\"=\"\u{c5}\u{bb}\u{c3}\u{b3}\u{c5}\u{82}w\"\r\n\"Multi\"=hex(7):6e,61,ef,76,65,00,00\r\n";
    let read = parse(old);
    let key = read.find(&split("HKEY_USERS\\.DEFAULT\\Software\\Café")).expect("the key");
    assert_eq!(key.value("Café").map(|v| v.data.clone()), Some(sz("C:\\Café".as_bytes())));
    assert_eq!(key.value("Own").map(|v| v.data.clone()), Some(sz("Żółw".as_bytes())));
    assert_eq!(key.value("Multi").map(|v| v.data.clone()), Some("naïve\0\0".as_bytes().to_vec()));
}
