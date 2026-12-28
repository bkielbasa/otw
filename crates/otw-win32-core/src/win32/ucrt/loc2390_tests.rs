//! What the C runtimes' locales hold and who shares them, against
//! Windows' answers to `loc2390.c` (testdata/loc2390-windows.txt, #2390,
//! #2593), as a 32-bit and as a 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/loc2390-windows.txt");
const UCRT: &str = "ucrtbase.dll";
const TEXT: u64 = 0x2000;

/// The process's memory, with the thread that calls.
struct Threads {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Threads {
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
        self.memory.1
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

/// A test program: its calls, by DLL.
struct Program {
    ctx: ApiContext,
    m: Threads,
}

/// One of each width.
fn programs() -> [Program; 2] {
    [x86(), x64()].map(|(ctx, memory)| Program { ctx, m: Threads { memory, thread: 1 } })
}

impl Program {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let wide = self.m.ptr_size() == 8;
        let outcome = self.ctx.call(&mut self.m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{dll} {name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// `setlocale(category, name)`: the name it gives back.
    fn choose(&mut self, dll: &str, category: u64, name: &str) -> String {
        self.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
        let given = self.call(dll, "setlocale", &[category, TEXT]);
        assert_ne!(given, 0, "{dll} setlocale({name})");
        self.text(given)
    }

    fn text(&mut self, at: u64) -> String {
        String::from_utf8_lossy(&super::cstr(&mut self.m, at)).into_owned()
    }

    /// The probe's `report` of the calling thread.
    fn report(&mut self) -> String {
        let mode = self.call(UCRT, "_configthreadlocale", &[0]);
        let now = self.call(UCRT, "setlocale", &[0, 0]);
        format!("mode {mode} setlocale \"{}\" mb_cur_max {}", self.text(now), self.call(UCRT, "___mb_cur_max_func", &[]))
    }
}

/// The lines of the probe's `threads` section.
fn thread_lines() -> impl Iterator<Item = &'static str> {
    WINDOWS.lines().skip_while(|line| !line.starts_with("[start] main:")).take_while(|line| !line.starts_with("msvcrt.dll"))
}

/// Every step the probe's five threads took, and what each thread then
/// goes by.
#[test]
fn each_thread_goes_by_the_locale_windows_gives_it() {
    const NAMES: [&str; 6] = ["main", "one", "two", "three", "four", "five"];
    for mut p in programs() {
        // (A handler, or a refused mode would end the program: the
        // refusals are `invalid2424_tests`'.)
        let mut steps = 0;
        for line in thread_lines() {
            let Some((when, rest)) = line.strip_prefix('[').and_then(|line| line.split_once("] ")) else { continue };
            let (what, answer) = rest.split_once(": ").unwrap();
            let who = if what.contains('(') && !what.contains("started") { when } else { what };
            p.m.thread = 1 + NAMES.iter().position(|name| who.split(' ').next() == Some(name)).unwrap() as u32;
            let argument = what.split_once('(').map_or("", |(_, rest)| rest.trim_end_matches(')'));
            let got = if what.starts_with("_configthreadlocale") {
                let mode: i32 = argument.parse().unwrap();
                if !(-1..=2).contains(&mode) {
                    continue;
                }
                format!("{} errno 0", p.call(UCRT, "_configthreadlocale", &[u64::from(mode as u32)]))
            } else if what.starts_with("setlocale") {
                p.choose(UCRT, 0, argument)
            } else {
                p.report()
            };
            assert!(answer.starts_with(&got), "{}-bit {line}\n got {got}", p.m.ptr_size() * 8);
            steps += 1;
        }
        assert_eq!(steps, 40);
    }
}

#[test]
fn a_threads_own_locale_goes_with_it() {
    for mut p in programs() {
        p.m.thread = 7;
        assert_eq!(p.call(UCRT, "_configthreadlocale", &[1]), 2);
        p.choose(UCRT, 0, ".932");
        super::thread_exited(&p.ctx, 7);
        // Another thread with the same number.
        assert_eq!(p.report(), "mode 2 setlocale \"C\" mb_cur_max 1");
    }
}
