//! The measured testdata/urla2455-windows.txt (#2455, #2454) replayed
//! through the A and W functions of a 32-bit and a 64-bit program, the
//! same calls with everything above 4 GiB, and what clr.dll's loader asks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::{file_url::{self, tests_units as units}, testing::{High, Sparse}};
use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

const MEASURED: &str = include_str!("../testdata/urla2455-windows.txt");
/// How many lines of each kind there are, so that none goes unread.
const ESCAPES: usize = 98;
const CANONS: usize = 222;
const UNESCAPES: usize = 20;
const COMBINES: usize = 40;
const PARTS: usize = 37;
const CHARACTERS: usize = 14 + 18;
const ROOMS: usize = 66;
const LONGS: usize = 6;
const ALLOCS: usize = 11;
/// The room the probe's buffers had.
const ROOM: u32 = 8000;
const TEXT: u64 = 0x1_0000;
const RELATIVE: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;
const LENGTH: u64 = 0x4_0000;

fn string(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("{text}"))
}

/// Each `"..."` a line starts with, commas between them, and the rest.
fn quoted(mut text: &str) -> (Vec<&str>, &str) {
    let mut found = Vec::new();
    loop {
        let end = text[1..].find('"').unwrap_or_else(|| panic!("{text}")) + 2;
        found.push(&text[..end]);
        text = &text[end..];
        match text.strip_prefix(',') {
            Some(more) => text = more,
            None => return (found, text),
        }
    }
}

/// What a function answered: HRESULT, `*length`, the text.
type Answer = (u32, u32, Vec<u16>);

/// The answer a RESULT stands for (`given`: the text of `=`), and what is
/// left of it.
fn answer<'a>(result: &'a str, given: &[u16]) -> (Answer, &'a str) {
    let (hr, text, rest) = if let Some(rest) = result.strip_prefix('=') {
        (0, given.to_vec(), rest)
    } else if result.starts_with('"') {
        let (text, rest) = quoted(result);
        (0, units(text[0]), rest)
    } else {
        (hex(&result[..8]), Vec::new(), &result[8..])
    };
    let size = if hr > 1 { ROOM } else { text.len() as u32 };
    match rest.strip_prefix('#') {
        Some(count) => {
            let end = count.find(' ').unwrap_or(count.len());
            ((hr, count[..end].parse().unwrap(), text), &count[end..])
        }
        None => ((hr, size, text), rest),
    }
}

/// The answers of the W and the A function a RESULT stands for; the A
/// one's text is its bytes, one to a unit.
fn answers(result: &str, given: &[u16]) -> [(bool, Answer); 2] {
    let (wide, rest) = answer(result, given);
    let bytes = |text: &[u16]| unicode::wide_to_cp(unicode::ACP, text).into_iter().map(u16::from).collect::<Vec<u16>>();
    let narrow = match rest.strip_prefix(" A:") {
        Some(rest) => answer(rest, given).0,
        None => {
            assert_eq!(rest, "", "{result}");
            let text = bytes(&wide.2);
            (wide.0, if wide.0 > 1 { wide.1 } else { text.len() as u32 }, text)
        }
    };
    [(true, wide), (false, narrow)]
}

/// A program: its memory and its calls.
struct Program<M> {
    ctx: ApiContext,
    memory: M,
    /// Added to every address.
    base: u64,
    /// The answers that were not Windows'.
    wrong: Vec<String>,
}

fn programs() -> [Program<Sparse>; 2] {
    [false, true].map(|x64| program(x64, Sparse::new(if x64 { 8 } else { 4 }), 0))
}

fn program<M>(x64: bool, memory: M, base: u64) -> Program<M> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = true;
    Program { ctx, memory, base, wrong: Vec::new() }
}

impl<M: GuestMemory> Program<M> {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let args = if self.ctx.shared.borrow().x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        SystemCalls::call(&self.ctx, &mut self.memory, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// `text` for a function; false when the A one's code page lacks some.
    fn put(&mut self, at: u64, text: &[u16], wide: bool) -> bool {
        if wide {
            unicode::write_wide_at(&mut self.memory, self.base + at, text, true);
            return true;
        }
        let bytes = unicode::wide_to_cp(unicode::ACP, text);
        self.memory.write_bytes_at(self.base + at, &[bytes.as_slice(), &[0]].concat()).unwrap();
        unicode::cp_to_wide(unicode::ACP, &bytes) == text
    }

    fn text(&mut self, at: u64, wide: bool) -> Vec<u16> {
        let at = self.base + at;
        if wide { unicode::read_wstr_at(&mut self.memory, at) } else { crate::kernel::memory::read_long_cstr_at(&mut self.memory, at).into_iter().map(u16::from).collect() }
    }

    /// The function (escape, canon, unescape, combine or part) of TEXT into
    /// OUT; `None` when the A one cannot be asked.
    fn answer(&mut self, function: &str, wide: bool, text: &[u16], more: &[u64], relative: Option<&[u16]>) -> Option<Answer> {
        if !self.put(TEXT, text, wide) || !relative.map_or(true, |relative| self.put(RELATIVE, relative, wide)) {
            return None;
        }
        self.memory.write_bytes_at(self.base + OUT, &[0x5A; 8]).unwrap();
        self.memory.write_u32_at(self.base + LENGTH, ROOM).unwrap();
        let mut args = vec![self.base + TEXT];
        args.extend(relative.map(|_| self.base + RELATIVE));
        args.extend([self.base + OUT, self.base + LENGTH]);
        args.extend(more);
        let hr = self.call("SHLWAPI.dll", &named(function, wide), &args);
        let length = self.memory.read_u32_at(self.base + LENGTH).unwrap();
        if hr > 1 {
            assert_eq!(self.memory.read_bytes_at(self.base + OUT, 8), Some(vec![0x5A; 8]), "{function} {}: untouched", string(text));
        }
        Some((hr, length, if hr > 1 { Vec::new() } else { self.text(OUT, wide) }))
    }

    /// One RESULT of a line against the W and the A function.
    fn check(&mut self, line: &str, function: &str, text: &[u16], more: &[u64], relative: Option<&[u16]>, result: &str) {
        for (wide, (hr, length, expected)) in answers(result, relative.unwrap_or(text)) {
            let Some(got) = self.answer(function, wide, text, more, relative) else { continue };
            if got != (hr, length, expected.clone()) {
                let shown = |(hr, length, text): (u32, u32, &[u16])| format!("{hr:x}#{length} {:?}", string(text));
                let (got, expected) = (shown((got.0, got.1, &got.2)), shown((hr, length, &expected)));
                self.wrong.push(format!("{} {more:x?} {:?} of {line:.120}\n  gives   {got}\n  Windows {expected}", named(function, wide), relative.map(string)));
            }
        }
    }

    /// Nothing [`Program::check`]ed answered otherwise.
    fn all_as_windows(&self) {
        assert!(self.wrong.is_empty(), "{} answers are not Windows':\n{}", self.wrong.len(), self.wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    }
}

fn named(function: &str, wide: bool) -> String {
    let name = match function {
        "escape" => "UrlEscape",
        "canon" => "UrlCanonicalize",
        "unescape" => "UrlUnescape",
        "combine" => "UrlCombine",
        _ => "UrlGetPart",
    };
    format!("{name}{}", if wide { 'W' } else { 'A' })
}

/// The lines of the kinds `wanted`, and the flags a line's first result
/// stands for: those its function's last `flags` line has.
fn lines(wanted: &[&str]) -> Vec<(&'static str, &'static str, Vec<u32>)> {
    let mut tables = std::collections::BTreeMap::new();
    let mut out = Vec::new();
    for line in MEASURED.lines().filter(|line| !line.starts_with(['#', '='])) {
        let (kind, rest) = line.split_once(' ').unwrap();
        if kind == "flags" {
            let (function, flags) = rest.split_once(' ').unwrap();
            tables.insert(function, flags.split(',').map(hex).collect::<Vec<_>>());
        } else if wanted.contains(&kind) {
            let flags = tables.get(kind.trim_start_matches("chars-")).cloned().unwrap_or_default();
            out.push((kind, rest, flags));
        }
    }
    out
}

/// (flag, RESULT) of every flag of a line `| RESULT | FLAGS RESULT ...`.
fn by_flag<'a>(results: &'a str, flags: &[u32]) -> Vec<(u32, &'a str)> {
    let mut results = results.trim_start_matches(" | ").split(" | ");
    let usual = results.next().unwrap();
    let named: Vec<(u32, &str)> = results
        .flat_map(|result| {
            let (flags, result) = result.split_once(' ').unwrap();
            flags.split(',').map(move |flag| (hex(flag), result))
        })
        .collect();
    assert!(named.iter().all(|(flag, _)| flags.contains(flag)), "{named:x?}");
    flags.iter().map(|&flag| (flag, named.iter().find(|(named, _)| *named == flag).map_or(usual, |(_, result)| *result))).collect()
}

#[test]
fn every_measured_escape_canonicalize_and_unescape_answers_as_windows() {
    let lines = lines(&["escape", "canon", "unescape"]);
    assert_eq!(["escape", "canon", "unescape"].map(|kind| lines.iter().filter(|line| line.0 == kind).count()), [ESCAPES, CANONS, UNESCAPES]);
    for program in &mut programs() {
        for (function, line, flags) in &lines {
            let (text, results) = quoted(line);
            for (flag, result) in by_flag(results, flags) {
                program.check(line, function, &units(text[0]), &[flag.into()], None, result);
            }
        }
        program.all_as_windows();
    }
}

#[test]
fn every_measured_combine_and_part_answers_as_windows() {
    let combines = lines(&["combine"]);
    let parts = lines(&["part"]);
    assert_eq!((combines.len(), parts.len()), (COMBINES, PARTS));
    for program in &mut programs() {
        for (_, line, _) in &combines {
            let (flags, rest) = line.split_once(' ').unwrap();
            let (base, results) = quoted(rest);
            for result in results.split(" | ").skip(1) {
                let (relatives, result) = quoted(result);
                for relative in relatives {
                    program.check(line, "combine", &units(base[0]), &[hex(flags).into()], Some(&units(relative)), result.trim_start());
                }
            }
        }
        for (_, line, _) in &parts {
            let (url, results) = quoted(line);
            for result in results.split(" | ").skip(1) {
                let (parts, result) = result.split_once(' ').unwrap();
                for part in parts.split(',') {
                    let (part, keep) = part.strip_suffix("+1").map_or((part, 0), |part| (part, 1));
                    program.check(line, "part", &units(url[0]), &[part.parse().unwrap(), keep], None, result);
                }
            }
        }
        program.all_as_windows();
    }
}

/// Which characters come out as %XX, left out and otherwise.
#[test]
fn every_character_is_escaped_as_windows_escapes_it() {
    let lines = lines(&["chars-escape", "chars-canon"]);
    assert_eq!(lines.len(), CHARACTERS);
    for program in &mut programs() {
        for (kind, line, flags) in &lines {
            let function = kind.trim_start_matches("chars-");
            let (text, results) = quoted(line);
            let text = units(text[0]);
            let star = text.iter().position(|&unit| unit == u16::from(b'*')).unwrap();
            let with = |middle: &[u16]| [&text[..star], middle, &text[star + 1..]].concat();
            for (flag, result) in by_flag(results, flags) {
                let (result, other_a) = result.split_once(" A:").map_or((result, 0), |(result, n)| (result, n.parse().unwrap()));
                let in_list = |list: &str, unit: u16| {
                    result.split(' ').filter_map(|part| part.strip_prefix(list)).flat_map(|ranges| ranges.split(',')).any(|range| {
                        let (from, to) = range.split_once('-').unwrap_or((range, range));
                        (hex(from)..=hex(to)).contains(&unit.into())
                    })
                };
                let mut differs = 0;
                for unit in 1..=0x180u16 {
                    let given = with(&[unit]);
                    let (_, _, got) = program.answer(function, true, &given, &[flag.into()], None).unwrap();
                    let escaped = with(&format!("%{unit:02X}").encode_utf16().collect::<Vec<_>>());
                    let expected = if in_list("e:", unit) { "e" } else if in_list("d:", unit) { "d" } else if in_list("o:", unit) { "o" } else { "as given" };
                    let is = if got == escaped { "e" } else if got == with(&[]) { "d" } else if got != given { "o" } else { "as given" };
                    assert_eq!(is, expected, "{kind} {line:.60} {flag:x} U+{unit:04X}: {}", string(&got));
                    if let Some((_, _, narrow)) = program.answer(function, false, &given, &[flag.into()], None) {
                        differs += usize::from(narrow != unicode::wide_to_cp(unicode::ACP, &got).into_iter().map(u16::from).collect::<Vec<_>>());
                    }
                }
                assert_eq!(differs, other_a, "{kind} {line:.60} {flag:x}: the A function's");
            }
        }
    }
}

/// The buffers: too small, missing, the text's own.
#[test]
fn every_measured_buffer_is_used_as_windows_uses_it() {
    let rooms = lines(&["room"]);
    assert_eq!(rooms.len(), ROOMS);
    for program in &mut programs() {
        for (_, line, _) in &rooms {
            let (function, rest) = line.split_once(' ').unwrap();
            let (text, rest) = quoted(rest);
            let text = units(text[0]);
            let (asked, answered) = rest.trim_start().split_once(" -> ").unwrap();
            let asked: Vec<&str> = asked.split(' ').collect();
            let (size, flags) = (asked[0].parse::<u32>().unwrap(), hex(asked[asked.len() - 1]));
            let missing = |what: &str| asked.contains(&what);
            let (w, a) = answered.split_once(" A:").unwrap_or((answered, answered));
            for (wide, answered) in [(true, w), (false, a)] {
                assert!(program.put(TEXT, &text, wide));
                program.put(RELATIVE, &units("\"x\""), wide);
                program.memory.write_bytes_at(OUT, &[0x5A; 64]).unwrap();
                program.memory.write_u32_at(LENGTH, size).unwrap();
                let or_null = |at: u64, what: &str| if missing(what) { 0 } else { at };
                let out = if missing("in-place") { TEXT } else { or_null(OUT, "no-buffer") };
                let mut args = vec![or_null(TEXT, "no-text")];
                args.extend((function == "combine").then_some(RELATIVE));
                args.extend([out, or_null(LENGTH, "no-size")]);
                args.extend((function == "part").then_some(2));
                args.push(flags.into());
                let hr = program.call("SHLWAPI.dll", &named(function, wide), &args);
                let asked = format!("{} {line}", named(function, wide));
                let (code, shown) = answered.split_once(' ').unwrap();
                assert_eq!(format!("{hr:08x}#{}", program.memory.read_u32_at(LENGTH).unwrap()), code, "{asked}");
                // The buffer, and after it the text's own.
                let given = if let Some(given) = shown.strip_prefix('-') {
                    assert_eq!(program.memory.read_bytes_at(OUT, 64), Some(vec![0x5A; 64]), "{asked}: untouched");
                    given
                } else {
                    let (result, given) = quoted(shown);
                    assert_eq!(string(&program.text(OUT, wide)), string(&units(result[0])), "{asked}");
                    given
                };
                let given = if given.is_empty() { text.clone() } else { units(given.trim_start()) };
                let given = if wide || missing("in-place") || flags & URL_UNESCAPE_INPLACE != 0 { given } else { unicode::wide_to_cp(unicode::ACP, &given).into_iter().map(u16::from).collect() };
                assert_eq!(string(&program.text(TEXT, wide)), string(&given), "{asked}: the text's");
            }
        }
    }
}

/// Texts longer than INTERNET_MAX_URL_LENGTH.
#[test]
fn long_urls_are_taken_whole() {
    let longs = lines(&["long"]);
    assert_eq!(longs.len(), LONGS);
    for program in &mut programs() {
        for (_, line, _) in &longs {
            let (asked, answered) = line.split_once(" -> ").unwrap();
            let (function, size) = asked.split_once(' ').unwrap();
            let mut text = units(if function == "part" { "\"http://\"" } else { "\"http://h/\"" });
            text.resize(size.parse().unwrap(), b'a'.into());
            let relative = units("\"x\"");
            let more: &[u64] = if function == "part" { &[2, 0] } else { &[0] };
            for wide in [true, false] {
                let (hr, length, result) = program.answer(function, wide, &text, more, (function == "combine").then_some(&relative[..])).unwrap();
                assert_eq!(format!("{hr:08x}#{length} {}", result.len()), answered, "{line} {wide}");
            }
        }
    }
}

/// PathCreateFromUrlAlloc: the path in a block of LocalAlloc's, just as
/// long; NULL where there is none. (Windows faults without a place for it.)
#[test]
fn every_measured_path_is_allocated_as_windows_allocates_it() {
    let allocs = lines(&["alloc"]);
    assert_eq!(allocs.len(), ALLOCS);
    for program in &mut programs() {
        let pointer = if program.ctx.shared.borrow().x64 { 8 } else { 4 };
        for (_, line, _) in &allocs {
            let (asked, answered) = line.split_once(" -> ").unwrap();
            let (url, reserved) = asked.rsplit_once(' ').unwrap();
            let at = if url == "NULL" { 0 } else { TEXT };
            if at != 0 {
                program.put(TEXT, &units(url), true);
            }
            program.memory.write_bytes_at(OUT, &[0x5A; 16]).unwrap();
            let hr = program.call("SHLWAPI.dll", "PathCreateFromUrlAlloc", &[at, OUT, hex(reserved).into()]);
            let after = program.memory.read_bytes_at(OUT + pointer, 16 - pointer as usize).unwrap();
            assert!(after.iter().all(|&byte| byte == 0x5A), "{line}: one pointer");
            let block = program.memory.read_u32_at(OUT).unwrap();
            let got = if block == 0 {
                format!("{hr:08x} NULL")
            } else {
                let path = string(&program.text(block.into(), true));
                let size = program.call("KERNEL32.dll", "LocalSize", &[block.into()]);
                assert_eq!(program.call("KERNEL32.dll", "LocalFree", &[block.into()]), 0, "{line}: freed");
                format!("{hr:08x} \"{path}\" {size}")
            };
            let (code, expected) = answered.split_once(' ').unwrap();
            let expected = if expected == "NULL" {
                expected.to_string()
            } else {
                let (path, size) = quoted(expected);
                format!("\"{}\"{size}", string(&units(path[0])))
            };
            assert_eq!(got, format!("{code} {expected}"), "{line}");
        }
        assert_eq!(program.call("SHLWAPI.dll", "PathCreateFromUrlAlloc", &[TEXT, 0, 0]), 0x8007_0057);
    }
}

/// Texts, buffers, lengths and the pointer to the path above 4 GiB, at
/// addresses whose low half is that of nothing (#2007).
#[test]
fn everything_may_be_above_4_gib() {
    let mut program = program(true, High::new(), 0x8_0000_0000);
    for (function, text, relative, more, result) in [
        ("escape", "\"http://h/a b\"", None, &[0u64][..], "\"http://h/a%20b\""),
        ("canon", "\"http://H/a/../b\"", None, &[0], "\"http://h/b\""),
        ("unescape", "\"a%20b\"", None, &[0], "\"a b\""),
        ("combine", "\"http://h/a/b\"", Some("\"c\""), &[0], "\"http://h/a/c\""),
        ("part", "\"http://h/a\"", None, &[2, 1], "\"http:h\""),
        ("escape", "\"\"", None, &[0], "= A:00000001#0"),
    ] {
        program.check(text, function, &units(text), more, relative.map(units).as_deref(), result);
    }
    program.all_as_windows();
    for wide in [true, false] {
        // In place, and too small.
        program.put(TEXT, &units("\"a%20b\""), wide);
        assert_eq!(program.call("SHLWAPI.dll", &named("unescape", wide), &[program.base + TEXT, 0, 0, URL_UNESCAPE_INPLACE.into()]), 0);
        assert_eq!(string(&program.text(TEXT, wide)), "a b");
        program.memory.write_u32_at(program.base + LENGTH, 2).unwrap();
        let args = [TEXT, OUT, LENGTH].map(|at| program.base + at);
        assert_eq!(program.call("SHLWAPI.dll", &named("escape", wide), &[&args[..], &[0]].concat()), 0x8000_4003);
        assert_eq!(program.memory.read_u32_at(program.base + LENGTH), Some(6));
    }
    program.put(TEXT, &units("\"file:///C:/a%20b\""), true);
    assert_eq!(program.call("SHLWAPI.dll", "PathCreateFromUrlAlloc", &[program.base + TEXT, program.base + OUT, 0]), 0);
    let block = program.memory.read_u64_at(program.base + OUT).unwrap();
    assert_eq!(string(&unicode::read_wstr_at(&mut program.memory, block)), "C:\\a b");
    // Nothing at the low halves.
    for at in [TEXT, RELATIVE, OUT, LENGTH] {
        assert!((0..0x100).all(|i| !program.memory.low.memory.0.contains_key(&(at as u32 + i))), "{at:x}");
    }
}

/// URL_ESCAPE_SPACES_ONLY with URL_DONT_ESCAPE_EXTRA_INFO leaves the query
/// and fragment (`inet2642.c`'s `shlcanon` lines, run 52439701907, #2642).
#[test]
fn spaces_alone_are_not_escaped_in_the_extra_info_when_asked() {
    let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    for (url, flags, expected) in [
        ("http://h/a b?c d#e f", 0x0400_0000, "http://h/a%20b?c%20d#e%20f"),
        ("http://h/a b?c d#e f", 0x0600_0000, "http://h/a%20b?c d#e f"),
        ("http://h/a b?c d#e f", 0x1600_0000, "http://h/a%20b?c d#e f"),
        ("?a b", 0x0600_0000, "?a b"),
    ] {
        assert_eq!(string(&canonicalize(&wide(url), flags)), expected, "{flags:#x}");
    }
}

/// Every `shlcanon` and `shlcombine` line of `inet2642.c` (run 52439701907,
/// #2664), A and W, and the `URL_WININET_COMPATIBILITY | URL_ESCAPE_UNSAFE`
/// combinations that `InternetCanonicalizeUrl` turns `0x2000`, `0x80000`
/// and `0x40000000` into.
#[test]
fn every_inet2642_shlwapi_line_and_flag_answers_as_windows() {
    const SHLWAPI_LINES: &str = include_str!("../testdata/url2664-windows.txt");
    for program in &mut programs() {
        let mut flags = Vec::new();
        let mut counts = [0, 0];
        for line in SHLWAPI_LINES.lines().filter(|l| !l.starts_with('#')) {
            let (kind, rest) = line.split_once(' ').unwrap();
            let (function, inputs) = match kind {
                "flags" => {
                    flags = rest.split(',').map(hex).collect();
                    continue;
                }
                "shlcanon" => ("canon", 1),
                "shlcombine" => ("combine", 2),
                _ => panic!("{line}"),
            };
            counts[inputs - 1] += 1;
            let (first, rest) = quoted(rest);
            let url = units(first[0]);
            let (relative, results) = if inputs == 2 {
                let (second, rest) = quoted(rest.trim_start());
                (Some(units(second[0])), rest)
            } else {
                (None, rest)
            };
            for (flag, result) in by_flag(results, &flags) {
                // Without a scheme Windows' 0x40000000 varies by build
                // ("//a/./b c" on 32-bit 2022, "/a/./b c" on 64-bit).
                if function == "canon" && flag == 0x4000_0000 && scheme(&url).0 == Kind::None {
                    continue;
                }
                let result = match result.strip_prefix('!') {
                    Some(code) => {
                        let (hr, size) = code.split_once('#').unwrap();
                        format!("{:08x}#{size}", hr.parse::<u32>().unwrap())
                    }
                    None if result == "\"\"" || (result == "=" && relative.as_deref().unwrap_or(&url).is_empty()) => {
                        format!("{result} A:00000001#0")
                    }
                    None => result.to_string(),
                };
                program.check(line, function, &url, &[flag.into()], relative.as_deref(), &result);
            }
        }
        assert_eq!(counts, [37, 60]);
        for (url, flags, expected) in [
            // URL_ESCAPE_SEGMENT_ONLY (0x2000) on WinINet file URLs and paths.
            ("file:///C:/a b#c?d", 0xA000_2000u32, "\"file:%2F%2FC:%2Fa%20b%23c%3Fd\""),
            ("file://server/share/a b", 0xA000_2000, "\"file:%2F%2F%2F%2Fserver%2Fshare%2Fa%20b\""),
            ("C:\\dir\\a b.txt", 0xA000_2000, "\"file:%2F%2FC:%2Fdir%2Fa%20b.txt\""),
            ("\\\\server\\share\\a b", 0xA000_2000, "\"file:%2F%2F%2F%2Fserver%2Fshare%2Fa%20b\""),
            // URL_ESCAPE_ASCII_URI_COMPONENT (0x80000) on the same.
            ("file:///C:/a b#c?d", 0xA008_0000, "\"file://\\C%3A\\a%20b%23c?d\""),
            ("file://server/share/a b", 0xA008_0000, "\"file://\\\\server\\share\\a%20b\""),
            ("C:\\dir\\a b.txt", 0xA008_0000, "\"file://\\C%3A\\dir\\a%20b.txt\""),
            ("\\\\server\\share\\a b", 0xA008_0000, "\"file://\\\\server\\share\\a%20b\""),
            // URL_PLUGGABLE_PROTOCOL (0x40000000): unknown schemes keep their
            // `/` and `#...?...` in place; known schemes and bare paths do not.
            ("foo://H/a b/../c#d?e", 0x4000_0000, "="),
            ("foo://H/a b/../c#d?e", 0x6000_0000, "\"foo://H/a%20b/../c#d?e\""),
            ("foo://H/a b/../c#d?e", 0xE000_0000, "\"foo://H/a%20b/../c#d?e\""),
            ("FOO://H/a b/../c#d?e", 0x6000_0000, "\"foo://H/a%20b/../c#d?e\""),
            ("data:text/plain,a b", 0x4000_0000, "="),
            ("data:text/plain,a b", 0x6000_0000, "\"data:text/plain,a%20b\""),
            ("data:text/plain,a b", 0xE000_0000, "\"data:text/plain,a%20b\""),
            ("url:http://h/a b", 0x4000_0000, "="),
            ("url:http://h/a b", 0x6000_0000, "\"url:http://h/a%20b\""),
            ("url:http://h/a b", 0xE000_0000, "\"url:http://h/a%20b\""),
            ("ws://h/a b", 0x6000_0000, "\"ws://h/a%20b\""),
            ("HTTP://H.Com/A/./b/../c%41%20d", 0x6000_0000, "\"http://h.com/A/c%41%20d\""),
            ("mailto:a b@h?subject=x y", 0x6000_0000, "\"mailto:a%20b@h%3Fsubject=x%20y\""),
        ] {
            let quoted = format!("\"{url}\"");
            program.check(&quoted, "canon", &units(&quoted), &[flags.into()], None, expected);
        }
        program.all_as_windows();
    }
}

/// What clr.dll's assembly loader makes of an application's base and turns
/// back into the path, for a folder of any name.
#[test]
fn a_path_made_a_url_comes_back() {
    let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    for path in ["C:\\Program Files\\App\\a.dll", "C:\\caf\u{E9} \u{17B}\u{F3}\u{142}w\\100%41 & [x].dll", "\\\\server\\share\\\u{E9} \u{1F600}.dll"] {
        for flags in [0, URL_FILE_USE_PATHURL, URL_ESCAPE_UNSAFE] {
            let url = canonicalize(&canonicalize(&wide(path), 0), flags);
            let expected = if flags == URL_FILE_USE_PATHURL { path.replace("%41", "A") } else { path.to_string() };
            assert_eq!(string(&file_url::path_from_url(&url).unwrap()), expected, "{flags:#x}");
        }
    }
    let base = canonicalize(&wide("C:\\apps\\hello\\"), 0);
    assert_eq!(string(&base), "file:///C:/apps/hello/");
    assert_eq!(string(&combine(&base, &wide("lib/a.dll"), 0)), "file:///C:/apps/hello/lib/a.dll");
    assert_eq!(string(&combine(&base, &wide("../other/b.dll"), 0)), "file:///C:/apps/other/b.dll");
}
