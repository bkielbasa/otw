//! Locales by name and identifier against what Windows answered
//! scripts/windows-oracle/locale2298.c (testdata/locale2298-windows.txt,
//! #2298): every kept line is asked again, in a 64-bit and a 32-bit
//! process, through the system call interface, and OTW's answer printed
//! as the probe printed Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{read_wide, wide, x64, x86, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/locale2298-windows.txt");
const NAME: u32 = 0x1000;
const OUT: u32 = 0x2000;
const COUNTED: u32 = 0x3000;
const K32: &str = "KERNEL32.dll";
const NTDLL: &str = "ntdll.dll";

fn sys(ctx: &ApiContext, memory: &mut Sparse, wide: bool, dll: &str, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let outcome = SystemCalls::call(ctx, memory, dll, &import, &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) & 0xFFFF_FFFF
}

/// The last error as the program reads it.
fn last_error(ctx: &ApiContext, m: &mut Sparse, x64: bool) -> u64 {
    sys(ctx, m, x64, K32, "GetLastError", &[])
}

/// OTW's answer to what one probe line asked (`edge FUNCTION what`), as
/// the probe prints an answer.
fn answer(ctx: &ApiContext, m: &mut Sparse, x64: bool, asked: &str) -> String {
    let rest = asked.strip_prefix("edge ").unwrap();
    let (function, rest) = rest.split_once(' ').unwrap();
    let (name, rest) = match rest.strip_prefix('[') {
        Some(rest) => {
            let (name, rest) = rest.split_once(']').unwrap();
            (Some(name), rest.trim_start())
        }
        None => (None, rest),
    };
    let words: Vec<&str> = rest.split(' ').collect();
    let hex = |text: &str| u64::from_str_radix(text, 16).unwrap();
    let field = |key: &str| words.iter().find_map(|w| w.strip_prefix(key)).unwrap_or_else(|| panic!("{key} in {asked}"));

    sys(ctx, m, x64, K32, "SetLastError", &[0xDEAD]);
    let _ = m.write_bytes(OUT, &wide("untouched"));
    let name_at = match name {
        None | Some("(null)") => 0,
        Some(name) => {
            let _ = m.write_bytes(NAME, &wide(name));
            u64::from(NAME)
        }
    };
    let out = u64::from(OUT);
    let text_or_number = |m: &mut Sparse, n: u64, lctype: u64| {
        if lctype & 0x2000_0000 != 0 {
            format!("number {:X}", if n != 0 { m.read_u32(OUT).unwrap() } else { 0 })
        } else {
            format!("[{}]", read_wide(m, OUT))
        }
    };
    match function {
        "LCIDToLocaleName" => {
            let capacity = field("cap=").parse::<i32>().unwrap() as u32;
            let buffer = if field("buffer=") == "1" { out } else { 0 };
            let n = sys(ctx, m, x64, K32, function, &[hex(words[0]), buffer, u64::from(capacity), hex(field("flags="))]);
            format!("{n} error {} [{}]", last_error(ctx, m, x64), read_wide(m, OUT))
        }
        "IsValidLocale" => {
            let n = sys(ctx, m, x64, K32, function, &[hex(words[0]), hex(field("flags="))]);
            format!("{n} error {}", last_error(ctx, m, x64))
        }
        "GetLocaleInfoW" => {
            let lctype = hex(words[1]);
            let n = sys(ctx, m, x64, K32, function, &[hex(words[0]), lctype, out, 512]);
            format!("{n} error {} {}", last_error(ctx, m, x64), text_or_number(m, n, lctype))
        }
        "GetLocaleInfoEx" => {
            let lctype = hex(words[0]);
            let n = sys(ctx, m, x64, K32, function, &[name_at, lctype, out, 512]);
            format!("{n} error {} {}", last_error(ctx, m, x64), text_or_number(m, n, lctype))
        }
        "LocaleNameToLCID" => {
            let lcid = sys(ctx, m, x64, K32, function, &[name_at, hex(field("flags="))]);
            format!("{lcid:X} error {}", last_error(ctx, m, x64))
        }
        "ResolveLocaleName" => {
            let capacity = field("cap=").parse::<i32>().unwrap();
            let args = if capacity < 0 { [name_at, 0, 0] } else { [name_at, out, capacity as u64] };
            let n = sys(ctx, m, x64, K32, function, &args);
            format!("{n} error {} [{}]", last_error(ctx, m, x64), read_wide(m, OUT))
        }
        "IsValidLocaleName" => {
            let n = sys(ctx, m, x64, K32, function, &[name_at]);
            format!("{n} error {}", last_error(ctx, m, x64))
        }
        "RtlLcidToLocaleName" => {
            // A counted string of 86 characters' room at OUT.
            let _ = m.write_bytes(COUNTED, &[0, 0, 172, 0, 0, 0, 0, 0]);
            let _ = m.write_bytes(COUNTED + if x64 { 8 } else { 4 }, &u64::from(OUT).to_le_bytes());
            let status = sys(ctx, m, x64, NTDLL, function, &[hex(words[0]), u64::from(COUNTED), hex(field("flags=")), 0]);
            let length = m.read_u32(COUNTED).unwrap() & 0xFFFF;
            format!("{status:08X} {length} [{}]", read_wide(m, OUT))
        }
        "RtlLocaleNameToLcid" => {
            let _ = m.write_u32(OUT, 0xDEAD);
            let status = sys(ctx, m, x64, NTDLL, function, &[name_at, out, hex(field("flags="))]);
            format!("{status:08X} {:X}", m.read_u32(OUT).unwrap())
        }
        other => panic!("{other}: not replayed"),
    }
}

fn replay(wide: bool) {
    let (ctx, mut m) = if wide { x64() } else { x86() };
    let mut asked_lines = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("edge ")) {
        let (asked, _) = line.split_once(": ").unwrap();
        assert_eq!(format!("{asked}: {}", answer(&ctx, &mut m, wide, asked)), line, "x64={wide}");
        asked_lines += 1;
    }
    assert!(asked_lines > 200, "{asked_lines} lines replayed");
}

#[test]
fn a_64_bit_program_gets_windows_answers_for_names_and_identifiers() {
    replay(true);
}

#[test]
fn a_32_bit_program_gets_windows_answers_for_names_and_identifiers() {
    replay(false);
}

#[test]
fn the_table_is_sorted_and_its_rows_point_at_rows() {
    assert!(LOCALES.len() > 900);
    assert!(LOCALES.windows(2).all(|w| w[0].name.to_ascii_lowercase() < w[1].name.to_ascii_lowercase()), "sorted by name, no duplicates");
    assert!(LCIDS.windows(2).all(|w| w[0].0 < w[1].0), "sorted by identifier");
    for row in LOCALES {
        let resolved = &LOCALES[usize::from(row.resolved)];
        assert!(!resolved.neutral, "{} resolves to a specific locale, not {}", row.name, resolved.name);
        assert_eq!(row.text.matches('\t').count(), Field::NativeDisplay as usize + 1, "{}", row.name);
    }
    for &(lcid, plain, neutral, _) in LCIDS {
        assert!(usize::from(plain) < LOCALES.len() && usize::from(neutral) < LOCALES.len(), "{lcid:#x}");
        assert!(!LOCALES[usize::from(plain)].neutral, "{lcid:#x} is named as a specific locale without the flag");
    }
}

#[test]
fn every_locale_with_an_identifier_goes_to_it_and_back() {
    // What the issue was: every name was 0x409 and every identifier en-US.
    let mut own = 0;
    for row in LOCALES.iter().filter(|row| !row.neutral && row.lcid != CUSTOM_UNSPECIFIED) {
        assert_eq!(lcid_of_name(Some(row.name), false), Some(row.lcid));
        assert_eq!(by_lcid(row.lcid, false).map(|back| back.name), Some(row.name));
        own += 1;
    }
    assert!(own > 200, "{own} locales with an identifier of their own");
    for (name, lcid) in [("de-DE", 0x407), ("fr-FR", 0x40C), ("ja-JP", 0x411), ("pt-BR", 0x416), ("ru-RU", 0x419), ("zh-TW", 0x404), ("en-GB", 0x809), ("es-ES", 0xC0A)] {
        assert_eq!(lcid_of_name(Some(name), false), Some(lcid), "{name}");
        assert_eq!(by_lcid(lcid, false).unwrap().name, name);
    }
}

#[test]
fn a_locale_says_which_one_it_is() {
    let value = |name: &str, lctype: u32| value(by_name(name).unwrap(), lctype).unwrap();
    assert_eq!(value("pl-PL", 0x1001), "Polish");
    assert_eq!(value("pl-PL", 0x1002), "Poland");
    assert_eq!(value("pl-PL", 0x72), "Polish (Poland)");
    assert_eq!(value("pl-PL", 0x73), "polski (Polska)");
    assert_eq!(value("pl", 0x72), "Polish");
    assert_eq!(value("pl-PL", 0x01), "0415");
    assert_eq!(value("pl-PL", 0x03), "PLK");
    assert_eq!(value("pl-PL", 0x15), "PLN");
    assert_eq!(value("pl-PL", 0x1004), "1250");
    assert_eq!(value("pl-PL", 0x0B), "852");
    assert_eq!(value("de-DE", 0x59), "de");
    assert_eq!(value("de-DE", 0x5A), "DE");
    assert_eq!(value("de-DE", 0x1002), "Germany");
    assert_eq!(value("de-DE", 0x04), "Deutsch");
    assert_eq!(value("ja-JP", 0x1004), "932");
    assert_eq!(value("zh-CN", 0x6D), "zh-Hans");
    assert_eq!(value("zh-CN", 0x72), "Chinese (Simplified, Mainland China)", "a display name that is not language (country)");
    assert_eq!(value("sr-Latn-RS", 0x6D), "sr-Latn");
    // The formats are not the table's.
    assert_eq!(super::value(by_name("pl-PL").unwrap(), 0x1F), None);
}

#[test]
fn names_are_found_without_case_with_an_underscore_and_with_their_own_script() {
    assert_eq!(by_name("PL-pl").unwrap().name, "pl-PL");
    assert_eq!(by_name("pl_PL").unwrap().name, "pl-PL");
    assert_eq!(by_name("zh-hans-cn").unwrap().name, "zh-CN");
    assert_eq!(by_name("de-de_PHONEB").unwrap().name, "de-DE_phoneb");
    assert!(by_name("en-Latn-US").is_none(), "Latin is not a script en-US is listed under");
    assert!(by_name("xx-YY").is_none());
    assert_eq!(by_name("").unwrap().lcid, 0x7F);
    for name in ["xx", "xx-YY", "x-foo", "pl-PL-x-foo", "en-US-posix", "und", "plk", "en-Latn-US", "pl_XX"] {
        assert!(is_well_formed(name), "{name}");
    }
    for name in ["", "e", "root", "english", "pl-", "-PL", " pl-PL", "pl PL", "x", "pl-abcdefghi", "p1"] {
        assert!(!is_well_formed(name), "{name:?}");
    }
    assert_eq!(parent_of_other("pl-XX"), "pl");
    assert_eq!(parent_of_other("pl-PL-x-foo"), "pl-PL");
    assert_eq!(parent_of_other("x-foo"), "");
    assert_eq!(parent_of_other("xx"), "");
}

#[test]
fn the_a_function_and_other_locales_values_come_from_the_table() {
    let (ctx, mut m) = x86();
    let narrow = |m: &mut Sparse| {
        let bytes = m.read_bytes(OUT, 64).unwrap();
        String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap()]).into_owned()
    };
    let args = |lcid: u64, lctype: u64| [lcid, lctype, u64::from(OUT), 64];
    assert_eq!(sys(&ctx, &mut m, false, K32, "GetLocaleInfoA", &args(0x407, 0x1002)), 8);
    assert_eq!(narrow(&mut m), "Germany");
    assert_eq!(sys(&ctx, &mut m, false, K32, "GetLocaleInfoA", &args(0x40C, 0x5C)), 6);
    assert_eq!(narrow(&mut m), "fr-FR");
    // An identifier that is no locale's.
    assert_eq!(sys(&ctx, &mut m, false, K32, "GetLocaleInfoA", &args(0x12345, 0x5C)), 0);
    assert_eq!(last_error(&ctx, &mut m, false), 87);
    // The user's locale keeps its formats.
    assert_eq!(sys(&ctx, &mut m, false, K32, "GetLocaleInfoA", &args(0x400, 0x1F)), 9);
    assert_eq!(narrow(&mut m), "M/d/yyyy");
}
