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
use crate::win32::{ApiContext, GuestMemory};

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

/// The kept line that starts with `key` and a colon, after it.
fn answer(key: &str) -> &'static str {
    let prefix = format!("{key}:");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no line {key}")).trim()
}

/// The values a line of runs ("from-to:value") gives for the characters
/// -1 to 255.
fn values(runs: &str) -> Vec<u64> {
    let mut values = vec![0; 257];
    for run in runs.split_whitespace() {
        let (range, value) = run.split_once(':').unwrap();
        let (from, to) = range.split_once('-').unwrap();
        for c in from.parse::<usize>().unwrap()..=to.parse().unwrap() {
            values[c + 1] = u64::from_str_radix(value, 16).unwrap();
        }
    }
    values
}

/// Windows' type table of locale `name`.
fn windows_table(name: &str) -> Vec<u64> {
    if matches!(name, "C" | ".1252") {
        return values(answer(&format!("[{name}] __pctype_func")));
    }
    let mut table = values(answer(&format!("[{name}] __pctype_func from 127")));
    table[..128].copy_from_slice(&windows_table(".1252")[..128]);
    table
}

/// The locales whose tables were kept.
const LOCALES: [&str; 14] =
    ["C", ".1250", ".1251", ".1252", ".1253", ".437", ".850", ".852", ".866", ".932", ".936", ".949", ".950", ".UTF8"];

impl Program {
    /// The 257 entries of the type table whose entry 0 is at `at`.
    fn table(&mut self, at: u64) -> Vec<u64> {
        let bytes = self.m.read_bytes_at(at - 2, 257 * 2).unwrap();
        bytes.chunks(2).map(|entry| u64::from(u16::from_le_bytes([entry[0], entry[1]]))).collect()
    }

    /// What `name(c)` answers for the characters -1 to 255.
    fn classes(&mut self, dll: &str, name: &str) -> Vec<u64> {
        (-1..256i32).map(|c| self.call(dll, name, &[u64::from(c as u32), 0])).collect()
    }
}

/// `__pctype_func()` in every locale, of both runtimes (MSVCRT knows no
/// UTF-8), and `_isctype` with it.
#[test]
fn the_type_table_is_the_chosen_locales() {
    for mut p in programs() {
        for dll in ["msvcrt.dll", UCRT] {
            for name in LOCALES.iter().filter(|name| dll == UCRT || **name != ".UTF8") {
                p.choose(dll, 0, name);
                let at = p.call(dll, "__pctype_func", &[]);
                let bits = p.m.ptr_size() * 8;
                assert_eq!(p.table(at), windows_table(name), "{bits}-bit {dll} {name}");
                let lead = windows_table(name).iter().map(|entry| entry & 0x8000).collect::<Vec<_>>();
                assert_eq!(p.classes(dll, "isleadbyte"), lead, "{bits}-bit {dll} {name}");
                let got: Vec<u64> = (-1..256i32).map(|c| p.call(dll, "_isctype", &[u64::from(c as u32), 0xFFFF])).collect();
                assert_eq!(got, windows_table(name), "{bits}-bit {dll} {name} _isctype");
            }
        }
    }
}

#[test]
fn the_narrow_functions_classify_in_the_chosen_locale() {
    for mut p in programs() {
        for dll in ["msvcrt.dll", UCRT] {
            // (And back: "C" is as it was.)
            for name in [".1252", "C"] {
                p.choose(dll, 0, name);
                for function in ["isalpha", "iscntrl", "isgraph", "isprint", "ispunct", "isspace", "isblank", "_isblank_l"] {
                    // (MSVCRT.DLL has no isblank.)
                    if dll == UCRT || !function.contains("isblank") {
                        let windows = values(answer(&format!("[{name}] {function}")));
                        assert_eq!(p.classes(dll, function), windows, "{}-bit {dll} {name} {function}", p.m.ptr_size() * 8);
                    }
                }
            }
        }
        // The others are the table's bits too.
        p.choose(UCRT, 0, ".932");
        for (function, mask) in [("isupper", 1), ("islower", 2), ("isdigit", 4), ("isxdigit", 0x80), ("isalnum", 0x107)] {
            let windows: Vec<u64> = windows_table(".932").iter().map(|entry| entry & mask).collect();
            assert_eq!(p.classes(UCRT, function), windows, "{function}");
        }
    }
}

/// A program keeps `__pctype_func()`'s pointer over a setlocale ("C's
/// table after setlocale(en-US): as it was, another pointer").
#[test]
fn a_type_table_stays_where_it_is_over_setlocale() {
    for mut p in programs() {
        let c = p.call(UCRT, "__pctype_func", &[]);
        p.choose(UCRT, 0, "en-US");
        let us = p.call(UCRT, "__pctype_func", &[]);
        assert_ne!(us, c);
        p.choose(UCRT, 0, "en-US");
        assert_eq!(p.call(UCRT, "__pctype_func", &[]), us, "setlocale(en-US) again: the same table");
        p.choose(UCRT, 4, "C");
        assert_eq!(p.call(UCRT, "__pctype_func", &[]), us, "setlocale(LC_NUMERIC, C): the same table");
        p.choose(UCRT, 0, "pl-PL");
        assert_eq!((p.table(c), p.table(us)), (windows_table("C"), windows_table(".1252")));
        p.choose(UCRT, 0, "C");
        assert_eq!(p.call(UCRT, "__pctype_func", &[]), c, "setlocale(C) again: the first table");
    }
}

#[test]
fn ntdlls_functions_know_no_setlocale() {
    for mut p in programs() {
        p.choose(UCRT, 0, ".1252");
        for function in ["isalpha", "ispunct", "isprint"] {
            assert_eq!(p.classes("ntdll.dll", function), values(answer(&format!("[C] {function}"))), "{function}");
        }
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
