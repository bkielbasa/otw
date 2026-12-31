//! `_mbstok` and its forms (#2401) against Windows' answers to
//! `fp2385.c` (testdata/mbstok2401-windows.txt): every kept line replayed
//! through the UCRT and MSVCRT, as a 64-bit and as a 32-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, msvcrt64, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/mbstok2401-windows.txt");

const TEXT: u64 = 0x3000;
const DELIMITERS: u64 = 0x3100;
const NAME: u64 = 0x3200;
const CONTEXT: u64 = 0x3300;

/// A program of one width calling one runtime.
struct Program {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
    msvcrt: bool,
}

impl Program {
    fn new(wide: bool, msvcrt: bool) -> Program {
        let (ctx, m) = if wide { x64() } else { x86() };
        Program { ctx, m, wide, msvcrt }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let outcome = match (self.msvcrt, self.wide) {
            (false, true) => super::call(&self.ctx, &mut self.m, name, args),
            (false, false) => super::x86::call(&self.ctx, &mut self.m, name, &narrow),
            (true, true) => msvcrt64::call(&self.ctx, &mut self.m, name, args),
            (true, false) => msvcrt::call(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), &narrow),
        };
        let outcome = outcome.unwrap_or_else(|| panic!("no {name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn text(&mut self, at: u64, bytes: &[u8]) {
        self.m.write_bytes_at(at, &[bytes, &[0]].concat()).unwrap();
    }

    fn errno(&mut self) -> u32 {
        let at = super::errno_block(&self.ctx, &mut self.m);
        self.m.read_u32(at).unwrap()
    }

    /// The tokens of `text` by `delimiters` as the probe prints them
    /// (`calls` calls, then what is left of the text), through `name`
    /// with the locale `locale` if it takes one.
    fn tokens(&mut self, name: &str, text: &[u8], delimiters: &[u8], calls: usize, locale: u64) -> String {
        self.text(TEXT, text);
        self.text(DELIMITERS, delimiters);
        self.m.write_bytes_at(CONTEXT, &[0; 8]).unwrap();
        let mut said = String::new();
        for call in 0..calls {
            let string = if call == 0 { TEXT } else { 0 };
            let found = match name {
                "_mbstok" => self.call(name, &[string, DELIMITERS]),
                "_mbstok_l" => self.call(name, &[string, DELIMITERS, locale]),
                "_mbstok_s" => self.call(name, &[string, DELIMITERS, CONTEXT]),
                _ => self.call(name, &[string, DELIMITERS, CONTEXT, locale]),
            };
            if found == 0 {
                said.push_str("NULL ");
            } else {
                let token = super::cstr(&mut self.m, found);
                said.push_str(&format!("{}={} ", found - TEXT, hex(&token)));
            }
        }
        let left = self.m.read_bytes_at(TEXT, text.len() + 1).unwrap();
        format!("{said}left {}", hex(&left))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

/// A token line: the function (and its locale's name), the page, the
/// text, the delimiters and Windows' answer.
struct Line {
    function: &'static str,
    locale: Option<&'static str>,
    page: u64,
    text: Vec<u8>,
    delimiters: Vec<u8>,
    answer: &'static str,
}

fn token_lines() -> Vec<Line> {
    let mut all = Vec::new();
    for line in WINDOWS.lines().filter(|line| line.contains(" page ") && line.contains(" by ")) {
        let rest = line.strip_prefix("mbstok ucrtbase.dll ").unwrap();
        let (head, answer) = rest.split_once("\": ").unwrap();
        let (function, rest) = head.split_once(' ').unwrap();
        let (function, locale) = match function.split_once('(') {
            Some((function, locale)) => (function, Some(locale.trim_end_matches(')'))),
            None => (function, None),
        };
        let rest = rest.strip_prefix("page ").unwrap();
        let (page, rest) = rest.split_once(" \"").unwrap();
        let (text, delimiters) = rest.split_once("\" by \"").unwrap();
        all.push(Line { function, locale, page: page.parse().unwrap(), text: unhex(text), delimiters: unhex(delimiters), answer });
    }
    all
}

/// The runtimes that answer alike: the UCRT in both widths, MSVCRT too.
fn programs() -> Vec<Program> {
    vec![Program::new(true, false), Program::new(false, false), Program::new(true, true), Program::new(false, true)]
}

#[test]
fn the_tokens_are_windows_in_every_page_and_locale() {
    let lines = token_lines();
    assert_eq!(lines.len(), 16 + 1 + 16 + 1 + 3 + 12);
    for line in &lines {
        for mut p in programs() {
            // (A single-byte page is 0 to _getmbcp.)
            p.call("_setmbcp", &[if line.page == 1252 { 0 } else { line.page }]);
            let locale = match line.locale {
                None | Some("NULL") => 0,
                Some(name) => {
                    p.text(NAME, name.as_bytes());
                    let made = p.call("_create_locale", &[0, NAME]);
                    assert_ne!(made, 0, "_create_locale({name})");
                    made
                }
            };
            let calls = line.answer.split(' ').take_while(|&part| part != "left").count();
            let said = p.tokens(line.function, &line.text, &line.delimiters, calls, locale);
            assert_eq!(said, line.answer, "{} page {} {} by {}, 64-bit {}, MSVCRT {}", line.function, line.page, hex(&line.text), hex(&line.delimiters), p.wide, p.msvcrt);
        }
    }
}

#[test]
fn the_caller_s_context_ends_where_windows_leaves_it() {
    let lines = token_lines();
    let mut seen = 0;
    for kept in WINDOWS.lines().filter(|line| line.contains(" case ")) {
        let rest = kept.strip_prefix("mbstok ucrtbase.dll _mbstok_s page ").unwrap();
        let (page, rest) = rest.split_once(" case ").unwrap();
        let (case, end) = rest.split_once(": the context ends at ").unwrap();
        let (page, case, end): (u64, usize, u64) = (page.parse().unwrap(), case.parse().unwrap(), end.parse().unwrap());
        let line = lines.iter().filter(|line| line.function == "_mbstok" && line.page == page).nth(case).unwrap();
        for mut p in programs() {
            p.call("_setmbcp", &[if page == 1252 { 0 } else { page }]);
            let calls = line.answer.split(' ').take_while(|&part| part != "left").count();
            assert_eq!(p.tokens("_mbstok_s", &line.text, &line.delimiters, calls, 0), line.answer, "{kept}");
            assert_eq!(p.m.read_ptr_at(CONTEXT).unwrap() - TEXT, end, "{kept}");
        }
        seen += 1;
    }
    assert_eq!(seen, 32);
}

#[test]
fn nothing_to_go_on_from_is_an_invalid_parameter() {
    let said = |what: &str| {
        let line = WINDOWS.lines().find(|line| line.contains(what)).unwrap_or_else(|| panic!("no line {what}"));
        line.rsplit_once(": ").unwrap().1.split(" invalid=").next().unwrap().to_string()
    };
    // (The 32-bit MSVCRT faults on the two _mbstok ones:
    // mbstok2425_tests.rs.)
    for mut p in programs() {
        let faults = p.msvcrt && !p.wide;
        let check = |p: &mut Program, what: &str, name: &str, args: &[u64]| {
            let at = super::errno_block(&p.ctx, &mut p.m);
            p.m.write_u32(at, 0).unwrap();
            let found = p.call(name, args);
            let found = if found == 0 { "NULL".to_string() } else { format!("{found:#x}") };
            assert_eq!(format!("{found} errno={}", p.errno()), said(what), "{what}");
        };
        if !faults {
            check(&mut p, "_mbstok(NULL, \",\") first of all", "_mbstok", &[0, DELIMITERS]);
        }
        p.text(TEXT, b"a,b");
        p.text(DELIMITERS, b",");
        p.m.write_bytes_at(CONTEXT, &[0; 8]).unwrap();
        check(&mut p, "_mbstok_s(NULL, \",\", &NULL)", "_mbstok_s", &[0, DELIMITERS, CONTEXT]);
        check(&mut p, "_mbstok_s(text, NULL, &context)", "_mbstok_s", &[TEXT, 0, CONTEXT]);
        check(&mut p, "_mbstok_s(text, \",\", NULL)", "_mbstok_s", &[TEXT, DELIMITERS, 0]);
        if !faults {
            check(&mut p, "_mbstok(text, NULL)", "_mbstok", &[TEXT, 0]);
        }
        check(&mut p, "_mbstok_s_l(NULL, \",\", &NULL, NULL)", "_mbstok_s_l", &[0, DELIMITERS, CONTEXT, 0]);
        assert_eq!(p.m.read_bytes_at(TEXT, 4).unwrap(), b"a,b\0", "the text is not touched");
    }
}

/// `_mbstok` keeps its own place, not strtok's (the UCRT's line; a
/// 32-bit MSVCRT shares them: mbstok2425_tests.rs).
#[test]
fn mbstok_s_place_is_not_strtok_s() {
    let said = |what: &str| WINDOWS.lines().find(|line| line.contains(what)).unwrap().rsplit_once(": ").unwrap().1;
    for mut p in [Program::new(true, false), Program::new(false, false)] {
        p.text(TEXT, b"a b c");
        p.text(TEXT + 0x40, b"x y z");
        p.text(DELIMITERS, b" ");
        p.call("strtok", &[TEXT, DELIMITERS]);
        p.call("_mbstok", &[TEXT + 0x40, DELIMITERS]);
        let next = p.call("strtok", &[0, DELIMITERS]);
        assert_eq!(String::from_utf8(super::cstr(&mut p.m, next)).unwrap(), said("strtok(NULL)"));
        let next = p.call("_mbstok", &[0, DELIMITERS]);
        assert_eq!(String::from_utf8(super::cstr(&mut p.m, next)).unwrap(), said("then _mbstok(NULL)"));
    }
}
