//! `RegLoadMUIStringW` (#2146) against what Windows answered
//! (`ucrt/testdata/crt2146-windows.txt`, the `mui` lines of
//! `crt2146.c`): the probe's own string 101 ("Probe text 2146") stands
//! in a module the process has loaded, `C:\App\probe.dll`. A 64-bit
//! program's names, buffers and outs above 4 GiB, and a 32-bit one's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::testing::{drive, user, HKCU};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::{High, Sparse}, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../ucrt/testdata/crt2146-windows.txt");
const MODULE: u32 = 0x40_0000;

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let wide = m.ptr_size() == 8;
    let outcome = SystemCalls::call(ctx, m, "ADVAPI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut dyn GuestMemory, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

/// The probe's values, with this test's module for its program.
const VALUES: [(&str, u32, &str); 13] = [
    ("plain", 1, "Hello"),
    ("expand", 2, "%OS%x"),
    ("at", 1, "@nosuch2146.dll,-5"),
    ("multi", 7, "ab\0cd\0"),
    ("", 1, "Default"),
    ("own", 1, "@C:\\App\\probe.dll,-101"),
    ("ownplus", 1, "@C:\\App\\probe.dll,101"),
    ("ownmissing", 1, "@C:\\App\\probe.dll,-999"),
    ("owncomment", 1, "@C:\\App\\probe.dll,-101;a comment"),
    ("ownrelative", 1, "@probe.dll,-101"),
    ("ownexpand", 2, "@%OTW2146DIR%\\probe.dll,-101"),
    ("ownexpandsz", 1, "@%OTW2146DIR%\\probe.dll,-101"),
    ("ownnocomma", 1, "@C:\\App\\probe.dll"),
];

/// A process with the module loaded and the probe's key; the key.
fn process(m: &mut dyn GuestMemory, at: u64) -> (ApiContext, u64) {
    let token = user(1000, false);
    super::set_current_user(&token.hkcu());
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = m.ptr_size() == 8;
        shared.token = token;
    }
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "probe.dll".into(), image_base: MODULE, size: 0x1_0000, path: b"C:\\App\\probe.dll".to_vec(), ..Default::default() });
    // String 101: the 6th of block 7.
    let mut table = Vec::new();
    for index in 0..16 {
        let units: Vec<u16> = if index == 101 % 16 { "Probe text 2146".encode_utf16().collect() } else { Vec::new() };
        table.extend((units.len() as u16).to_le_bytes());
        table.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    }
    crate::win32::user::resource_module(m, MODULE, 6, 101 / 16 + 1, &table);
    crate::win32::env::set(&ctx, "OTW2146DIR", Some("C:\\App"));
    let path = put(m, at, "Software\\otw2146");
    let out = at + 0x80;
    assert_eq!(call(&ctx, m, "RegCreateKeyExW", &[u64::from(HKCU), path, 0, 0, 0, 0xF_003F, 0, out, 0]), 0);
    let key = m.read_ptr_at(out).unwrap();
    let (name, data) = (at + 0x100, at + 0x200);
    for (value, kind, text) in VALUES {
        put(m, name, value);
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let _ = m.write_bytes_at(data, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<_>>());
        let named = if value.is_empty() { 0 } else { name };
        assert_eq!(call(&ctx, m, "RegSetValueExW", &[key, named, 0, u64::from(kind), data, 2 * units.len() as u64]), 0, "{value}");
    }
    put(m, name, "number");
    let _ = m.write_u32_at(data, 5);
    assert_eq!(call(&ctx, m, "RegSetValueExW", &[key, name, 0, 4, data, 4]), 0);
    (ctx, key)
}

/// Each `mui NAME size=S flags=F used-ptr=U dir=D ret=R used=X text=T`
/// line: the answer, what `used` holds and the buffer's first 20
/// characters ('#' what was not written).
fn replay(m: &mut dyn GuestMemory, at: u64) -> usize {
    let (ctx, key) = process(m, at);
    let mut replayed = 0;
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("mui ")) {
        let field = |key: &str| line.split(' ').find_map(|f| f.strip_prefix(key)).unwrap();
        let name = line.split(' ').next().unwrap();
        let (size, flags): (u64, u64) = (field("size=").parse().unwrap(), field("flags=").parse().unwrap());
        let (value, buffer, used, folder) = (at + 0x100, at + 0x400, at + 0x90, at + 0x300);
        let value = if name == "(null)" { 0 } else { put(m, value, name) };
        put(m, folder, "C:\\App");
        let _ = m.write_bytes_at(buffer, &"#".repeat(64).encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        let _ = m.write_u32_at(used, 0xDEAD);
        let used_ptr = if field("used-ptr=") == "1" { used } else { 0 };
        let folder = if field("dir=") == "1" { folder } else { 0 };
        let status = call(&ctx, m, "RegLoadMUIStringW", &[key, value, if size == 0 { 0 } else { buffer }, size, used_ptr, flags, folder]);
        assert_eq!(status.to_string(), field("ret="), "{line}");
        assert_eq!(m.read_u32_at(used).unwrap().to_string(), field("used="), "{line}");
        let shown: String = m.read_bytes_at(buffer, 40).unwrap().chunks_exact(2).map(|b| {
            let unit = u16::from_le_bytes([b[0], b[1]]);
            if (32..127).contains(&unit) { unit as u8 as char } else { '.' }
        }).collect();
        assert_eq!(shown, line.rsplit_once("text=").unwrap().1, "{line}");
        replayed += 1;
    }
    let name = at + 0x100;
    let _ = m.write_bytes_at(name, b"own\0");
    assert_eq!(WINDOWS.lines().find_map(|l| l.strip_prefix("muiA own ")), Some("ret=120 used=57005"));
    assert_eq!(call(&ctx, m, "RegLoadMUIStringA", &[key, name, at + 0x400, 64, at + 0x90, 0, 0]), 120);
    replayed
}

#[test]
fn reg_load_mui_string_answers_as_windows_in_64_bit_programs() {
    let _root = drive("mui2146");
    let mut m = High::new();
    assert_eq!(replay(&mut m, 0x8_0000_0000), 31);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn reg_load_mui_string_answers_as_windows_in_32_bit_programs() {
    let _root = drive("mui2146-32");
    assert_eq!(replay(&mut Sparse::new(4), 0x7000_0000), 31);
}

#[test]
fn an_indirect_string_names_a_file_and_an_id() {
    assert_eq!(super::mui::indirect("@C:\\a.dll,-101"), Some(("C:\\a.dll", 101)));
    assert_eq!(super::mui::indirect("@%SystemRoot%\\system32\\shell32.dll,-21769;why"), Some(("%SystemRoot%\\system32\\shell32.dll", 21769)));
    assert_eq!(super::mui::indirect("@a.dll,101"), None, "the id without its minus");
    assert_eq!(super::mui::indirect("@a.dll"), None);
    assert_eq!(super::mui::indirect("a.dll,-1"), None);
}
