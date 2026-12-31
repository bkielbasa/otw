//! NTDLL's C runtime functions and MSVCP60's and MSVCIRT's, which OTW has
//! as MSVCRT's (#2489), against Windows' answers to `ntcrt2489.c`
//! (testdata/ntcrt2489-windows.txt): every kept call replayed as the
//! import of a 64-bit and of a 32-bit program, and the character classes
//! character by character.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::crt2480_tests::{argument, hex, prepare, units, Extra, ARR, NP, UP, WUP};
use super::invalid2424_tests::{field, tokens, Arg, Program, Runtime, BUF, IP, STR, WBUF, WSTR, ZP};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{ApiOutcome, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/ntcrt2489-windows.txt");

const NTDLL: &str = "ntdll.dll";
const JA: u64 = 0x5900;
const DP: u64 = 0x5980;
const COUNTED: u64 = 0x59A0;
const WCOUNTED: u64 = 0x59C0;
const TEXTS: u64 = 0x59E0;
const UN: u64 = 0x5740;
/// MSVCRT's `errno` before each call: a value no function sets.
const UNTOUCHED: u32 = 99;

const DOUBLES: &[&str] = &["atan", "atan2", "ceil", "cos", "fabs", "floor", "log", "pow", "sin", "sqrt", "tan"];

/// The call `dll!name` as the program's import makes it.
fn import(p: &mut Program, dll: &str, name: &str, args: &[Arg]) -> Option<ApiOutcome> {
    let import = ImportName::ByName(name.into());
    let mut wide = Vec::new();
    let mut slots = Vec::new();
    (p.m.xmm, p.m.result) = ([0; 4], None);
    for (index, arg) in args.iter().enumerate() {
        let (value, double) = match *arg {
            Arg::Word(value) => {
                slots.push(value as u32);
                (value, false)
            }
            Arg::Quad(value) => (value, false),
            Arg::Double(value) => (value, true),
        };
        if !matches!(arg, Arg::Word(_)) {
            slots.extend([value as u32, (value >> 32) as u32]);
        }
        if double && index < 4 {
            p.m.xmm[index] = value;
        }
        wide.push(value);
    }
    let args = if p.wide { Args::new(wide, true) } else { Args::narrow(&slots) };
    SystemCalls::call(&p.ctx, &mut p.m, dll, &import, &args, 0)
}

/// The argument count of `dll!name` in a program of one width.
fn count(wide: bool, dll: &str, name: &str) -> Option<usize> {
    let p = Program::new(wide, Runtime::Msvcrt);
    let import = ImportName::ByName(name.into());
    if wide { SystemCalls::arg_count64(&p.ctx, dll, &import) } else { SystemCalls::arg_count(&p.ctx, dll, &import) }
}

fn value(outcome: ApiOutcome) -> u64 {
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// The characters of a C literal (`"a\xe9"`): its quotes taken off.
fn literal(text: &str) -> Vec<u16> {
    let inner = text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or_else(|| panic!("the literal {text}"));
    let mut out = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c as u16);
            continue;
        }
        match chars.next().unwrap() {
            't' => out.push(9),
            'n' => out.push(10),
            'x' => {
                let mut unit = 0;
                while let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) {
                    unit = unit * 16 + digit as u16;
                    chars.next();
                }
                out.push(unit);
            }
            other => out.push(other as u16),
        }
    }
    out
}

fn bytes_of(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

/// What the probe sets up before each call.
fn set_up(p: &mut Program) {
    prepare(p);
    let slot = u64::from(p.m.ptr_size());
    for (at, start, count) in [(BUF, &b""[..], 64), (STR, b"abc\0", 64), (UP, b"AbC1\0", 64), (JA, b"", 64)] {
        let mut bytes = vec![b'x'; count];
        bytes[..start.len()].copy_from_slice(start);
        p.m.m.write_bytes_at(at, &bytes).unwrap();
    }
    p.m.m.write_bytes_at(WBUF, &bytes_of(&[b'x'.into(); 64])).unwrap();
    p.m.m.write_bytes_at(ZP, &[0; 8]).unwrap();
    p.m.m.write_bytes_at(DP, &0.5f64.to_le_bytes()).unwrap();
    // The ANSI_STRING and the UNICODE_STRING: no NUL after the text.
    p.m.m.write_bytes_at(TEXTS, b"xyzq").unwrap();
    p.m.m.write_bytes_at(TEXTS + 8, &bytes_of(&[0x75, 0x76, 0x77])).unwrap();
    for (at, lengths, text) in [(COUNTED, 3 | 4 << 16, TEXTS), (WCOUNTED, 4 | 6 << 16, TEXTS + 8)] {
        p.m.m.write_u32_at(at, lengths).unwrap();
        p.m.m.write_ptr_at(at + slot, text).unwrap();
    }
}

fn token(p: &mut Program, extra: &mut Extra, name: &str, token: &str) -> Arg {
    if let Some(text) = token.strip_prefix('L').filter(|text| text.starts_with('"')) {
        let mut units = literal(text);
        units.push(0);
        return Arg::Word(p.literal(&bytes_of(&units)));
    }
    if token.starts_with('"') {
        let mut bytes: Vec<u8> = literal(token).iter().map(|&unit| unit as u8).collect();
        bytes.push(0);
        return Arg::Word(p.literal(&bytes));
    }
    // The strings to change, their second character put in.
    for (made, at) in [("whigh(", WUP), ("high(", UP)] {
        if let Some(c) = token.strip_prefix(made).and_then(|rest| rest.strip_suffix(')')) {
            let c = Program::number(c) as u16;
            let unit = c.to_le_bytes();
            let (place, unit) = if at == WUP { (at + 2, &unit[..]) } else { (at + 1, &unit[..1]) };
            p.m.m.write_bytes_at(place, unit).unwrap();
            return Arg::Word(at);
        }
    }
    match token {
        "ja" => Arg::Word(JA),
        "dp" => Arg::Word(DP),
        "&counted" => Arg::Word(COUNTED),
        "&wcounted" => Arg::Word(WCOUNTED),
        _ if DOUBLES.contains(&name) => Arg::Double(token.parse::<f64>().unwrap().to_bits()),
        _ => argument(p, extra, token),
    }
}

/// NTDLL's `errno`, by the function that gives its address.
fn ntdll_errno(p: &mut Program) -> u64 {
    let outcome = import(p, NTDLL, "_errno", &[]).unwrap();
    value(outcome) & p.all_ones()
}

/// The call made by `p` as an import of `dll`: what differs from Windows'
/// answer.
fn replay(p: &mut Program, dll: &str, call: &str, answer: &str) -> Vec<String> {
    let (name, arguments) = call.split_once('(').unwrap();
    let (page, name) = name.split_once(':').map_or((None, name), |(page, name)| (Some(page), name));
    set_up(p);
    let locale = p.literal(format!("{}\0", page.map_or("C".into(), |page| format!(".{page}"))).as_bytes());
    assert_ne!(p.value("setlocale", &[0, locale]), 0, "{call}: the locale");
    let mut extra = Extra::default();
    let args: Vec<Arg> = tokens(arguments.strip_suffix(')').unwrap()).iter().map(|text| token(p, &mut extra, name, text)).collect();
    let own_errno = ntdll_errno(p);
    p.m.m.write_u32_at(own_errno, 0).unwrap();
    let before = if dll == NTDLL { UNTOUCHED } else { 0 };
    p.set_errno(before);
    let Some(outcome) = import(p, dll, name, &args) else { return vec!["not there".into()] };
    if outcome.exit_code.is_some() {
        return vec!["the program ends".into()];
    }
    let here = value(outcome);
    let ones = p.all_ones();
    let ret = field(answer, "ret").unwrap();
    let place = |place: &str, offset: &str| {
        let base = match place {
            "buf" => BUF,
            "wbuf" => WBUF,
            "up" => UP,
            "wup" => WUP,
            "arr" => ARR,
            _ => return false,
        };
        here & ones == base + offset.parse::<u64>().unwrap()
    };
    let right = match ret {
        "void" => true,
        "NULL" => here & ones == 0,
        _ if DOUBLES.contains(&name) => {
            let here = f64::from_bits(if p.wide { p.m.result.unwrap_or(0) } else { here });
            let near = |windows: f64| here == windows || (here - windows).abs() <= windows.abs() * 4.0 * f64::EPSILON;
            if ret.contains("nan") { here.is_nan() } else { near(ret.parse().unwrap()) && here.is_sign_negative() == ret.starts_with('-') }
        }
        _ => ret.split_once('+').map_or_else(
            || {
                let windows = Program::number(ret);
                // (The functions of 64 bits, and those of an int.)
                let whole = ["_wtoi64", "_atoi64", "_wcstoi64", "_wcstoui64"].contains(&name);
                if whole { here as i64 == windows } else { here as u32 == windows as u32 }
            },
            |(base, offset)| place(base, offset),
        ),
    };
    let mut wrong = Vec::new();
    if !right {
        wrong.push(format!("ret {ret}, here {here:#x} {:x?}", p.m.result));
    }
    let mut check = |name: &str, usual: &str, here: String| {
        let windows = field(answer, name).unwrap_or(usual);
        if windows != here {
            wrong.push(format!("{name} {windows}, here {here}"));
        }
    };
    check("errno", "0", p.m.m.read_u32_at(own_errno).unwrap().to_string());
    check("msvcrt", &before.to_string(), p.errno().to_string());
    let bytes = |p: &mut Program, at: u64| hex(&p.m.m.read_bytes_at(at, 64).unwrap());
    check("buf", "", bytes(p, BUF));
    check("str", "61626300", bytes(p, STR));
    check("up", "4162433100", bytes(p, UP));
    check("ja", "", bytes(p, JA));
    check("wbuf", "", units(p, WBUF, 64));
    check("wstr", "0061,0062,0063,0000", units(p, WSTR, 31));
    check("wup", "0041,0062,0043,0031,0000", units(p, WUP, 31));
    check("ip", "119", (p.pointer(IP) as u32 as i32).to_string());
    check("zp", "0", p.pointer(ZP).to_string());
    check("np", "5", p.m.m.read_u32_at(NP).unwrap().to_string());
    check("dp", "0.5", f64::from_bits(p.m.m.read_u64_at(DP).unwrap()).to_string());
    let sorted: Vec<String> = (0..5).map(|i| p.m.m.read_u32_at(UN + 4 * i).unwrap().to_string()).collect();
    check("un", "9,1,7,3,5", sorted.join(","));
    wrong
}

/// Every kept call of the programs of one width; how many there were.
fn mismatches(wide: bool) -> (Vec<String>, usize) {
    let (mut wrong, mut seen) = (Vec::new(), 0);
    for line in WINDOWS.lines().filter(|line| !line.starts_with(['#', 'c'])) {
        let Some((left, answer)) = line.split_once(" => ") else { continue };
        let (programs, call) = left.split_once(' ').unwrap();
        for program in programs.split(',').filter(|program| program.starts_with('x') == wide) {
            let dll = if program.ends_with('n') { NTDLL } else { "msvcp60.dll" };
            seen += 1;
            let mut p = Program::new(wide, Runtime::Msvcrt);
            wrong.extend(replay(&mut p, dll, call, answer).into_iter().map(|what| format!("{dll} {call}: {what}")));
        }
    }
    (wrong, seen)
}

#[test]
fn the_kept_calls_answer_as_windows_in_a_64_bit_program() {
    let (wrong, seen) = mismatches(true);
    assert!(wrong.is_empty(), "{} of {seen}:\n{}", wrong.len(), wrong.join("\n"));
    assert!(seen > 300, "{seen}");
}

#[test]
fn the_kept_calls_answer_as_windows_in_a_32_bit_program() {
    let (wrong, seen) = mismatches(false);
    assert!(wrong.is_empty(), "{} of {seen}:\n{}", wrong.len(), wrong.join("\n"));
    assert!(seen > 300, "{seen}");
}

/// Each function's answers for every character, hashed as the probe did,
/// in the "C" locale and with MSVCRT's set to ".1252".
#[test]
fn ntdlls_character_classes_are_windows_in_any_locale() {
    let mut wrong = Vec::new();
    for (wide, locale) in [(true, "C"), (true, ".1252"), (false, "C"), (false, ".1252")] {
        let mut p = Program::new(wide, Runtime::Msvcrt);
        let name = p.literal(format!("{locale}\0").as_bytes());
        assert_ne!(p.value("setlocale", &[0, name]), 0);
        for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("class ")) {
            let (function, answer) = line.split_once(' ').unwrap();
            let (function, mask) = function.split_once('-').map_or((function, None), |(f, mask)| (f, u64::from_str_radix(mask, 16).ok()));
            // (The system's case table is another matter: `simple_upper`.)
            if function == "towupper" {
                continue;
            }
            let last = if function.starts_with("isw") || function == "towlower" { 0xFFFF } else { 0xFF };
            let (mut count, mut hash) = (0, 2_166_136_261u32);
            for c in 0..=last {
                let args: Vec<Arg> = [Some(c), mask].into_iter().flatten().map(Arg::Word).collect();
                let answer = value(import(&mut p, NTDLL, function, &args).unwrap()) as u32;
                // (The probe hashed whether a character has a class.)
                let answer = if mask.is_some() { answer.min(1) } else { answer };
                if answer != 0 {
                    count += 1;
                    hash = (hash ^ c as u32).wrapping_mul(16_777_619);
                    hash = (hash ^ answer).wrapping_mul(16_777_619);
                }
            }
            let here = format!("count={count} hash={hash:08x}");
            if here != answer {
                wrong.push(format!("{function} {mask:x?} ({locale}, 64-bit {wide}): {here}, Windows {answer}"));
            }
        }
        // Above a byte: the low one, but for `tolower`'s answer.
        for (function, answer) in [("isalpha", 1), ("isxdigit", 0x80), ("__isascii", 0), ("tolower", 0x161), ("toupper", 0x41)] {
            assert_eq!(value(import(&mut p, NTDLL, function, &[Arg::Word(0x141)]).unwrap()) as u32, answer, "{function}(0x141)");
        }
        for (c, up) in [(0x61, 0x41), (0xE9, 0xC9), (0x3B1, 0x391), (0x31, 0x31)] {
            assert_eq!(value(import(&mut p, NTDLL, "towupper", &[Arg::Word(c)]).unwrap()) as u32, up, "towupper({c:#x})");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The comparisons and case changes do not follow MSVCRT's locale.
#[test]
fn ntdll_has_no_locale() {
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Msvcrt);
        let locale = p.literal(b".1252\0");
        assert_ne!(p.value("setlocale", &[0, locale]), 0);
        let named = p.value("setlocale", &[0, 0]) & p.all_ones();
        let named = p.m.m.read_bytes_at(named, 27).unwrap();
        let (large, small) = (p.literal(b"\xC9\0"), p.literal(b"\xE9\0"));
        assert_ne!(value(import(&mut p, NTDLL, "_stricmp", &[Arg::Word(large), Arg::Word(small)]).unwrap()) as u32, 0);
        value(import(&mut p, NTDLL, "_strupr_s", &[Arg::Word(small), Arg::Word(2)]).unwrap());
        assert_eq!(p.m.m.read_bytes_at(small, 2).unwrap(), b"\xE9\0");
        // MSVCRT's locale is as it was, with a function NTDLL runs of its.
        assert_eq!(value(import(&mut p, NTDLL, "strlen", &[Arg::Word(small)]).unwrap()) as u32, 1);
        let still = p.value("setlocale", &[0, 0]) & p.all_ones();
        assert_eq!(p.m.m.read_bytes_at(still, 27).unwrap(), named);
        assert!(named.windows(5).any(|part| part == b".1252"), "{named:?}");
    }
}

/// `_errno` of NTDLL gives another variable than MSVCRT's, the same one
/// each time.
#[test]
fn ntdlls_errno_is_its_own() {
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Msvcrt);
        let own = ntdll_errno(&mut p);
        let msvcrts = p.value("_errno", &[]) & p.all_ones();
        assert_ne!(own, msvcrts);
        assert_eq!(ntdll_errno(&mut p), own);
    }
}

/// The 32-bit helpers' code, run on the interpreter; NTDLL's `_ftol2_sse`
/// gives 64 bits, unlike MSVCRT's.
#[test]
fn ntdlls_compiler_helpers_answer_as_windows() {
    let mut p = Program::new(false, Runtime::Msvcrt);
    let mut seen = 0;
    for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("x87 ")) {
        let (call, answer) = line.split_once('=').unwrap();
        let (name, arguments) = call.strip_suffix(')').unwrap().split_once('(').unwrap();
        let numbers: Vec<f64> = arguments.split(',').map(|n| n.parse().unwrap()).collect();
        let import_name = ImportName::ByName(name.into());
        let native = SystemCalls::native_x86(&p.ctx, NTDLL, &import_name);
        seen += 1;
        if name.starts_with("_ftol") {
            let (integer, _) = super::intrinsics_tests::run_code(native.unwrap(), name, &numbers, false);
            assert_eq!(format!("{:08x}:{:08x}", integer >> 32, integer & 0xFFFF_FFFF), answer, "{line}");
            continue;
        }
        let number = if name.starts_with("_CI") {
            super::intrinsics_tests::run_code(native.unwrap(), name, &numbers, true).1
        } else {
            // In XMM0 and out of it.
            assert!(native.is_none(), "{name}");
            import(&mut p, NTDLL, name, &[]);
            p.m.xmm[0] = numbers[0].to_bits();
            let outcome = SystemCalls::call(&p.ctx, &mut p.m, NTDLL, &import_name, &Args::narrow(&[]), 0);
            assert_eq!(outcome.map(|o| o.arg_count), Some(0), "{name}");
            f64::from_bits(p.m.result.unwrap())
        };
        if answer.contains("nan") {
            assert!(number.is_nan(), "{line}: {number}");
        } else {
            // (The last digit is the host's maths library's own.)
            let windows: f64 = answer.parse().unwrap();
            assert!((number - windows).abs() <= windows.abs() * 4.0 * f64::EPSILON, "{line}: {number:?}");
        }
    }
    assert_eq!(seen, 23);
    // The maths functions leave theirs on the x87 stack too; none of it in
    // a 64-bit program.
    assert!(SystemCalls::native_x86(&p.ctx, NTDLL, &ImportName::ByName("floor".into())).is_some_and(|native| native.slow));
    for name in ["_CIpow", "_ftol", "_libm_sse2_sin_precise"] {
        assert!(count(false, NTDLL, name).is_some(), "{name}");
        assert_eq!(count(true, NTDLL, name), None, "{name}");
    }
}

/// `setjmp` of the UCRT is the 64-bit runtime's alone.
#[test]
fn the_ucrts_setjmp_is_a_64_bit_programs() {
    assert_eq!(count(true, "ucrtbase.dll", "setjmp"), Some(2));
    assert_eq!(count(false, "ucrtbase.dll", "setjmp"), None);
}

/// MSVCIRT's class `exception`: made of a text, copied, asked and gone.
#[test]
fn msvcirts_exception_keeps_a_copy_of_its_text() {
    const NAMES: [[&str; 4]; 2] = [
        ["??0exception@@QAE@ABQBD@Z", "??0exception@@QAE@ABV0@@Z", "?what@exception@@UBEPBDXZ", "??1exception@@UAE@XZ"],
        ["??0exception@@QEAA@AEBQEBD@Z", "??0exception@@QEAA@AEBV0@@Z", "?what@exception@@UEBAPEBDXZ", "??1exception@@UEAA@XZ"],
    ];
    const DLL: &str = "msvcirt.dll";
    for (wide, [make, copy, what, end]) in [false, true].into_iter().zip(NAMES) {
        let mut p = Program::new(wide, Runtime::Msvcrt);
        let (first, second, text) = (0x6000, 0x6040, p.literal(b"said\0"));
        p.m.m.write_ptr_at(0x6080, text).unwrap();
        let ones = p.all_ones();
        let call = |p: &mut Program, name: &str, args: &[u64]| {
            let args: Vec<Arg> = args.iter().map(|&arg| Arg::Word(arg)).collect();
            value(import(p, DLL, name, &args).unwrap_or_else(|| panic!("{name}"))) & ones
        };
        assert_eq!(call(&mut p, make, &[first, 0x6080]), first);
        assert_eq!(call(&mut p, copy, &[second, first]), second);
        for this in [first, second] {
            let said = call(&mut p, what, &[this]);
            assert_ne!(said, text, "a copy");
            assert_eq!(p.m.m.read_bytes_at(said, 5).unwrap(), b"said\0");
            call(&mut p, end, &[this]);
        }
        if !wide {
            let native = SystemCalls::native_x86(&p.ctx, DLL, &ImportName::ByName(make.into()));
            assert_eq!(native.map(|native| native.code), Some(super::THISCALL), "`this` from ECX");
        }
    }
}
