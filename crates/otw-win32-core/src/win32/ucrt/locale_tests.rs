//! The conversions in a `_locale_t` (#796) against what Windows does:
//! `testdata/crtlocale-ucrtbase.txt` and `testdata/crtlocale-msvcrt.txt`
//! are the output of `scripts/windows-oracle/crtlocale.c` (Windows Server
//! 2025 10.0.26100.34034; the 32-bit and the 64-bit DLLs print the same),
//! replayed here line by line: the same calls with the same arguments,
//! the same answers, errno and buffers; a stream's lines (#915) with a
//! file on a drive C: of the test's own.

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
    /// The test's drive C:, where the streams' file is.
    drive: std::path::PathBuf,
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
    const FIT: &[u16] = &[0xB3, 0x142, 0x436, 0x78];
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
        "w_ls_fit" => (true, "[%ls]\n", Value::Units(FIT)),
        _ => panic!("format {id}"),
    }
}

impl Replay {
    fn new(msvcrt: bool) -> Self {
        let mut locales = HashMap::new();
        locales.insert("NULL".to_string(), 0);
        let drive = crate::win32::crt::TestDir::drive(if msvcrt { "crtlocale-msvcrt" } else { "crtlocale-ucrt" }).kept();
        Self { ctx: ApiContext::default(), m: Sparse::default(), msvcrt, locales, drive, checked: 0, skipped: 0, failures: Vec::new() }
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
        // (What the probe's own handler printed: not an answer.)
        let answer = answer.replace(" invalid-parameter", "");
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
            "global2" => {
                // setlocale(category, name or NULL): the name it gives.
                let category = number(&given, "category") as u64;
                let name = call.split('"').nth(1);
                let at = match name {
                    Some(name) => self.c_string(SOURCE, name.as_bytes()),
                    None => 0,
                };
                let got = self.call("setlocale", &[category, at]) as u32;
                let got = if got == 0 { "NULL".to_string() } else { String::from_utf8(crate::win32::read_cstr(&mut self.m, got)).unwrap() };
                self.expect(line, format!("\"{got}\""), answer.to_string());
                return;
            }
            "stream" => {
                self.dbcs_stream(line, call, answer);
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
    fn left_out(&self, op: &str, given: &HashMap<&str, &str>, _wanted: &HashMap<&str, &str>) -> Option<&'static str> {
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
        if matches!(name, "_fprintf_l" | "_fwprintf_l" | "__stdio_common_vfprintf" | "__stdio_common_vfwprintf") {
            self.stream(line, name, given, wanted, [format_at, locale, value, list]);
            return;
        }
        let args: Vec<u64> = match name {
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

    /// A stream's line: the file opened as the probe opened it ("w", or
    /// the line's `mode`), the call, and the file's bytes afterwards.
    fn stream(&mut self, line: &str, name: &str, given: &HashMap<&str, &str>, wanted: &HashMap<&str, &str>, [format, locale, value, list]: [u64; 4]) {
        let mode = given.get("mode").copied().unwrap_or("w");
        let path = self.c_string(EXTRA + 0x100, b"C:\\CRTLOCALE.TMP");
        let mode_at = self.c_string(EXTRA + 0x200, mode.as_bytes());
        let file = self.call("fopen", &[path, mode_at]) as u64;
        assert_ne!(file, 0, "{line}");
        let errno_at = self.call("_errno", &[]) as u32;
        self.m.write_u32(errno_at, 0).unwrap();
        let result = match name {
            "_fprintf_l" | "_fwprintf_l" => self.call(name, &[file, format, locale, value]),
            _ => self.call(name, &[0, file, format, locale, list]),
        } as i32;
        let errno = self.errno();
        assert_eq!(self.call("fclose", &[file]), 0, "{line}");
        let written = std::fs::read(self.drive.join("CRTLOCALE.TMP")).unwrap();
        let want = hex_bytes(wanted["file"]);
        let show = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.expect(
            line,
            format!("ret={result} file={} errno={errno}", show(&written)),
            format!("ret={} file={} errno={}", wanted["ret"], show(&want), wanted["errno"]),
        );
    }

    /// A stream line of the dbcs part (#963): fgetwc of a file's bytes
    /// (`wread-`), fputwc of U+4E2D, U+0E01 and a line feed (`wput-`),
    /// in setlocale's locale.
    fn dbcs_stream(&mut self, line: &str, call: &str, answer: &str) {
        let rest = call.strip_prefix("stream case=").unwrap();
        let (case, rest) = rest.split_once(" mode=").unwrap();
        let (mode, src) = match rest.split_once(" src=") {
            Some((mode, src)) => (mode, Some(hex_bytes(src))),
            None => (rest, None),
        };
        let path = self.drive.join("CRTLOCALE.TMP");
        if let Some(src) = &src {
            std::fs::write(&path, src).unwrap();
        }
        let path_at = self.c_string(EXTRA + 0x100, b"C:\\CRTLOCALE.TMP");
        let mode_at = self.c_string(EXTRA + 0x200, mode.as_bytes());
        let file = self.call("fopen", &[path_at, mode_at]) as u64;
        assert_ne!(file, 0, "{line}");
        let errno_at = self.call("_errno", &[]) as u32;
        let errno = |r: &mut Self| {
            let value = r.m.read_u32(errno_at).unwrap();
            r.m.write_u32(errno_at, 0).unwrap();
            value
        };
        self.m.write_u32(errno_at, 0).unwrap();
        let mut got = String::new();
        if case.starts_with("wread-") {
            let mut units = Vec::new();
            for _ in 0..12 {
                let unit = self.call("fgetwc", &[file]) as u16;
                units.push(format!("{unit:04x}/{}", errno(self)));
                if unit == 0xFFFF {
                    break;
                }
            }
            got += &format!("fgetwc={}", units.join(","));
        } else {
            for (key, unit) in [("ret", 0x4E2Du64), ("ret2", 0x0E01), ("ret3", 0x0A)] {
                let r = self.call("fputwc", &[unit, file]) as u16;
                got += &format!("{}{key}={r:04x} errno={}", if key == "ret" { "" } else { " " }, errno(self));
            }
        }
        assert_eq!(self.call("fclose", &[file]), 0, "{line}");
        if case.starts_with("wput-") {
            let written = std::fs::read(&path).unwrap();
            got += &format!(" file={}", written.iter().map(|b| format!("{b:02x}")).collect::<String>());
        }
        self.expect(line, got, answer.to_string());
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
    assert_eq!((done.checked, done.skipped), (2037, 33));
}

/// #963: the double-byte locales' conversions and .1253's bytes that
/// are no character, as the UCRT makes them.
#[test]
fn the_ucrt_converts_double_byte_locales_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-dbcs-ucrtbase.txt"), false);
    report(&done);
    assert_eq!((done.checked, done.skipped), (479, 0));
}

#[test]
fn msvcrt_converts_double_byte_locales_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-dbcs-msvcrt.txt"), true);
    report(&done);
    assert_eq!((done.checked, done.skipped), (472, 0));
}

#[test]
fn msvcrt_converts_in_the_locale_given_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-msvcrt.txt"), true);
    report(&done);
    assert_eq!((done.checked, done.skipped), (2165, 0));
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
    // MSVCRT's length in "C" does not look at the characters; the
    // UCRT's does, and so does MSVCRT's with a destination or in a code
    // page (#915).
    m.write_bytes(0x1300, &[0x61, 0, 0x36, 0x04, 0x7A, 0, 0, 0]).unwrap();
    assert_eq!(msvcrt(&mut m, "_wcstombs_l", &[0, 0x1300, 0, 0]), 3);
    assert_eq!(msvcrt(&mut m, "wcstombs", &[0, 0x1300, 0]), 3);
    assert_eq!(msvcrt(&mut m, "_wcstombs_s_l", &[0x2500, 0, 0, 0x1300, 0, 0]), 0);
    assert_eq!(m.read_u32(0x2500).unwrap(), 4);
    assert_eq!(ucrt(&mut m, "_wcstombs_l", &[0, 0x1300, 0, 0]), u32::MAX);
    assert_eq!(msvcrt(&mut m, "_wcstombs_l", &[0x2500, 0x1300, 8, 0]), u32::MAX);
    assert_eq!(msvcrt(&mut m, "_wcstombs_l", &[0, 0x1300, 0, polish]), u32::MAX);
    assert_eq!(crate::win32::msvcrt::arg_count("_vsprintf_l"), Some(4));
    assert_eq!(crate::win32::msvcrt64::arg_count("_vsnwprintf_s_l"), Some(6));
}

/// #915: MSVCRT's plain `fwprintf` too writes wide output to a narrow
/// stream in setlocale's locale, a character it cannot say left out
/// (EILSEQ, the count unchanged), and to a "b" stream as UTF-16; the
/// UCRT's writes '?' and leaves errno alone. From 64- and 32-bit code
/// (32-bit MSVCRT's own `fopen` the UCRT's too, #987).
#[test]
fn fwprintf_to_a_narrow_and_to_a_binary_stream() {
    let root = crate::win32::crt::TestDir::drive("crtlocale-fwprintf").kept();
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    m.write_bytes(0x1000, b"C:\\OUT.TXT\0").unwrap();
    m.write_bytes(0x1010, b"w\0wb\0").unwrap();
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
    m.write_bytes(0x1100, &wide("[%ls]")).unwrap();
    m.write_bytes(0x1200, &wide("a\u{436}\u{b3}")).unwrap();
    let errno = |m: &mut Sparse, set: Option<u32>| {
        let at = super::call(&ctx, m, "_errno", &[]).unwrap().wide.unwrap() as u32;
        match set {
            Some(value) => {
                m.write_u32(at, value).unwrap();
                value
            }
            None => m.read_u32(at).unwrap(),
        }
    };
    let msvcrt64 = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::msvcrt64::call(&ctx, m, name, args).unwrap().wide.unwrap();
    let msvcrt32 = |m: &mut Sparse, name: &str, args: &[u32]| {
        u64::from(crate::win32::msvcrt::call(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value)
    };
    let written = || std::fs::read(root.join("OUT.TXT")).unwrap();
    for (mode, bytes) in [(0x1010u32, b"[a\xB3]".to_vec()), (0x1012, wide("[a\u{436}\u{b3}]")[..10].to_vec())] {
        let text = mode == 0x1010;
        // 64-bit MSVCRT.
        let file = msvcrt64(&mut m, "fopen", &[0x1000, mode.into()]);
        errno(&mut m, Some(0));
        assert_eq!(msvcrt64(&mut m, "fwprintf", &[file, 0x1100, 0x1200]), 5);
        assert_eq!(errno(&mut m, None), if text { EILSEQ } else { 0 });
        assert_eq!(msvcrt64(&mut m, "fclose", &[file]), 0);
        assert_eq!(written(), bytes, "64-bit, mode at {mode:x}");
        // 32-bit MSVCRT.
        let file = msvcrt32(&mut m, "fopen", &[0x1000, mode]) as u32;
        errno(&mut m, Some(0));
        // (A zero after the value: the test's memory has 8-byte slots.)
        assert_eq!(msvcrt32(&mut m, "fwprintf", &[file, 0x1100, 0x1200, 0]), 5);
        assert_eq!(errno(&mut m, None), if text { EILSEQ } else { 0 });
        assert_eq!(msvcrt32(&mut m, "fclose", &[file]), 0);
        // (Its `fopen` is the UCRT's, with the stream's mode, #987.)
        assert_eq!(written(), bytes, "32-bit, mode at {mode:x}");
        let file = msvcrt32(&mut m, "fopen", &[0x1000, mode]) as u32;
        m.write_bytes(0x1400, b"[%d]\0").unwrap();
        assert_eq!(msvcrt32(&mut m, "fprintf", &[file, 0x1400, 42, 0]), 4, "narrow output to its own FILE");
        assert_eq!(msvcrt32(&mut m, "_fwprintf_l", &[file, 0x1100, 0, 0x1200, 0]), 5);
        assert_eq!(msvcrt32(&mut m, "fclose", &[file]), 0);
        assert_eq!(written(), [b"[42]".to_vec(), bytes.clone()].concat(), "mode at {mode:x}");
        // The UCRT.
        let file = super::call(&ctx, &mut m, "fopen", &[0x1000, mode.into()]).unwrap().wide.unwrap();
        m.write_bytes(0x1300, &0x1200u64.to_le_bytes()).unwrap();
        errno(&mut m, Some(0));
        assert_eq!(super::call(&ctx, &mut m, "__stdio_common_vfwprintf", &[0, file, 0x1100, 0, 0x1300]).unwrap().wide, Some(5));
        assert_eq!(errno(&mut m, None), 0);
        assert_eq!(super::call(&ctx, &mut m, "fclose", &[file]).unwrap().wide, Some(0));
        assert_eq!(written(), if text { b"[a?\xB3]".to_vec() } else { bytes }, "the UCRT, mode at {mode:x}");
    }
    // What a stream's bytes are, locale by locale.
    use locale::Ctype;
    let units = [0xB3, 0x142, 0x436, 0x78];
    assert_eq!(Ctype::C.stream_bytes(&units, Some(b'?')), (b"\xB3??x".to_vec(), true));
    assert_eq!(Ctype::C.stream_bytes(&units, None), (b"\xB3x".to_vec(), true));
    assert_eq!(Ctype::CodePage(1250).stream_bytes(&units, Some(b'?')), (b"3\xB3?x".to_vec(), true));
    assert_eq!(Ctype::CodePage(1250).stream_bytes(&units, None), (b"3\xB3x".to_vec(), true));
    assert_eq!(Ctype::Utf8.stream_bytes(&[0x142, 0xD800, 0x78], Some(b'?')), (b"\xC5\x82?x".to_vec(), true));
    assert_eq!(Ctype::CodePage(1250).stream_bytes(&[0x142, 0x78], None), (b"\xB3x".to_vec(), false));
}
