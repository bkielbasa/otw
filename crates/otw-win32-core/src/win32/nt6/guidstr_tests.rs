//! `guidstr` against what Windows answered (`com1607.c`, runs 51308829986
//! and 51310164134: the same on Server 2025 and 2022, 64- and 32-bit).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};

const WINDOWS: &str = include_str!("testdata/com1607-windows.txt");

/// The probe's `inputs` (index 11 is its NULL).
const INPUTS: &[Option<&str>] = &[
    Some("{00000000-0000-0000-C000-000000000046}"),
    Some("{00020400-0000-0000-c000-000000000046}"),
    Some("00000000-0000-0000-C000-000000000046"),
    Some("{00000000-0000-0000-C000-000000000046"),
    Some("{00000000-0000-0000-C000-000000000046}x"),
    Some("{00000000-0000-0000-C000-00000000004G}"),
    Some("{0000000G-0000-0000-C000-000000000046}"),
    Some("{00000000-0000-0000-C000-0000000000}"),
    Some("{00000000-0000-0000-C000-00000000004600}"),
    Some("{00000000+0000-0000-C000-000000000046}"),
    Some(""),
    None,
    Some("Scripting.Dictionary"),
    Some("No.Such.ProgID.1607"),
    Some("{ 0000000-0000-0000-C000-000000000046}"),
    Some("(00000000-0000-0000-C000-000000000046)"),
    Some("{12345678-9ABC-DEF0-1234-56789ABCDEF0}"),
    Some("{0x000000-0000-0000-C000-000000000046}"),
    Some("{FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF}"),
    Some("{00000000-0000-0000-C000-000000000046}garbage-long-trailing"),
    Some("{"),
    Some("scripting.dictionary"),
    Some("{0000000-00000-0000-C000-000000000046}"),
    Some("{00000000-0000-0000-C000-000000000046}}"),
    Some("{00000000-0000-0000-C000-000000000046 "),
    Some("{00000000-0000-0000-C000-00000000046}x"),
    Some("{00000000-0000-0000-C0000-00000000046}"),
    Some("Scripting.Dictionary.1607x"),
    Some("{12345678-9abc-def0-1234-56789abcdef0}"),
    Some("{00000000-0000-0000-C000-000000000046}\u{1}"),
];

/// The probe's `pos ... more` strings.
const MORE: &[&str] = &[
    "{12345678-9ABC-DEF0-1234-56789ABCDEF0}x",
    "{12345678-9ABC-DEF0-1234-56789ABCDEF0}}}",
    "{1234567-89ABC-DEF0-1234-56789ABCDEF0}",
    "{12345678-9ABC-DEF0-12345-6789ABCDEF0}",
    "{12345678-9ABC-DEF0-123-456789ABCDEF0}",
    "{12345678-9ABCD-EF0-1234-56789ABCDEF0}",
    "{12345678-9AB-CDEF0-1234-56789ABCDEF0}",
    "{+2345678-9ABC-DEF0-1234-56789ABCDEF0}",
    "{-2345678-9ABC-DEF0-1234-56789ABCDEF0}",
    "{1234567 -9ABC-DEF0-1234-56789ABCDEF0}",
    "{12345678-9ABC-DEF0-1234-56789ABCDEF0\u{ff}",
    "{\u{ff}1234-5678-9ABC-DEF0-123456789ABC}",
    "{\u{131}2345678-9ABC-DEF0-1234-56789ABCDEF0}",
];

const BASE: &str = "{12345678-9ABC-DEF0-1234-56789ABCDEF0}";
const TEXT: u64 = 0x1000;
const OUT: u64 = 0x100;

/// Scripting.Dictionary's class, as the runner registers it.
fn register_dictionary() {
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Scripting.Dictionary\\CLSID", "", b"{EE09B103-97E0-11CF-978F-00A02463E06F}");
}

/// `name(text, &guid)` with the GUID filled with 0xAA first: the HRESULT
/// and the GUID's bytes as the probe prints them.
fn run(memory: &mut Sparse, call: &mut dyn FnMut(&mut Sparse, &str, u64, u64) -> u64, name: &str, text: Option<&str>) -> String {
    memory.write_bytes(OUT as u32, &[0xAA; 16]).unwrap();
    let at = match text {
        Some(text) => {
            let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(TEXT as u32, &wide).unwrap();
            TEXT
        }
        None => 0,
    };
    let hr = call(memory, name, at, OUT);
    let out: String = memory.read_bytes(OUT as u32, 16).unwrap().iter().map(|b| format!("{b:02x}")).collect();
    format!("hr={hr:08x} out={out}")
}

/// Every `str noinit` and `pos` line of the probe's output, answered by
/// `call`.
fn replay(call: &mut dyn FnMut(&mut Sparse, &str, u64, u64) -> u64, memory: &mut Sparse) {
    register_dictionary();
    let mut checked = 0;
    for line in WINDOWS.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let (name, case, answer) = match words.as_slice() {
            ["str", "noinit", name, case, hr, out] => (*name, case.to_string(), format!("{hr} {out}")),
            ["str", "noinit", name, case, hr] => (*name, case.to_string(), hr.to_string()),
            ["pos", name, kind, index, hr, out] => (*name, format!("{kind} {index}"), format!("{hr} {out}")),
            _ => continue,
        };
        let text: Option<String> = if let Ok(index) = case.parse::<usize>() {
            INPUTS[index].map(str::to_owned)
        } else if let Some(index) = case.strip_prefix("spoil ") {
            let index: usize = index.parse().unwrap();
            let mut units: Vec<char> = BASE.chars().collect();
            units[index] = if matches!(units[index], '-' | '{' | '}') { 'x' } else { 'G' };
            Some(units.into_iter().collect())
        } else if let Some(length) = case.strip_prefix("prefix ") {
            Some(BASE[..length.parse::<usize>().unwrap()].to_owned())
        } else if let Some(index) = case.strip_prefix("more ") {
            Some(MORE[index.parse::<usize>().unwrap()].to_owned())
        } else {
            // nullout-good, nullout-bad, nullout-progid: a NULL GUID.
            let text = match case.as_str() {
                "nullout-good" => INPUTS[0],
                "nullout-bad" => INPUTS[5],
                _ => INPUTS[12],
            };
            let wide: Vec<u8> = text.unwrap().encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(TEXT as u32, &wide).unwrap();
            assert_eq!(format!("hr={:08x}", call(memory, name, TEXT, 0)), answer, "{name} {case}");
            checked += 1;
            continue;
        };
        assert_eq!(run(memory, call, name, text.as_deref()), answer, "{name} {case} {text:?}");
        checked += 1;
    }
    assert_eq!(checked, 4 * 33 + 2 * (38 + 38 + MORE.len()));
}

#[test]
fn guid_strings_are_read_as_windows_reads_them_in_a_64_bit_program() {
    let (ctx, mut memory) = x64();
    replay(&mut |m, name, text, out| crate::win32::nt6::testing::call(&ctx, m, name, &[text, out]), &mut memory);
}

#[test]
fn guid_strings_are_read_as_windows_reads_them_in_a_32_bit_program() {
    // Through the 32-bit entry, as a program's import makes the call.
    let (ctx, mut memory) = x86();
    replay(&mut |m, name, text, out| call32(&ctx, m, "ole32.dll", name, &[text as u32, out as u32]), &mut memory);
}

#[test]
fn a_brace_string_writes_each_field_once_it_is_whole() {
    // Data2 waits for its dash; Data4's second byte for the dash after it.
    let mut guid = [0xAA_u8; 16];
    let text: Vec<u16> = "{12345678-9ABC-DEF0-12345-6789ABCDEF0}".encode_utf16().collect();
    let hr = clsid_from_string(Some(&text), &mut |at, bytes| guid[at..at + bytes.len()].copy_from_slice(bytes));
    assert_eq!(hr, CO_E_CLASSSTRING);
    assert_eq!(guid, [0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 0x12, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA]);
    // A good one, in small letters.
    let text: Vec<u16> = "{00020400-0000-0000-c000-000000000046}".encode_utf16().collect();
    assert_eq!(iid_from_string(Some(&text), &mut |at, bytes| guid[at..at + bytes.len()].copy_from_slice(bytes)), S_OK);
    assert_eq!(guid, crate::win32::com::guid("00020400-0000-0000-C000-000000000046"));
}

#[test]
fn is_equal_guid_compares_the_sixteen_bytes() {
    // #1874: Double Commander calls OLE32's IsEqualGUID export; a stub's
    // 0 said no two GUIDs were the same.
    let unknown = crate::win32::com::guid("00000000-0000-0000-C000-000000000046");
    let dispatch = crate::win32::com::guid("00020400-0000-0000-C000-000000000046");
    let (ctx, mut memory) = x64();
    memory.write_bytes(0x1000, &unknown).unwrap();
    memory.write_bytes(0x1100, &unknown).unwrap();
    memory.write_bytes(0x1200, &dispatch).unwrap();
    assert_eq!(crate::win32::nt6::testing::call(&ctx, &mut memory, "IsEqualGUID", &[0x1000, 0x1100]), 1);
    assert_eq!(crate::win32::nt6::testing::call(&ctx, &mut memory, "IsEqualGUID", &[0x1000, 0x1200]), 0);
    let (ctx, mut memory) = x86();
    memory.write_bytes(0x1000, &unknown).unwrap();
    memory.write_bytes(0x1100, &unknown).unwrap();
    memory.write_bytes(0x1200, &dispatch).unwrap();
    assert_eq!(call32(&ctx, &mut memory, "ole32.dll", "IsEqualGUID", &[0x1000, 0x1100]), 1);
    assert_eq!(call32(&ctx, &mut memory, "ole32.dll", "IsEqualGUID", &[0x1000, 0x1200]), 0);
}
