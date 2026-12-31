//! The C runtime functions #2480 added and the refusals #2479 left open,
//! against Windows' answers to `crt2480.c` (testdata/crt2480-windows.txt,
//! and -x86 for the lines a 32-bit program gets otherwise): every kept
//! call replayed through the UCRT with a handler set and with none, and
//! through MSVCRT, as a 64-bit and as a 32-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::invalid2424_tests::{field, tokens, Arg, Program, Runtime, BUF, CB, HANDLER, IP, PP, STR, WBUF, WSTR, ZP};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2480-windows.txt");
const WINDOWS_X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2480-windows-x86.txt");

// The probe's own scratch values (`prepare` in crt2480.c).
pub(super) const UP: u64 = 0x5000;
pub(super) const WUP: u64 = 0x5100;
pub(super) const BIG: u64 = 0x5200;
const WBIG: u64 = 0x5400;
const IP2: u64 = 0x5700;
pub(super) const ARR: u64 = 0x5710;
const UN: u64 = 0x5740;
const K5: u64 = 0x5770;
const K4: u64 = 0x5778;
pub(super) const NP: u64 = 0x5780;
const HI: u64 = 0x5790;
const HIBAD: u64 = 0x57B0;
const VA_N: u64 = 0x57D0;
const TM: u64 = 0x5800;
const TV: u64 = 0x5830;
const CBS: u64 = 0x7_4000;

/// The program's comparison functions: `cb(a, b)` and `cbs(context, a,
/// b)`, which notes in its context that it came.
fn code(m: &mut Sparse, function: u64, args: &[u64]) -> u64 {
    let (a, b) = match function {
        CB => (args[0], args[1]),
        CBS => {
            if args[0] != 0 {
                m.write_u32_at(args[0], 1).unwrap();
            }
            (args[1], args[2])
        }
        _ => return 0,
    };
    let (x, y) = (m.read_bytes_at(a, 4).unwrap(), m.read_bytes_at(b, 4).unwrap());
    match x.cmp(&y) {
        ::core::cmp::Ordering::Less => u64::MAX,
        ::core::cmp::Ordering::Equal => 0,
        ::core::cmp::Ordering::Greater => 1,
    }
}

/// What the probe sets up besides `inv2424.c`'s values.
#[derive(Default)]
pub(super) struct Extra {
    reading: Option<u64>,
    block: Option<u64>,
    aligned: Option<u64>,
    aligned64: Option<u64>,
    locale932: Option<u64>,
    locale_c: Option<u64>,
}

pub(super) fn prepare(p: &mut Program) {
    let fill = |m: &mut Sparse, at: u64, length: usize, start: &[u8]| {
        let mut bytes = vec![b'x'; length];
        bytes[..start.len()].copy_from_slice(start);
        m.write_bytes_at(at, &bytes).unwrap();
    };
    let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let m = &mut p.m.m;
    fill(m, UP, 63, b"AbC1\0");
    m.write_bytes_at(UP + 63, &[0]).unwrap();
    fill(m, BIG, 299, b"");
    m.write_bytes_at(BIG + 299, &[0]).unwrap();
    let units = |start: &str, count: usize| {
        let mut bytes = wide(&"x".repeat(count));
        let start = wide(start);
        bytes[..start.len()].copy_from_slice(&start);
        bytes.extend_from_slice(&[0, 0]);
        bytes
    };
    m.write_bytes_at(WUP, &units("AbC1\0", 31)).unwrap();
    m.write_bytes_at(WBIG, &units("", 299)).unwrap();
    m.write_bytes_at(IP2, &0x77u64.to_le_bytes()).unwrap();
    let ints = |values: &[u32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    const FILL: u32 = 0x7878_7878;
    m.write_bytes_at(ARR, &ints(&[1, 3, 5, 7, 9, FILL, FILL, FILL])).unwrap();
    m.write_bytes_at(UN, &ints(&[9, 1, 7, 3, 5, FILL, FILL, FILL])).unwrap();
    m.write_bytes_at(K5, &ints(&[5, 0])).unwrap();
    m.write_bytes_at(K4, &ints(&[4, 0])).unwrap();
    m.write_bytes_at(NP, &ints(&[5, 0])).unwrap();
    m.write_bytes_at(HI, &[0; 24]).unwrap();
    m.write_bytes_at(HIBAD, &[0; 24]).unwrap();
    m.write_bytes_at(HIBAD, &ARR.to_le_bytes()).unwrap();
    let slots: Vec<u8> = if p.wide { [42u64, 7, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect() } else { ints(&[42, 7, 0, 0]) };
    m.write_bytes_at(VA_N, &slots).unwrap();
    p.m.code = Some(code);
    ::std::fs::write(p.drive.join("crt2480r.tmp"), b"0123456789abcdef\nline2\n").unwrap();
    // (The probe's stream is open on it for every case.)
    if !p.drive.join("inv2424.tmp").exists() {
        ::std::fs::write(p.drive.join("inv2424.tmp"), b"").unwrap();
    }
    let read_only = p.drive.join("crt2480ro.tmp");
    ::std::fs::write(&read_only, b"ro").unwrap();
    let mut permissions = ::std::fs::metadata(&read_only).unwrap().permissions();
    permissions.set_readonly(true);
    ::std::fs::set_permissions(&read_only, permissions).unwrap();
}

/// One argument of a call as the probe wrote it.
pub(super) fn argument(p: &mut Program, extra: &mut Extra, token: &str) -> Arg {
    let numbers = |inner: &str| inner.split(',').map(|n| Program::number(n.trim())).collect::<Vec<i64>>();
    if let Some(inner) = token.strip_prefix("TM(").and_then(|rest| rest.strip_suffix(')')) {
        let mut fields: Vec<u8> = numbers(inner).iter().flat_map(|&v| (v as i32).to_le_bytes()).collect();
        fields.extend_from_slice(&[0; 4]);
        p.m.m.write_bytes_at(TM, &fields).unwrap();
        return Arg::Word(TM);
    }
    if let Some(inner) = token.strip_prefix("TV(").and_then(|rest| rest.strip_suffix(')')) {
        p.m.m.write_bytes_at(TV, &Program::number(inner).to_le_bytes()).unwrap();
        return Arg::Word(TV);
    }
    let made = |p: &mut Program, slot: &mut Option<u64>, name: &str, args: &[u64]| -> u64 {
        if slot.is_none() {
            *slot = Some(p.value(name, args));
        }
        slot.unwrap()
    };
    Arg::Word(match token {
        "up" => UP,
        "wup" => WUP,
        "big" => BIG,
        "wbig" => WBIG,
        "ip2" => IP2,
        "str1" => STR + 1,
        "arr" => ARR,
        "un" => UN,
        "k5" => K5,
        "k4" => K4,
        "np" => NP,
        "hi" => HI,
        "hibad" => HIBAD,
        "va_n" => VA_N,
        "cbs" => CBS,
        "fr" => {
            let (name, mode) = (p.literal(b"crt2480r.tmp\0"), p.literal(b"rb\0"));
            made(p, &mut extra.reading, "fopen", &[name, mode])
        }
        "mem" => made(p, &mut extra.block, "malloc", &[100]),
        "am" => made(p, &mut extra.aligned, "_aligned_malloc", &[100, 16]),
        "am64" => made(p, &mut extra.aligned64, "_aligned_malloc", &[100, 64]),
        "loc932" => {
            let name = p.literal(b".932\0");
            made(p, &mut extra.locale932, "_create_locale", &[0, name])
        }
        "locc" => {
            let name = p.literal(b"C\0");
            made(p, &mut extra.locale_c, "_create_locale", &[0, name])
        }
        _ => return p.argument(token),
    })
}

/// `bytes` as hex, the probe's fill ('x') cut from the end.
pub(super) fn hex(bytes: &[u8]) -> String {
    let end = bytes.iter().rposition(|&b| b != b'x').map_or(0, |at| at + 1);
    bytes[..end].iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn units(p: &mut Program, at: u64, count: usize) -> String {
    let bytes = p.m.m.read_bytes_at(at, count * 2).unwrap();
    let all: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = all.iter().rposition(|&u| u != u16::from(b'x')).map_or(0, |at| at + 1);
    all[..end].iter().map(|u| format!("{u:04x}")).collect::<Vec<_>>().join(",")
}

fn ints(p: &mut Program, at: u64) -> String {
    let bytes = p.m.m.read_bytes_at(at, 32).unwrap();
    let all: Vec<i32> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let end = all.iter().rposition(|&v| v != 0x7878_7878).map_or(0, |at| at + 1);
    all[..end].iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")
}

/// The functions whose `_doserrno` is checked too.
const DOS: [&str; 5] = ["_lseek", "_chdrive", "_getdcwd", "_wgetdcwd", "_lseeki64"];
const DOUBLES: [&str; 1] = ["_wtof"];

/// The probe's own cases: what OTW's functions answer for them.
fn own_case(p: &mut Program, extra: &mut Extra, name: &str) -> Option<(u64, String)> {
    match name {
        "walk_mem" => {
            let block = argument(p, extra, "mem");
            let Arg::Word(block) = block else { unreachable!() };
            let (mut found, mut size, mut used, mut count) = (0, 0, -1, 0);
            let mut answer;
            loop {
                answer = p.value("_heapwalk", &[HI]) as u32 as i32;
                if answer != -2 || count > 4_000_000 {
                    break;
                }
                count += 1;
                if p.pointer(HI) == block {
                    found += 1;
                    size = p.pointer(HI + if p.wide { 8 } else { 4 });
                    used = p.m.m.read_u32_at(HI + if p.wide { 16 } else { 8 }).unwrap() as i32;
                }
            }
            Some((answer as u32 as u64, format!("end={answer},found={found},size={size},use={used},some={}", u8::from(count > 10))))
        }
        "error_modes" => {
            let answers: Vec<String> = [3, 1, 3, 2, 0, 3].iter().map(|&mode| (p.value("_set_error_mode", &[mode]) as u32 as i32).to_string()).collect();
            Some((0, answers.join(",")))
        }
        _ => None,
    }
}

/// The call of a kept line made by `p`: what differs from `answer`
/// (Windows'), field by field. `ended`: whether Windows ended the
/// program there.
fn replay(p: &mut Program, call: &str, answer: &str, ended: bool) -> Vec<String> {
    let run = ::std::panic::AssertUnwindSafe(|| replay_unguarded(p, call, answer, ended));
    ::std::panic::catch_unwind(run).unwrap_or_else(|_| vec!["OTW panics".into()])
}

fn replay_unguarded(p: &mut Program, call: &str, answer: &str, ended: bool) -> Vec<String> {
    let (name, arguments) = call.split_once('(').unwrap();
    let arguments = arguments.strip_suffix(')').unwrap();
    let mut extra = Extra::default();
    prepare(p);
    let args: Vec<Arg> = tokens(arguments).iter().map(|token| argument(p, &mut extra, token)).collect();
    if name == "gets_s" {
        let (file, mode, input) = (p.literal(b"crt2480r.tmp\0"), p.literal(b"r\0"), p.value("__acrt_iob_func", &[0]));
        p.value("freopen", &[file, mode, input]);
    }
    let stream = if call.contains("fs") { Some(p.stream()) } else { None };
    p.set_errno(0);
    let dos_at = u64::from(p.m.errno_at) + 4;
    p.m.m.write_u32_at(dos_at, 0).unwrap();
    p.m.runs = 0;
    p.m.first = None;
    let mut wrong = Vec::new();
    let (value, exit, said) = match own_case(p, &mut extra, name) {
        Some((value, said)) => (value, None, Some(said)),
        None => {
            let Some(outcome) = p.outcome(name, &args) else {
                return vec!["not there".into()];
            };
            (outcome.wide.unwrap_or(u64::from(outcome.value)), outcome.exit_code, None)
        }
    };
    if ended {
        if exit != Some(super::invalid::FAST_FAIL) {
            wrong.push(format!("the program goes on ({exit:x?})"));
        }
        return wrong;
    }
    if exit.is_some() {
        wrong.push(format!("the program ends ({exit:x?})"));
        return wrong;
    }
    let ones = p.all_ones();
    let ret = field(answer, "ret").unwrap_or("void");
    let block = extra.block;
    let offset = |base: u64, prefix: &str| ret.strip_prefix(prefix).and_then(|n| n.parse::<u64>().ok()).is_some_and(|n| value == base + 4 * n);
    let right = match ret {
        "void" | "other" => true,
        "NULL" => value & ones == 0,
        "buf" => value == BUF,
        "str" => value == STR,
        "up" => value == UP,
        "big" => value == BIG,
        "wbuf" => value == WBUF,
        "wstr" => value == WSTR,
        "wup" => value == WUP,
        "wbig" => value == WBIG,
        "mem" => Some(value) == block,
        "fs" => Some(value) == stream,
        "ptr" => value & ones != 0,
        _ if ret.starts_with("arr+") => offset(ARR, "arr+"),
        _ if ret.starts_with("un+") => offset(UN, "un+"),
        _ if DOUBLES.contains(&name) => {
            let bits = if p.wide { p.m.result.unwrap_or(0) } else { value };
            let windows: f64 = ret.parse().unwrap();
            f64::from_bits(bits) == windows
        }
        number => {
            let number = Program::number(number);
            value as i64 == number || i64::from(value as u32 as i32) == number || i64::from(value as u32) == number
        }
    };
    if !right {
        wrong.push(format!("ret {ret}, here {value:#x}"));
    }
    let mut check = |name: &str, usual: &str, here: String| {
        let windows = field(answer, name).unwrap_or(usual);
        if windows != here {
            wrong.push(format!("{name} {windows}, here {here}"));
        }
    };
    let errno = p.errno();
    check("errno", "0", errno.to_string());
    if DOS.contains(&name) {
        let dos = p.m.m.read_u32_at(dos_at).unwrap();
        check("dos", "0", dos.to_string());
    }
    check("invalid", "0", p.m.runs.to_string());
    if let Some((_, then)) = p.m.first.clone() {
        check("eih", &errno.to_string(), then.to_string());
    }
    let bytes = |p: &mut Program, at: u64, count: usize| hex(&p.m.m.read_bytes_at(at, count).unwrap());
    check("buf", "", bytes(p, BUF, 48));
    check("str", "61626300", bytes(p, STR, 16));
    check("wbuf", "", units(p, WBUF, 30));
    check("wstr", "0061,0062,0063,0000", units(p, WSTR, 8));
    check("up", "4162433100", bytes(p, UP, 16));
    check("wup", "0041,0062,0043,0031,0000", units(p, WUP, 8));
    check("ip", "119", (p.pointer(IP) as u32 as i32).to_string());
    check("ip2", "119", (p.pointer(IP2) as u32 as i32).to_string());
    check("zp", "119", p.pointer(ZP).to_string());
    let stored = match p.pointer(PP) {
        0 => "NULL",
        0x11 => "kept",
        pointer if Some(pointer) == stream => "fs",
        _ => "set",
    };
    check("pp", "kept", stored.to_string());
    check("arr", "1,3,5,7,9", ints(p, ARR));
    check("un", "9,1,7,3,5", ints(p, UN));
    check("np", "5", p.m.m.read_u32_at(NP).unwrap().to_string());
    if field(answer, "text").is_some() {
        let mut text = Vec::new();
        while let Some(&[byte]) = p.m.m.read_bytes_at(value + text.len() as u64, 1).as_deref() {
            if byte == 0 || text.len() > 80 || value & ones == 0 {
                break;
            }
            text.push(byte);
        }
        check("text", "", text.iter().map(|b| format!("{b:02x}")).collect());
    }
    if field(answer, "wtext").is_some() && value & ones != 0 {
        let mut text = Vec::new();
        loop {
            let unit = p.m.m.read_bytes_at(value + 2 * text.len() as u64, 2).unwrap();
            let unit = u16::from_le_bytes([unit[0], unit[1]]);
            if unit == 0 || text.len() > 80 {
                break;
            }
            text.push(format!("{unit:04x}"));
        }
        check("wtext", "", text.join(","));
    }
    if field(answer, "msize").is_some() {
        let whole = if value & ones != 0 { value } else { block.unwrap_or(0) };
        let size = p.value("_msize", &[whole]);
        check("msize", "", (size & ones).to_string());
    }
    if field(answer, "file").is_some() {
        if let Some(stream) = stream {
            p.value("fflush", &[stream]);
        }
        let data = ::std::fs::read(p.drive.join("inv2424.tmp")).unwrap_or_default();
        check("file", "", data.iter().take(24).map(|b| format!("{b:02x}")).collect());
    }
    if let Some(said) = said {
        check("extra", "", said);
    }
    wrong
}

/// A kept line: the call, the UCRT's answer with a handler set, and
/// MSVCRT's where it is not the UCRT's with nothing called.
struct Kept {
    call: &'static str,
    handler: &'static str,
    msvcrt: Option<&'static str>,
}

fn kept(wide: bool) -> Vec<Kept> {
    let parse = |line: &'static str| {
        let (call, rest) = line.split_once(" => ").unwrap_or_else(|| panic!("{line}"));
        let (handler, msvcrt) = match rest.split_once("; msvcrt: ") {
            Some((handler, msvcrt)) => (handler, Some(msvcrt)),
            None => (rest, None),
        };
        Kept { call, handler, msvcrt }
    };
    let lines = |text: &'static str| text.lines().filter(|line| !line.starts_with('#') && !line.is_empty()).map(parse).collect::<Vec<_>>();
    let narrow = lines(WINDOWS_X86);
    let mut all = lines(WINDOWS);
    if !wide {
        for line in all.iter_mut() {
            if let Some(own) = narrow.iter().find(|own| own.call == line.call) {
                *line = Kept { call: own.call, handler: own.handler, msvcrt: own.msvcrt };
            }
        }
    }
    all
}

/// Every kept line through the three programs of one width.
fn mismatches(wide: bool) -> Vec<String> {
    let width = if wide { "x64" } else { "x86" };
    let mut all = Vec::new();
    for line in kept(wide) {
        let mut report = |what: &str, wrong: Vec<String>| {
            if !wrong.is_empty() {
                all.push(format!("{width} {what} {}: {}", line.call, wrong.join("; ")));
            }
        };
        let ends = line.handler.starts_with("exit=");
        if line.handler != "absent" {
            // A handler set: it runs, and the function answers.
            let mut program = Program::new(wide, Runtime::Ucrt);
            program.value("_set_invalid_parameter_handler", &[HANDLER]);
            report("handler", replay(&mut program, line.call, line.handler, ends));
            // None: a program the handler would have run for ends.
            let ran = field(line.handler, "invalid").is_some_and(|runs| runs != "0");
            let mut program = Program::new(wide, Runtime::Ucrt);
            report("none", replay(&mut program, line.call, line.handler, ran || ends));
        }
        // MSVCRT: nothing is called and the program goes on.
        let answer = match line.msvcrt {
            Some("absent") => continue,
            Some(own) => own.to_owned(),
            None => line.handler.replace("invalid=1", "invalid=0").replace("invalid=2", "invalid=0"),
        };
        if answer.contains("fault=") || answer.contains("exit=") {
            continue;
        }
        let mut program = Program::new(wide, Runtime::Msvcrt);
        super::call(&program.ctx, &mut program.m, "_set_invalid_parameter_handler", &[HANDLER]).unwrap();
        let wrong = replay(&mut program, line.call, &answer, false);
        if wrong.first().is_some_and(|first| first == "not there") {
            continue;
        }
        report("msvcrt", wrong.into_iter().filter(|w| w.starts_with("the program") || w.starts_with("invalid")).collect());
    }
    all.retain(|wrong| !STATE.iter().any(|call| wrong.contains(call)) || wrong.contains("invalid ") || wrong.contains("the program"));
    all
}

/// The calls whose answers came of files the probe's earlier cases had
/// left (a read-only "crt2480n.tmp", a stream open on "inv2424.tmp"):
/// kept for the handler, which Windows did not call for them, beside the
/// calls it refused; only that is compared. (`tmpfile_s` too: the test's
/// drive has no folder for temporary files.)
const STATE: [&str; 4] = ["tmpfile_s(pp)", "_sopen_s(ip, \"crt2480n.tmp\"", "fopen(\"inv2424.tmp\", \"rTD\")", "fopen(\"inv2424.tmp\", \"rD\")"];

#[test]
fn the_kept_calls_answer_as_windows_in_a_64_bit_program() {
    let wrong = mismatches(true);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_kept_calls_answer_as_windows_in_a_32_bit_program() {
    let wrong = mismatches(false);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
