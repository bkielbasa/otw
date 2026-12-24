//! EnumCalendarInfo against what Windows answered: the probe's calendar
//! lines (crtlocale.c's `mui` round, run 51506597992,
//! testdata/mui1850-windows.txt) for the locales OTW has Windows' lists
//! of, replayed in a 32-bit and a 64-bit process through the system call
//! interface, the callback answering as the probe's did.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/mui1850-windows.txt");
const CALLBACK: u64 = 0x0040_1000;

/// Memory whose callback keeps the texts it was given (and the
/// calendars, for the Ex form) and answers FALSE at the `stop`th call.
struct Enumerating {
    memory: Sparse,
    wide: bool,
    seen: Vec<String>,
    stop: usize,
}

impl GuestMemory for Enumerating {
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func, CALLBACK);
        let wide = self.wide;
        let text = crate::win32::nt6::read_text(self, args[0] as u32, wide);
        self.seen.push(match args.get(1) {
            Some(calendar) => format!("[{calendar}:{text}]"),
            None => format!("[{text}]"),
        });
        Some(u64::from(self.seen.len() < self.stop))
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
}

fn field<'a>(text: &'a str, key: &str) -> &'a str {
    text.split(' ').find_map(|part| part.strip_prefix(key)?.strip_prefix('=')).unwrap()
}

fn number(text: &str) -> u64 {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

/// One `EnumCalendarInfo* lcid=.. cal=.. type=.. stop=..` line in the
/// probe's words: the texts, ret, err and the number of calls.
fn answer(ctx: &ApiContext, memory: Sparse, function: &str, inputs: &str) -> String {
    let lcid = u64::from_str_radix(field(inputs, "lcid"), 16).unwrap();
    let (calendar, caltype, stop) = (number(field(inputs, "cal")), number(field(inputs, "type")), number(field(inputs, "stop")));
    let mut memory = Enumerating { memory, wide: function.ends_with('W'), seen: Vec::new(), stop: stop as usize };
    let import = ImportName::ByName(function.into());
    let x64 = ctx.shared.borrow().x64;
    // SetLastError(0) as the probe's (a 64-bit thread's is in its TEB).
    let reset = ImportName::ByName("SetLastError".into());
    SystemCalls::call(ctx, &mut memory, "KERNEL32.dll", &reset, &Args::from_wide(&[0], x64), 0).unwrap();
    let outcome = SystemCalls::call(ctx, &mut memory, "KERNEL32.dll", &import, &Args::from_wide(&[CALLBACK, lcid, calendar, caltype], x64), 0).unwrap();
    let error = ctx.shared.borrow().last_error;
    let mut text = String::new();
    for seen in &memory.seen {
        text += &format!(" {seen}");
    }
    format!("{text} ret={} err={error} calls={}", outcome.value, memory.seen.len())
}

/// The calendar lines of the locales whose values OTW has as Windows
/// gave them: English (United States) by its LCID, the user's, the
/// system's and LOCALE_NEUTRAL, and LCIDs that are none.
fn replay(make: fn() -> (ApiContext, Sparse)) {
    let mut lines = 0;
    let mut differences = Vec::new();
    for line in WINDOWS.lines().skip_while(|line| !line.starts_with("# calendars")) {
        let Some((call_text, expected)) = line.split_once(" =>") else { continue };
        let (function, inputs) = call_text.split_once(' ').unwrap();
        if !function.starts_with("EnumCalendarInfo") || !inputs.starts_with("lcid=") {
            continue;
        }
        if !["0409", "0400", "0800", "0000", "1234"].contains(&field(inputs, "lcid")) {
            continue;
        }
        let (ctx, memory) = make();
        let got = answer(&ctx, memory, function, inputs);
        lines += 1;
        if got != expected {
            differences.push(format!("{call_text}\n  windows:{expected}\n  otw:    {got}"));
        }
    }
    assert!(lines > 60, "{lines} lines replayed");
    assert!(differences.is_empty(), "{} of {lines} lines differ:\n{}", differences.len(), differences.join("\n"));
}

#[test]
fn a_32_bit_programs_calendar_values_are_as_on_windows() {
    replay(x86);
}

#[test]
fn a_64_bit_programs_calendar_values_are_as_on_windows() {
    replay(x64);
}

#[test]
fn another_locale_has_its_one_gregorian_calendar() {
    // OTW has no lists of other locales: calendar 1 and the locale's one
    // value of each type (en-GB: English, its LCID OTW has).
    let (ctx, memory) = x86();
    assert_eq!(answer(&ctx, memory, "EnumCalendarInfoW", "lcid=0809 cal=0xffffffff type=0x4 stop=99"), " [A.D.] ret=1 err=0 calls=1");
    let (ctx, memory) = x86();
    assert_eq!(answer(&ctx, memory, "EnumCalendarInfoExW", "lcid=0415 cal=0x2 type=0x4 stop=99"), " ret=0 err=87 calls=0");
}

#[test]
fn no_callback_is_an_invalid_parameter() {
    // The probe's last line: EnumCalendarInfoW(NULL, 0x409, 1, CAL_SERASTRING).
    assert!(WINDOWS.contains("EnumCalendarInfoW proc=null => ret=0 err=87"));
    let (ctx, mut memory) = x86();
    ctx.shared.borrow_mut().last_error = 0;
    let import = ImportName::ByName("EnumCalendarInfoW".into());
    let outcome = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &import, &Args::narrow(&[0, 0x409, 1, 4]), 0).unwrap();
    assert_eq!((outcome.value, ctx.shared.borrow().last_error), (0, 87));
}

#[test]
fn enum_calendar_info_ex_ex_names_the_locale() {
    // (callback, locale name, calendar, reserved, type, lparam): NULL is
    // the user's locale, with both of its calendars.
    let (ctx, sparse) = x64();
    let mut memory = Enumerating { memory: sparse, wide: true, seen: Vec::new(), stop: 99 };
    assert_eq!(super::super::call(&ctx, &mut memory, "EnumCalendarInfoExEx", &[CALLBACK, 0, 0xFFFF_FFFF, 0, 4, 0x77]).unwrap().wide, Some(1));
    assert_eq!(memory.seen, ["[1:A.D.]", "[2:A.D.]"]);
}
