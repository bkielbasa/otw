//! The C runtime functions programs import that #2256 and #2257 added,
//! against Windows' answers to `crt2256.c`
//! (testdata/crt2256-windows.txt): every kept call replayed through the
//! UCRT with a handler set and through MSVCRT, as a 64-bit and as a
//! 32-bit program, and the character classes character by character.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::crt2480_tests::{argument, hex, prepare, units, Extra, ARR, BIG, NP, UP, WUP};
use super::invalid2424_tests::{field, tokens, Arg, Program, Runtime, BUF, HANDLER, IP, PP, STR, WBUF, WSTR, ZP};
use super::x86::{self, Returns};
use crate::win32::{GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2256-windows.txt");

/// The probe's string of code page 932: HIRAGANA A, "a", HIRAGANA I, "B".
const JA: u64 = 0x5900;
const T1: u64 = 0x5960;

/// The kept calls of the program `who` (`xm`, `xu`, `nm`, `nu`): the call
/// and Windows' answer.
fn kept(who: &str) -> Vec<(&'static str, &'static str)> {
    let mine = |line: &'static str| {
        let (left, answer) = line.split_once(" => ")?;
        let (programs, call) = left.split_once(' ')?;
        programs.split(',').any(|program| program == who).then_some((call, answer))
    };
    WINDOWS.lines().filter(|line| !line.starts_with('#')).filter_map(mine).collect()
}

/// The call made by `p`: what differs from Windows' answer.
fn replay(p: &mut Program, call: &str, answer: &str) -> Vec<String> {
    let (name, arguments) = call.split_once('(').unwrap();
    let name = match name.strip_prefix("932:") {
        Some(name) => {
            p.value("_setmbcp", &[932]);
            name
        }
        None => name,
    };
    prepare(p);
    p.m.m.write_bytes_at(JA, &[&b"\x82\xa0a\x82\xa2B\0"[..], &[b'x'; 25]].concat()).unwrap();
    p.m.m.write_bytes_at(T1, &86_400u64.to_le_bytes()).unwrap();
    let mut extra = Extra::default();
    let args: Vec<Arg> = tokens(arguments.strip_suffix(')').unwrap())
        .iter()
        .map(|token| match &token[..] {
            "ja" => Arg::Word(JA),
            "t1" => Arg::Word(T1),
            token => argument(p, &mut extra, token),
        })
        .collect();
    if name == "wcsrtombs" {
        p.m.m.write_ptr_at(PP, WSTR).unwrap();
    }
    let stream = call.contains("fs").then(|| p.stream());
    p.set_errno(0);
    (p.m.runs, p.m.first) = (0, None);
    let Some(outcome) = p.outcome(name, &args) else { return vec!["not there".into()] };
    if outcome.exit_code.is_some() {
        return vec!["the program ends".into()];
    }
    let value = outcome.wide.unwrap_or(u64::from(outcome.value));
    let ones = p.all_ones();
    let ret = field(answer, "ret").unwrap_or("void");
    let at = |place: &str, offset: &str| {
        let base = match place {
            "buf" => BUF,
            "str" => STR,
            "wbuf" => WBUF,
            "wstr" => WSTR,
            "up" => UP,
            "wup" => WUP,
            "ja" => JA,
            "arr" => ARR,
            _ => return false,
        };
        offset.parse::<u64>().is_ok_and(|offset| value & ones == base + offset)
    };
    let number = || match x86::result(name) {
        Returns::Int => {
            let number = Program::number(ret);
            value as i64 == number || i64::from(value as u32 as i32) == number || i64::from(value as u32) == number
        }
        result => {
            let bits = if p.wide { p.m.result.unwrap_or(0) } else { value };
            let here = if matches!(result, Returns::Float) { f64::from(f32::from_bits(bits as u32)) } else { f64::from_bits(bits) };
            let windows: f64 = ret.parse().unwrap();
            // (The gamma function's last digits are the library's own.)
            let near = name == "tgamma" && (here - windows).abs() < 1e-14 * windows.abs();
            here == windows || near || (here.is_nan() && windows.is_nan())
        }
    };
    let right = match ret {
        "void" => true,
        "NULL" => value & ones == 0,
        "ptr" => value & ones != 0,
        _ => ret.split_once('+').map_or_else(number, |(place, offset)| at(place, offset)),
    };
    let mut wrong = Vec::new();
    if !right {
        wrong.push(format!("ret {ret}, here {value:#x} {:x?}", p.m.result));
    }
    let mut check = |name: &str, usual: &str, here: String| {
        let windows = field(answer, name).unwrap_or(usual);
        if windows != here {
            wrong.push(format!("{name} {windows}, here {here}"));
        }
    };
    check("errno", "0", p.errno().to_string());
    check("invalid", "0", p.m.runs.to_string());
    let bytes = |p: &mut Program, at: u64, count: usize| hex(&p.m.m.read_bytes_at(at, count).unwrap());
    check("buf", "", bytes(p, BUF, 48));
    check("str", "61626300", bytes(p, STR, 16));
    check("ja", "82a06182a24200", bytes(p, JA, 16));
    check("wbuf", "", units(p, WBUF, 30));
    check("wstr", "0061,0062,0063,0000", units(p, WSTR, 8));
    check("up", "4162433100", bytes(p, UP, 16));
    check("wup", "0041,0062,0043,0031,0000", units(p, WUP, 8));
    check("ip", "119", (p.pointer(IP) as u32 as i32).to_string());
    check("zp", "119", p.pointer(ZP).to_string());
    let stored = match p.pointer(PP) {
        0 => "NULL",
        0x11 => "kept",
        _ => "set",
    };
    check("pp", "kept", stored.to_string());
    check("np", "5", p.m.m.read_u32_at(NP).unwrap().to_string());
    if let (Some(stream), Some(_)) = (stream, field(answer, "file")) {
        p.value("fflush", &[stream]);
        let data = ::std::fs::read(p.drive.join("inv2424.tmp")).unwrap_or_default();
        check("file", "", data.iter().map(|b| format!("{b:02x}")).collect());
    }
    wrong
}

/// Every kept call of the program `who`.
fn mismatches(who: &str) -> Vec<String> {
    let (wide, runtime) = (who.starts_with('x'), if who.ends_with('m') { Runtime::Msvcrt } else { Runtime::Ucrt });
    let calls = kept(who);
    assert!(calls.len() > 150, "{who}: {} calls", calls.len());
    let wrong = |&(call, answer): &(&'static str, &'static str)| {
        let mut program = Program::new(wide, runtime);
        if runtime == Runtime::Ucrt {
            program.value("_set_invalid_parameter_handler", &[HANDLER]);
        }
        let wrong = replay(&mut program, call, answer);
        (!wrong.is_empty()).then(|| format!("{who} {call}: {}", wrong.join("; ")))
    };
    calls.iter().filter_map(wrong).collect()
}

#[test]
fn a_64_bit_program_gets_windows_answers() {
    let wrong = [mismatches("xu"), mismatches("xm")].concat();
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_32_bit_program_gets_windows_answers() {
    let wrong = [mismatches("nu"), mismatches("nm")].concat();
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

/// The probe's count and hash of the characters a function answers other
/// than 0 for.
fn members(answers: impl Iterator<Item = u32>) -> String {
    let (count, hash) = (0u32..).zip(answers).filter(|&(_, value)| value != 0).fold((0, 2_166_136_261u32), |(count, hash), (c, value)| {
        let hash = (hash ^ c).wrapping_mul(16_777_619);
        (count + 1, (hash ^ value).wrapping_mul(16_777_619))
    });
    format!("count={count} hash={hash:08x}")
}

#[test]
fn each_character_is_of_windows_classes() {
    let mut p = Program::new(true, Runtime::Ucrt);
    let locales = ["C", ".1252", ".932"].map(|name| {
        let text = p.literal(&[name.as_bytes(), &[0]].concat());
        (name, p.value("_create_locale", &[0, text]))
    });
    let mut wrong = Vec::new();
    let mut seen = 0;
    for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("class ")) {
        let [dll, name, of, count, hash] = line.split(' ').collect::<Vec<_>>()[..] else { panic!("{line}") };
        seen += 1;
        for msvcrt in [false, true] {
            if dll == if msvcrt { "ucrtbase" } else { "msvcrt" } {
                continue;
            }
            let _runtime = msvcrt.then(|| super::invalid::msvcrt(&p.ctx, p.m.current_thread()));
            let here = if let Some(page) = of.strip_prefix("page") {
                let page: u32 = page.parse().unwrap();
                if let Some(class) = name.strip_prefix("_ismbc") {
                    members((0..0x1_0000).map(|c| u32::from(super::mbclass::character_is(page, class, c))))
                } else {
                    super::call(&p.ctx, &mut p.m, "_setmbcp", &[page.into()]).unwrap();
                    members((0..256).map(|c| super::mbclass::call(&p.ctx, name, &[c]).unwrap().wide.unwrap() as u32))
                }
            } else {
                let locale = locales.iter().find(|(name, _)| *name == of).map(|&(_, locale)| locale);
                let (last, second) = locale.map_or((0x1_0000, 0), |locale| (256, locale));
                let mut answer = |c: u64| {
                    let args = [c, second];
                    let answer = super::chartypes::call(&p.ctx, &mut p.m, name, &args);
                    answer.or_else(|| super::chars::call(&p.ctx, &mut p.m, name, &args)).unwrap_or_else(|| panic!("no {name}"))
                };
                members((0..last).map(|c| answer(c).wide.unwrap() as u32))
            };
            if here != format!("{count} {hash}") {
                wrong.push(format!("{line} (msvcrt {msvcrt}): {here}"));
            }
        }
    }
    assert!(seen > 100);
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_last_error_reads_as_text() {
    for runtime in [Runtime::Ucrt, Runtime::Msvcrt] {
        let mut p = Program::new(true, runtime);
        let said = p.literal(b"said\0");
        let wide_said = p.literal(&"said\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
        p.set_errno(2);
        let error = super::error_text(2);
        let at = p.value("_strerror", &[said]);
        assert_eq!(super::cstr(&mut p.m, at), format!("said: {error}\n").into_bytes());
        let at = p.value("_strerror", &[0]);
        assert_eq!(super::cstr(&mut p.m, at), format!("{error}\n").into_bytes());
        let at = p.value("__wcserror", &[wide_said]);
        assert_eq!(String::from_utf16_lossy(&super::wstr(&mut p.m, at)), format!("said: {error}\n"));
        let at = p.value("_wcserror", &[13]);
        assert_eq!(String::from_utf16_lossy(&super::wstr(&mut p.m, at)), super::error_text(13));
        assert_eq!(p.value("_strerror_s", &[BIG, 80, said]), 0);
        assert_eq!(super::cstr(&mut p.m, BIG), format!("said: {error}").into_bytes(), "no newline");
        assert_eq!(p.value("__wcserror_s", &[BIG, 80, 0]), 0);
        assert_eq!(String::from_utf16_lossy(&super::wstr(&mut p.m, BIG)), error);
    }
}

#[test]
fn wcsrtombs_stops_before_a_character_that_does_not_fit() {
    let mut p = Program::new(true, Runtime::Ucrt);
    let locale = p.literal(b".932\0");
    p.value("setlocale", &[0, locale]);
    let text: Vec<u8> = [0x61u16, 0x3042, 0x62, 0].iter().flat_map(|u| u.to_le_bytes()).collect();
    let text = p.literal(&text);
    p.m.m.write_ptr_at(PP, text).unwrap();
    assert_eq!(p.value("wcsrtombs", &[0, PP, 0, 0]), 4, "the length, `from` left");
    assert_eq!(p.pointer(PP), text);
    assert_eq!(p.value("wcsrtombs", &[BUF, PP, 2, 0]), 1);
    assert_eq!((p.pointer(PP), p.m.m.read_bytes_at(BUF, 2)), (text + 2, Some(b"ax".to_vec())));
    assert_eq!(p.value("wcsrtombs", &[BUF, PP, 9, 0]), 3);
    assert_eq!((p.pointer(PP), p.m.m.read_bytes_at(BUF, 4)), (0, Some(b"\x82\xa0b\0".to_vec())));
}

#[test]
fn a_time_with_its_fraction_is_written() {
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Msvcrt);
        assert_eq!(p.value("_ftime32_s", &[BUF]), 0);
        assert_ne!(p.m.read_u32(BUF as u32).unwrap(), 0x7878_7878);
        let part = p.m.m.read_bytes_at(BUF + 4, 8).unwrap();
        assert!(u16::from_le_bytes([part[0], part[1]]) < 1000);
        // `_mkgmtime` has the time_t of the program's width.
        prepare(&mut p);
        let Arg::Word(tm) = argument(&mut p, &mut Extra::default(), "TM(40, 46, 1, 9, 8, 101, 0, 0)") else { unreachable!() };
        assert_eq!(p.value("_mkgmtime", &[tm]), 1_000_000_000);
    }
}
