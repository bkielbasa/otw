//! MSVCRT's `_onexit` and `atexit` functions and what runs them (#2656):
//! each line Windows printed (`testdata/atexit2656-windows.txt`, the probe
//! `scripts/windows-oracle/atexit2656.c`) is played again through the calls
//! the probe makes, in a 32-bit and in a 64-bit process, and through
//! MSVCRT20's in a 32-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::ApiContext;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/atexit2656-windows.txt");

const TEXT: u32 = 0x12_0000;
const FILE: &str = "atexit2656.txt";
const THREAD: u32 = 0x2656_0000;

/// The program's functions.
const A: u32 = 0x40_1000;
const B: u32 = 0x40_2000;
const C: u32 = 0x40_3000;
const GIVES: u32 = 0x40_4000;
const EXITS: u32 = 0x40_5000;
const LEAVES: u32 = 0x40_6000;
const CEXITS: u32 = 0x40_7000;
const WRITES: u32 = 0x40_8000;

struct Program {
    memory: Sparse,
    ctx: ApiContext,
    wide: bool,
    /// The C run-time it imports.
    crt: &'static str,
    said: Vec<String>,
    ended: Option<u32>,
    file: u64,
}

impl GuestMemory for Program {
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
        self.memory.ptr_size()
    }
    fn call_guest_wide(&mut self, func: u32, _args: &[u64]) -> Option<u64> {
        assert_eq!(self.ended, None, "no code runs once the process has ended");
        self.code(func);
        self.ended.is_none().then_some(0)
    }
    fn call_guest_ex(&mut self, func: u32, _args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        self.call_guest_wide(func, &[]).map(|value| value as u32)
    }
    fn current_thread(&self) -> u32 {
        THREAD
    }
    fn current_tib(&self) -> u32 {
        0
    }
    fn stopping(&self) -> bool {
        self.ended.is_some()
    }
}

impl Program {
    fn new(wide: bool, crt: &'static str) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.main_thread = THREAD;
        }
        Program { memory: Sparse::new(if wide { 8 } else { 4 }), ctx, wide, crt, said: Vec::new(), ended: None, file: 0 }
    }

    fn say(&mut self, line: impl Into<String>) {
        self.said.push(line.into());
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        assert_eq!(self.ended, None, "{name}: no code runs once the process has ended");
        let (ctx, wide) = (self.ctx.clone(), self.wide);
        let outcome = SystemCalls::call(&ctx, self, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0)
            .unwrap_or_else(|| panic!("{dll} {name}"));
        // (cdecl: the caller removes the arguments.)
        assert!(wide || dll == "KERNEL32.dll" || outcome.arg_count == 0,"{dll} {name} leaves the stack to its caller");
        if let Some(code) = outcome.exit_code {
            self.ended.get_or_insert(code);
        }
        outcome.wide.unwrap_or(outcome.value.into())
    }

    fn crt(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call(self.crt, name, args)
    }

    fn onexit(&mut self, function: u32) -> u64 {
        self.crt("_onexit", &[function.into()])
    }

    fn atexit(&mut self, function: u32) -> i32 {
        self.crt("atexit", &[function.into()]) as u32 as i32
    }

    fn exit_process(&mut self, code: u64) {
        self.call("KERNEL32.dll", "ExitProcess", &[code]);
    }

    fn text(&mut self, at: u32, text: &str) -> u64 {
        self.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        at.into()
    }

    fn contents(&self) -> String {
        ::std::fs::read_to_string(crate::win32::crt::drive_root().join(FILE)).unwrap_or_default()
    }

    fn open_file(&mut self) {
        let (name, mode) = (self.text(TEXT, &format!("C:\\{FILE}")), self.text(TEXT + 0x100, "w"));
        self.file = self.crt("fopen", &[name, mode]);
        assert_ne!(self.file, 0);
        self.puts("early ");
    }

    fn puts(&mut self, text: &str) {
        let text = self.text(TEXT + 0x200, text);
        self.crt("fputs", &[text, self.file]);
    }

    fn code(&mut self, func: u32) {
        match func {
            A => self.say("a"),
            B => self.say("b"),
            C => self.say("c"),
            GIVES => {
                self.say("gives");
                self.onexit(A);
                self.onexit(B);
                self.say("given");
            }
            EXITS => {
                self.say("exits");
                self.crt("exit", &[9]);
                assert!(self.ended.is_some(), "exit does not return");
            }
            LEAVES => {
                self.say("leaves");
                self.crt("_exit", &[9]);
                assert!(self.ended.is_some(), "_exit does not return");
            }
            CEXITS => {
                self.say("cexits");
                self.crt("_cexit", &[]);
                self.say("cexit returned");
            }
            WRITES => {
                self.say("writes");
                self.puts("late");
            }
            _ => panic!("{func:x}"),
        }
    }

    fn plays(&mut self, case: &str) {
        match case {
            "order" => {
                let back = self.onexit(A) == u64::from(A);
                self.say(format!("_onexit gives it back {}", u32::from(back)));
                let answer = self.atexit(B);
                self.say(format!("atexit {answer}"));
                self.onexit(C);
                self.onexit(A);
                self.crt("exit", &[7]);
            }
            "during" => {
                self.onexit(C);
                self.onexit(GIVES);
                self.crt("exit", &[7]);
            }
            "exit-inside" | "_exit-inside" | "cexit-inside" => {
                let inside = match case {
                    "exit-inside" => EXITS,
                    "_exit-inside" => LEAVES,
                    _ => CEXITS,
                };
                self.onexit(A);
                self.onexit(inside);
                self.onexit(C);
                self.crt("exit", &[7]);
            }
            "_exit" => {
                self.onexit(A);
                self.crt("_exit", &[7]);
            }
            "_c_exit" => {
                self.onexit(A);
                self.crt("_c_exit", &[]);
                self.say("returned");
                self.exit_process(5);
            }
            "_cexit" => {
                self.onexit(A);
                self.onexit(B);
                for _ in 0..2 {
                    self.crt("_cexit", &[]);
                    self.say("returned");
                }
                self.onexit(C);
                self.crt("exit", &[7]);
            }
            "_cexit-again" => {
                self.crt("_cexit", &[]);
                let back = self.onexit(A) == u64::from(A);
                self.say(format!("_onexit after it {}", u32::from(back)));
                self.crt("_cexit", &[]);
                self.say("returned");
                self.exit_process(5);
            }
            "null" => {
                let given = self.onexit(0) != 0;
                self.say(format!("_onexit {}", u32::from(given)));
                let answer = self.atexit(0);
                self.say(format!("atexit {answer}"));
                self.onexit(A);
                self.onexit(0);
                self.onexit(B);
                self.crt("exit", &[7]);
            }
            "return" => {
                self.onexit(A);
                self.exit_process(5);
            }
            "both" => {
                self.call("ucrtbase.dll", "_crt_atexit", &[B.into()]);
                self.onexit(A);
                self.crt("exit", &[7]);
            }
            "stream-exit" => {
                self.open_file();
                self.onexit(WRITES);
                self.crt("exit", &[7]);
            }
            "stream-_exit" => {
                self.open_file();
                self.crt("_exit", &[7]);
            }
            "stream-_cexit" => {
                self.open_file();
                let has = self.contents();
                self.say(format!("before the file has '{has}'"));
                self.onexit(WRITES);
                self.crt("_cexit", &[]);
                let has = self.contents();
                self.say(format!("after the file has '{has}'"));
                self.exit_process(5);
            }
            "_cexit-then-return" => {
                self.crt("_cexit", &[]);
                self.onexit(A);
                self.exit_process(5);
            }
            "return-inside" => {
                self.onexit(A);
                self.onexit(EXITS);
                self.onexit(GIVES);
                self.exit_process(5);
            }
            "stream-return" => {
                self.open_file();
                self.onexit(WRITES);
                self.exit_process(5);
            }
            _ => panic!("{case}"),
        }
    }
}

fn replay(wide: bool, crt: &'static str, streams: bool) {
    let mut cases = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (case, expected) = line.split_once(": ").unwrap();
        if !streams && case.starts_with("stream-") {
            continue;
        }
        let _drive = crate::win32::crt::TestDir::drive(&format!("atexit2656-{case}-{crt}-{wide}"));
        let mut program = Program::new(wide, crt);
        program.plays(case);
        if let Some(code) = program.ended {
            program.say(format!("exit code {code:x}"));
            crate::win32::dll_notices::process_ended(&program.ctx);
        }
        if case.starts_with("stream-") {
            let has = program.contents();
            program.say(format!("then '{has}'"));
        }
        assert_eq!(program.said.join(" | "), expected, "{case}, {crt}, 64-bit {wide}");
        cases += 1;
    }
    assert_eq!(cases, if streams { 18 } else { 14 });
}

#[test]
fn a_32_bit_programs_exit_functions_run_as_on_windows() {
    replay(false, "msvcrt.dll", true);
}

#[test]
fn a_64_bit_programs_exit_functions_run_as_on_windows() {
    replay(true, "msvcrt.dll", true);
}

#[test]
fn msvcrt20s_exit_functions_run_as_msvcrts() {
    replay(false, "msvcrt20.dll", false);
}
