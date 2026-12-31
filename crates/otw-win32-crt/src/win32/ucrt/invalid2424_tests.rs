//! The invalid-parameter handler (#2424) against Windows' answers to
//! `inv2424.c` (testdata/inv2424-windows.txt, and -x86 for the lines a
//! 32-bit program gets otherwise): every kept call replayed through the
//! UCRT with a handler set and with none, and through MSVCRT, as a
//! 64-bit and as a 32-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, msvcrt64, ApiContext, ApiOutcome, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/inv2424-windows.txt");
const WINDOWS_X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/inv2424-windows-x86.txt");

pub(super) const HANDLER: u64 = 0x7_1000;
const OTHER_HANDLER: u64 = 0x7_2000;
pub(super) const CB: u64 = 0x7_3000;
// The probe's scratch values (`prepare` in inv2424.c).
pub(super) const BUF: u64 = 0x3000;
pub(super) const STR: u64 = 0x3100;
pub(super) const WBUF: u64 = 0x3200;
pub(super) const WSTR: u64 = 0x3300;
pub(super) const IP: u64 = 0x3400;
pub(super) const ZP: u64 = 0x3410;
pub(super) const PP: u64 = 0x3420;
const PP0: u64 = 0x3430;
const T0: u64 = 0x3440;
const TNEG: u64 = 0x3450;
const TBIG: u64 = 0x3460;
const TMV: u64 = 0x3480;
const TMBAD: u64 = 0x34C0;
const VA: u64 = 0x3500;
const LITERALS: u64 = 0x4000;

/// A program's memory, and the calls of its handlers.
pub(super) struct Guest {
    pub(super) m: Sparse,
    pub(super) errno_at: u32,
    /// How often each handler ran, the first one's arguments and errno
    /// as it ran.
    pub(super) runs: u32,
    other_runs: u32,
    pub(super) first: Option<(Vec<u64>, u32)>,
    /// The floating-point arguments of a 64-bit call by position, and
    /// the floating-point result it left.
    pub(super) xmm: [u64; 4],
    pub(super) result: Option<u64>,
    /// The program's other functions (comparison functions): what each
    /// answers.
    pub(super) code: Option<fn(&mut Sparse, u64, &[u64]) -> u64>,
}

impl GuestMemory for Guest {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if func == HANDLER {
            if self.runs == 0 {
                let errno = self.m.read_u32(self.errno_at).unwrap_or(0);
                self.first = Some((args.to_vec(), errno));
            }
            self.runs += 1;
        } else if func == OTHER_HANDLER {
            self.other_runs += 1;
        } else if let Some(code) = self.code {
            return Some(code(&mut self.m, func, args));
        }
        Some(0)
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.result = Some(bits);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Runtime {
    Ucrt,
    Msvcrt,
}

/// A program of one width calling one runtime.
pub(super) struct Program {
    pub(super) ctx: ApiContext,
    pub(super) m: Guest,
    pub(super) wide: bool,
    runtime: Runtime,
    literals: u64,
    stream: Option<u64>,
    descriptor: Option<u64>,
    closed: Option<u64>,
    /// Its drive C:, where its files are.
    pub(super) drive: ::std::path::PathBuf,
}

/// An argument: one stack slot, a 64-bit value (two slots of a 32-bit
/// program), or a double (two slots, or an XMM register).
#[derive(Clone, Copy)]
pub(super) enum Arg {
    Word(u64),
    Quad(u64),
    Double(u64),
}

impl Program {
    pub(super) fn new(wide: bool, runtime: Runtime) -> Program {
        let drive = crate::win32::crt::TestDir::drive("inv2424").kept();
        for name in ["inv2424.tmp", "inv2424b.tmp", "inv2424c.tmp"] {
            ::std::fs::write(drive.join(name), b"").unwrap();
        }
        let (ctx, m) = if wide { x64() } else { x86() };
        let mut m = Guest { m, errno_at: 0, runs: 0, other_runs: 0, first: None, xmm: [0; 4], result: None, code: None };
        m.errno_at = super::errno_block(&ctx, &mut m);
        let mut program = Program { ctx, m, wide, runtime, literals: LITERALS, stream: None, descriptor: None, closed: None, drive };
        program.prepare();
        program
    }

    fn prepare(&mut self) {
        let m = &mut self.m;
        let mut buf = [b'x'; 64];
        buf[63] = 0;
        m.write_bytes_at(BUF, &buf).unwrap();
        buf[..4].copy_from_slice(b"abc\0");
        m.write_bytes_at(STR, &buf).unwrap();
        let mut units = [u16::from(b'x'); 32];
        units[31] = 0;
        let bytes = |units: &[u16]| units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
        m.write_bytes_at(WBUF, &bytes(&units)).unwrap();
        units[..4].copy_from_slice(&[0x61, 0x62, 0x63, 0]);
        m.write_bytes_at(WSTR, &bytes(&units)).unwrap();
        m.write_bytes_at(IP, &0x77u64.to_le_bytes()).unwrap();
        m.write_bytes_at(ZP, &0x77u64.to_le_bytes()).unwrap();
        m.write_bytes_at(PP, &0x11u64.to_le_bytes()).unwrap();
        m.write_bytes_at(PP0, &0u64.to_le_bytes()).unwrap();
        m.write_bytes_at(T0, &0u64.to_le_bytes()).unwrap();
        m.write_bytes_at(TNEG, &u64::MAX.to_le_bytes()).unwrap();
        m.write_bytes_at(TBIG, &(i64::MAX as u64).to_le_bytes()).unwrap();
        let tm = |fields: [u32; 9]| fields.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        m.write_bytes_at(TMV, &tm([0, 0, 0, 1, 0, 100, 6, 0, 0])).unwrap();
        m.write_bytes_at(TMBAD, &tm([0, 0, 0, 1, 99, 100, 99, 0, 0])).unwrap();
        m.write_bytes_at(VA, &IP.to_le_bytes()).unwrap();
    }

    /// The call as the program's width and runtime make it.
    pub(super) fn outcome(&mut self, name: &str, args: &[Arg]) -> Option<ApiOutcome> {
        let wide: Vec<u64> = args.iter().map(|arg| match *arg {
            Arg::Word(value) | Arg::Quad(value) | Arg::Double(value) => value,
        }).collect();
        let slots: Vec<u32> = args.iter().flat_map(|arg| match *arg {
            Arg::Word(value) => vec![value as u32],
            Arg::Quad(value) | Arg::Double(value) => vec![value as u32, (value >> 32) as u32],
        }).collect();
        self.m.xmm = [0; 4];
        self.m.result = None;
        for (index, arg) in args.iter().enumerate().take(4) {
            if let Arg::Double(bits) = *arg {
                self.m.xmm[index] = bits;
            }
        }
        match (self.runtime, self.wide) {
            (Runtime::Ucrt, true) => super::call(&self.ctx, &mut self.m, name, &wide),
            (Runtime::Ucrt, false) => super::x86::call(&self.ctx, &mut self.m, name, &slots),
            (Runtime::Msvcrt, true) => msvcrt64::call(&self.ctx, &mut self.m, name, &wide),
            (Runtime::Msvcrt, false) => msvcrt::call(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), &slots),
        }
    }

    pub(super) fn value(&mut self, name: &str, args: &[u64]) -> u64 {
        let args: Vec<Arg> = args.iter().map(|&a| Arg::Word(a)).collect();
        let outcome = self.outcome(name, &args).unwrap_or_else(|| panic!("no {name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    pub(super) fn literal(&mut self, bytes: &[u8]) -> u64 {
        let at = self.literals;
        self.m.write_bytes_at(at, bytes).unwrap();
        self.literals += (bytes.len() as u64 + 15) & !15;
        at
    }

    pub(super) fn all_ones(&self) -> u64 {
        if self.wide { u64::MAX } else { 0xFFFF_FFFF }
    }

    pub(super) fn number(text: &str) -> i64 {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let value = match digits.strip_prefix("0x") {
            Some(hex) => i128::from_str_radix(hex, 16),
            None => digits.parse(),
        }
        .unwrap_or_else(|_| panic!("the number {text}"));
        (if negative { -value } else { value }) as i64
    }

    /// One argument of a call as the probe wrote it.
    pub(super) fn argument(&mut self, token: &str) -> Arg {
        let unescape = |text: &str| text.replace("\\\\", "\\");
        if let Some(text) = token.strip_prefix("L\"") {
            let text = unescape(text.strip_suffix('"').unwrap());
            let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
            return Arg::Word(self.literal(&bytes));
        }
        if let Some(text) = token.strip_prefix('"') {
            let text = unescape(text.strip_suffix('"').unwrap());
            return Arg::Word(self.literal(&[text.as_bytes(), &[0]].concat()));
        }
        if let Some(inner) = token.strip_prefix("Z(") {
            let value = Self::number(inner.strip_suffix(')').unwrap());
            return Arg::Word(value as u64 & self.all_ones());
        }
        if let Some(inner) = token.strip_prefix("Q(") {
            return Arg::Quad(Self::number(inner.strip_suffix(')').unwrap()) as u64);
        }
        Arg::Word(match token {
            "NULL" => 0,
            "buf" => BUF,
            "str" => STR,
            "wbuf" => WBUF,
            "wstr" => WSTR,
            "ip" => IP,
            "zp" => ZP,
            "pp" => PP,
            "pp0" => PP0,
            "t0" => T0,
            "tneg" => TNEG,
            "tbig" => TBIG,
            "tmv" => TMV,
            "tmbad" => TMBAD,
            "va_ip" => VA,
            "cb" => CB,
            "fs" => self.stream(),
            "fd" => self.descriptor(),
            "closed" => self.closed(),
            "out" => self.value("__acrt_iob_func", &[1]),
            _ if token.contains('.') => return Arg::Double(token.parse::<f64>().unwrap().to_bits()),
            _ => Self::number(token) as i32 as u32 as u64,
        })
    }

    pub(super) fn stream(&mut self) -> u64 {
        if self.stream.is_none() {
            let (name, mode) = (self.literal(b"inv2424.tmp\0"), self.literal(b"w+\0"));
            self.stream = Some(self.value("fopen", &[name, mode]));
        }
        self.stream.unwrap()
    }

    fn descriptor(&mut self) -> u64 {
        if self.descriptor.is_none() {
            let name = self.literal(b"inv2424b.tmp\0");
            self.descriptor = Some(self.value("_open", &[name, 0x0102, 0x180]));
        }
        self.descriptor.unwrap()
    }

    fn closed(&mut self) -> u64 {
        if self.closed.is_none() {
            let name = self.literal(b"inv2424c.tmp\0");
            let fd = self.value("_open", &[name, 0x0102, 0x180]);
            self.value("_close", &[fd]);
            self.closed = Some(fd);
        }
        self.closed.unwrap()
    }

    pub(super) fn errno(&mut self) -> u32 {
        self.m.m.read_u32(self.m.errno_at).unwrap()
    }

    pub(super) fn set_errno(&mut self, value: u32) {
        let at = self.m.errno_at;
        self.m.m.write_u32(at, value).unwrap();
    }

    fn hex(&mut self, at: u64, bytes: usize) -> String {
        self.m.read_bytes_at(at, bytes).unwrap().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn units(&mut self, at: u64, count: usize) -> String {
        let bytes = self.m.read_bytes_at(at, count * 2).unwrap();
        bytes.chunks(2).map(|c| format!("{:04x}", u16::from_le_bytes([c[0], c[1]]))).collect::<Vec<_>>().join(",")
    }

    pub(super) fn pointer(&mut self, at: u64) -> u64 {
        let bytes = self.m.read_bytes_at(at, 8).unwrap();
        u64::from_le_bytes(bytes.try_into().unwrap()) & self.all_ones()
    }
}

/// The arguments of `call`'s text, split at its top-level commas.
pub(super) fn tokens(arguments: &str) -> Vec<String> {
    let (mut out, mut now, mut quoted, mut depth) = (Vec::new(), String::new(), false, 0);
    let mut chars = arguments.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted => {
                now.push(c);
                now.extend(chars.next());
                continue;
            }
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                out.push(now.trim().to_owned());
                now.clear();
                continue;
            }
            _ => {}
        }
        now.push(c);
    }
    if !now.trim().is_empty() {
        out.push(now.trim().to_owned());
    }
    out
}

/// A kept line: the call, what Windows' UCRT answered with a handler
/// set, without one where that is not the rule, and MSVCRT's answer
/// where it is not the UCRT's with nothing called.
struct Kept {
    call: &'static str,
    handler: &'static str,
    none: Option<&'static str>,
    msvcrt: Option<&'static str>,
}

fn kept(wide: bool) -> Vec<Kept> {
    let parse = |line: &'static str| {
        let (call, rest) = line.split_once(" => ").unwrap_or_else(|| panic!("{line}"));
        let mut parts = rest.split("; ");
        let handler = parts.next().unwrap();
        let (mut none, mut msvcrt) = (None, None);
        for part in parts {
            if let Some(text) = part.strip_prefix("none: ") {
                none = Some(text);
            } else if let Some(text) = part.strip_prefix("msvcrt: ") {
                msvcrt = Some(text);
            } else {
                panic!("{line}");
            }
        }
        Kept { call, handler, none, msvcrt }
    };
    let lines = |text: &'static str| text.lines().filter(|line| !line.starts_with('#') && !line.is_empty()).map(parse).collect::<Vec<_>>();
    let narrow = lines(WINDOWS_X86);
    let mut all = lines(WINDOWS);
    if !wide {
        for line in all.iter_mut() {
            if let Some(own) = narrow.iter().find(|own| own.call == line.call) {
                *line = Kept { call: own.call, handler: own.handler, none: own.none, msvcrt: own.msvcrt };
            }
        }
    }
    all
}

/// The field `name` of an answer; what the probe set up when the line
/// leaves it out.
pub(super) fn field<'a>(answer: &'a str, name: &str) -> Option<&'a str> {
    let prefix = format!("{name}=");
    answer.split(' ').find_map(|part| part.strip_prefix(prefix.as_str()))
}

const DOUBLES: [&str; 5] = ["atof", "strtod", "wcstod", "_wtof", "_atof_l"];

/// The call of `line` made by `program`: what differs from `answer`
/// (Windows'), field by field. `ended`: whether Windows ended the
/// program there.
fn replay(program: &mut Program, call: &str, answer: &str, ended: bool) -> Vec<String> {
    let run = ::std::panic::AssertUnwindSafe(|| replay_unguarded(program, call, answer, ended));
    ::std::panic::catch_unwind(run).unwrap_or_else(|_| vec!["OTW panics".into()])
}

fn replay_unguarded(program: &mut Program, call: &str, answer: &str, ended: bool) -> Vec<String> {
    let (name, arguments) = call.split_once('(').unwrap();
    let arguments = arguments.strip_suffix(')').unwrap();
    let args: Vec<Arg> = tokens(arguments).iter().map(|token| program.argument(token)).collect();
    program.set_errno(0);
    let Some(outcome) = program.outcome(name, &args) else {
        return vec!["not there".into()];
    };
    let mut wrong = Vec::new();
    let exit = outcome.exit_code;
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
    let value = outcome.wide.unwrap_or(u64::from(outcome.value));
    let ones = program.all_ones();
    let ret = field(answer, "ret").unwrap_or("void");
    let right = match ret {
        "void" | "other" => true,
        "NULL" => value & ones == 0,
        "buf" => value == BUF,
        "str" => value == STR,
        "wbuf" => value == WBUF,
        "wstr" => value == WSTR,
        "ptr" => value & ones != 0,
        _ if DOUBLES.contains(&name) => true,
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
    let errno = program.errno();
    check("errno", "0", errno.to_string());
    check("invalid", "0", program.m.runs.to_string());
    if let Some((args, then)) = program.m.first.clone() {
        check("eih", &errno.to_string(), then.to_string());
        check("args", "0,0,0,0,0", args.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(","));
    }
    check("buf", "78787878", program.hex(BUF, 4));
    check("str", "616263007878", program.hex(STR, 6));
    check("wbuf", "0078,0078", program.units(WBUF, 2));
    check("wstr", "0061,0062,0063,0000,0078", program.units(WSTR, 5));
    let ip = program.pointer(IP) as u32 as i32;
    check("ip", "119", ip.to_string());
    let zp = program.pointer(ZP);
    check("zp", "119", zp.to_string());
    let pp = match program.pointer(PP) {
        0 => "NULL",
        0x11 => "kept",
        _ => "set",
    };
    check("pp", "kept", pp.to_string());
    wrong
}

/// Every kept line through the three programs of one width.
fn mismatches(wide: bool) -> Vec<String> {
    let width = if wide { "x64" } else { "x86" };
    let mut all = Vec::new();
    for line in kept(wide) {
        // conio (`_cputs`, `_cputws`) lives in otw-win32-console (`core_extracted_tests`).
        if matches!(line.call.split('(').next(), Some("_cputs" | "_cputws")) {
            continue;
        }
        let mut report = |what: &str, wrong: Vec<String>| {
            if !wrong.is_empty() {
                all.push(format!("{width} {what} {}: {}", line.call, wrong.join("; ")));
            }
        };
        // A handler set: it runs, and the function answers.
        let ends = line.handler.starts_with("exit=");
        if line.handler != "absent" {
            let mut program = Program::new(wide, Runtime::Ucrt);
            program.value("_set_invalid_parameter_handler", &[HANDLER]);
            report("handler", replay(&mut program, line.call, line.handler, ends));
            // None: a program the handler would have run for ends.
            let ran = field(line.handler, "invalid").is_some_and(|runs| runs != "0");
            let (answer, ended) = match line.none {
                Some(own) => (own, own.starts_with("exit=")),
                None => (line.handler, ran || ends),
            };
            let mut program = Program::new(wide, Runtime::Ucrt);
            report("none", replay(&mut program, line.call, answer, ended));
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
        // (Its handler never runs, so `eih` is none of its fields.)
        report("msvcrt", wrong.into_iter().filter(|w| w.starts_with("the program") || w.starts_with("invalid")).collect());
    }
    all
}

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

#[test]
fn the_threads_handler_goes_before_the_processs() {
    // handlers ucrtbase.dll ...: each set answers the one before, a
    // thread's own handler runs instead of the process's, and a thread
    // without one has the process's.
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Ucrt);
        let bad = |p: &mut Program| {
            p.m.runs = 0;
            p.m.other_runs = 0;
            assert_eq!(p.value("strcpy_s", &[0, 0, 0]), 22);
            assert_eq!(p.errno(), 22);
            (p.m.runs, p.m.other_runs)
        };
        assert_eq!(p.value("_get_invalid_parameter_handler", &[]), 0);
        assert_eq!(p.value("_get_thread_local_invalid_parameter_handler", &[]), 0);
        assert_eq!(p.value("_set_invalid_parameter_handler", &[HANDLER]), 0);
        assert_eq!(bad(&mut p), (1, 0), "process A");
        assert_eq!(p.value("_set_thread_local_invalid_parameter_handler", &[OTHER_HANDLER]), 0);
        assert_eq!(p.value("_get_invalid_parameter_handler", &[]), HANDLER);
        assert_eq!(p.value("_get_thread_local_invalid_parameter_handler", &[]), OTHER_HANDLER);
        assert_eq!(bad(&mut p), (0, 1), "process A, thread B");
        assert_eq!(p.value("_set_invalid_parameter_handler", &[0]), HANDLER);
        assert_eq!(bad(&mut p), (0, 1), "process NULL, thread B");
        assert_eq!(p.value("_set_invalid_parameter_handler", &[OTHER_HANDLER]), 0);
        assert_eq!(p.value("_set_thread_local_invalid_parameter_handler", &[HANDLER]), OTHER_HANDLER);
        assert_eq!(bad(&mut p), (1, 0), "process B, thread A");
        assert_eq!(p.value("_set_thread_local_invalid_parameter_handler", &[0]), HANDLER);
        assert_eq!(p.value("_get_thread_local_invalid_parameter_handler", &[]), 0);
        assert_eq!(bad(&mut p), (0, 1), "process B, thread NULL");
        // A thread that ended takes its handler with it.
        p.value("_set_thread_local_invalid_parameter_handler", &[HANDLER]);
        let thread = p.m.current_thread();
        super::thread_exited(&p.ctx, thread);
        assert_eq!(p.value("_get_thread_local_invalid_parameter_handler", &[]), 0);
    }
}

#[test]
fn a_program_without_handler_ends_with_the_fast_fail_code_and_stays_ended() {
    // exit ucrtbase.dll n 5 strcpy_s(NULL, Z(4), "ab")=c0000409, and the
    // debugger's "exception code=c0000409 ... first parameter=5".
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Ucrt);
        let outcome = p.outcome("strcpy_s", &[Arg::Word(0), Arg::Word(4), Arg::Word(STR)]).unwrap();
        assert_eq!(outcome.exit_code, Some(0xC000_0409));
        assert_eq!(p.errno(), 22);
        // (Whatever its other threads call meanwhile.)
        assert_eq!(p.outcome("_errno", &[]).unwrap().exit_code, Some(0xC000_0409));
        // _invoke_watson ends a program that has a handler, uncalled.
        let mut p = Program::new(wide, Runtime::Ucrt);
        p.value("_set_invalid_parameter_handler", &[HANDLER]);
        let outcome = p.outcome("_invoke_watson", &[Arg::Word(0); 5]).unwrap();
        assert_eq!((outcome.exit_code, p.m.runs), (Some(0xC000_0409), 0));
        // "inv ucrtbase.dll h _invalid_parameter_noinfo_noreturn(): the
        // handler runs", then "exit ...=c0000409".
        let outcome = p.outcome("_invalid_parameter_noinfo_noreturn", &[]).unwrap();
        assert_eq!((outcome.exit_code, p.m.runs), (Some(0xC000_0409), 1));
    }
}
