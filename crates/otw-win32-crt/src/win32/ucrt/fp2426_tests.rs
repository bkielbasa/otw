//! The floating-point control and status functions of an ARM64 program
//! (#2426) against Windows on ARM's answers to `fp2426.c`
//! (testdata/fp2426-windows-arm64.txt): every kept line replayed with a
//! thread's FPCR and FPSR. The arithmetic after them, run by a processor,
//! is `fp2426_cpu_tests`; callbacks and new threads are otw-kernel's
//! (`cpu_arm64::float_tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fp2385_tests::{after, arguments, hex, lines};
use super::fpenv_arm64::{control_register, control_word, flags, raised};
use crate::kernel::memory::FullRegisters;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{msvcrt64, ApiContext, GuestMemory, GuestMemoryAt};

pub(super) const ARM64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/fp2426-windows-arm64.txt");

/// Where the functions write what they give through pointers.
const OUT: u64 = 0x6000;

/// An ARM64 thread in a system call: its memory, and its registers as
/// the kernels give and take them.
pub(super) struct Thread {
    memory: Sparse,
    pub registers: FullRegisters,
    /// How often the registers were set.
    pub set: usize,
}

impl Thread {
    pub fn new(fpcr: u32, fpsr: u32) -> Thread {
        let registers = FullRegisters { fpcr, fpsr, arm64_sp: 0x9000, ..FullRegisters::default() };
        Thread { memory: Sparse::new(8), registers, set: 0 }
    }

    fn words(&self) -> (u32, u32) {
        (self.registers.fpcr, self.registers.fpsr)
    }

    fn out(&mut self, offset: u64) -> u32 {
        self.read_u32_at(OUT + offset).unwrap()
    }

    fn call(&mut self, ctx: &ApiContext, dll: &str, name: &str, args: &[u64]) -> u32 {
        // (The other argument registers hold anything.)
        let mut all = [0xDEAD_0000_DEAD_0000u64; 5];
        all[..args.len()].copy_from_slice(args);
        let outcome = if dll == "msvcrt.dll" { msvcrt64::call(ctx, self, name, &all) } else { super::call(ctx, self, name, &all) };
        outcome.unwrap_or_else(|| panic!("{dll} has no {name}")).value
    }
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn is_arm64(&self) -> bool {
        true
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.registers.clone())
    }
    fn set_full_registers(&mut self, registers: &FullRegisters) {
        self.registers = registers.clone();
        self.set += 1;
    }
}

fn context() -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        (shared.x64, shared.arm64) = (true, true);
    }
    ctx
}

/// The two words of `block=`.
fn block(answer: &str) -> (u32, u32) {
    let text = &answer[answer.find("block=").unwrap() + 6..];
    (hex(&text[..8]), hex(&text[9..17]))
}

#[test]
fn an_arm64_program_s_control_and_status_functions_answer_as_windows_does() {
    let mut replayed = 0;
    for (section, dll, what, answer) in lines(ARM64) {
        let line = format!("{section} {dll} {what}: {answer}");
        if matches!(section, "fpround" | "callback" | "fpstart") {
            continue;
        }
        let ctx = context();
        let first = answer.split(' ').next().unwrap();
        let name = what.split(['(', ' ']).next().unwrap();
        let given = (after(what, "fpcr=").unwrap_or(0), after(what, "fpsr=").unwrap_or(0));
        let mut thread = Thread::new(given.0, given.1);
        if section == "fpstatus" {
            let (before, then) = answer.split_once(" then ").unwrap();
            thread.registers.fpsr = after(before, "fpsr=").unwrap();
            assert_eq!(thread.call(&ctx, dll, "_statusfp", &[]), after(before, "_statusfp=").unwrap(), "{line}");
            assert_eq!(thread.call(&ctx, dll, "_clearfp", &[]), after(before, "_clearfp=").unwrap(), "{line}");
            assert_eq!(thread.words(), (given.0, after(then, "fpsr=").unwrap()), "{line}");
            replayed += 1;
            continue;
        }
        let args = if what.contains('(') { arguments(what) } else { Vec::new() };
        let number = |index: usize| u64::from(hex(args[index]));
        let result = match name {
            "_controlfp" | "_control87" => thread.call(&ctx, dll, name, &[number(0), number(1)]),
            "_controlfp_s" => {
                let now = if args[0] == "NULL" { 0 } else { OUT };
                thread.call(&ctx, dll, name, &[now, number(1), number(2)])
            }
            "_fpreset" | "fegetround" => thread.call(&ctx, dll, name, &[]),
            "fesetround" | "feclearexcept" | "fetestexcept" => thread.call(&ctx, dll, name, &[number(0)]),
            "fegetenv" | "feholdexcept" => thread.call(&ctx, dll, name, &[OUT]),
            "fesetenv" => {
                if what.contains("as fegetenv gave it") {
                    thread.call(&ctx, dll, "fegetenv", &[OUT]);
                } else {
                    thread.write_u32_at(OUT, hex(args[0])).unwrap();
                    thread.write_u32_at(OUT + 4, hex(args[1])).unwrap();
                }
                thread.call(&ctx, dll, name, &[OUT])
            }
            "fegetexceptflag" => thread.call(&ctx, dll, name, &[OUT, number(1)]),
            "fesetexceptflag" => {
                thread.write_u32_at(OUT, hex(args[0].trim_start_matches('&'))).unwrap();
                thread.call(&ctx, dll, name, &[OUT, number(1)])
            }
            _ => panic!("a line no test replays: {line}"),
        };
        match name {
            "_fpreset" => {}
            "_controlfp_s" => assert_eq!(result, first.parse::<u32>().unwrap(), "{line}"),
            _ => assert_eq!(result, hex(first), "{line}"),
        }
        let expected = (after(answer, "fpcr=").unwrap_or(given.0), after(answer, "fpsr=").unwrap_or(given.1));
        assert_eq!(thread.words(), expected, "{line}");
        assert_eq!(thread.registers.arm64_sp, 0x9000, "the other registers stay: {line}");
        assert_eq!(thread.set > 0, expected != given, "set only when they change: {line}");
        if let Some(now) = after(answer, "now=") {
            assert_eq!(thread.out(0), now, "{line}");
        }
        if let Some(flag) = after(answer, "flag=") {
            assert_eq!(thread.out(0), flag, "{line}");
        }
        if answer.contains("block=") {
            assert_eq!((thread.out(0), thread.out(4)), block(answer), "{line}");
        }
        if let Some(again) = after(answer, "(0,0)=") {
            assert_eq!(thread.call(&ctx, dll, name, &[0, 0]), again, "again, {line}");
        }
        replayed += 1;
    }
    // All but the rounding (10), the callbacks (3) and the threads (4).
    assert_eq!(replayed, lines(ARM64).len() - 17);
}

/// The control word and FPCR, the runtime's exceptions and FPSR's: each
/// bit's place, both ways.
#[test]
fn the_runtime_s_bits_are_the_processor_s_each_in_its_place() {
    for (word, fpcr) in [(0u32, 0u32), (0x100, 0x0080_0000), (0x200, 0x0040_0000), (0x300, 0x00C0_0000), (0x0100_0000, 0x0100_0000), (0x0100_0300, 0x01C0_0000)] {
        assert_eq!(control_register(word), fpcr, "{word:x}");
        assert_eq!(control_word(fpcr), word | 0x8_001F, "{fpcr:x}");
    }
    // The three ways to flush denormals are FPCR's one; the masks none.
    assert_eq!([0x0200_0000, 0x0300_0000, 0x8_001F].map(control_register), [0x0100_0000, 0x0100_0000, 0]);
    // What the word has no bit for is not in it.
    assert_eq!(control_word(0x0608_9F00), 0x8_001F);
    for (word, fpsr) in [(0x10u32, 0x01u32), (0x08, 0x02), (0x04, 0x04), (0x02, 0x08), (0x01, 0x10), (0x8_0000, 0x80)] {
        assert_eq!((flags(word), raised(fpsr)), (fpsr, word));
    }
    assert_eq!((flags(u32::MAX), raised(u32::MAX), raised(0xF800_0060)), (0x9F, 0x8_001F, 0));
}

/// Each thread's words are its own registers': OTW keeps none, so what
/// one thread sets another does not see.
#[test]
fn two_threads_calls_that_cross_each_have_their_own_registers() {
    let ctx = context();
    let (mut first, mut second) = (Thread::new(0, 0), Thread::new(0, 0x10));
    assert_eq!(first.call(&ctx, "ucrtbase.dll", "fesetround", &[0x300]), 0);
    assert_eq!(second.call(&ctx, "ucrtbase.dll", "fegetround", &[]), 0);
    assert_eq!(second.call(&ctx, "ucrtbase.dll", "_controlfp", &[0x100_0000, 0x300_0000]), 0x108_001F);
    assert_eq!(second.call(&ctx, "ucrtbase.dll", "_clearfp", &[]), 1);
    assert_eq!(first.call(&ctx, "ucrtbase.dll", "_controlfp", &[0, 0]), 0x8_031F);
    assert_eq!((first.words(), second.words()), ((0x00C0_0000, 0), (0x0100_0000, 0)));
}
