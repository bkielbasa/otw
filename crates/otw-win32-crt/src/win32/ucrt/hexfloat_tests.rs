//! Hexadecimal floating-point output (`%a`, `%A`, #2957) against Windows
//! Server 2025 and 2022 (`locale2924n.cpp`, run 52643929694): with no
//! precision given, the UCRT writes all 13 hexadecimal fraction digits
//! while `msvcrt.dll` writes six.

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
const VALUES: [f64; 5] = [1234567.5, -0.25, 0.0, 1e-7, 3.0];

// Above 64 KiB so 64-bit MSVCRT's 2-argument `swprintf(buf, fmt, ...)`
// tells `fmt` apart from a small buffer count.
const NAME: u64 = 0x2_0000;
const PATH: u64 = 0x2_0100;
const MODE: u64 = 0x2_0200;
const FORMAT: u64 = 0x2_0400;
const LIST: u64 = 0x2_0800;
const BUFFER: u64 = 0x2_1000;

struct Program {
    ctx: ApiContext,
    m: Sparse,
}

fn programs() -> [Program; 2] {
    [x86(), x64()].map(|(ctx, m)| Program { ctx, m })
}

impl Program {
    fn wide64(&self) -> bool {
        self.m.1 == 8
    }

    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let wide = self.wide64();
        let outcome = self.ctx.call(&mut self.m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0).unwrap_or_else(|| panic!("{dll} {name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn put(&mut self, at: u64, text: &str) -> u64 {
        self.m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        at
    }

    fn put_wide(&mut self, at: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes_at(at, &bytes).unwrap();
        at
    }

    fn narrow(&mut self, at: u64) -> String {
        String::from_utf8_lossy(&super::cstr(&mut self.m, at)).into_owned()
    }

    fn wide(&mut self, at: u64) -> String {
        String::from_utf16_lossy(&super::wstr(&mut self.m, at))
    }

    fn choose(&mut self, dll: &str, locale: &str) {
        let at = self.put(NAME, locale);
        assert_ne!(self.call_in(dll, "setlocale", &[0, at]), 0, "{dll} setlocale({locale})");
    }

    fn double_args(&self, value: f64) -> Vec<u64> {
        let bits = value.to_bits();
        if self.wide64() { vec![bits] } else { vec![bits & 0xFFFF_FFFF, bits >> 32] }
    }

    fn stdio(&mut self, name: &str, rest: &[u64]) -> u64 {
        let mut args = vec![0; if self.wide64() { 1 } else { 2 }];
        args.extend_from_slice(rest);
        self.call_in(UCRT, name, &args)
    }

    /// Format one `f64` through UCRT's narrow and wide `vsprintf`, `vsprintf_s` and `vsprintf_p`.
    fn ucrt_print(&mut self, fmt: &str, value: f64) -> (String, String) {
        self.m.write_bytes_at(LIST, &value.to_bits().to_le_bytes()).unwrap();
        let nfmt = self.put(FORMAT, fmt);
        self.stdio("__stdio_common_vsprintf", &[BUFFER, 200, nfmt, 0, LIST]);
        let plain = self.narrow(BUFFER);
        self.stdio("__stdio_common_vsprintf_s", &[BUFFER, 200, nfmt, 0, LIST]);
        assert_eq!(self.narrow(BUFFER), plain, "vsprintf_s {fmt}");
        self.stdio("__stdio_common_vsprintf_p", &[BUFFER, 200, nfmt, 0, LIST]);
        assert_eq!(self.narrow(BUFFER), plain, "vsprintf_p {fmt}");

        let wfmt = self.put_wide(FORMAT, fmt);
        self.stdio("__stdio_common_vswprintf", &[BUFFER, 200, wfmt, 0, LIST]);
        let wide = self.wide(BUFFER);
        self.stdio("__stdio_common_vswprintf_s", &[BUFFER, 200, wfmt, 0, LIST]);
        assert_eq!(self.wide(BUFFER), wide, "vswprintf_s {fmt}");
        self.stdio("__stdio_common_vswprintf_p", &[BUFFER, 200, wfmt, 0, LIST]);
        assert_eq!(self.wide(BUFFER), wide, "vswprintf_p {fmt}");
        (plain, wide)
    }

    /// Format `(precision, value)` through `%.*a` in `dll`.
    fn star_precision(&mut self, dll: &str, fmt: &str, prec: i32, value: f64) -> String {
        let nfmt = self.put(FORMAT, fmt);
        if dll == UCRT {
            if self.wide64() {
                self.m.write_u64_at(LIST, prec as u32 as u64).unwrap();
                self.m.write_u64_at(LIST + 8, value.to_bits()).unwrap();
            } else {
                self.m.write_u32_at(LIST, prec as u32).unwrap();
                self.m.write_bytes_at(LIST + 4, &value.to_bits().to_le_bytes()).unwrap();
            }
            self.stdio("__stdio_common_vsprintf", &[BUFFER, 200, nfmt, 0, LIST]);
        } else {
            let mut args = vec![BUFFER, nfmt, prec as u32 as u64];
            args.extend(self.double_args(value));
            self.call_in(MSVCRT, "sprintf", &args);
        }
        self.narrow(BUFFER)
    }

    /// Format one `f64` through MSVCRT's narrow `sprintf` and wide `swprintf` (and `_snprintf`, `sprintf_s`, `_sprintf_p`).
    fn msvcrt_print(&mut self, fmt: &str, value: f64) -> (String, String) {
        let tail = self.double_args(value);
        let nfmt = self.put(FORMAT, fmt);
        let mut args = vec![BUFFER, nfmt];
        args.extend_from_slice(&tail);
        self.call_in(MSVCRT, "sprintf", &args);
        let narrow = self.narrow(BUFFER);

        let mut sn_args = vec![BUFFER, 200, nfmt];
        sn_args.extend_from_slice(&tail);
        self.call_in(MSVCRT, "_snprintf", &sn_args);
        assert_eq!(self.narrow(BUFFER), narrow, "msvcrt _snprintf {fmt}");
        self.call_in(MSVCRT, "sprintf_s", &sn_args);
        assert_eq!(self.narrow(BUFFER), narrow, "msvcrt sprintf_s {fmt}");
        self.call_in(MSVCRT, "_sprintf_p", &sn_args);
        assert_eq!(self.narrow(BUFFER), narrow, "msvcrt _sprintf_p {fmt}");

        let wfmt = self.put_wide(FORMAT, fmt);
        let mut wargs = vec![BUFFER, wfmt];
        wargs.extend_from_slice(&tail);
        self.call_in(MSVCRT, "swprintf", &wargs);
        let wide = self.wide(BUFFER);

        let mut wsn_args = vec![BUFFER, 200, wfmt];
        wsn_args.extend_from_slice(&tail);
        self.call_in(MSVCRT, "_snwprintf", &wsn_args);
        assert_eq!(self.wide(BUFFER), wide, "msvcrt _snwprintf {fmt}");
        self.call_in(MSVCRT, "swprintf_s", &wsn_args);
        assert_eq!(self.wide(BUFFER), wide, "msvcrt swprintf_s {fmt}");
        self.call_in(MSVCRT, "_swprintf_p", &wsn_args);
        assert_eq!(self.wide(BUFFER), wide, "msvcrt _swprintf_p {fmt}");

        (narrow, wide)
    }
}

#[test]
fn ucrt_hexfloat_keeps_thirteen_digits_and_honors_explicit_precision() {
    for mut p in programs() {
        p.choose(UCRT, "C");
        for (fmt, value, expected) in [
            ("%a", 1234567.5, "0x1.2d68780000000p+20"),
            ("%A", 1234567.5, "0X1.2D68780000000P+20"),
            ("%a", -0.25, "-0x1.0000000000000p-2"),
            ("%a", 0.0, "0x0.0000000000000p+0"),
            ("%a", -0.0, "-0x0.0000000000000p+0"),
            ("%a", 1e-7, "0x1.ad7f29abcaf48p-24"),
            ("%a", 3.0, "0x1.8000000000000p+1"),
            ("%a", f64::from_bits(1), "0x0.0000000000001p-1022"),
            ("%A", f64::from_bits(1), "0X0.0000000000001P-1022"),
            ("%a", f64::INFINITY, "inf"),
            ("%A", f64::NEG_INFINITY, "-INF"),
            ("%a", f64::from_bits(0x7FF8_0000_0000_0000), "nan"),
            ("%A", f64::from_bits(0xFFF8_0000_0000_0000), "-NAN(IND)"),
            ("%.0a", 1.0, "0x1p+0"),
            ("%#.0a", 1.0, "0x1.p+0"),
            ("%.a", 0.0, "0x0p+0"),
            ("%#.a", 0.0, "0x0.p+0"),
            ("%.6a", 1234567.5, "0x1.2d6878p+20"),
            ("%.6a", 3.0, "0x1.800000p+1"),
            ("%.13a", 3.0, "0x1.8000000000000p+1"),
            ("%.16a", 3.0, "0x1.8000000000000000p+1"),
            ("%+.4A", 1.5, "+0X1.8000P+0"),
        ] {
            let (narrow, wide) = p.ucrt_print(fmt, value);
            assert_eq!(narrow, expected, "ucrt narrow {fmt} {value}");
            assert_eq!(wide, expected, "ucrt wide {fmt} {value}");
        }
        // Negative `*` precision omits precision -> default 13 digits.
        assert_eq!(p.star_precision(UCRT, "%.*a", -1, 3.0), "0x1.8000000000000p+1");
        assert_eq!(p.star_precision(UCRT, "%.*a", 4, 3.0), "0x1.8000p+1");

        // Alternate-form zero precision uses LC_NUMERIC's decimal point.
        p.choose(UCRT, "de-DE");
        assert_eq!(p.ucrt_print("%#.0a", 1.0), ("0x1,p+0".into(), "0x1,p+0".into()));
        assert_eq!(p.ucrt_print("%.0a", 1.0), ("0x1p+0".into(), "0x1p+0".into()));
    }
}

#[test]
fn msvcrt_hexfloat_replays_windows_six_digit_lines_and_explicit_precision() {
    for mut p in programs() {
        for locale in ["C", "German"] {
            p.choose(MSVCRT, locale);
            let matching: Vec<&str> = KEPT.lines().filter(|l| l.starts_with(&format!("MF loc={locale} fmt="))).collect();
            assert_eq!(matching.len(), 2, "MF lines for {locale}");
            for line in matching {
                let fmt = &line[line.find("fmt=[").unwrap() + 5..line.find("] ").unwrap()];
                let mut got = format!("MF loc={locale} fmt=[{fmt}]");
                for value in VALUES {
                    let (narrow, wide) = p.msvcrt_print(fmt, value);
                    got += &format!(" {narrow}={wide}");
                }
                assert_eq!(got, line);
            }
        }
        p.choose(MSVCRT, "C");
        assert_eq!(p.msvcrt_print("%.13a", 3.0), ("0x1.8000000000000p+1".into(), "0x1.8000000000000p+1".into()));
        assert_eq!(p.msvcrt_print("%.16a", 3.0), ("0x1.8000000000000000p+1".into(), "0x1.8000000000000000p+1".into()));
        assert_eq!(p.msvcrt_print("%.0a", 1.0), ("0x1p+0".into(), "0x1p+0".into()));
        assert_eq!(p.msvcrt_print("%#.0a", 1.0), ("0x1.p+0".into(), "0x1.p+0".into()));
        // Negative `*` precision omits precision -> MSVCRT's default 6 digits.
        assert_eq!(p.star_precision(MSVCRT, "%.*a", -1, 3.0), "0x1.800000p+1");
    }
}

#[test]
fn stream_printf_separates_ucrt_and_msvcrt_hexfloat_defaults() {
    let drive = crate::win32::crt::TestDir::drive("hexfloat2957-stream");
    for (idx, mut p) in programs().into_iter().enumerate() {
        p.m.write_bytes_at(LIST, &3.0f64.to_bits().to_le_bytes()).unwrap();
        let mode = p.put(MODE, "w");

        // UCRT stream: `__stdio_common_vfprintf`, `__stdio_common_vfwprintf`, `__stdio_common_vfprintf_p`.
        let ucrt_name = format!("UCRT{idx}.TXT");
        let path = p.put(PATH, &format!("C:\\{ucrt_name}"));
        let file = p.call_in(UCRT, "fopen", &[path, mode]);
        assert_ne!(file, 0);
        let nfmt = p.put(FORMAT, "%a ");
        p.stdio("__stdio_common_vfprintf", &[file, nfmt, 0, LIST]);
        let pfmt = p.put(FORMAT, "%1$A ");
        p.stdio("__stdio_common_vfprintf_p", &[file, pfmt, 0, LIST]);
        let wfmt = p.put_wide(FORMAT, "%a");
        p.stdio("__stdio_common_vfwprintf", &[file, wfmt, 0, LIST]);
        assert_eq!(p.call_in(UCRT, "fclose", &[file]), 0);
        assert_eq!(
            std::fs::read_to_string(drive.join(&ucrt_name)).unwrap(),
            "0x1.8000000000000p+1 0X1.8000000000000P+1 0x1.8000000000000p+1"
        );

        // MSVCRT stream: `fprintf`, `_fprintf_p`, `fwprintf`.
        let msvcrt_name = format!("MSVCRT{idx}.TXT");
        let path = p.put(PATH, &format!("C:\\{msvcrt_name}"));
        let file = p.call_in(MSVCRT, "fopen", &[path, mode]);
        assert_ne!(file, 0);
        let tail = p.double_args(3.0);
        let nfmt = p.put(FORMAT, "%a ");
        let mut args = vec![file, nfmt];
        args.extend_from_slice(&tail);
        p.call_in(MSVCRT, "fprintf", &args);
        let pfmt = p.put(FORMAT, "%1$A ");
        let mut pargs = vec![file, pfmt];
        pargs.extend_from_slice(&tail);
        p.call_in(MSVCRT, "_fprintf_p", &pargs);
        let wfmt = p.put_wide(FORMAT, "%a");
        let mut wargs = vec![file, wfmt];
        wargs.extend_from_slice(&tail);
        p.call_in(MSVCRT, "fwprintf", &wargs);
        assert_eq!(p.call_in(MSVCRT, "fclose", &[file]), 0);
        assert_eq!(
            std::fs::read_to_string(drive.join(&msvcrt_name)).unwrap(),
            "0x1.800000p+1 0X1.800000P+1 0x1.800000p+1"
        );
    }
}

#[test]
fn hexfloat_handles_rounding_carries_precision_cap_and_stdio_apiset() {
    use super::{format_float_in, FLOAT_PRECISION_LARGEST};

    // Largest subnormal: 13 digits exact in UCRT, rounds into `0x1.000000p-1022` at 6 digits.
    let max_subnormal = f64::from_bits((1 << 52) - 1);
    assert_eq!(format_float_in(max_subnormal, b'a', None, false, false), "0x0.fffffffffffffp-1022");
    assert_eq!(format_float_in(max_subnormal, b'a', None, false, true), "0x1.000000p-1022");

    // All-ones fraction on a normal number: carries into the next power of two when rounded.
    let near_two = f64::from_bits(0x3FFF_FFFF_FFFF_FFFF);
    assert_eq!(format_float_in(near_two, b'a', None, false, false), "0x1.fffffffffffffp+0");
    assert_eq!(format_float_in(near_two, b'a', None, false, true), "0x1.000000p+1");

    // Precision above FLOAT_PRECISION_LARGEST is clamped rather than panicking or overflowing.
    let clamped = format_float_in(3.0, b'a', Some(FLOAT_PRECISION_LARGEST + 100), false, false);
    assert_eq!(clamped.len(), "0x1.".len() + FLOAT_PRECISION_LARGEST + "p+1".len());

    // Real UCRT programs import `__stdio_common_vsprintf` from `api-ms-win-crt-stdio-l1-1-0.dll`,
    // and MSVCRT's `_sprintf_l` / `_swprintf_s_l` keep MSVCRT's six-digit default.
    const STDIO_APISET: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
    for mut p in programs() {
        p.m.write_bytes_at(LIST, &1234567.5f64.to_bits().to_le_bytes()).unwrap();
        let nfmt = p.put(FORMAT, "%a");
        let mut args = vec![0; if p.wide64() { 1 } else { 2 }];
        args.extend_from_slice(&[BUFFER, 200, nfmt, 0, LIST]);
        p.call_in(STDIO_APISET, "__stdio_common_vsprintf", &args);
        assert_eq!(p.narrow(BUFFER), "0x1.2d68780000000p+20");

        let tail = p.double_args(3.0);
        let mut largs = vec![BUFFER, nfmt, 0];
        largs.extend_from_slice(&tail);
        p.call_in(MSVCRT, "_sprintf_l", &largs);
        assert_eq!(p.narrow(BUFFER), "0x1.800000p+1");

        let wfmt = p.put_wide(FORMAT, "%A");
        let mut wlargs = vec![BUFFER, 200, wfmt, 0];
        wlargs.extend_from_slice(&tail);
        p.call_in(MSVCRT, "_swprintf_s_l", &wlargs);
        assert_eq!(p.wide(BUFFER), "0X1.800000P+1");
    }
}

