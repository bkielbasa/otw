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

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/loc2390-windows.txt");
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
        let now = self.text(now);
        let (longest, page) = (self.call(UCRT, "___mb_cur_max_func", &[]), self.call(UCRT, "___lc_codepage_func", &[]));
        let types = self.call(UCRT, "__pctype_func", &[]);
        let types = self.table(types);
        // (The probe's own words, but that the object agrees.)
        let object = self.call(UCRT, "_get_current_locale", &[]);
        let wanted = format!("locinfo set mbcinfo set mb_cur_max {longest} codepage {page} pctype __pctype_func's");
        assert_eq!(self.object(object), wanted);
        self.call(UCRT, "_free_locale", &[object]);
        format!(
            "mode {mode} setlocale \"{now}\" mb_cur_max {longest} codepage {page} 'A' {:x} 0xC0 {:x} isalpha(0xC0) {:x}",
            types[1 + 0x41],
            types[1 + 0xC0],
            self.call(UCRT, "isalpha", &[0xC0])
        )
    }

    /// The type table, the longest character and the code page of a
    /// UCRT's locale, read as corecrt.h's inline functions do.
    fn public(&mut self, locale: u64) -> (u64, u32, u32) {
        let build = if self.m.ptr_size() == 8 { "x64 [header] " } else { "x86 [header] " };
        let header = WINDOWS.lines().find_map(|line| line.strip_prefix(build)).unwrap();
        let offset = |field: &str| -> u64 {
            let rest = header.split(&format!("{field} at ")).nth(1).unwrap();
            rest.split([',', ';']).next().unwrap().parse().unwrap()
        };
        let info = self.pointer(locale + offset("locinfo"));
        let types = self.pointer(info + offset("_locale_pctype"));
        let longest = self.m.read_u32((info + offset("_locale_mb_cur_max")) as u32).unwrap();
        (types, longest, self.m.read_u32((info + offset("_locale_lc_codepage")) as u32).unwrap())
    }

    /// What the probe prints of a UCRT's locale.
    fn object(&mut self, locale: u64) -> String {
        let set = |at: u64| if at == 0 { "NULL" } else { "set" };
        let size = u64::from(self.m.ptr_size());
        let (info, multibyte) = (self.pointer(locale), self.pointer(locale + size));
        assert_ne!(info, 0);
        let (types, longest, page) = self.public(locale);
        let whose = if types == self.call(UCRT, "__pctype_func", &[]) { "__pctype_func's" } else { "another" };
        format!("locinfo {} mbcinfo {} mb_cur_max {longest} codepage {page} pctype {whose}", set(info), set(multibyte))
    }

    fn pointer(&mut self, at: u64) -> u64 {
        self.m.read_ptr(at as u32).unwrap()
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
            assert_eq!(got, answer, "{}-bit {line}", p.m.ptr_size() * 8);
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
        assert_eq!(p.report(), answer("[start] main"));
    }
}

const MSVCRT: &str = "msvcrt.dll";

impl Program {
    /// `_create_locale(category, name)`.
    fn create(&mut self, dll: &str, category: u64, name: &str) -> u64 {
        self.m.write_bytes(TEXT as u32, &[name.as_bytes(), &[0]].concat()).unwrap();
        self.call(dll, "_create_locale", &[category, TEXT])
    }

    /// The code page functions as the probe prints them.
    fn pages(&mut self) -> String {
        format!(
            "___mb_cur_max_func {} ___lc_codepage_func {} ___lc_collate_cp_func {}",
            self.call(UCRT, "___mb_cur_max_func", &[]),
            self.call(UCRT, "___lc_codepage_func", &[]),
            self.call(UCRT, "___lc_collate_cp_func", &[])
        )
    }
}

#[test]
fn a_ucrt_locale_has_what_the_public_headers_read() {
    for mut p in programs() {
        for (name, table) in [("C", "C"), ("en-US", ".1252"), ("pl-PL", ".1250"), ("ja-JP", ".932"), (".UTF8", ".UTF8")] {
            p.choose(UCRT, 0, "C");
            let made = p.create(UCRT, 0, name);
            assert_eq!(p.object(made), answer(&format!("[{name}] _create_locale")));
            let types = p.public(made).0;
            assert_eq!(p.table(types), windows_table(table), "{name}");
            let again = p.create(UCRT, 0, name);
            assert_ne!(p.pointer(again), p.pointer(made), "another locinfo");
            assert_eq!(p.public(again).0 == types, name == "C", "the same pctype for C alone");
            p.call(UCRT, "_free_locale", &[again]);
            assert_eq!(p.table(types), windows_table(table), "{name}: another one freed");

            let given = p.choose(UCRT, 0, name);
            assert_eq!(format!("\"{given}\" {}", p.pages()), answer(&format!("[{name}] setlocale")));
            let (current, same) = (p.call(UCRT, "_get_current_locale", &[]), p.call(UCRT, "_get_current_locale", &[]));
            assert_eq!(p.object(current), answer(&format!("[{name}] _get_current_locale")));
            assert_ne!(current, same);
            assert_eq!(p.pointer(current), p.pointer(same));
        }
        p.choose(UCRT, 0, "C");
        for category in [1, 2] {
            let made = p.create(UCRT, category, "pl-PL");
            assert_eq!(p.object(made), answer(&format!("[pl-PL] _create_locale category {category}")));
        }
        for (category, line) in [(2, "[LC_CTYPE pl-PL] "), (1, "[LC_COLLATE pl-PL] ")] {
            p.choose(UCRT, 0, "C");
            p.choose(UCRT, category, "pl-PL");
            let windows = WINDOWS.lines().find_map(|l| l.strip_prefix(line)).unwrap();
            assert_eq!(p.pages(), windows);
        }
    }
}

/// The probe's `held` section: an object keeps its locale.
#[test]
fn a_held_locale_keeps_its_values() {
    for mut p in programs() {
        let c = p.call(UCRT, "_get_current_locale", &[]);
        p.choose(UCRT, 0, "en-US");
        assert_eq!(p.object(c), answer("[en-US] the object of C"));
        let us = p.call(UCRT, "_get_current_locale", &[]);
        assert_eq!(p.object(us), answer("[en-US] the object of en-US"));
        p.choose(UCRT, 0, "pl-PL");
        assert_eq!(p.object(us), answer("[pl-PL] the object of en-US"));
        p.call(UCRT, "_free_locale", &[us]);
        let pl = p.call(UCRT, "_get_current_locale", &[]);
        p.choose(UCRT, 4, "C");
        assert_eq!(p.object(pl), answer("[pl-PL, numeric C] the object of pl-PL"));
        let made = p.create(UCRT, 0, "ja-JP");
        p.choose(UCRT, 0, "C");
        let types = p.public(pl).0;
        assert_eq!(p.table(types), windows_table(".1250"));
        assert_eq!(p.object(pl), answer("[C] the object of pl-PL"));
        assert_eq!(p.object(made), answer("[C] the object of ja-JP"));
        p.call(UCRT, "_free_locale", &[c]);
        let other = p.call(UCRT, "_get_current_locale", &[]);
        assert_eq!(p.object(other), answer("[C] another object of C after _free_locale"));
        p.call(UCRT, "_free_locale", &[0]);
    }
}

/// A freed locale's blocks go back to the heap, and it is no locale any
/// more: nothing is read or counted through what the program wrote there.
#[test]
fn a_freed_locale_is_not_looked_at_again() {
    for mut p in programs() {
        for dll in [UCRT, MSVCRT] {
            let name = if dll == UCRT { "ja-JP" } else { "Japanese_Japan.932" };
            let used = |p: &Program| p.ctx.shared.borrow().heap.blocks().len();
            // (What is made once for the process.)
            let first = p.create(dll, 0, name);
            p.call(dll, "_free_locale", &[first]);
            let before = used(&p);
            let made = p.create(dll, 0, name);
            assert_ne!(made, 0);
            // The program wrote over the object's pointers.
            const DECOY: u32 = 0x3000;
            p.m.write_u32(DECOY, 9).unwrap();
            p.m.write_ptr(made as u32, DECOY.into()).unwrap();
            p.call(dll, "_free_locale", &[made]);
            assert_eq!(used(&p), before, "{dll}: every block of it is free");
            p.call(dll, "_free_locale", &[made]);
            assert_eq!(p.m.read_u32(DECOY), Some(9), "{dll}");
            assert_eq!(p.call(UCRT, "_isleadbyte_l", &[0x81, made]), 0, "{dll}: the current locale's");
        }
    }
}

/// MSVCRT's current locale after setlocale of a named one: one `locinfo`
/// that every object counts in, its table `__pctype_func()`'s.
#[test]
fn msvcrts_current_locale_is_shared_in_a_named_locale_too() {
    for mut p in programs() {
        let size = u64::from(p.m.ptr_size());
        for (name, line) in [("C", "C"), ("English_United States.1252", "en-US"), ("Polish_Poland.1250", "pl-PL")] {
            p.choose(MSVCRT, 0, name);
            let key = |what: &str| answer(&format!("msvcrt.dll [{line}] {what}"));
            let locale = p.call(MSVCRT, "_get_current_locale", &[]);
            let info = p.pointer(locale) as u32;
            let read = |p: &mut Program, at: u32| p.m.read_u32(at).unwrap();
            let rest = info + 72 + 24 * size as u32;
            let whole = format!(
                "refcount {} codepage {} collate {} clike {} mb_cur_max {}",
                read(&mut p, info),
                read(&mut p, info + 4),
                read(&mut p, info + 8),
                read(&mut p, rest),
                read(&mut p, rest + 4)
            );
            assert_eq!(whole, key("current"));
            let types = p.pointer(u64::from(rest) + 8 + 6 * size);
            assert_eq!(types, p.call(MSVCRT, "__pctype_func", &[]));
            // Category 5's name.
            let text = p.pointer(u64::from(info) + 72 + 5 * 4 * size);
            assert!(key("current category 5").contains(&format!("\"{}\"", p.text(text))));
            let again = p.call(MSVCRT, "_get_current_locale", &[]);
            assert_eq!(p.pointer(again) as u32, info);
            assert_eq!(format!("the same locinfo, refcount {}", read(&mut p, info)), key("current again"));
            p.call(MSVCRT, "_free_locale", &[again]);
            assert_eq!(format!("refcount {}", read(&mut p, info)), key("after _free_locale"));
            // Held over another setlocale.
            p.choose(MSVCRT, 0, "C");
            assert_eq!(read(&mut p, info + 4).to_string(), key("current").split(' ').nth(3).unwrap());
            p.call(MSVCRT, "_free_locale", &[locale]);
        }
    }
}

/// `_Gettnames` follows LC_TIME: the numbers after the names, English's
/// formats, and the same texts in UTF-16.
#[test]
fn gettnames_follows_setlocale() {
    for mut p in programs() {
        let size = u64::from(p.m.ptr_size());
        for (name, line) in [("C", "C"), ("English_United States.1252", "en-US"), ("Polish_Poland.1250", "pl-PL")] {
            p.choose(MSVCRT, 0, name);
            let key = |what: &str| answer(&format!("msvcrt.dll [{line}] {what}"));
            let block = p.call(MSVCRT, "_Gettnames", &[]);
            let after = (block + 43 * size) as u32;
            let numbers: Vec<String> = (0..3).map(|k| format!("{:x}", p.m.read_u32(after + 4 * k).unwrap())).collect();
            assert_eq!(numbers.join(" "), key("numbers"));
            // (Polish's own names: #2604.)
            if line == "pl-PL" {
                continue;
            }
            let wide = (u64::from(after) + 12).next_multiple_of(size);
            for index in [40, 41, 42] {
                let at = p.pointer(block + index * size);
                // (Where it lies: the 64-bit build's was kept.)
                let place = if size == 8 { at - block } else { at - block + 704 - 356 };
                assert_eq!(format!("\"{}\" at {place}", p.text(at)), key(&format!("name {index}")));
            }
            for index in [7, 40] {
                let at = p.pointer(wide + index * size);
                let units = super::wstr(&mut p.m, at);
                assert_eq!(format!("\"{}\"", String::from_utf16_lossy(&units)), key(&format!("wide {index}")));
            }
        }
    }
}

/// What `tolower` (`toupper`) makes of the characters -1 to 255 in locale
/// `name`, by Windows' kept lines.
fn windows_case(dll: &str, name: &str, lower: bool) -> Vec<u32> {
    let function = if lower { "tolower" } else { "toupper" };
    let ascii = |c: i32| match u8::try_from(c) {
        Ok(b) if lower => u32::from(b.to_ascii_lowercase()),
        Ok(b) => u32::from(b.to_ascii_uppercase()),
        Err(_) => c as u32,
    };
    let mut wanted: Vec<u32> = (-1..256).map(ascii).collect();
    let page = match name {
        "en-US" => ".1252",
        "pl-PL" => ".1250",
        other => other,
    };
    let prefix = format!("[{page}] {function} changes from 80:");
    let Some(changes) = WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())) else { return wanted };
    for pair in changes.split_whitespace() {
        let (from, to) = pair.split_once('>').unwrap();
        wanted[usize::from_str_radix(from, 16).unwrap() + 1] = u32::from_str_radix(to, 16).unwrap();
    }
    if dll != UCRT {
        let top = answer(&format!("msvcrt.dll [{page}] -1"));
        let value = top.split(&format!("{function} ")).nth(1).unwrap().split(' ').next().unwrap();
        wanted[0] = u32::from_str_radix(value, 16).unwrap();
    }
    wanted
}

#[test]
fn tolower_and_toupper_change_the_letters_of_the_chosen_locale() {
    let names = [
        "en-US", ".1250", "pl-PL", ".1251", ".1252", ".1253", ".437", ".850", ".852", ".866", "ja-JP", ".932", ".936", ".949", ".950",
        ".UTF8", "pl-PL.UTF-8", "C",
    ];
    for mut p in programs() {
        for dll in [UCRT, "msvcrt.dll"] {
            for name in names {
                // MSVCRT has its own names and no UTF-8 (the probe's `known`, #2629).
                if dll != UCRT && (name.ends_with("UTF8") || name.ends_with("UTF-8")) {
                    p.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
                    assert_eq!(p.call(dll, "setlocale", &[0, TEXT]), 0, "{dll} setlocale({name})");
                    continue;
                }
                let known = match name {
                    "en-US" if dll != UCRT => "English_United States.1252",
                    "pl-PL" if dll != UCRT => "Polish_Poland.1250",
                    "ja-JP" if dll != UCRT => "Japanese_Japan.932",
                    other => other,
                };
                if known != name {
                    p.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
                    assert_eq!(p.call(dll, "setlocale", &[0, TEXT]), 0, "{dll} setlocale({name})");
                }
                p.choose(dll, 0, known);
                for (function, lower) in [("tolower", true), ("toupper", false)] {
                    let got: Vec<u32> = (-1..256i64).map(|c| p.call(dll, function, &[c as u64]) as u32).collect();
                    assert_eq!(got, windows_case(dll, name, lower), "{dll} [{name}] {function}");
                }
            }
        }
    }
}

#[test]
fn tolower_follows_the_ctype_category_and_the_threads_own_locale() {
    for mut p in programs() {
        assert_eq!(p.call(UCRT, "toupper", &[0xE0]), 0xE0);
        // LC_COLLATE alone changes nothing, LC_CTYPE alone does.
        p.choose(UCRT, 1, "en-US");
        assert_eq!(p.call(UCRT, "toupper", &[0xE0]), 0xE0);
        p.choose(UCRT, 2, "en-US");
        assert_eq!(p.call(UCRT, "toupper", &[0xE0]), 0xC0);
        // A thread with a locale of its own.
        p.call(UCRT, "_configthreadlocale", &[1]);
        p.choose(UCRT, 2, "C");
        assert_eq!(p.call(UCRT, "toupper", &[0xE0]), 0xE0);
        p.m.thread = 2;
        assert_eq!(p.call(UCRT, "toupper", &[0xE0]), 0xC0);
        // What is no character of one byte stays as it is.
        assert_eq!(p.call(UCRT, "tolower", &[0x141]), 0x141);
        assert_eq!(p.call("msvcrt.dll", "tolower", &[-64i64 as u64]) as u32, -64i32 as u32);
    }
}

/// A program with both C runtimes, whose UCRT chose a name MSVCRT does not
/// know: MSVCRT's setlocale gives that name for the locale the two keep,
/// and takes it back, now and after "C" between (#2629), a category's and
/// LC_ALL's list too. Names it never gave it still refuses.
#[test]
fn msvcrts_setlocale_takes_back_the_name_it_gave() {
    const MSVCRT: &str = "msvcrt.dll";
    const UTF8: &str = "English_United States.utf8";
    for mut p in programs() {
        let refuses = |p: &mut Program, name: &str| {
            p.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
            assert_eq!(p.call(MSVCRT, "setlocale", &[0, TEXT]), 0, "{name}");
        };
        refuses(&mut p, UTF8);
        assert_eq!(p.choose(UCRT, 0, ".UTF8"), UTF8);
        assert_eq!(p.choose(MSVCRT, 0, UTF8), UTF8, "the name now");
        for category in [0, 2] {
            let now = p.call(MSVCRT, "setlocale", &[category, 0]);
            assert_eq!(p.text(now), UTF8);
            assert_eq!(p.choose(MSVCRT, category, "C"), "C");
            assert_eq!(p.choose(MSVCRT, category, UTF8), UTF8, "{category}");
        }
        assert_eq!(p.choose(MSVCRT, 4, "C"), "C");
        let list = p.call(MSVCRT, "setlocale", &[0, 0]);
        let list = p.text(list);
        assert!(list.contains("LC_NUMERIC=C;") && list.contains(UTF8), "{list}");
        assert_eq!(p.choose(MSVCRT, 0, "C"), "C");
        assert_eq!(p.choose(MSVCRT, 0, &list), list);
        for name in [".UTF8", "en-US", "Polish_Poland.utf8"] {
            refuses(&mut p, name);
        }
    }
}

/// The case maps above ASCII: a letter whose other case the code page has
/// not is its best fit, or '?', and a lead byte a space.
#[test]
fn the_case_maps_have_windows_entries_above_ascii() {
    let changes = |line: &str| -> Vec<(usize, u8)> {
        let pair = |text: &str| -> Option<(usize, u8)> {
            let (from, to) = text.split_once('>')?;
            Some((usize::from_str_radix(from, 16).ok()?, u8::from_str_radix(to, 16).ok()?))
        };
        line.split_whitespace().map(|text| pair(text).unwrap()).collect()
    };
    let above = |map: &[u8]| -> Vec<(usize, u8)> { (0x80..256).filter(|&b| usize::from(map[b]) != b).map(|b| (b, map[b])).collect() };
    let (lower, upper) = super::locinfo::case_maps(437);
    assert_eq!(above(&lower), changes(answer("[.437] tolower changes from 80")));
    assert_eq!(above(&upper), changes(answer("[.437] toupper changes from 80")));
    let (lower, upper) = super::locinfo::case_maps(932);
    for (map, name) in [(lower, "lower"), (upper, "upper")] {
        let windows = values(answer(&format!("msvcrt.dll [ja-JP] current {name} map from 128")));
        let windows: Vec<(usize, u8)> = (0x80..256).filter(|&b| windows[b + 1] != 0).map(|b| (b, windows[b + 1] as u8)).collect();
        assert_eq!(above(&map), windows, "{name}");
    }
    // (The functions leave a lead byte alone.)
    for mut p in programs() {
        let japanese = p.create(UCRT, 0, "ja-JP");
        assert_eq!(p.call(UCRT, "_tolower_l", &[0x81, japanese]), 0x81);
    }
}
