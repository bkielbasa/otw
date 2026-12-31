//! The floating-point control and status functions (#2385) against
//! Windows' answers to `fp2385.c` (testdata/fp2385-windows-x64.txt and
//! -x86): every kept line replayed, in a 64-bit and a 32-bit program,
//! with the words the import's machine code hands the function. The
//! machine code itself, run by a processor, is `fp2385_cpu_tests`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fpenv::{self, Words};
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, msvcrt64, ApiContext, GuestMemory, GuestMemoryAt};

pub(super) const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/fp2385-windows-x64.txt");
pub(super) const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/fp2385-windows-x86.txt");

/// Where the words are, as the machine code stores them, and where the
/// functions write what they give through pointers.
const BLOCK: u64 = 0x5000;
const OUT: u64 = 0x6000;

/// A thread's words and the program that calls with them.
struct Fp {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

pub(super) fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("{text} is no number"))
}

/// The number after `key` in `text`, if it is there.
pub(super) fn after(text: &str, key: &str) -> Option<u32> {
    let rest = &text[text.find(key)? + key.len()..];
    Some(hex(rest.split([' ', ',', ')']).next().unwrap()))
}

impl Fp {
    fn new(wide: bool) -> Fp {
        let (ctx, m) = if wide { x64() } else { x86() };
        let mut fp = Fp { ctx, m, wide };
        fp.set(0x027F, 0, 0x1F80);
        fp
    }

    fn set(&mut self, control: u32, status: u32, mxcsr: u32) {
        self.m.write_bytes_at(BLOCK, &[0; 0x20]).unwrap();
        self.m.write_u32_at(BLOCK, control).unwrap();
        self.m.write_u32_at(BLOCK + 4, status).unwrap();
        self.m.write_u32_at(BLOCK + 8, 0xFFFF).unwrap();
        self.m.write_u32_at(BLOCK + fpenv::BLOCK_MXCSR, mxcsr).unwrap();
        self.m.write_u32_at(BLOCK + fpenv::BLOCK_MARK, fpenv::MARK).unwrap();
    }

    fn words(&mut self) -> (u32, u32, u32) {
        let mut word = |offset: u64| self.m.read_u32_at(BLOCK + offset).unwrap();
        (word(0) & 0xFFFF, word(4) & 0xFFFF, word(fpenv::BLOCK_MXCSR))
    }

    /// `dll`'s function called as its import's machine code calls it.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let mut all = [0u64; 5];
        all[..args.len()].copy_from_slice(args);
        all[4] = BLOCK;
        let narrow: Vec<u32> = all.iter().map(|&a| a as u32).collect();
        let outcome = match (dll, self.wide) {
            ("ucrtbase.dll", true) => super::call(&self.ctx, &mut self.m, name, &all),
            ("ucrtbase.dll", false) => super::x86::call(&self.ctx, &mut self.m, name, &narrow),
            (_, true) => msvcrt64::call(&self.ctx, &mut self.m, name, &all),
            (_, false) => msvcrt::call(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), &narrow),
        };
        outcome.unwrap_or_else(|| panic!("{dll} has no {name}")).value
    }

    fn out(&mut self, offset: u64) -> u32 {
        self.m.read_u32_at(OUT + offset).unwrap()
    }

    /// The words and `_statusfp` after a call, as `answer` has them.
    fn check(&mut self, dll: &str, line: &str, answer: &str) {
        let (control, status, mxcsr) = self.words();
        for (key, now) in [("x87=", control), ("status=", status & 0xFF), ("mxcsr=", mxcsr)] {
            if let Some(expected) = after(answer, key) {
                assert_eq!(now, expected, "{key} of {line}");
            }
        }
        if let Some(expected) = after(answer, "_statusfp=") {
            assert_eq!(self.call(dll, "_statusfp", &[]), expected, "_statusfp of {line}");
        }
    }
}

/// The eight bytes at [`OUT`] as the probe prints a block.
fn block_text(fp: &mut Fp) -> String {
    let (control, status) = (fp.out(0), fp.out(4));
    control.to_le_bytes().iter().chain(status.to_le_bytes().iter()).map(|byte| format!("{byte:02x}")).collect()
}

/// A kept file's lines: (section, DLL, what was done, Windows' answer).
pub(super) fn lines(text: &'static str) -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let (section, rest) = line.split_once(' ').unwrap();
            let (dll, rest) = rest.split_once(' ').unwrap();
            let (what, answer) = rest.rsplit_once(": ").unwrap();
            (section, dll, what, answer)
        })
        .collect()
}

/// The arguments between the parentheses of `what`.
pub(super) fn arguments(what: &str) -> Vec<&str> {
    let inner = &what[what.find('(').unwrap() + 1..what.find(')').unwrap()];
    inner.trim_matches(['{', '}']).split(',').collect()
}

/// Replays every line of `text`; how many it replayed.
fn replay(text: &'static str, wide: bool) -> usize {
    let all = lines(text);
    let mut replayed = 0;
    for (index, &(section, dll, what, answer)) in all.iter().enumerate() {
        let line = format!("{section} {dll} {what}: {answer}");
        let first = || answer.split(' ').next().unwrap();
        let name = what.split(['(', ' ', '\'']).next().unwrap();
        let mut fp = Fp::new(wide);
        // The state the line names, and what was raised before the call.
        let raised = if what.contains("an inexact result") {
            0x24
        } else if what.contains("a division by zero in both") {
            0x04
        } else {
            0
        };
        let (in_x87, in_sse) = (!what.ends_with("in sse"), !what.ends_with("in x87"));
        let given = (after(what, "x87=").unwrap_or(0x027F), after(what, "mxcsr=").unwrap_or(0x1F80));
        let start = |fp: &mut Fp, (control, mxcsr): (u32, u32)| {
            fp.set(control, if in_x87 { raised } else { 0 }, mxcsr | if in_sse { raised } else { 0 });
        };
        match (section, name) {
            // The machine code's part (`fp2385_cpu_tests`).
            ("fpround", _) => continue,
            // A thread starts with these words, whoever made it; a call
            // that brings no words answers from them.
            ("fpstart", "the" | "a") => {
                if what == "the first thread after them" {
                    continue;
                }
                let start = Words::default();
                assert_eq!((u32::from(start.control), start.mxcsr), (after(answer, "x87=").unwrap(), after(answer, "mxcsr=").unwrap()), "{line}");
                if let Some(word) = after(answer, "_controlfp(0,0)=") {
                    let (ctx, mut m) = if wide { x64() } else { x86() };
                    let got = if wide { super::call(&ctx, &mut m, "_controlfp", &[0, 0]) } else { super::x86::call(&ctx, &mut m, "_controlfp", &[0, 0]) };
                    assert_eq!(got.unwrap().value, word, "{line}");
                }
            }
            ("fpstatus", _) => {
                let (before, then) = answer.split_once(" then ").unwrap();
                fp.set(0x027F, after(before, "status=").unwrap(), 0x1F80 | after(before, "flags=").unwrap());
                assert_eq!(fp.call(dll, "_statusfp", &[]), after(before, "_statusfp=").unwrap(), "{line}");
                if let Some((_, two)) = then.split_once("_statusfp2 ") {
                    fp.call(dll, "_statusfp2", &[OUT, OUT + 4]);
                    assert_eq!((fp.out(0), fp.out(4)), (after(two, "x87=").unwrap(), after(two, "sse=").unwrap()), "_statusfp2 of {line}");
                }
                assert_eq!(fp.call(dll, "_clearfp", &[]), after(before, "_clearfp=").unwrap(), "_clearfp of {line}");
                let (_, status, mxcsr) = fp.words();
                assert_eq!((status & 0xFF, mxcsr & 0x3F), (after(then, "status=").unwrap(), after(then, "flags=").unwrap()), "{line}");
                assert_eq!(fp.call(dll, "_statusfp", &[]), after(then, "_statusfp=").unwrap(), "{line}");
            }
            (_, "_controlfp" | "_control87") => {
                let args = arguments(what);
                start(&mut fp, given);
                assert_eq!(fp.call(dll, name, &[hex(args[0]).into(), hex(args[1]).into()]), hex(first()), "{line}");
                if let Some(again) = after(answer, "(0,0)=") {
                    assert_eq!(fp.call(dll, name, &[0, 0]), again, "again, {line}");
                }
                fp.check(dll, &line, answer);
            }
            (_, "_controlfp_s") => {
                let args = arguments(what);
                let now = if args[0] == "NULL" { 0 } else { OUT };
                assert_eq!(fp.call(dll, name, &[now, hex(args[1]).into(), hex(args[2]).into()]), first().parse::<u32>().unwrap(), "{line}");
                if let Some(word) = after(answer, "now=") {
                    assert_eq!(fp.out(0), word, "{line}");
                }
                fp.check(dll, &line, answer);
            }
            (_, "__control87_2") => {
                let args = arguments(what);
                let (x87, sse) = (if args[2] == "NULL" { 0 } else { OUT }, if args[3] == "NULL" { 0 } else { OUT + 4 });
                assert_eq!(fp.call(dll, name, &[hex(args[0]).into(), hex(args[1]).into(), x87, sse]), hex(first()), "{line}");
                for (key, offset) in [("x87 word=", 0), ("sse word=", 4)] {
                    if let Some(word) = after(answer, key) {
                        assert_eq!(fp.out(offset), word, "{key} of {line}");
                    }
                }
                fp.check(dll, &line, answer);
            }
            (_, "_fpreset") => {
                start(&mut fp, given);
                fp.call(dll, name, &[]);
                fp.check(dll, &line, answer);
            }
            (_, "_statusfp" | "fegetround") => {
                start(&mut fp, given);
                assert_eq!(fp.call(dll, name, &[]), hex(first()), "{line}");
            }
            (_, "fesetround" | "feclearexcept" | "fetestexcept") => {
                start(&mut fp, given);
                assert_eq!(fp.call(dll, name, &[hex(arguments(what)[0]).into()]), hex(first()), "{line}");
                fp.check(dll, &line, answer);
            }
            (_, "fegetenv") => {
                start(&mut fp, given);
                assert_eq!(fp.call(dll, name, &[OUT]), hex(first()), "{line}");
                assert_eq!(block_text(&mut fp), answer.split(' ').nth(1).unwrap()[..16], "{line}");
            }
            (_, "fesetenv") => {
                if what.contains("that block of") {
                    // The block of the state named, set from a thread's
                    // first words with exceptions raised.
                    fp.set(given.0, 0, given.1);
                    fp.call(dll, "fegetenv", &[OUT]);
                    start(&mut fp, (0x027F, 0x1F80));
                } else if what.contains("the first state's block") {
                    fp.call(dll, "fegetenv", &[OUT]);
                    let bit = what.split(' ').nth_back(1).unwrap().parse::<u32>().unwrap();
                    let offset = if what.contains("status bit") { 4 } else { 0 };
                    let word = fp.out(offset) ^ 1 << bit;
                    fp.m.write_u32_at(OUT + offset, word).unwrap();
                } else {
                    let args = arguments(what);
                    start(&mut fp, given);
                    fp.m.write_u32_at(OUT, hex(args[0])).unwrap();
                    fp.m.write_u32_at(OUT + 4, hex(args[1])).unwrap();
                }
                assert_eq!(fp.call(dll, name, &[OUT]), hex(first()), "{line}");
                fp.check(dll, &line, answer);
            }
            // (The block it stored is the line before the first, the
            // line after the others.)
            (_, "feholdexcept") if what.ends_with("block") => continue,
            (_, "its") => continue,
            (_, "feholdexcept") => {
                start(&mut fp, given);
                assert_eq!(fp.call(dll, name, &[OUT]), hex(first()), "{line}");
                fp.check(dll, &line, answer);
                let before = all.get(index.wrapping_sub(1)).filter(|l| l.2 == "feholdexcept's block");
                let stored = before.or_else(|| all.get(index + 1).filter(|l| l.2 == "its block"));
                let stored = stored.unwrap_or_else(|| panic!("no block of {line}"));
                assert_eq!(block_text(&mut fp), stored.3[..16], "the block of {line}");
                replayed += 1;
            }
            (_, "fegetexceptflag") => {
                start(&mut fp, given);
                assert_eq!(fp.call(dll, name, &[OUT, hex(arguments(what)[1]).into()]), hex(first()), "{line}");
                assert_eq!(fp.out(0), after(answer, "flag=").unwrap(), "{line}");
            }
            (_, "fesetexceptflag") => {
                let args = arguments(what);
                start(&mut fp, given);
                fp.m.write_u32_at(OUT, hex(args[0].trim_start_matches('&').split(' ').next().unwrap())).unwrap();
                assert_eq!(fp.call(dll, name, &[OUT, hex(args[1]).into()]), hex(first()), "{line}");
                fp.check(dll, &line, answer);
            }
            _ => panic!("a line no test replays: {line}"),
        }
        replayed += 1;
    }
    replayed
}

#[test]
fn a_64_bit_program_s_control_and_status_functions_answer_as_windows_does() {
    // Every line but the rounding ones (7) and the first thread's own.
    assert_eq!(replay(X64, true), lines(X64).len() - 7 - 1);
}

#[test]
fn a_32_bit_program_s_control_and_status_functions_answer_as_windows_does() {
    assert_eq!(replay(X86, false), lines(X86).len() - 8 - 1);
}

/// A call that does not come through the import's machine code keeps the
/// words here: each thread its own, gone with it.
#[test]
fn a_call_without_the_processor_s_words_keeps_them_per_thread() {
    for wide in [true, false] {
        let (ctx, mut m) = if wide { x64() } else { x86() };
        let start = if wide { 0x8001F } else { 0x9001F };
        fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u32 {
            super::call(ctx, m, name, args).unwrap().value
        }
        assert_eq!(call(&ctx, &mut m, "_controlfp", &[0x300, 0x300]), start | 0x300);
        assert_eq!(call(&ctx, &mut m, "_controlfp", &[0, 0]), start | 0x300);
        assert_eq!(call(&ctx, &mut m, "fegetround", &[]), 0x300);
        // A block that is not the machine code's is not taken for one.
        assert_eq!(call(&ctx, &mut m, "_controlfp", &[0, 0, 0, 0, 0x7000]), start | 0x300);
        super::thread_exited(&ctx, m.current_thread());
        assert_eq!(call(&ctx, &mut m, "_controlfp", &[0, 0]), start, "a thread of the same id starts anew");
    }
}

/// Each of them is bound to the machine code that brings the words, in
/// both runtimes and both widths, and takes the block as fifth argument.
#[test]
fn every_function_is_bound_to_the_machine_code_that_brings_the_words() {
    let names = [
        "_controlfp", "_control87", "_controlfp_s", "__control87_2", "_statusfp", "_statusfp2", "_clearfp", "_fpreset", "fegetround",
        "fesetround", "fegetenv", "fesetenv", "feholdexcept", "feclearexcept", "fetestexcept", "fegetexceptflag", "fesetexceptflag",
    ];
    for name in names {
        assert!(fpenv::is(name), "{name}");
        assert_eq!(super::arg_count(name), Some(5), "{name}");
        assert_eq!(super::x86::arg_count(name), Some(5), "{name}");
        assert_eq!(super::native_x64(name), Some(fpenv::STUB_X64.as_slice()), "{name}");
        assert!(super::native_x64_slow(name), "{name}");
        assert_eq!(super::x86::native(name).map(|native| (native.code, native.slow)), Some((fpenv::STUB_X86.as_slice(), true)), "{name}");
    }
    for name in ["_controlfp", "_control87", "_controlfp_s", "_statusfp", "_clearfp", "_fpreset"] {
        assert_eq!(msvcrt::arg_count(name), Some(5), "{name}");
        assert_eq!(msvcrt64::arg_count(name), Some(5), "{name}");
        assert_eq!(msvcrt64::native_x64(name), Some(fpenv::STUB_X64.as_slice()), "{name}");
        assert_eq!(msvcrt::x87_native("msvcrt.dll", name).map(|native| native.code), Some(fpenv::STUB_X86.as_slice()), "{name}");
    }
    // The 64-bit code's frame is described, for a walk through it.
    assert_eq!(super::native_x64_unwind(&fpenv::STUB_X64), Some(fpenv::STUB_X64_TABLE));
    let table = fpenv::STUB_X64_TABLE as usize;
    let dword = |at: usize| u32::from_le_bytes(fpenv::STUB_X64[at..at + 4].try_into().unwrap());
    assert_eq!((dword(table), dword(table + 4), dword(table + 8)), (0, 0x32, 0x34));
    assert_eq!(fpenv::STUB_X64[0x31], 0xC3, "the function ends before its unwind data");
    // What Windows' runtimes do not export is not offered.
    for name in ["feraiseexcept", "feupdateenv", "_Fenv1"] {
        assert_eq!(super::arg_count(name), None, "{name}");
    }
}
