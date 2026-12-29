//! The IDN and Rtl normalization functions against what Windows printed for
//! `idn2622.c` (#2622): every kept call, made by a 32-bit program and, with
//! its text above 4 GiB, a 64-bit one, and every code point.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::unicode::{idn_convert, IdnOperation, IdnRefused};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const CALLS: &str = include_str!("../../testdata/idn2622-windows.txt");
const CODE_POINTS: &str = include_str!("../../testdata/idn2622-map-windows.txt");
const MARK: u32 = 48879;
const FILL: u16 = 0x2A2A;

struct Program {
    ctx: ApiContext,
    memory: High,
    x64: bool,
    heap: u64,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Program { ctx, memory: High::new(), x64, heap: if x64 { 0x8_0000_0000 } else { 0x10_0000 } }
    }

    fn put(&mut self, at: u64, units: &[u16]) {
        let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        self.memory.write_bytes_at(at, &bytes).unwrap();
    }

    fn get(&mut self, at: u64, count: usize) -> Vec<u16> {
        let bytes = self.memory.read_bytes_at(at, count * 2).unwrap();
        bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
    }

    fn system(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let args = Args::new(args.to_vec(), self.x64);
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, dll, &ImportName::ByName(name.into()), &args, 0);
        outcome.unwrap_or_else(|| panic!("{dll}!{name} not handled")).value
    }

    /// The return and the last error.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u32, u32) {
        self.system("KERNEL32.dll", "SetLastError", &[u64::from(MARK)]);
        let value = self.system(dll, name, args);
        (value, self.system("KERNEL32.dll", "GetLastError", &[]))
    }
}

fn units(word: &str) -> Vec<u16> {
    word.split(',').filter(|unit| !unit.is_empty() && *unit != "-").map(|unit| u16::from_str_radix(unit, 16).unwrap()).collect()
}

fn listed(text: &[u16]) -> String {
    if text.iter().all(|&unit| unit == FILL) {
        return "-".into();
    }
    text.iter().map(|unit| format!("{unit:X}")).collect::<Vec<_>>().join(",")
}

fn name_of(kind: &str) -> &'static str {
    match kind {
        "a" => "IdnToAscii",
        "u" => "IdnToUnicode",
        _ => "IdnToNameprepUnicode",
    }
}

fn hex(word: &str) -> u64 {
    u64::from_str_radix(word, 16).unwrap()
}

fn number(word: &str) -> i64 {
    word.parse().unwrap()
}

/// The source in memory, or 0 for NULL, and the output buffer filled.
fn arguments(program: &mut Program, source: &str) -> (u64, u64) {
    let (at, out) = (program.heap, program.heap + 0x8000);
    let text = (source != "null").then(|| units(source));
    program.put(at, text.as_deref().unwrap_or_default());
    program.put(out, &[FILL; 2100]);
    (if text.is_some() { at } else { 0 }, out)
}

/// "KIND FLAGS LENGTH ROOM SOURCE = ..." of the Win32 functions.
fn win32(program: &mut Program, words: &[&str]) -> String {
    let (flags, length, room) = (hex(words[1]), number(words[2]), number(words[3]));
    let (source, out) = arguments(program, words[4]);
    let (buffer, size) = match room {
        -2 => (0, 0),
        -3 => (0, 100),
        _ if room < 0 => (0, room),
        _ => (out, room),
    };
    let args = [flags, source, length as u32 as u64, buffer, size as u32 as u64];
    let (result, error) = program.call("KERNEL32.dll", name_of(words[0]), &args);
    let result = result as i32;
    let mut got = format!("{result} {error}");
    if room > 0 {
        let shown = if result > 0 { result as usize } else { room.min(12) as usize };
        let text = program.get(out, shown + 1);
        got += &format!(" {}", listed(&text[..shown]));
        if result > 0 && text[shown] != FILL {
            got += &format!(" next {:X}", text[shown]);
        }
    }
    got
}

/// An NTDLL function: "KIND FLAGS LENGTH ROOM SOURCE = STATUS LEFT ERROR".
fn native(program: &mut Program, words: &[&str]) -> String {
    let (flags, length, room) = (hex(words[1]), number(words[2]), number(words[3]));
    let (source, out) = arguments(program, words[4]);
    let size_at = program.heap + 0x7000;
    let (buffer, size) = match room {
        -2 => (0, 0),
        _ if room < 0 => (0, 100),
        _ => (out, room),
    };
    program.memory.write_u32_at(size_at, size as u32).unwrap();
    let name = if words[0] == "norm" { "RtlNormalizeString".into() } else { format!("Rtl{}", name_of(words[0])) };
    let (status, error) = program.call("ntdll.dll", &name, &[flags, source, length as u32 as u64, buffer, size_at]);
    let left = program.memory.read_u32_at(size_at).unwrap() as i32;
    let mut got = format!("{status:08X} {left} {error}");
    if room > 0 {
        let good = status < 0x8000_0000 && left > 0 && left < 4096;
        let shown = if good { left as usize } else { room.min(12) as usize };
        got += &format!(" {}", listed(&program.get(out, shown)));
    }
    got
}

/// "is FORM LENGTH SOURCE = STATUS ANSWER ERROR".
fn is_normalized(program: &mut Program, words: &[&str]) -> String {
    let (source, _) = arguments(program, words[3]);
    let answer = program.heap + 0x7000;
    program.memory.write_bytes_at(answer, &[0x55]).unwrap();
    let args = [hex(words[1]), source, number(words[2]) as u32 as u64, answer];
    let (status, error) = program.call("ntdll.dll", "RtlIsNormalizedString", &args);
    format!("{status:08X} {} {error}", program.memory.read_bytes_at(answer, 1).unwrap()[0])
}

#[test]
fn every_call_answers_as_windows_in_both_widths() {
    for x64 in [false, true] {
        let mut program = Program::new(x64);
        let mut wrong = Vec::new();
        let mut checked = 0;
        for line in CALLS.lines().filter(|line| !line.starts_with('#')) {
            let (before, expected) = line.split_once(" = ").unwrap();
            let words: Vec<&str> = before.split(' ').collect();
            let got = match (words[0], words[1]) {
                (_, "is") => is_normalized(&mut program, &words[1..]),
                ("r", _) => native(&mut program, &words[1..]),
                _ => win32(&mut program, &words[1..]),
            };
            checked += 1;
            if got != expected {
                wrong.push(format!("{line}\n    got {got}"));
            }
        }
        assert!(checked > 2000, "{checked}");
        assert!(wrong.is_empty(), "x64 {x64}: {} of {checked}:\n{}", wrong.len(), wrong[..wrong.len().min(30)].join("\n"));
    }
}

/// What the runs of `tag` say of each code point they name.
fn runs(tag: &str) -> std::collections::BTreeMap<u32, &'static str> {
    let mut out = std::collections::BTreeMap::new();
    for line in CODE_POINTS.lines() {
        let mut words = line.split(' ');
        if words.next() != Some(tag) {
            continue;
        }
        let (first, last) = (hex(words.next().unwrap()) as u32, hex(words.next().unwrap()) as u32);
        let what = words.next().unwrap_or("");
        out.extend((first..=last).map(|code| (code, what)));
    }
    out
}

/// The name a code point's UTF-16 makes: what Windows printed for it.
fn prepared(flags: u32, name: &[u16]) -> String {
    match idn_convert(IdnOperation::Nameprep, flags, name) {
        Ok(out) => listed(&out),
        Err(IdnRefused::Name) => "e123".into(),
        Err(IdnRefused::Long) => "e122".into(),
    }
}

fn utf16(code: u32) -> Vec<u16> {
    match char::from_u32(code) {
        Some(c) => c.encode_utf16(&mut [0; 2]).to_vec(),
        None => vec![code as u16],
    }
}

/// Up to the end of plane 2, the tags of plane 14 and the planes' ends.
fn code_points() -> impl Iterator<Item = u32> {
    let ends = (3..=16).flat_map(|plane| [plane << 16, (plane << 16) + 0xFFFD, (plane << 16) + 0xFFFF]);
    (0..0x3_0000).chain(0xE_0000..0xE_1000).chain(ends)
}

#[test]
fn every_code_point_is_prepared_as_windows_does() {
    let (with, without, between) = (runs("m1"), runs("m0"), runs("i"));
    let mut wrong = Vec::new();
    for code in code_points() {
        let text = utf16(code);
        let expected = match with.get(&code) {
            None => listed(&text),
            Some(&what) if what.starts_with('e') => what.into(),
            Some(&what) if what.starts_with('d') => listed(&utf16(code.wrapping_add_signed(number(&what[1..]) as i32))),
            Some(&what) => listed(&units(&what[1..])),
        };
        let got = prepared(1, &text);
        let plain = if without.contains_key(&code) { "e123".into() } else { expected.clone() };
        let got_plain = prepared(0, &text);
        // Between an a and a b where it fails alone.
        let inside = between.get(&code).map(|&what| {
            let expected: String = what.strip_prefix('=').map_or(what.into(), |to| to.into());
            let name: Vec<u16> = [&[u16::from(b'a')][..], &text, &[u16::from(b'b')]].concat();
            (expected, prepared(1, &name))
        });
        if got != expected || got_plain != plain || inside.as_ref().is_some_and(|(a, b)| a != b) {
            wrong.push(format!("{code:X}: {got} {got_plain} {inside:?}, not {expected} {plain}"));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong[..wrong.len().min(40)].join("\n"));
}

#[test]
fn the_strict_forms_refuse_what_windows_has_not_assigned() {
    let strict = runs("b1");
    let form = crate::win32::unicode::Form::from_number(0x101).unwrap();
    let mut wrong = Vec::new();
    // Half pairs and noncharacters no form takes (`norm2572.c`).
    let text = |code: &u32| !(0xD800..0xE000).contains(code) && !(0xFDD0..=0xFDEF).contains(code) && code & 0xFFFE != 0xFFFE;
    for code in code_points().filter(text) {
        let refused = crate::win32::unicode::normalize_into(form, &utf16(code), 64).1.is_some();
        if refused != strict.contains_key(&code) {
            wrong.push(format!("{code:X}"));
        }
    }
    assert!(wrong.is_empty(), "{}: {:?}", wrong.len(), &wrong[..wrong.len().min(40)]);
}

/// Lengths, as `idn2622.c`'s "len" lines had them: (text, flags, operation,
/// the units written or the error).
#[test]
fn long_names_and_labels() {
    let text = |word: &str| -> Vec<u16> { word.encode_utf16().collect() };
    let labels = |count: usize, each: usize, fill: char| text(&vec![fill.to_string().repeat(each); count].join("."));
    let run = |operation, flags, name: &[u16]| idn_convert(operation, flags, name).map(|out| out.len());
    use IdnOperation::{Ascii, Nameprep, Unicode};
    let (name, long) = (Err::<usize, _>(IdnRefused::Name), Err::<usize, _>(IdnRefused::Long));
    for operation in [Ascii, Unicode, Nameprep] {
        assert_eq!(run(operation, 0, &labels(1, 63, 'a')), Ok(63));
        assert_eq!(run(operation, 0, &labels(1, 64, 'a')), name);
        // 254 units without the last dot, 255 with it.
        let mut longest: Vec<u16> = text(&"a.".repeat(127));
        assert_eq!(run(operation, 0, &longest), Ok(254));
        longest.pop();
        longest.extend(text("a"));
        assert_eq!(run(operation, 0, &longest), Ok(254));
        longest.extend(text("."));
        assert_eq!(run(operation, 0, &longest), Ok(255));
        longest.pop();
        longest.extend(text("a"));
        assert_eq!(run(operation, 0, &longest), name);
    }
    // The label's length is that of its Punycode: 57 umlauts make 63.
    assert_eq!(run(Ascii, 0, &labels(1, 57, '\u{fc}')), Ok(63));
    assert_eq!(run(Ascii, 0, &labels(1, 58, '\u{fc}')), name);
    assert_eq!(run(Nameprep, 0, &labels(1, 58, '\u{fc}')), name);
    assert_eq!(run(Ascii, 0, &labels(30, 1, '\u{fc}')), Ok(239));
    assert_eq!(run(Ascii, 0, &labels(60, 1, '\u{fc}')), name);
    // Past Windows' buffer it is too little room.
    assert_eq!(run(Ascii, 0, &labels(65, 1, '\u{fc}')), long);
    assert_eq!(run(Nameprep, 0, &labels(140, 1, '\u{fc}')), long);
    assert_eq!(run(Ascii, 0, &labels(140, 7, 'a')), name);
    // What the name loses does not count.
    let soft: Vec<u16> = [text("a"), vec![0xAD; 1000], text("b")].concat();
    assert_eq!(run(Ascii, 0, &soft), Ok(2));
    // An email address: a local part of any length, then one unit more of
    // a domain.
    let mail = |local: usize, fill: char, domain: &[u16]| [text(&fill.to_string().repeat(local)), text("@"), domain.to_vec()].concat();
    assert_eq!(run(Ascii, 4, &mail(1000, 'a', &text("b"))), Ok(1002));
    assert_eq!(run(Unicode, 4, &mail(500, 'a', &text("b"))), Ok(502));
    assert_eq!(run(Unicode, 4, &mail(600, 'a', &text("b"))), name);
    assert_eq!(run(Ascii, 4, &mail(500, '\u{fc}', &text("b"))), Ok(508));
    assert_eq!(run(Ascii, 4, &mail(600, '\u{fc}', &text("b"))), name);
    let domain = |length: usize| -> Vec<u16> { (0..length).map(|at| u16::from(if at % 50 == 49 { b'.' } else { b'a' })).collect() };
    assert_eq!(run(Ascii, 4, &mail(8, 'a', &domain(255))), Ok(264));
    assert_eq!(run(Ascii, 4, &mail(8, 'a', &domain(256))), name);
}

#[test]
fn normaliz_dll_is_loaded_and_has_its_five_functions() {
    for x64 in [false, true] {
        let mut program = Program::new(x64);
        program.put(program.heap, &"normaliz.dll\0".encode_utf16().collect::<Vec<_>>());
        let module = program.system("KERNEL32.dll", "LoadLibraryW", &[program.heap]);
        assert_ne!(module, 0, "x64 {x64}");
        for function in ["IdnToAscii", "IdnToUnicode", "IdnToNameprepUnicode", "IsNormalizedString", "NormalizeString"] {
            let name = ImportName::ByName(function.into());
            assert!(crate::win32::has_implementation("normaliz.dll", &name), "{function}");
        }
        // A static import's call goes to the same code.
        let name: Vec<u16> = "B\u{fc}cher\0".encode_utf16().collect();
        program.put(program.heap, &name);
        let out = program.heap + 0x1000;
        let count = program.system("Normaliz.dll", "IdnToAscii", &[0, program.heap, u32::MAX as u64, out, 100]);
        let expected: Vec<u16> = "xn--bcher-kva\0".encode_utf16().collect();
        assert_eq!((count as usize, program.get(out, expected.len())), (expected.len(), expected));
    }
}
