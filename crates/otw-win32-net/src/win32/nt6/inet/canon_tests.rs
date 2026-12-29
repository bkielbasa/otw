//! The measured testdata/inet2642-windows.txt (#2642) replayed: in a
//! 32-bit program, and in a 64-bit one with everything above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::call;
use crate::win32::nt6::testing::{last_error, High, Sparse};
use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

const MEASURED: &str = include_str!("../../testdata/inet2642-windows.txt");
/// The probe's buffers, and the length it gives where no size is tried.
const ROOM: u32 = 4000;

struct Program {
    ctx: ApiContext,
    memory: Box<dyn GuestMemory>,
    /// Where everything it gives the functions lies.
    at: u64,
}

fn programs() -> [Program; 2] {
    let x64 = ApiContext::default();
    x64.shared.borrow_mut().x64 = true;
    [Program { ctx: ApiContext::default(), memory: Box::new(Sparse::new(4)), at: 0x10_0000 }, Program { ctx: x64, memory: Box::new(High::new()), at: 0x8_0000_0000 }]
}

/// What a function answered: whether it worked, the last error, the
/// length and the buffer's text.
#[derive(Debug)]
struct Answer {
    ok: bool,
    error: u32,
    length: u32,
    text: Vec<u16>,
}

impl Program {
    fn put(&mut self, at: u64, text: &[u16], wide: bool) -> u64 {
        let bytes: Vec<u8> = if wide {
            text.iter().chain([&0]).flat_map(|unit| unit.to_le_bytes()).collect()
        } else {
            unicode::wide_to_cp(unicode::ACP, text).into_iter().chain([0]).collect()
        };
        self.memory.write_bytes_at(at, &bytes).unwrap();
        at
    }

    /// The function `name` (without its A or W) of `texts`, a `None` one a
    /// NULL; `room`: the length given, and whether with a buffer.
    fn ask(&mut self, name: &str, wide: bool, texts: &[Option<&[u16]>], (room, buffer): (Option<u32>, bool), flags: u32) -> Answer {
        let at = self.at;
        let mut args = Vec::new();
        for (index, text) in texts.iter().enumerate() {
            args.push(text.map_or(0, |text| self.put(at + 0x1000 * index as u64, text, wide)));
        }
        let (out, length) = (at + 0x10000, at + 0x20000);
        self.memory.write_bytes_at(out, &[0; 2]).unwrap();
        self.memory.write_u32_at(length, room.unwrap_or(0)).unwrap();
        args.extend([if buffer { out } else { 0 }, if room.is_some() { length } else { 0 }, flags.into()]);
        self.ctx.shared.borrow_mut().last_error = 12345;
        let name = format!("{name}{}", if wide { 'W' } else { 'A' });
        let ok = call(&self.ctx, &mut *self.memory, &name, &args).unwrap_or_else(|| panic!("{name} not handled"));
        let text = if wide {
            unicode::read_wstr_at(&mut *self.memory, out)
        } else {
            let bytes = crate::kernel::memory::read_long_cstr_at(&mut *self.memory, out);
            unicode::cp_to_wide(unicode::ACP, &bytes)
        };
        Answer { ok: ok == 1, error: last_error(&self.ctx), length: self.memory.read_u32_at(length).unwrap_or(0), text }
    }
}

/// The quoted text at the start of `line` and what follows it.
fn quoted(line: &str) -> (Vec<u16>, &str) {
    let (inside, rest) = line.strip_prefix('"').unwrap().split_once('"').unwrap();
    let mut parts = inside.split("\\u");
    let mut units: Vec<u16> = parts.next().unwrap().encode_utf16().collect();
    for part in parts {
        units.push(u16::from_str_radix(&part[..4], 16).unwrap());
        units.extend(part[4..].encode_utf16());
    }
    (units, rest)
}

/// Whether the ANSI code page has all of `text`.
fn ansi(text: &[u16]) -> bool {
    unicode::cp_to_wide(unicode::ACP, &unicode::wide_to_cp(unicode::ACP, text)) == text
}

fn hex(number: &str) -> u32 {
    u32::from_str_radix(number, 16).unwrap()
}

/// The `canon` and `combine` lines answer as measured, A and W.
#[test]
fn every_measured_url_canonicalizes_and_combines_as_on_windows() {
    let mut wrong = Vec::new();
    let mut lines = [0, 0];
    for program in &mut programs() {
        let mut flags = Vec::new();
        for line in MEASURED.lines() {
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            let (name, count) = match kind {
                "flags" => {
                    flags = rest.split(',').map(hex).collect();
                    continue;
                }
                "canon" => ("InternetCanonicalizeUrl", 1),
                "combine" => ("InternetCombineUrl", 2),
                _ => continue,
            };
            lines[count - 1] += 1;
            let mut texts = Vec::new();
            let mut rest = rest;
            for _ in 0..count {
                let (text, after) = quoted(rest.trim_start());
                texts.push(text);
                rest = after;
            }
            let mut results = rest.strip_prefix(" | ").unwrap().split(" | ");
            let usual = results.next().unwrap();
            let named: Vec<(u32, &str)> = results
                .flat_map(|result| {
                    let (flags, result) = result.split_once(' ').unwrap();
                    flags.split(',').map(move |flag| (hex(flag), result))
                })
                .collect();
            let given: Vec<Option<&[u16]>> = texts.iter().map(|text| Some(&text[..])).collect();
            for &flag in &flags {
                let result = named.iter().find(|(named, _)| *named == flag).map_or(usual, |(_, result)| *result);
                for wide in [true, false] {
                    if !wide && !texts.iter().all(|text| ansi(text)) {
                        continue;
                    }
                    let got = program.ask(name, wide, &given, (Some(ROOM), true), flag);
                    let right = if let Some(error) = result.strip_prefix('!') {
                        let (error, length) = error.split_once('#').map_or((error, ROOM), |(e, l)| (e, l.parse().unwrap()));
                        !got.ok && got.error == error.parse::<u32>().unwrap() && got.length == length
                    } else {
                        let (text, length) = match result.strip_prefix('=') {
                            Some(length) => (texts[count - 1].clone(), length),
                            None => quoted(result),
                        };
                        let length = length.strip_prefix('#').map_or(text.len() as u32, |length| length.parse().unwrap());
                        got.ok && got.text == text && got.length == length
                    };
                    if !right {
                        wrong.push(format!("{name} {wide} {flag:x} {:?}: {} {} {:?}, Windows {result}", texts.iter().map(|t| String::from_utf16_lossy(t)).collect::<Vec<_>>(), got.ok, got.error, String::from_utf16_lossy(&got.text)));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} answers are not Windows':\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(lines, [2 * 37, 2 * 60]);
}

/// Which characters come out escaped, left out or changed.
#[test]
fn the_characters_of_a_url_are_escaped_as_on_windows() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for program in &mut programs() {
        for line in MEASURED.lines().filter(|line| line.starts_with("chars")) {
            count += 1;
            let mut words = line.splitn(3, ' ');
            let wide = words.next() == Some("chars");
            let flags = hex(words.next().unwrap());
            let (url, expected) = quoted(words.next().unwrap());
            let star = url.iter().position(|&u| u == u16::from(b'*')).unwrap();
            let mut url = url.clone();
            url[star] = u16::from(b'Q');
            let canon = |program: &mut Program, url: &[u16], wide| program.ask("InternetCanonicalizeUrl", wide, &[Some(url)], (Some(ROOM), true), flags);
            let plain = canon(program, &url, true).text;
            let at = plain.iter().position(|&u| u == u16::from(b'Q')).unwrap();
            let mut lists = [Vec::new(), Vec::new(), Vec::new()];
            for c in 1..=0x180u16 {
                url[star] = c;
                if !wide && !ansi(&url) {
                    continue;
                }
                let got = canon(program, &url, wide);
                let with = |middle: &[u16]| [&plain[..at], middle, &plain[at + 1..]].concat();
                if got.ok && got.text == with(&[c]) {
                    continue;
                }
                let escaped: Vec<u16> = format!("%{c:02X}").encode_utf16().collect();
                let kind = if got.ok && got.text == with(&escaped) { 0 } else if got.ok && got.text == with(&[]) { 1 } else { 2 };
                lists[kind].push(format!("{c:X}"));
            }
            let got = format!(" e:{} d:{} o:{}", lists[0].join(","), lists[1].join(","), lists[2].join(","));
            if got != expected {
                wrong.push(format!("{line:.60}\n  gives   {got:.300}\n  Windows {expected:.300}"));
            }
        }
    }
    assert_eq!(count, 2 * 68);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Buffers too small or missing, NULLs, the length returned and the last
/// error, a success's too.
#[test]
fn buffers_and_missing_arguments_answer_as_on_windows() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for program in &mut programs() {
        for line in MEASURED.lines() {
            let Some(rest) = line.strip_prefix("room ") else { continue };
            count += 1;
            let (function, mut rest) = rest.split_once(' ').unwrap();
            let (function, wide) = function.strip_suffix('W').map_or_else(|| (function.strip_suffix('A').unwrap(), false), |f| (f, true));
            let mut texts = Vec::new();
            for _ in 0..2 {
                if let Some(after) = rest.strip_prefix("NULL ") {
                    texts.push(None);
                    rest = after;
                } else {
                    let (text, after) = quoted(rest);
                    texts.push(Some(text));
                    rest = after.trim_start();
                }
            }
            // size N flags F -> OK error E length L TEXT
            let words: Vec<&str> = rest.splitn(11, ' ').collect();
            let size: i32 = words[1].parse().unwrap();
            let room = match size {
                -1 => 0,
                -2 => ROOM,
                size => size as u32,
            };
            let (name, given): (_, Vec<Option<&[u16]>>) = match function {
                "canon" => ("InternetCanonicalizeUrl", vec![texts[1].as_deref()]),
                _ => ("InternetCombineUrl", vec![texts[0].as_deref(), texts[1].as_deref()]),
            };
            let got = program.ask(name, wide, &given, (Some(room), size >= 0), hex(words[3]));
            let (ok, error, length, text) = (words[5] == "1", words[7].parse::<u32>().unwrap(), words[9].parse::<u32>().unwrap(), words[10]);
            let mut right = (got.ok, got.error, got.length) == (ok, error, length);
            // (The buffer is untouched after a failure.)
            if size >= 0 {
                right &= if ok { got.text == quoted(text).0 } else { got.text.is_empty() };
            }
            if !right {
                wrong.push(format!("{line}\n  gives {} {} {}", got.ok, got.error, got.length));
            }
        }
        for wide in [true, false] {
            let url: Vec<u16> = "http://h/".encode_utf16().collect();
            for (name, texts) in [("InternetCanonicalizeUrl", 1), ("InternetCombineUrl", 2)] {
                let got = program.ask(name, wide, &vec![Some(&url[..]); texts], (None, true), 0);
                assert_eq!((got.ok, got.error), (false, 87), "{name} without a length");
            }
        }
    }
    assert_eq!(count, 2 * 74);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
