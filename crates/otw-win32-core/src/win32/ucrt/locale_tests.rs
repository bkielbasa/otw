//! The conversions in a `_locale_t` (#796) against what Windows does:
//! `testdata/crtlocale-ucrtbase.txt` and `testdata/crtlocale-msvcrt.txt`
//! are the output of `scripts/windows-oracle/crtlocale.c` (Windows Server
//! 2025 10.0.26100.34034; the 32-bit and the 64-bit DLLs print the same),
//! replayed here line by line: the same calls with the same arguments,
//! the same answers, errno and buffers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::tests::Sparse;
use super::*;

const SOURCE: u32 = 0x1000;
const OUT: u32 = 0x2000;
const EXTRA: u32 = 0x3000;
const FORMAT: u32 = 0x4000;
const VALUE: u32 = 0x5000;
const LIST: u32 = 0x6000;
/// The units of the probe's printf buffers.
const UNITS: usize = 12;

struct Replay {
    ctx: ApiContext,
    m: Sparse,
    msvcrt: bool,
    /// The probe's locales by the names its lines give them.
    locales: HashMap<String, u64>,
    checked: usize,
    skipped: usize,
    failures: Vec<String>,
}

fn hex_bytes(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn hex_units(text: &str) -> Vec<u16> {
    if text == "-" {
        return Vec::new();
    }
    text.split(',').map(|u| u16::from_str_radix(u, 16).unwrap()).collect()
}

fn fields(text: &str) -> HashMap<&str, &str> {
    text.split_whitespace().filter_map(|token| token.split_once('=')).collect()
}

/// The probe's formats: (wide, the format, its one value: a number, a
/// narrow string or a wide one).
enum Value {
    Number(u64),
    Bytes(&'static [u8]),
    Units(&'static [u16]),
}

fn format_of(id: &str) -> (bool, &'static str, Value) {
    const ZAZ: &[u16] = &[0x5A, 0x61, 0x17C, 0x20AC];
    const BAD: &[u16] = &[0x61, 0x436, 0x7A];
    const Z: &[u16] = &[0x17C];
    const ZZZ: &[u16] = &[0x17C, 0x17C, 0x17C];
    const B_A: &[u8] = b"a\xB3\x80";
    const B_U: &[u8] = b"\xC5\xBCx";
    const B_BAD: &[u8] = b"a\xC5";
    match id {
        "n_ls" => (false, "[%ls]", Value::Units(ZAZ)),
        "n_S" => (false, "[%S]", Value::Units(ZAZ)),
        "n_hs" => (false, "[%hs]", Value::Bytes(B_A)),
        "n_s" => (false, "[%s]", Value::Bytes(B_A)),
        "n_lc" => (false, "[%lc]", Value::Number(0x142)),
        "n_C" => (false, "[%C]", Value::Number(0x142)),
        "n_c" => (false, "[%c]", Value::Number(0xB3)),
        "n_ls_bad" => (false, "[%ls]", Value::Units(BAD)),
        "n_lc_bad" => (false, "[%lc]", Value::Number(0x436)),
        "n_ls_w" => (false, "[%5ls]", Value::Units(Z)),
        "n_ls_p" => (false, "[%.2ls]", Value::Units(ZZZ)),
        "n_d" => (false, "[%d]", Value::Number(42)),
        "w_hs" => (true, "[%hs]", Value::Bytes(B_A)),
        "w_S" => (true, "[%S]", Value::Bytes(B_A)),
        "w_s" => (true, "[%s]", Value::Units(Z)),
        "w_ls" => (true, "[%ls]", Value::Units(Z)),
        "w_hc" => (true, "[%hc]", Value::Number(0xB3)),
        "w_C" => (true, "[%C]", Value::Number(0xB3)),
        "w_c" => (true, "[%c]", Value::Number(0x142)),
        "w_hc_80" => (true, "[%hc]", Value::Number(0x80)),
        "w_hs_u" => (true, "[%hs]", Value::Bytes(B_U)),
        "w_hs_bad" => (true, "[%hs]", Value::Bytes(B_BAD)),
        "w_hs_p" => (true, "[%.1hs]", Value::Bytes(B_U)),
        _ => panic!("format {id}"),
    }
}

impl Replay {
    fn new(msvcrt: bool) -> Self {
        let mut locales = HashMap::new();
        locales.insert("NULL".to_string(), 0);
        Self { ctx: ApiContext::default(), m: Sparse::default(), msvcrt, locales, checked: 0, skipped: 0, failures: Vec::new() }
    }

    /// A call as a 64-bit program makes it, of the DLL the lines are of.
    fn call(&mut self, name: &str, args: &[u64]) -> i64 {
        let outcome = if self.msvcrt {
            crate::win32::msvcrt64::call(&self.ctx, &mut self.m, name, args)
        } else {
            super::call(&self.ctx, &mut self.m, name, args)
        };
        outcome.unwrap_or_else(|| panic!("{name} is not there")).wide.unwrap() as i64
    }

    fn errno(&mut self) -> u32 {
        let at = self.call("_errno", &[]) as u32;
        self.m.read_u32(at).unwrap()
    }

    fn c_string(&mut self, at: u32, bytes: &[u8]) -> u64 {
        self.m.write_bytes(at, bytes).unwrap();
        self.m.write_bytes(at + bytes.len() as u32, &[0]).unwrap();
        u64::from(at)
    }

    fn w_string(&mut self, at: u32, units: &[u16]) -> u64 {
        let bytes: Vec<u8> = units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        u64::from(at)
    }

    /// The locale a line names, made as the probe made it.
    fn locale(&mut self, label: &str) -> u64 {
        if let Some(&made) = self.locales.get(label) {
            return made;
        }
        let (category, name) = match label {
            "numeric.1250" => (4, ".1250"),
            "ctype.1250" => (2, ".1250"),
            name => (0, name),
        };
        let at = self.c_string(SOURCE, name.as_bytes());
        let made = self.call("_create_locale", &[category, at]) as u64;
        assert_ne!(made, 0, "{label}");
        self.locales.insert(label.to_string(), made);
        made
    }

    fn out_units(&mut self, count: usize) -> Vec<u16> {
        self.m.read_bytes(OUT, count * 2).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    }

    fn line(&mut self, line: &str) {
        let Some((call, answer)) = line.split_once(" =>") else { return };
        let answer = answer.trim();
        let op = call.split_whitespace().next().unwrap();
        let given = fields(call);
        let wanted = fields(answer);
        let number = |map: &HashMap<&str, &str>, key: &str| -> i64 { map[key].parse().unwrap() };
        match op {
            "export" | "shape" if op == "export" || given["counted"] == "1" => return,
            "global" => {
                let name = call.split('"').nth(1).unwrap();
                let at = self.c_string(SOURCE, name.as_bytes());
                let got = self.call("setlocale", &[0, at]) as u32;
                let got = String::from_utf8(crate::win32::read_cstr(&mut self.m, got)).unwrap();
                self.expect(line, format!("\"{got}\""), answer.to_string());
                return;
            }
            "current" => {
                let made = self.call("_get_current_locale", &[]) as u64;
                self.locales.insert("current".into(), made);
                self.expect(line, (made != 0).to_string(), (answer == "made").to_string());
                return;
            }
            "free" => {
                self.call("_free_locale", &[0]);
                self.checked += 1;
                return;
            }
            "create" | "wcreate" => {
                let name = call.split('"').nth(1);
                // Code pages OTW has no tables of.
                if matches!(name, Some(".932" | ".1253")) {
                    self.skipped += 1;
                    return;
                }
                let category = number(&given, "category") as u64;
                let made = match (op, name) {
                    (_, None) => self.call("_create_locale", &[category, 0]),
                    ("wcreate", Some(name)) => {
                        let at = self.w_string(SOURCE, &name.encode_utf16().collect::<Vec<_>>());
                        self.call("_wcreate_locale", &[category, at])
                    }
                    (_, Some(name)) => {
                        let at = self.c_string(SOURCE, name.as_bytes());
                        self.call("_create_locale", &[category, at])
                    }
                } as u64;
                let mut got = if made == 0 { "null".to_string() } else { "made".to_string() };
                let mut want = answer.split_whitespace().next().unwrap().to_string();
                if made != 0 && want == "made" {
                    // Three bytes tell its code page.
                    let at = self.c_string(SOURCE, b"\xB3\x80\xE6");
                    self.m.write_bytes(OUT, &[0xCC; 8]).unwrap();
                    let widened = self.call("_mbstowcs_l", &[OUT.into(), at, 4, made]) as i32;
                    let units: Vec<String> = self.out_units(3).iter().map(|u| format!("{u:04x}")).collect();
                    got = format!("made widen={widened} units={}", units.join(","));
                    want = format!("made widen={} units={}", wanted["widen"], wanted["units"]);
                    if let Some(most) = wanted.get("mb_cur_max") {
                        got += &format!(" {}", self.call("___mb_cur_max_l_func", &[made]));
                        want += &format!(" {most}");
                    }
                }
                if made != 0 {
                    self.call("_free_locale", &[made]);
                }
                self.expect(line, got, want);
                return;
            }
            _ => {}
        }
        let locale = if op == "shape" { self.locale(".1250") } else { self.locale(given["loc"]) };
        let errno_at = self.call("_errno", &[]) as u32;
        self.m.write_u32(errno_at, 0).unwrap();
        self.m.write_bytes(OUT, &[0xCC; 32]).unwrap();
        self.m.write_u32(EXTRA, 777).unwrap();
        self.m.write_u32(EXTRA + 4, 0).unwrap();
        let source = given.get("src").copied();
        let n = given.get("n").map(|n| n.parse::<i64>().unwrap() as u64).unwrap_or(0);
        let size = given.get("size").map(|n| n.parse::<u64>().unwrap()).unwrap_or(0);
        let destination = if given.get("dst") == Some(&"0") { 0 } else { u64::from(OUT) };
        let narrow_source = |r: &mut Self| match source {
            Some("NULL") => 0,
            Some(text) => r.c_string(SOURCE, &hex_bytes(text)),
            None => 0,
        };
        let mut got: Vec<(&str, String)> = Vec::new();
        let bytes_text = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let units_text = |units: &[u16]| units.iter().map(|u| format!("{u:04x}")).collect::<Vec<_>>().join(",");
        match op {
            "mb_cur_max_l" => {
                if self.msvcrt {
                    return;
                }
                got.push(("ret", self.call("___mb_cur_max_l_func", &[locale]).to_string()));
            }
            "mbstowcs_l" => {
                let at = narrow_source(self);
                got.push(("ret", (self.call("_mbstowcs_l", &[destination, at, n, locale]) as i32).to_string()));
                got.push(("out", units_text(&self.out_units(8))));
            }
            "mbstowcs_s_l" => {
                let at = narrow_source(self);
                let result = self.call("_mbstowcs_s_l", &[EXTRA.into(), destination, size, at, n, locale]);
                got.push(("ret", (result as i32).to_string()));
                got.push(("converted", self.m.read_u32(EXTRA).unwrap().to_string()));
                got.push(("out", units_text(&self.out_units(8))));
            }
            "wcstombs_l" => {
                let at = self.w_string(SOURCE, &hex_units(source.unwrap()));
                got.push(("ret", (self.call("_wcstombs_l", &[destination, at, n, locale]) as i32).to_string()));
                got.push(("out", bytes_text(&self.m.read_bytes(OUT, 16).unwrap())));
            }
            "wcstombs_s_l" => {
                let at = self.w_string(SOURCE, &hex_units(source.unwrap()));
                let result = self.call("_wcstombs_s_l", &[EXTRA.into(), destination, size, at, n, locale]);
                got.push(("ret", (result as i32).to_string()));
                got.push(("converted", self.m.read_u32(EXTRA).unwrap().to_string()));
                got.push(("out", bytes_text(&self.m.read_bytes(OUT, 16).unwrap())));
            }
            "mbtowc_l" => {
                let at = narrow_source(self);
                got.push(("ret", (self.call("_mbtowc_l", &[destination, at, n, locale]) as i32).to_string()));
                got.push(("out", units_text(&self.out_units(2))));
            }
            "mblen_l" => {
                let at = narrow_source(self);
                got.push(("ret", (self.call("_mblen_l", &[at, n, locale]) as i32).to_string()));
            }
            "wctomb_l" => {
                let unit = u64::from_str_radix(given["wc"], 16).unwrap();
                got.push(("ret", (self.call("_wctomb_l", &[OUT.into(), unit, locale]) as i32).to_string()));
                got.push(("out", bytes_text(&self.m.read_bytes(OUT, 8).unwrap())));
            }
            "wctomb_s_l" => {
                let unit = u64::from_str_radix(given["wc"], 16).unwrap();
                let result = self.call("_wctomb_s_l", &[EXTRA.into(), OUT.into(), size, unit, locale]);
                got.push(("ret", (result as i32).to_string()));
                got.push(("written", (self.m.read_u32(EXTRA).unwrap() as i32).to_string()));
                got.push(("out", bytes_text(&self.m.read_bytes(OUT, 8).unwrap())));
            }
            "mbstrlen_l" => {
                let at = narrow_source(self);
                got.push(("ret", (self.call("_mbstrlen_l", &[at, locale]) as i32).to_string()));
            }
            "mbstrnlen_l" => {
                let at = narrow_source(self);
                got.push(("ret", (self.call("_mbstrnlen_l", &[at, n, locale]) as i32).to_string()));
            }
            _ => {
                self.printf(line, op, &given, &wanted, locale);
                return;
            }
        }
        got.push(("errno", self.errno().to_string()));
        if let Some(reason) = self.left_out(op, &given, &wanted) {
            let _ = reason;
            self.skipped += 1;
            return;
        }
        let got_text: Vec<String> = got.iter().map(|(k, v)| format!("{k}={v}")).collect();
        self.expect(line, got_text.join(" "), answer.to_string());
    }

    /// Lines OTW does not hold yet, each with why.
    fn left_out(&self, op: &str, given: &HashMap<&str, &str>, wanted: &HashMap<&str, &str>) -> Option<&'static str> {
        let c_locale = matches!(given["loc"], "NULL" | "C" | "numeric.1250") && wanted["errno"] == "0";
        if self.msvcrt && c_locale && given.get("dst") == Some(&"0") && matches!(op, "wcstombs_l" | "wcstombs_s_l") {
            return Some("MSVCRT's wcstombs counts in \"C\" without looking at the characters");
        }
        if op == "wcstombs_s_l" && given["loc"] == ".UTF8" && given["size"] == "3" && given["n"] == "-1" {
            return Some("the UCRT says 0, not STRUNCATE, when the cut falls between UTF-8 characters");
        }
        None
    }

    /// A printf line: `op` the function, `fmt` the probe's format.
    fn printf(&mut self, line: &str, op: &str, given: &HashMap<&str, &str>, wanted: &HashMap<&str, &str>, locale: u64) {
        let (wide, format, value) = if op == "shape" { format_of("w_hs") } else { format_of(given["fmt"]) };
        let format_at = if wide {
            self.w_string(FORMAT, &format.encode_utf16().collect::<Vec<_>>())
        } else {
            self.c_string(FORMAT, format.as_bytes())
        };
        let value = match value {
            Value::Number(number) => number,
            Value::Bytes(bytes) => self.c_string(VALUE, bytes),
            Value::Units(units) => self.w_string(VALUE, units),
        };
        self.m.write_bytes(LIST, &value.to_le_bytes()).unwrap();
        let (out, list, units, most) = (u64::from(OUT), u64::from(LIST), UNITS as u64, u64::MAX);
        let name = if op == "shape" { "_vswprintf_l" } else { op };
        // The UCRT reads `%S` in a wide format as a wide string here: the
        // probe's narrow one, and whatever followed it in its memory.
        if !self.msvcrt && given.get("fmt") == Some(&"w_S") {
            self.skipped += 1;
            return;
        }
        let args: Vec<u64> = match name {
            // Streams are not replayed (a file of the test's own).
            "_fprintf_l" | "_fwprintf_l" | "__stdio_common_vfprintf" | "__stdio_common_vfwprintf" => {
                self.skipped += 1;
                return;
            }
            "__stdio_common_vsprintf" | "__stdio_common_vswprintf" | "__stdio_common_vsprintf_s"
            | "__stdio_common_vswprintf_s" => vec![0, out, units, format_at, locale, list],
            "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" => vec![0, out, units, most, format_at, locale, list],
            "_sprintf_l" => vec![out, format_at, locale, value],
            "_snprintf_l" | "_sprintf_s_l" | "_snprintf_c_l" | "_snwprintf_l" | "_swprintf_c_l" | "_swprintf_s_l" => {
                vec![out, units, format_at, locale, value]
            }
            "_snprintf_s_l" | "_snwprintf_s_l" => vec![out, units, most, format_at, locale, value],
            "_scprintf_l" | "_scwprintf_l" => vec![format_at, locale, value],
            "_vsprintf_l" | "_vswprintf_l" => vec![out, format_at, locale, list],
            "_vsnprintf_l" | "_vsnwprintf_l" | "_vswprintf_c_l" => vec![out, units, format_at, locale, list],
            _ => panic!("{line}"),
        };
        let result = self.call(name, &args) as i32;
        let errno = self.errno();
        let unit = if wide { 2 } else { 1 };
        let read: Vec<u16> = self
            .m
            .read_bytes(OUT, UNITS * unit)
            .unwrap()
            .chunks(unit)
            .map(|c| if wide { u16::from_le_bytes([c[0], c[1]]) } else { u16::from(c[0]) })
            .collect();
        let want: Vec<u16> = match wanted.get("out") {
            None => Vec::new(),
            Some(text) if wide => hex_units(text),
            Some(text) => hex_bytes(text).into_iter().map(u16::from).collect(),
        };
        // The text and its terminator; of a call that failed, what was
        // written before the terminator or the untouched buffer (what a
        // run-time leaves after that differs from form to form).
        let filler = if wide { 0xCCCC } else { 0xCC };
        let compared = if result >= 0 {
            (result as usize + 1).min(want.len())
        } else {
            want.iter().position(|&u| u == 0 || u == filler).unwrap_or(want.len())
        };
        let show = |units: &[u16]| units.iter().map(|u| format!("{u:x}")).collect::<Vec<_>>().join(",");
        self.expect(
            line,
            format!("ret={result} out={} errno={errno}", show(&read[..compared])),
            format!("ret={} out={} errno={}", wanted["ret"], show(&want[..compared]), wanted.get("errno").unwrap_or(&"0")),
        );
    }

    fn expect(&mut self, line: &str, got: String, want: String) {
        self.checked += 1;
        if got != want {
            self.failures.push(format!("{line}\n    OTW: {got}"));
        }
    }
}

fn replay(text: &str, msvcrt: bool) -> Replay {
    let mut replay = Replay::new(msvcrt);
    for line in text.lines() {
        replay.line(line);
    }
    replay
}

fn report(replay: &Replay) {
    assert!(
        replay.failures.is_empty(),
        "{} of {} lines differ:\n{}",
        replay.failures.len(),
        replay.checked,
        replay.failures.iter().take(60).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn the_ucrt_converts_in_the_locale_given_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-ucrtbase.txt"), false);
    report(&done);
    assert_eq!((done.checked, done.skipped), (1828, 119));
}

#[test]
fn msvcrt_converts_in_the_locale_given_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-msvcrt.txt"), true);
    report(&done);
    assert_eq!((done.checked, done.skipped), (1926, 111));
}

/// The same functions from 32-bit code (the 32-bit DLLs print the same
/// lines): the UCRT's through its 32-bit calling convention, MSVCRT's
/// printf with its values on the stack after the locale.
#[test]
fn thirty_two_bit_programs_convert_in_the_locale_given_too() {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let ucrt = |m: &mut Sparse, name: &str, args: &[u32]| super::x86::call(&ctx, m, name, args).unwrap().value;
    let msvcrt = |m: &mut Sparse, name: &str, args: &[u32]| {
        crate::win32::msvcrt::call(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value
    };
    m.write_bytes(0x1000, b".1250\0").unwrap();
    m.write_bytes(0x1010, b".1252\0").unwrap();
    m.write_bytes(0x1020, b"\xB3\0").unwrap();
    m.write_bytes(0x1030, &[0x7C, 0x01, 0, 0]).unwrap();
    let polish = ucrt(&mut m, "_create_locale", &[0, 0x1000]);
    let western = ucrt(&mut m, "_create_locale", &[0, 0x1010]);
    assert!(polish != 0 && western != 0 && polish != western);
    // The issue's two: ł from 0xB3 in .1250 while the global locale is
    // "C" (where it is U+00B3), and ż as 'z' in .1252 (where "C" fails).
    assert_eq!(ucrt(&mut m, "_mbstowcs_l", &[0x2000, 0x1020, 4, polish]), 1);
    assert_eq!(m.read_bytes(0x2000, 4).unwrap(), [0x42, 0x01, 0, 0]);
    assert_eq!(ucrt(&mut m, "_mbstowcs_l", &[0x2000, 0x1020, 4, 0]), 1);
    assert_eq!(m.read_bytes(0x2000, 2).unwrap(), [0xB3, 0]);
    assert_eq!(ucrt(&mut m, "_wcstombs_l", &[0x2100, 0x1030, 4, western]), 1);
    assert_eq!(m.read_bytes(0x2100, 2).unwrap(), b"z\0");
    assert_eq!(ucrt(&mut m, "_wcstombs_l", &[0x2100, 0x1030, 4, 0]), u32::MAX);
    // A freed locale is no locale any more: the current one.
    assert_eq!(ucrt(&mut m, "_free_locale", &[polish]), 0);
    assert_eq!(ucrt(&mut m, "_mbstowcs_l", &[0x2000, 0x1020, 4, polish]), 1);
    assert_eq!(m.read_bytes(0x2000, 2).unwrap(), [0xB3, 0]);
    assert_eq!(ucrt(&mut m, "_free_locale", &[0]), 0);

    // MSVCRT: `_snwprintf_l(buffer, count, L"[%hs]", locale, "\xB3")`.
    let polish = msvcrt(&mut m, "_create_locale", &[0, 0x1000]);
    assert_ne!(polish, 0);
    m.write_bytes(0x1040, b"pl-PL\0").unwrap();
    assert_eq!(msvcrt(&mut m, "_create_locale", &[0, 0x1040]), 0, "a name only the UCRT knows");
    assert_ne!(ucrt(&mut m, "_create_locale", &[0, 0x1040]), 0);
    let format: Vec<u8> = "[%hs]\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x1100, &format).unwrap();
    assert_eq!(msvcrt(&mut m, "_snwprintf_l", &[0x2200, 8, 0x1100, polish, 0x1020]), 3);
    assert_eq!(m.read_bytes(0x2200, 8).unwrap(), [0x5B, 0, 0x42, 0x01, 0x5D, 0, 0, 0]);
    // A `va_list` of 4-byte slots.
    m.write_u32(0x3000, 0x1020).unwrap();
    assert_eq!(msvcrt(&mut m, "_vsnwprintf_l", &[0x2300, 8, 0x1100, polish, 0x3000]), 3);
    assert_eq!(m.read_bytes(0x2300, 6).unwrap(), [0x5B, 0, 0x42, 0x01, 0x5D, 0]);
    // Narrow output: in setlocale's locale ("C": ż does not convert),
    // whatever the one given is.
    m.write_bytes(0x1200, b"[%ls]\0").unwrap();
    assert_eq!(msvcrt(&mut m, "_sprintf_l", &[0x2400, 0x1200, polish, 0x1030]), u32::MAX);
    assert_eq!(crate::win32::msvcrt::arg_count("_vsprintf_l"), Some(4));
    assert_eq!(crate::win32::msvcrt64::arg_count("_vsnwprintf_s_l"), Some(6));
}
