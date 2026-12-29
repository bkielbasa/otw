//! GetDateFormat and GetTimeFormat against Windows' answers (#2711):
//! testdata/date2711-windows.txt, for a 32-bit and a 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const KEPT: &str = include_str!("testdata/date2711-windows.txt");
const TIME: u32 = 0x1_0000;
const PICTURE: u32 = 0x1_1000;
const OUT: u32 = 0x1_2000;
const NAME: u32 = 0x1_3000;

/// The probe's text: a character outside ASCII and a backslash as \uXXXX.
fn read(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        match rest.strip_prefix("\\u") {
            Some(code) => {
                out.push(u16::from_str_radix(&code[..4], 16).unwrap());
                rest = &code[4..];
            }
            None => {
                out.push(c as u16);
                rest = &rest[1..];
            }
        }
    }
    out
}

struct Program {
    ctx: ApiContext,
    memory: Sparse,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }) }
    }

    /// (value, last error)
    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::narrow(args), 0);
        let value = outcome.unwrap_or_else(|| panic!("{name}")).value as u32;
        (value, self.ctx.shared.borrow().last_error)
    }

    fn time(&mut self, words: [u16; 8]) -> u32 {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        self.memory.write_bytes(TIME, &bytes).unwrap();
        TIME
    }

    fn wide(&mut self, at: u32, units: &[u16]) -> u32 {
        let bytes: Vec<u8> = units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
        self.memory.write_bytes(at, &bytes).unwrap();
        at
    }

    fn out(&mut self, wide: bool, count: usize) -> Vec<u16> {
        let size = if wide { 2 } else { 1 };
        let bytes = self.memory.read_bytes(OUT, count * size).unwrap();
        bytes.chunks(size).map(|b| u16::from(b[0]) | b.get(1).map_or(0, |&high| u16::from(high) << 8)).collect()
    }
}

/// A SYSTEMTIME from "2026-12-29/2" and "14:5:9.7".
fn words(date: &str, time: &str) -> [u16; 8] {
    let numbers = |text: &str| -> Vec<u16> { text.split(['-', '/', ':', '.']).map(|n| n.parse().unwrap()).collect() };
    let (d, t) = (numbers(date), numbers(time));
    [d[0], d[1], d[3], d[2], t[0], t[1], t[2], t[3]]
}

fn replay(x64: bool) {
    let mut p = Program::new(x64);
    let mut checked = 0;
    for line in KEPT.lines().filter(|l| l.starts_with("D ") || l.starts_with("T ")) {
        let (asked, answer) = line.split_once(" => ").unwrap();
        let mut asked = asked.splitn(6, ' ');
        let mut next = || asked.next().unwrap();
        let what = if next() == "D" { "Date" } else { "Time" };
        let hex = |text: &str| u32::from_str_radix(text, 16).unwrap();
        let (lcid, flags) = (hex(next()), hex(next()));
        let time = words(next(), next());
        let picture = next().strip_prefix('[').map(|text| read(text.strip_suffix(']').unwrap()));
        let mut answer = answer.splitn(3, ' ');
        let mut next = || answer.next().unwrap();
        let expected: (u32, u32) = (next().parse().unwrap(), next().parse().unwrap());
        let text = read(next().strip_prefix('[').unwrap().strip_suffix(']').unwrap());

        let time = p.time(time);
        let at = picture.as_ref().map_or(0, |units| p.wide(PICTURE, units));
        let got = p.call(&format!("Get{what}FormatW"), &[lcid, flags, time, at, OUT, 255]);
        assert_eq!(got, expected, "{line} (x64 {x64})");
        if got.0 != 0 {
            assert_eq!(p.out(true, text.len() + 1), [&text[..], &[0]].concat(), "{line} (x64 {x64})");
        }
        // The A function: the same where there is nothing but ASCII.
        if picture.iter().flatten().chain(&text).all(|&u| u < 0x80) {
            if let Some(units) = &picture {
                let bytes: Vec<u8> = units.iter().map(|&u| u as u8).chain([0]).collect();
                p.memory.write_bytes(PICTURE, &bytes).unwrap();
            }
            let got = p.call(&format!("Get{what}FormatA"), &[lcid, flags, time, at, OUT, 255]);
            assert_eq!(got, expected, "{line} (A, x64 {x64})");
            if got.0 != 0 {
                assert_eq!(p.out(false, text.len() + 1), [&text[..], &[0]].concat(), "{line} (A, x64 {x64})");
            }
        }
        checked += 1;
    }
    assert!(checked > 180, "{checked}");
}

#[test]
fn a_32_bit_programs_dates_and_times_are_windows() {
    replay(false);
}

#[test]
fn a_64_bit_programs_dates_and_times_are_windows() {
    replay(true);
}

/// The kept buffer lines: what a size of none, too little and enough gives
/// and leaves in the buffer.
#[test]
fn the_buffer_is_filled_or_left_as_on_windows() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let mut checked = 0;
        for line in KEPT.lines().filter(|l| l.starts_with("time") || l.starts_with("date")) {
            let (asked, answer) = line.split_once(": ").unwrap();
            let (function, size) = asked.split_once(' ').unwrap();
            let size: i32 = size.parse().unwrap();
            let wide = function.ends_with('W');
            let name = format!("Get{}Format{}", if function.starts_with("date") { "Date" } else { "Time" }, if wide { "W" } else { "A" });
            let fill = if wide { [0x7E, 0].repeat(32) } else { vec![0x7E; 64] };
            p.memory.write_bytes(OUT, &fill).unwrap();
            let time = p.time([2026, 12, 2, 29, 14, 5, 9, 7]);
            let (value, error) = p.call(&name, &[0x409, 0, time, 0, OUT, size as u32]);
            let left = p.out(wide, 12).iter().map(|u| format!("{u:x}")).collect::<Vec<_>>().join(" ");
            assert_eq!(format!("{value} {error} {left}"), answer, "{line} (x64 {x64})");
            checked += 1;
        }
        assert_eq!(checked, 20);
        // No buffer: the size needed for none, else refused.
        let time = p.time([2026, 12, 2, 29, 14, 5, 9, 7]);
        for name in ["GetTimeFormatW", "GetTimeFormatA", "GetDateFormatW", "GetDateFormatA"] {
            assert_eq!(p.call(name, &[0x409, 0, time, 0, 0, 0]), (11, 0));
            assert_eq!(p.call(name, &[0x409, 0, time, 0, 0, 10]), (0, 87));
        }
    }
}

/// The A functions' pictures and texts are in the locale's code page.
#[test]
fn a_functions_text_is_in_the_locales_code_page() {
    let mut p = Program::new(false);
    let time = p.time([2026, 12, 2, 29, 14, 5, 9, 7]);
    // An e with an acute accent in 1252, a crossed l in 1250.
    for (lcid, byte) in [(0x409, 0xE9), (0x415, 0xB3)] {
        p.memory.write_bytes(PICTURE, &[byte, b' ', b'd', 0]).unwrap();
        assert_eq!(p.call("GetDateFormatA", &[lcid, 0, time, PICTURE, OUT, 64]), (5, 0));
        assert_eq!(p.memory.read_bytes(OUT, 5).unwrap(), [byte, b' ', b'2', b'9', 0]);
    }
}

/// The Ex functions: the locale by its name, the calendar kept for later.
#[test]
fn the_ex_functions_take_a_locales_name() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let time = p.time([2026, 12, 2, 29, 14, 5, 9, 7]);
        // Windows' answers (the probe's `ex` lines).
        let kept: [(Option<&str>, &str, &str); 7] = [
            (None, "12/29/2026", "2:05:09 PM"),
            (Some(""), "12/29/2026", "14:05:09"),
            (Some("en-US"), "12/29/2026", "2:05:09 PM"),
            (Some("en-us"), "12/29/2026", "2:05:09 PM"),
            (Some("en"), "12/29/2026", "2:05:09 PM"),
            (Some("xx-YY"), "12/29/2026", "14:05:09"),
            (Some("!x-sys-default-locale"), "12/29/2026", "2:05:09 PM"),
        ];
        for (name, date, clock) in kept {
            let at = name.map_or(0, |name| p.wide(NAME, &name.encode_utf16().collect::<Vec<_>>()));
            for (function, text) in [("GetDateFormatEx", date), ("GetTimeFormatEx", clock)] {
                let got = p.call(function, &[at, 0, time, 0, OUT, 64, 0]);
                assert_eq!(got, (text.len() as u32 + 1, 0), "{function} {name:?}");
                assert_eq!(p.out(true, text.len()), text.encode_utf16().collect::<Vec<_>>(), "{function} {name:?}");
            }
        }
        // No locale's name; a calendar, even one with no name.
        let at = p.wide(NAME, &"english".encode_utf16().collect::<Vec<_>>());
        assert_eq!(p.call("GetDateFormatEx", &[at, 0, time, 0, OUT, 64, 0]), (0, 87));
        assert_eq!(p.call("GetTimeFormatEx", &[at, 0, time, 0, OUT, 64]), (0, 87));
        let calendar = p.wide(NAME, &[]);
        assert_eq!(p.call("GetDateFormatEx", &[0, 0, time, 0, OUT, 64, calendar]), (0, 87));
    }
}

/// With no time given it is now's, and what the user changed in their
/// region settings counts but for LOCALE_NOUSEROVERRIDE.
#[test]
fn no_time_is_now_and_the_users_own_format_counts() {
    let mut p = Program::new(false);
    assert_eq!(p.call("GetDateFormatW", &[0x409, 0, 0, PICTURE, OUT, 64]), (1, 0), "an empty picture");
    let picture = p.wide(PICTURE, &"yyyy-MM-dd".encode_utf16().collect::<Vec<_>>());
    assert_eq!(p.call("GetDateFormatW", &[0x409, 0, 0, picture, OUT, 64]), (11, 0));
    let time = super::Time::from_words([2026, 12, 2, 29, 14, 5, 9, 7]);
    let short = |flags: u32| String::from_utf16(&super::text("no such user", true, 0x400, flags, &time, None).unwrap()).unwrap();
    assert_eq!((short(0), short(0x8000_0000)), ("12/29/2026".into(), "12/29/2026".into()));
}
