//! Floating-point numbers in the locale's decimal point (#2924): the lines
//! Windows answered `scripts/windows-oracle/locale2924n.cpp` with
//! (testdata/locale2924-windows.txt), replayed in a 32-bit and a 64-bit
//! program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const KEPT: &str = include_str!("testdata/locale2924-windows.txt");

const UCRT: &str = "ucrtbase.dll";
const MSVCRT: &str = "msvcrt.dll";

/// Where the tests' texts and results are.
const NAME: u64 = 0x2000;
const TEXT: u64 = 0x2100;
const FORMAT: u64 = 0x2400;
const LIST: u64 = 0x2600;
const END: u64 = 0x2700;
const OUT: u64 = 0x2800;
const COUNT: u64 = 0x2900;
const BUFFER: u64 = 0x3000;

struct Threads {
    memory: Sparse,
    thread: u32,
    /// What XMM0 was last given, and what the XMM arguments hold.
    result: Option<u64>,
    xmm: u64,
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
    fn set_xmm0(&mut self, value: u64) {
        self.result = Some(value);
    }
    fn xmm(&mut self, _index: usize) -> u64 {
        self.xmm
    }
}

struct Program {
    ctx: ApiContext,
    m: Threads,
}

fn programs() -> [Program; 2] {
    [x86(), x64()].map(|(ctx, memory)| Program { ctx, m: Threads { memory, thread: 1, result: None, xmm: 0 } })
}

impl Program {
    fn wide64(&self) -> bool {
        self.m.memory.1 == 8
    }

    /// The call's integer result, or the double it gave.
    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> Option<u64> {
        let wide = self.wide64();
        self.m.result = None;
        self.ctx.shared.borrow_mut().fpu_result = None;
        let outcome = self.ctx.call(&mut self.m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0)?;
        let fpu = self.ctx.shared.borrow_mut().fpu_result.take();
        Some(fpu.map(f64::to_bits).or(self.m.result.take()).or(outcome.wide).unwrap_or(u64::from(outcome.value)))
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call_in(UCRT, name, args).unwrap_or_else(|| panic!("{name}"))
    }

    fn put(&mut self, at: u64, bytes: &[u8]) -> u64 {
        self.m.write_bytes_at(at, &[bytes, &[0]].concat()).unwrap();
        at
    }

    fn put_wide(&mut self, at: u64, bytes: &[u8]) -> u64 {
        let units: Vec<u8> = bytes.iter().chain(&[0]).flat_map(|&b| [b, 0]).collect();
        self.m.write_bytes_at(at, &units).unwrap();
        at
    }

    fn string(&mut self, at: u64) -> String {
        String::from_utf8_lossy(&super::cstr(&mut self.m, at)).into_owned()
    }

    fn u64_at(&mut self, at: u64) -> u64 {
        self.m.read_u64_at(at).unwrap()
    }

    fn pointer_at(&mut self, at: u64) -> u64 {
        if self.wide64() {
            self.u64_at(at)
        } else {
            u64::from(self.m.read_u32_at(at).unwrap())
        }
    }

    fn choose(&mut self, dll: &str, category: u64, name: &str) -> Option<String> {
        let at = self.put(NAME, name.as_bytes());
        let given = self.call_in(dll, "setlocale", &[category, at]).unwrap();
        (given != 0).then(|| self.string(given))
    }

    /// localeconv()'s decimal point and thousands separator, as bytes.
    fn numbers(&mut self, dll: &str) -> (Vec<u8>, Vec<u8>) {
        let conv = self.call_in(dll, "localeconv", &[]).unwrap();
        let size = u64::from(self.m.memory.1);
        let decimal = self.pointer_at(conv);
        let thousands = self.pointer_at(conv + size);
        (super::cstr(&mut self.m, decimal), super::cstr(&mut self.m, thousands))
    }

    /// `__stdio_common_*`'s first argument, the options, in its slots.
    fn stdio(&mut self, name: &str, rest: &[u64]) -> u64 {
        let mut args = vec![0; if self.wide64() { 1 } else { 2 }];
        args.extend_from_slice(rest);
        self.call(name, &args)
    }

    /// printf of one double into a buffer, narrow and wide, in `locale`.
    fn print(&mut self, format: &str, value: f64, locale: u64) -> (String, String) {
        self.m.write_bytes_at(LIST, &value.to_bits().to_le_bytes()).unwrap();
        let narrow = self.put(FORMAT, format.as_bytes());
        self.stdio("__stdio_common_vsprintf", &[BUFFER, 200, narrow, locale, LIST]);
        let first = self.string(BUFFER);
        let wide = self.put_wide(FORMAT, format.as_bytes());
        self.stdio("__stdio_common_vswprintf", &[BUFFER, 200, wide, locale, LIST]);
        let units = super::wstr(&mut self.m, BUFFER);
        (first, String::from_utf16_lossy(&units))
    }

    /// sscanf (or swscanf) of one field and `%n`: what it gave, the bits
    /// of the double and the count (-1: not written).
    fn scan(&mut self, input: &[u8], format: &str, wide: bool, locale: u64) -> (i32, u64, i32) {
        let (text, format, name) = if wide {
            (self.put_wide(TEXT, input), self.put_wide(FORMAT, format.as_bytes()), "__stdio_common_vswscanf")
        } else {
            (self.put(TEXT, input), self.put(FORMAT, format.as_bytes()), "__stdio_common_vsscanf")
        };
        self.m.write_bytes_at(OUT, &(-1f64).to_bits().to_le_bytes()).unwrap();
        self.m.write_bytes_at(COUNT, &(-1i32).to_le_bytes()).unwrap();
        let size = self.m.memory.1 as usize;
        let list = [&OUT.to_le_bytes()[..size], &COUNT.to_le_bytes()[..size]].concat();
        self.m.write_bytes_at(LIST, &list).unwrap();
        let given = self.stdio(name, &[text, u64::MAX >> if self.wide64() { 0 } else { 32 }, format, locale, LIST]);
        (given as u32 as i32, self.u64_at(OUT), self.m.read_u32_at(COUNT).unwrap() as i32)
    }

    /// strtod or its kin of `input`: the bits and the units taken.
    fn read(&mut self, dll: &str, name: &str, input: &[u8], locale: Option<u64>) -> Option<(u64, u64)> {
        let wide = name.contains("wcs") || name.contains("wto");
        let text = if wide { self.put_wide(TEXT, input) } else { self.put(TEXT, input) };
        self.m.write_bytes_at(END, &[0; 8]).unwrap();
        let mut args = vec![text];
        if name.contains("str") || name.contains("wcs") {
            args.push(END);
        }
        args.extend(locale);
        let bits = self.call_in(dll, name, &args)?;
        let end = self.pointer_at(END);
        let used = if end == 0 { 0 } else { (end - text) / if wide { 2 } else { 1 } };
        Some((bits, used))
    }

    fn atodbl(&mut self, dll: &str, input: &[u8]) -> (u64, u64) {
        let text = self.put(TEXT, input);
        let given = self.call_in(dll, "_atodbl", &[OUT, text]).unwrap();
        (given, self.u64_at(OUT))
    }

    fn atodbl_l(&mut self, dll: &str, input: &[u8], locale: u64) -> (u64, u64) {
        let text = self.put(TEXT, input);
        self.m.write_bytes_at(OUT, &[0xFF; 12]).unwrap();
        let given = self.call_in(dll, "_atodbl_l", &[OUT, text, locale]).unwrap();
        assert_eq!(self.m.read_bytes_at(OUT + 8, 4).unwrap(), [0xFF; 4]);
        (given, self.u64_at(OUT))
    }

    fn atoflt(&mut self, dll: &str, name: &str, input: &[u8], locale: Option<u64>) -> (u64, u64) {
        let text = self.put(TEXT, input);
        self.m.write_bytes_at(OUT, &[0xFF; 8]).unwrap();
        let mut args = vec![OUT, text];
        args.extend(locale);
        let given = self.call_in(dll, name, &args).unwrap();
        assert_eq!(self.m.read_bytes_at(OUT + 4, 4).unwrap(), [0xFF; 4]);
        let raw = self.m.read_u32_at(OUT).unwrap();
        (given, f64::from(f32::from_bits(raw)).to_bits())
    }

    fn atoldbl(&mut self, dll: &str, name: &str, input: &[u8], locale: Option<u64>) -> (u64, String) {
        let text = self.put(TEXT, input);
        self.m.write_bytes_at(OUT, &[0x5A; 12]).unwrap();
        let mut args = vec![OUT, text];
        args.extend(locale);
        let given = self.call_in(dll, name, &args).unwrap();
        let bytes = self.m.read_bytes_at(OUT, 12).unwrap();
        assert_eq!(&bytes[10..12], &[0x5A, 0x5A]);
        let hex: String = (0..10).rev().map(|k| format!("{:02X}", bytes[k])).collect();
        (given, hex)
    }
}

/// A kept `\xA0` as the byte.
fn unescaped(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\x") {
        out.extend_from_slice(&rest.as_bytes()[..at]);
        out.push(u8::from_str_radix(&rest[at + 2..at + 4], 16).unwrap());
        rest = &rest[at + 4..];
    }
    out.extend_from_slice(rest.as_bytes());
    out
}

/// The value of `key=` in a line: up to the next space.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
    line[at..].split(' ').next().unwrap()
}

/// `HEX` or `HEX/N`.
fn number(text: &str) -> (u64, u64) {
    let (bits, used) = text.split_once('/').unwrap_or((text, "0"));
    (u64::from_str_radix(bits, 16).unwrap(), used.parse().unwrap())
}

/// Equal bits, or both not a number (whose bits are not looked at here).
fn same(here: u64, windows: u64) -> bool {
    here == windows || (f64::from_bits(here).is_nan() && f64::from_bits(windows).is_nan())
}

/// The lines of a kind and locale: `P loc=de-DE ...`.
fn lines(prefix: &str) -> Vec<&'static str> {
    let found: Vec<&str> = KEPT.lines().filter(|line| line.starts_with(prefix)).collect();
    assert!(!found.is_empty(), "no lines {prefix}");
    found
}

fn input_of(line: &str, after: &str) -> Vec<u8> {
    let start = line.find("in=[").unwrap() + 4;
    let end = line.find(after).unwrap();
    unescaped(&line[start..end])
}

#[test]
fn the_readers_take_the_locales_decimal_point() {
    for mut p in programs() {
        for locale in ["C", "de-DE"] {
            assert!(p.choose(UCRT, 0, locale).is_some());
            for line in lines(&format!("P loc={locale} ")) {
                let input = input_of(line, "] strtod=");
                for name in ["strtod", "wcstod", "strtold", "wcstold", "strtof", "wcstof", "atof", "_wtof"] {
                    let key = if name == "_wtof" { "wtof" } else { name };
                    let (mut bits, used) = p.read(UCRT, name, &input, None).unwrap();
                    let (mut windows, taken) = number(field(line, key));
                    if name.ends_with('f') && name != "atof" && name != "_wtof" {
                        // (A float's bits, in XMM0 or EAX.)
                        bits = f64::from(f32::from_bits(bits as u32)).to_bits();
                        windows = f64::from(f64::from_bits(windows) as f32).to_bits();
                    }
                    assert!(same(bits, windows), "{name} {line}: {bits:016X}");
                    assert_eq!(used, taken, "{name} {line}");
                }
                let (given, bits) = p.atodbl(UCRT, &input);
                let (windows, result) = number(field(line, "atodbl"));
                assert!(same(bits, windows) && given == result, "_atodbl {line}: {bits:016X} {given}");
                let (given, bits) = p.atoflt(UCRT, "_atoflt", &input, None);
                let (windows, result) = number(field(line, "atoflt"));
                let windows = f64::from(f64::from_bits(windows) as f32).to_bits();
                assert!(same(bits, windows) && given == result, "_atoflt {line}: {bits:016X} {given}");
                let (given, hex) = p.atoldbl(UCRT, "_atoldbl", &input, None);
                assert_eq!(format!("{hex}/{given}"), field(line, "atoldbl"), "_atoldbl {line}");
                for (key, format, wide) in [("sscanf", "%lf%n", false), ("swscanf", "%lf%n", true), ("sg", "%lg", false)] {
                    let (given, bits, count) = p.scan(&input, format, wide, 0);
                    let mut windows = field(line, key).split(',');
                    assert_eq!(given, windows.next().unwrap().parse::<i32>().unwrap(), "{key} {line}");
                    assert!(same(bits, number(windows.next().unwrap()).0), "{key} {line}: {bits:016X}");
                    if let Some(taken) = windows.next() {
                        assert_eq!(count, taken.parse::<i32>().unwrap(), "{key} %n {line}");
                    }
                }
            }
        }
    }
}

const VALUES: [f64; 5] = [1234567.5, -0.25, 0.0, 1e-7, 3.0];

#[test]
fn the_writers_write_the_locales_decimal_point() {
    for mut p in programs() {
        for locale in ["C", "de-DE"] {
            assert!(p.choose(UCRT, 0, locale).is_some());
            for line in lines(&format!("F loc={locale} fmt=")) {
                let format = &line[line.find("fmt=[").unwrap() + 5..line.find("] ").unwrap()];
                if format.to_ascii_lowercase() == "%a" {
                    // (OTW cuts %a's zeros, the UCRT does not: the point
                    // alone is looked at.)
                    let (narrow, wide) = p.print(format, 1234567.5, 0);
                    let point = if locale == "C" { '.' } else { ',' };
                    assert!(narrow.contains(point) && wide == narrow, "{format}: {narrow}");
                    continue;
                }
                let mut here = format!("F loc={locale} fmt=[{format}]");
                for value in VALUES {
                    let (narrow, wide) = p.print(format, value, 0);
                    here += &format!(" {narrow}={wide}");
                }
                assert_eq!(here, line);
            }
        }
    }
}

#[test]
fn gcvt_writes_the_point_and_ecvt_none() {
    for mut p in programs() {
        for locale in ["C", "de-DE"] {
            assert!(p.choose(UCRT, 0, locale).is_some());
            for line in lines(&format!("G loc={locale} ")) {
                let bits = u64::from_str_radix(field(line, "v"), 16).unwrap();
                p.m.xmm = bits;
                let (low, high) = (bits & 0xFFFF_FFFF, bits >> 32);
                let args = if p.wide64() { vec![bits, 8, BUFFER] } else { vec![low, high, 8, BUFFER] };
                p.call("_gcvt", &args);
                assert_eq!(p.string(BUFFER), field(line, "gcvt"), "{line}");
                let args = if p.wide64() { vec![BUFFER, 64, bits, 3] } else { vec![BUFFER, 64, low, high, 3] };
                p.call("_gcvt_s", &args);
                assert_eq!(p.string(BUFFER), field(line, "gcvt_s"), "{line}");
            }
        }
    }
}

/// The part of an `L` line for one input: from `[input]` to the next.
fn part<'a>(line: &'a str, input: &str) -> &'a str {
    let at = line.find(&format!(" [{input}]")).unwrap();
    let rest = &line[at + 1..];
    &rest[..rest[1..].find(" [").map_or(rest.len(), |end| end + 1)]
}

#[test]
fn a_locale_object_reads_and_writes_its_own_point() {
    for mut p in programs() {
        for current in ["C", "de-DE"] {
            for line in lines(&format!("L loc={current} obj=")) {
                let object = field(line, "obj");
                assert!(p.choose(UCRT, 0, current).is_some());
                let locale = match object {
                    "current" => p.call("_get_current_locale", &[]),
                    "was-current-now-C" => {
                        let locale = p.call("_get_current_locale", &[]);
                        p.choose(UCRT, 0, "C");
                        locale
                    }
                    made => {
                        let (name, category) = made.split_once('/').unwrap();
                        let at = p.put(NAME, name.as_bytes());
                        p.call("_create_locale", &[category.parse().unwrap(), at])
                    }
                };
                assert_ne!(locale, 0, "{line}");
                // The NULL locale is the current one, not this one.
                let (narrow, wide) = p.print("%.2f", 2.5, locale);
                assert_eq!((narrow.as_str(), wide.as_str()), (field(line, "sprintf_l"), field(line, "swprintf_s_l")), "{line}");
                for input in ["1,5", "1.5"] {
                    let windows = part(line, input);
                    for name in ["_strtod_l", "_wcstod_l", "_strtold_l", "_wcstold_l", "_atof_l", "_wtof_l"] {
                        let key = if name == "_wtof_l" { "wtof_l" } else { name.trim_start_matches('_') };
                        let (bits, used) = p.read(UCRT, name, input.as_bytes(), Some(locale)).unwrap();
                        let (expected, taken) = number(field(windows, key));
                        assert_eq!(bits, expected, "{name} {input} {line}");
                        if field(windows, key).contains('/') {
                            assert_eq!(used, taken, "{name} {input} {line}");
                        }
                    }
                    let (given, bits) = p.atodbl_l(UCRT, input.as_bytes(), locale);
                    assert_eq!((given, bits), (0, number(field(windows, "atodbl_l")).0), "_atodbl_l {input} {line}");
                    let (given, bits) = p.atoflt(UCRT, "_atoflt_l", input.as_bytes(), Some(locale));
                    assert_eq!((given, bits), (0, number(field(windows, "atoflt_l")).0), "_atoflt_l {input} {line}");
                    let (given, hex) = p.atoldbl(UCRT, "_atoldbl_l", input.as_bytes(), Some(locale));
                    let want_ld = if number(field(windows, "atodbl_l")).0 == 1.5f64.to_bits() {
                        "3FFFC000000000000000"
                    } else {
                        "3FFF8000000000000000"
                    };
                    assert_eq!((given, hex.as_str()), (0, want_ld), "_atoldbl_l {input} {line}");
                    let (_, bits, _) = p.scan(input.as_bytes(), "%lf", false, locale);
                    assert_eq!(bits, number(field(windows, "sscanf_l")).0, "sscanf_l {input} {line}");
                }
                p.call("_free_locale", &[locale]);
            }
        }
    }
}

#[test]
fn a_point_or_a_sign_alone_is_the_end_of_the_input() {
    for mut p in programs() {
        for line in lines("S loc=") {
            assert!(p.choose(UCRT, 0, field(line, "loc")).is_some());
            let input = input_of(line, "] sscanf=");
            let (given, ..) = p.scan(&input, "%lf%n", false, 0);
            assert_eq!(given, field(line, "sscanf").split(',').next().unwrap().parse::<i32>().unwrap(), "{line}");
        }
    }
}

#[test]
fn msvcrt_reads_and_writes_the_point_too() {
    for mut p in programs() {
        assert!(p.choose(MSVCRT, 0, "German").is_some());
        for line in lines("MP loc=German ") {
            let input = input_of(line, "] strtod=");
            // (MSVCRT reads no hexadecimal number and no "inf", which the
            // locale has no part in.)
            if input.starts_with(b"0x") || input == b"inf" || input == b"nan" {
                continue;
            }
            for name in ["strtod", "atof"] {
                let (bits, used) = p.read(MSVCRT, name, &input, None).unwrap();
                let (windows, taken) = number(field(line, name));
                assert_eq!(bits, windows, "{name} {line}");
                if name == "strtod" {
                    assert_eq!(used, taken, "{name} {line}");
                }
            }
            let (given, bits) = p.atodbl(MSVCRT, &input);
            let (result, windows) = field(line, "atodbl").split_once(',').unwrap();
            assert_eq!((given, bits), (result.parse().unwrap(), number(windows).0), "_atodbl {line}");
        }
        p.put(FORMAT, b"%.2f");
        let [low, high] = [2.5f64.to_bits() & 0xFFFF_FFFF, 2.5f64.to_bits() >> 32];
        let args = if p.wide64() { vec![BUFFER, FORMAT, 2.5f64.to_bits()] } else { vec![BUFFER, FORMAT, low, high] };
        p.call_in(MSVCRT, "sprintf", &args).unwrap();
        assert_eq!(p.string(BUFFER), "2,50");
        let bits = 1234.5f64.to_bits();
        p.m.xmm = bits;
        let args = if p.wide64() { vec![bits, 8, BUFFER] } else { vec![bits & 0xFFFF_FFFF, bits >> 32, 8, BUFFER] };
        p.call_in(MSVCRT, "_gcvt", &args).unwrap();
        assert_eq!(p.string(BUFFER), "1234,5");
    }
}

#[test]
fn msvcrt_takes_the_names_windows_msvcrt_takes() {
    for mut p in programs() {
        for line in lines("N [") {
            let name = &line[3..line.find("] ret=").unwrap()];
            let expected = &line[line.find("ret=[").unwrap() + 5..line.find("] dp=").unwrap()];
            p.choose(MSVCRT, 0, "C");
            let given = p.choose(MSVCRT, 0, name);
            assert_eq!(given.as_deref().unwrap_or("NULL"), expected, "{line}");
            let (decimal, thousands) = p.numbers(MSVCRT);
            assert_eq!(decimal, field(line, "dp").as_bytes(), "{line}");
            assert_eq!(thousands, unescaped(line.split(" ts=").nth(1).unwrap()), "{line}");
        }
    }
}

#[test]
fn the_narrow_separator_is_in_lc_ctypes_conversion() {
    for mut p in programs() {
        for line in lines("C loc=") {
            let (ctype, numeric) = field(line, "loc").split_once('+').unwrap();
            p.choose(UCRT, 0, "C");
            assert!(p.choose(UCRT, 2, ctype).is_some(), "{line}");
            assert!(p.choose(UCRT, 4, numeric).is_some(), "{line}");
            let (decimal, thousands) = p.numbers(UCRT);
            assert_eq!(decimal, field(line, "dp").as_bytes(), "{line}");
            assert_eq!(thousands, unescaped(field(line, "ts")), "{line}");
        }
    }
}

#[test]
fn a_program_that_chose_no_locale_sees_the_point() {
    // Another program's locale is not this one's.
    let [mut other, _] = programs();
    assert!(other.choose(UCRT, 0, "de-DE").is_some());
    for mut p in programs() {
        assert_eq!(p.print("%.2f", 2.5, 0), ("2.50".into(), "2.50".into()));
        assert_eq!(p.read(UCRT, "strtod", b"1.5", None), Some((1.5f64.to_bits(), 3)));
        assert_eq!(p.read(UCRT, "strtod", b"1,5", None), Some((1f64.to_bits(), 1)));
        assert_eq!(p.scan(b"1.5", "%lf%n", false, 0), (1, 1.5f64.to_bits(), 3));
    }
}

#[test]
fn a_threads_own_locale_has_its_own_point() {
    for mut p in programs() {
        p.call("_configthreadlocale", &[1]);
        assert!(p.choose(UCRT, 4, "de-DE").is_some());
        assert_eq!(p.print("%.2f", 2.5, 0).0, "2,50");
        p.m.thread = 2;
        assert_eq!(p.print("%.2f", 2.5, 0).0, "2.50");
        p.m.thread = 1;
    }
}

#[test]
fn atoflt_atoldbl_and_the_l_forms_cover_range_null_locale_and_exports() {
    const CONVERT: &str = "api-ms-win-crt-convert-l1-1-0.dll";
    for mut p in programs() {
        // NULL locale uses the current locale.
        assert!(p.choose(UCRT, 0, "de-DE").is_some());
        assert_eq!(p.atodbl_l(UCRT, b"1,5", 0), (0, 1.5f64.to_bits()));
        assert_eq!(p.atoflt(UCRT, "_atoflt_l", b"1,5", Some(0)), (0, 1.5f64.to_bits()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl_l", b"1,5", Some(0)), (0, "3FFFC000000000000000".into()));
        assert!(p.choose(UCRT, 0, "C").is_some());

        // Range codes: 3 (_OVERFLOW), 4 (_UNDERFLOW), 0 otherwise.
        assert_eq!(p.atoflt(UCRT, "_atoflt", b"1e50", None), (3, f64::INFINITY.to_bits()));
        assert_eq!(p.atoflt(UCRT, "_atoflt", b"-1e50", None), (3, f64::NEG_INFINITY.to_bits()));
        assert_eq!(p.atoflt(UCRT, "_atoflt", b"1e-50", None), (4, 0.0f64.to_bits()));
        assert_eq!(p.atoflt(UCRT, "_atoflt", b"-1e-50", None), (4, (-0.0f64).to_bits()));
        assert_eq!(p.atoflt(UCRT, "_atoflt", b"1.4e-45", None).0, 0);
        assert_eq!(p.atodbl_l(UCRT, b"1e400", 0), (3, f64::INFINITY.to_bits()));
        assert_eq!(p.atodbl_l(UCRT, b"1e-400", 0), (4, 0.0f64.to_bits()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"1e5000", None), (3, "7FFF8000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"-1e5000", None), (3, "FFFF8000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"1e-5000", None), (4, "00000000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"-1e-5000", None), (4, "80000000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"0x1p20000", None), (3, "7FFF8000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"0x1p-20000", None), (4, "00000000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"-0", None), (0, "80000000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"0xz", None), (0, "00000000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"1d2", None), (0, "3FFF8000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_atoldbl", b"-inf", None), (0, "FFFF0000000000000000".into()));

        // `_o_` aliases, the convert API set, and MSVCRT's exported subset.
        assert_eq!(p.atoflt(CONVERT, "_atoflt", b"2.5", None), (0, 2.5f64.to_bits()));
        assert_eq!(p.atoflt(UCRT, "_o__atoflt", b"2.5", None), (0, 2.5f64.to_bits()));
        assert_eq!(p.atoflt(UCRT, "_o__atoflt_l", b"2.5", Some(0)), (0, 2.5f64.to_bits()));
        let at = p.put(TEXT, b"2.5");
        assert_eq!(p.call_in(UCRT, "_o__atodbl_l", &[OUT, at, 0]), Some(0));
        assert_eq!(p.u64_at(OUT), 2.5f64.to_bits());
        assert_eq!(p.atoldbl(UCRT, "_o__atoldbl", b"2.5", None), (0, "4000A000000000000000".into()));
        assert_eq!(p.atoldbl(UCRT, "_o__atoldbl_l", b"2.5", Some(0)), (0, "4000A000000000000000".into()));
        assert_eq!(p.atodbl_l(MSVCRT, b"2.5", 0), (0, 2.5f64.to_bits()));
        assert_eq!(p.atoflt(MSVCRT, "_atoflt_l", b"2.5", Some(0)), (0, 2.5f64.to_bits()));
        assert_eq!(p.atoldbl(MSVCRT, "_atoldbl", b"2.5", None), (0, "4000A000000000000000".into()));
        assert_eq!(p.atoldbl(MSVCRT, "_atoldbl_l", b"2.5", Some(0)), (0, "4000A000000000000000".into()));

        // Invalid parameters with a handler set: NULL out gives 1, NULL text zeroes out and gives 0.
        let mut q = super::invalid2424_tests::Program::new(p.wide64(), super::invalid2424_tests::Runtime::Ucrt);
        q.value("_set_invalid_parameter_handler", &[super::invalid2424_tests::HANDLER]);
        let str_at = q.literal(b"1.5\0");
        for (name, width, locale) in [
            ("_atoflt", 4usize, false),
            ("_atoflt_l", 4, true),
            ("_atodbl_l", 8, true),
            ("_atoldbl", 10, false),
            ("_atoldbl_l", 10, true),
        ] {
            q.m.runs = 0;
            q.set_errno(0);
            let args: Vec<u64> = if locale { vec![0, str_at, 0] } else { vec![0, str_at] };
            assert_eq!(q.value(name, &args), 1, "{name} NULL out");
            assert_eq!((q.errno(), q.m.runs), (22, 1), "{name} NULL out errno");

            q.m.runs = 0;
            q.set_errno(0);
            q.m.write_bytes_at(OUT, &[0xCC; 12]).unwrap();
            let args: Vec<u64> = if locale { vec![OUT, 0, 0] } else { vec![OUT, 0] };
            assert_eq!(q.value(name, &args), 0, "{name} NULL text");
            assert_eq!((q.errno(), q.m.runs), (22, 1), "{name} NULL text errno");
            let after = q.m.read_bytes_at(OUT, 12).unwrap();
            assert!(after[..width].iter().all(|&b| b == 0), "{name} zeroed {width}");
            assert!(after[width..].iter().all(|&b| b == 0xCC), "{name} past {width}");
        }
    }
}

#[test]
fn atoflt_atoldbl_and_the_l_forms_take_high_pointers_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = crate::win32::nt6::testing::High::new();
    let decoy = [0xDDu8; 64];
    m.write_bytes_at(0x0020_0000, &decoy).unwrap();

    // Create a German locale below 4 GiB, then pass a high alias `(1 << 32) | de`
    // to verify a high pointer is not mistaken for the locale at its low half.
    let de_name = 0x8_0000_0000u64;
    m.write_bytes_at(de_name, b"de-DE\0").unwrap();
    let de = super::call(&ctx, &mut m, "_create_locale", &[0, de_name]).unwrap().wide.unwrap();
    assert!(de != 0 && de < 1 << 32);
    let high_alias = (1u64 << 32) | de;

    for base in [0x8_0000_0100u64, 0x1_0020_0000u64] {
        let text = base;
        let out = base + 0x20;
        m.write_bytes_at(text, b"1,5\0").unwrap();

        assert_eq!(super::call(&ctx, &mut m, "_atoflt", &[out, text]).unwrap().wide, Some(0));
        assert_eq!(m.read_u32_at(out).unwrap(), 1.0f32.to_bits());

        assert_eq!(super::call(&ctx, &mut m, "_atoflt_l", &[out, text, de]).unwrap().wide, Some(0));
        assert_eq!(m.read_u32_at(out).unwrap(), 1.5f32.to_bits());
        assert_eq!(super::call(&ctx, &mut m, "_atoflt_l", &[out, text, high_alias]).unwrap().wide, Some(0));
        assert_eq!(m.read_u32_at(out).unwrap(), 1.0f32.to_bits());

        assert_eq!(super::call(&ctx, &mut m, "_atodbl_l", &[out, text, de]).unwrap().wide, Some(0));
        assert_eq!(m.read_u64_at(out).unwrap(), 1.5f64.to_bits());
        assert_eq!(super::call(&ctx, &mut m, "_atodbl_l", &[out, text, high_alias]).unwrap().wide, Some(0));
        assert_eq!(m.read_u64_at(out).unwrap(), 1.0f64.to_bits());

        assert_eq!(super::call(&ctx, &mut m, "_atoldbl", &[out, text]).unwrap().wide, Some(0));
        assert_eq!(m.read_bytes_at(out, 10).unwrap(), [0, 0, 0, 0, 0, 0, 0, 0x80, 0xFF, 0x3F]);

        assert_eq!(super::call(&ctx, &mut m, "_atoldbl_l", &[out, text, de]).unwrap().wide, Some(0));
        assert_eq!(m.read_bytes_at(out, 10).unwrap(), [0, 0, 0, 0, 0, 0, 0, 0xC0, 0xFF, 0x3F]);
        assert_eq!(super::call(&ctx, &mut m, "_atoldbl_l", &[out, text, high_alias]).unwrap().wide, Some(0));
        assert_eq!(m.read_bytes_at(out, 10).unwrap(), [0, 0, 0, 0, 0, 0, 0, 0x80, 0xFF, 0x3F]);
    }

    assert_eq!(m.read_bytes_at(0x0020_0000, 64).unwrap(), decoy, "decoy untouched");
    let low_written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(low_written.is_empty(), "low 64 KiB untouched: {low_written:x?}");
    super::call(&ctx, &mut m, "_free_locale", &[de]).unwrap();
}
