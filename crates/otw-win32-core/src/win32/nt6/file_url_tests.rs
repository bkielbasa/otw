//! The conversions' lines of the measured testdata/fileurl2435-windows.txt
//! (#2435) replayed through the A and W calls of a 32-bit and a 64-bit
//! program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;

const MEASURED: &str = include_str!("../testdata/fileurl2435-windows.txt");
const TEXT: u32 = 0x1000;
const OUT: u32 = 0x3000;
const LENGTH: u32 = 0x5000;

/// Text of a kept line, in quotes, `\uXXXX` one unit.
pub(crate) fn units(quoted: &str) -> Vec<u16> {
    let text = quoted.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or_else(|| panic!("{quoted}"));
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let code = text[at..].strip_prefix("\\u").and_then(|t| t.get(..4)).and_then(|t| u16::from_str_radix(t, 16).ok());
        out.push(code.unwrap_or_else(|| u16::from(text.as_bytes()[at])));
        at += if code.is_some() { 6 } else { 1 };
    }
    out
}

/// A 32-bit and a 64-bit program.
fn programs() -> [(ApiContext, Sparse); 2] {
    [false, true].map(|x64| {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().needs_nt = true;
        (ctx, Sparse::new(if x64 { 8 } else { 4 }))
    })
}

fn call_as(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    let args = if ctx.shared.borrow().x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
    SystemCalls::call(ctx, memory, "SHLWAPI.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// `text` at TEXT; false when the A function's code page lacks some of it.
fn put(memory: &mut Sparse, text: &[u16], wide: bool) -> bool {
    let bytes = unicode::wide_to_cp(unicode::ACP, text);
    if wide {
        unicode::write_wide(memory, TEXT, text, true);
    } else {
        memory.write_bytes(TEXT, &[bytes.as_slice(), &[0]].concat()).unwrap();
    }
    wide || unicode::cp_to_wide(unicode::ACP, &bytes) == text
}

fn result(memory: &mut Sparse, wide: bool) -> Vec<u16> {
    if wide { unicode::read_wstr(memory, OUT) } else { unicode::cp_to_wide(unicode::ACP, &crate::win32::read_cstr(memory, OUT)) }
}

/// A conversion with a buffer of `room`: HRESULT, *length and the text.
fn convert(ctx: &ApiContext, memory: &mut Sparse, function: &str, room: u32, flags: u32) -> (u32, u32, Vec<u16>) {
    memory.write_bytes(OUT, &[0xCC; 8]).unwrap();
    memory.write_u32(LENGTH, room).unwrap();
    let hr = call_as(ctx, memory, function, &[TEXT, OUT, LENGTH, flags]);
    let length = memory.read_u32(LENGTH).unwrap();
    let text = if hr <= 1 { result(memory, function.ends_with('W')) } else { Vec::new() };
    if hr > 1 {
        assert_eq!(memory.read_bytes(OUT, 8), Some(vec![0xCC; 8]), "{function}: untouched");
    }
    (hr, length, text)
}

/// What the A function gives where the W one gives `text`.
fn through_the_code_page(text: &[u16], wide: bool) -> Vec<u16> {
    if wide { text.to_vec() } else { unicode::cp_to_wide(unicode::ACP, &unicode::wide_to_cp(unicode::ACP, text)) }
}

#[test]
fn every_measured_conversion_answers_as_windows() {
    let mut lines = [0; 4];
    for (ctx, memory) in &mut programs() {
        for line in MEASURED.lines().filter(|l| !l.starts_with(['#', '='])) {
            let Some((asked, answer)) = line.split_once(" -> ") else { continue };
            let (kind, rest) = asked.split_once(' ').unwrap();
            for suffix in ["A", "W"] {
                let wide = suffix == "W";
                match kind {
                    "url" => {
                        lines[0] += 1;
                        let (path, kinds) = answer.rsplit_once(" | ").unwrap();
                        if !put(memory, &units(rest), wide) {
                            continue;
                        }
                        let (hr, length, text) = convert(ctx, memory, &format!("PathCreateFromUrl{suffix}"), 2000, 0);
                        if path == "invalid" {
                            assert_eq!((hr, length), (0x8007_0057, 2000), "{suffix} {line}");
                        } else {
                            let expected = through_the_code_page(&units(path), wide);
                            assert_eq!((hr, String::from_utf16_lossy(&text)), (0, String::from_utf16_lossy(&expected)), "{suffix} {line}");
                            assert_eq!(length as usize, expected.len(), "{suffix} {line}");
                        }
                        let kinds = u32::from_str_radix(kinds, 16).unwrap();
                        let is = (0..8).fold(0, |bits, kind| bits | call_as(ctx, memory, &format!("UrlIs{suffix}"), &[TEXT, kind]) << kind);
                        assert_eq!(format!("{is:02x}"), format!("{kinds:02x}"), "{suffix} {line}");
                        assert_eq!(call_as(ctx, memory, &format!("PathIsURL{suffix}"), &[TEXT]), kinds & 1, "{suffix} {line}");
                    }
                    "path" => {
                        lines[1] += 1;
                        let given = units(rest);
                        if !put(memory, &given, wide) {
                            continue;
                        }
                        let (hr, length, text) = convert(ctx, memory, &format!("UrlCreateFromPath{suffix}"), 2000, 0);
                        let expected = if answer == "as given" { (1, given) } else { (0, units(answer)) };
                        assert_eq!((hr, String::from_utf16_lossy(&text)), (expected.0, String::from_utf16_lossy(&expected.1)), "{suffix} {line}");
                        assert_eq!(length as usize, expected.1.len(), "{suffix} {line}");
                    }
                    "room" => {
                        lines[2] += 1;
                        let (room, rest) = rest.split_once(' ').unwrap();
                        let (kind, text) = rest.split_once(' ').unwrap();
                        put(memory, &units(text), wide);
                        let function = if kind == "url" { "PathCreateFromUrl" } else { "UrlCreateFromPath" };
                        let (hr, length, _) = convert(ctx, memory, &format!("{function}{suffix}"), room.parse().unwrap(), 0);
                        assert_eq!(format!("{hr:08x} {length}"), answer, "{suffix} {line}");
                    }
                    "UrlCanonicalizeW" | "UrlEscapeW" | "UrlUnescapeW" if wide => {
                        lines[3] += 1;
                        let (flags, text) = rest.split_once(' ').unwrap();
                        put(memory, &units(text), true);
                        let (hr, _, text) = convert(ctx, memory, kind, 2000, u32::from_str_radix(flags, 16).unwrap());
                        assert_eq!((hr, String::from_utf16_lossy(&text)), (0, String::from_utf16_lossy(&units(answer))), "{line}");
                    }
                    _ => {}
                }
            }
        }
    }
    assert_eq!(lines, [4 * 197, 4 * 75,4 * 10, 2 * 26], "every line");
}

/// The characters a path's URL escapes, each a single `%XX`.
#[test]
fn a_paths_characters_are_escaped_as_windows_does() {
    let line = MEASURED.lines().find_map(|l| l.strip_prefix("escaped ")).unwrap();
    let hex = |text: &str| u16::from_str_radix(text, 16).unwrap();
    let ranges: Vec<(u16, u16)> = line.split(' ').map(|r| r.split_once('-').unwrap_or((r, r))).map(|(a, b)| (hex(a), hex(b))).collect();
    for unit in 1..0x180u16 {
        let path = [&units("\"C:\\a\"")[..], &[unit, u16::from(b'b')]].concat();
        let url = String::from_utf16(&url_from_path(&path, false)).unwrap();
        let expected = match unit {
            _ if ranges.iter().any(|&(from, to)| (from..=to).contains(&unit)) => format!("%{unit:02X}"),
            9 | 10 | 13 => String::new(),
            0x5C => "/".to_string(),
            _ => char::from_u32(unit.into()).unwrap().to_string(),
        };
        assert_eq!(url, format!("file:///C:/a{expected}b"), "{unit:X}");
    }
}

/// A NULL text, buffer or length: E_INVALIDARG.
#[test]
fn nothing_to_convert_or_no_room_for_it_is_an_invalid_argument() {
    for (ctx, memory) in &mut programs() {
        for function in ["PathCreateFromUrlA", "PathCreateFromUrlW", "UrlCreateFromPathA", "UrlCreateFromPathW"] {
            put(memory, &units("\"file:///C:/a\""), function.ends_with('W'));
            memory.write_u32(LENGTH, 100).unwrap();
            for args in [[0, OUT, LENGTH, 0], [TEXT, 0, LENGTH, 0], [TEXT, OUT, 0, 0]] {
                assert_eq!(call_as(ctx, memory, function, &args), 0x8007_0057, "{function} {args:x?}");
            }
            assert_eq!(memory.read_u32(LENGTH), Some(100), "{function}");
            assert_eq!(crate::win32::arg_count("SHLWAPI.dll", &ImportName::named(function)), Some(4), "{function}");
        }
    }
}
