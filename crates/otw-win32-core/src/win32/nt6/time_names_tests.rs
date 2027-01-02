//! Locale day and month names, AM/PM and formats in GetLocaleInfo,
//! GetDateFormat, GetTimeFormat and GetCalendarInfoEx (#2604), against the
//! names and formats `scripts/windows-oracle/loc2390.c` measured on Windows
//! Server 2025 (run 52408449204).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{read_wide, wide, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const NAME: u32 = 0x1000;
const TIME: u32 = 0x1200;
const OUT: u32 = 0x2000;
const K32: &str = "KERNEL32.dll";

const LOCALE_SSHORTDATE: u64 = 0x1F;
const LOCALE_SLONGDATE: u64 = 0x20;
const LOCALE_S1159: u64 = 0x28;
const LOCALE_S2359: u64 = 0x29;
const LOCALE_SDAYNAME1: u64 = 0x2A;
const LOCALE_SABBREVDAYNAME1: u64 = 0x31;
const LOCALE_SMONTHNAME1: u64 = 0x38;
const LOCALE_SABBREVMONTHNAME1: u64 = 0x44;
const LOCALE_STIMEFORMAT: u64 = 0x1003;
const LOCALE_USE_CP_ACP: u64 = 0x4000_0000;

fn sys(ctx: &ApiContext, m: &mut Sparse, is_x64: bool, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let outcome = SystemCalls::call(ctx, m, K32, &import, &Args::from_wide(args, is_x64), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) & 0xFFFF_FFFF
}

fn info_w(ctx: &ApiContext, m: &mut Sparse, is_x64: bool, lcid: u64, lctype: u64) -> String {
    let n = sys(ctx, m, is_x64, "GetLocaleInfoW", &[lcid, lctype, u64::from(OUT), 128]);
    assert_ne!(n, 0, "GetLocaleInfoW({lcid:#x}, {lctype:#x})");
    let text = read_wide(m, OUT);
    assert_eq!(n as usize, text.encode_utf16().count() + 1);
    text
}

fn info_ex(ctx: &ApiContext, m: &mut Sparse, is_x64: bool, locale: &str, lctype: u64) -> String {
    m.write_bytes(NAME, &wide(locale)).unwrap();
    let n = sys(ctx, m, is_x64, "GetLocaleInfoEx", &[u64::from(NAME), lctype, u64::from(OUT), 128]);
    assert_ne!(n, 0, "GetLocaleInfoEx({locale:?}, {lctype:#x})");
    read_wide(m, OUT)
}

fn info_a(ctx: &ApiContext, m: &mut Sparse, is_x64: bool, lcid: u64, lctype: u64) -> Vec<u8> {
    let n = sys(ctx, m, is_x64, "GetLocaleInfoA", &[lcid, lctype, u64::from(OUT), 128]);
    assert_ne!(n, 0, "GetLocaleInfoA({lcid:#x}, {lctype:#x})");
    let bytes = crate::win32::read_cstr(m, OUT);
    assert_eq!(n as usize, bytes.len() + 1);
    bytes
}

#[test]
fn get_locale_info_gives_each_languages_day_and_month_names_and_formats() {
    for (is_x64, (ctx, mut m)) in [(false, x86()), (true, x64())] {
        // Polish (0x0415, neutral 0x0015): LOCALE_SDAYNAME1 is Monday, 7 is Sunday.
        for lcid in [0x0415, 0x0015] {
            let days: Vec<String> = (0..7).map(|i| info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SDAYNAME1 + i)).collect();
            assert_eq!(days, ["poniedziałek", "wtorek", "środa", "czwartek", "piątek", "sobota", "niedziela"]);
            let short_days: Vec<String> = (0..7).map(|i| info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SABBREVDAYNAME1 + i)).collect();
            assert_eq!(short_days, ["pon.", "wt.", "śr.", "czw.", "pt.", "sob.", "niedz."]);
        }
        let months: Vec<String> = (0..12).map(|i| info_w(&ctx, &mut m, is_x64, 0x0415, LOCALE_SMONTHNAME1 + i)).collect();
        assert_eq!(
            months,
            ["styczeń", "luty", "marzec", "kwiecień", "maj", "czerwiec", "lipiec", "sierpień", "wrzesień", "październik", "listopad", "grudzień"]
        );
        let short_months: Vec<String> = (0..12).map(|i| info_w(&ctx, &mut m, is_x64, 0x0415, LOCALE_SABBREVMONTHNAME1 + i)).collect();
        assert_eq!(short_months, ["sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru"]);
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0415, LOCALE_SSHORTDATE), "d.MM.yyyy");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0415, LOCALE_SLONGDATE), "dddd, d MMMM yyyy");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0415, LOCALE_STIMEFORMAT), "HH:mm:ss");

        // German (0x0407, and phonebook sort 0x10407): empty AM/PM, "Mrz" and "März".
        for lcid in [0x0407, 0x10407] {
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SDAYNAME1), "Montag");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SDAYNAME1 + 6), "Sonntag");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SABBREVDAYNAME1 + 2), "Mi");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SMONTHNAME1 + 2), "März");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SABBREVMONTHNAME1 + 2), "Mrz");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SABBREVMONTHNAME1 + 9), "Okt");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SABBREVMONTHNAME1 + 11), "Dez");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_S1159), "");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_S2359), "");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SSHORTDATE), "dd.MM.yyyy");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_SLONGDATE), "dddd, d. MMMM yyyy");
            assert_eq!(info_w(&ctx, &mut m, is_x64, lcid, LOCALE_STIMEFORMAT), "HH:mm:ss");
        }

        // Japanese (0x0411): kanji weekdays, numeric short months, kanji AM/PM and long date.
        let ja_days: Vec<String> = (0..7).map(|i| info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SDAYNAME1 + i)).collect();
        assert_eq!(ja_days, ["月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日", "日曜日"]);
        let ja_short_days: Vec<String> = (0..7).map(|i| info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SABBREVDAYNAME1 + i)).collect();
        assert_eq!(ja_short_days, ["月", "火", "水", "木", "金", "土", "日"]);
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SABBREVMONTHNAME1), "1");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SABBREVMONTHNAME1 + 11), "12");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SMONTHNAME1), "1月");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SMONTHNAME1 + 11), "12月");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_S1159), "午前");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_S2359), "午後");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SSHORTDATE), "yyyy/MM/dd");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_SLONGDATE), "yyyy'年'M'月'd'日'");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0411, LOCALE_STIMEFORMAT), "H:mm:ss");

        // GetLocaleInfoEx by name (specific, neutral and constructed).
        assert_eq!(info_ex(&ctx, &mut m, is_x64, "pl-PL", LOCALE_SDAYNAME1 + 2), "środa");
        assert_eq!(info_ex(&ctx, &mut m, is_x64, "pl", LOCALE_SMONTHNAME1 + 9), "październik");
        assert_eq!(info_ex(&ctx, &mut m, is_x64, "pl-XX", LOCALE_SDAYNAME1), "poniedziałek");
        assert_eq!(info_ex(&ctx, &mut m, is_x64, "de-DE", LOCALE_SMONTHNAME1 + 2), "März");
        assert_eq!(info_ex(&ctx, &mut m, is_x64, "ja-JP", LOCALE_S1159), "午前");
        // Invariant and en-US keep their own formats and English names.
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x007F, LOCALE_SDAYNAME1), "Monday");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x007F, LOCALE_SSHORTDATE), "MM/dd/yyyy");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0409, LOCALE_SDAYNAME1), "Monday");
        assert_eq!(info_w(&ctx, &mut m, is_x64, 0x0409, LOCALE_SSHORTDATE), "M/d/yyyy");

        // GetLocaleInfoA encodes in the locale's own ANSI code page (1250, 1252, 932),
        // or best-fits in 1252 with LOCALE_USE_CP_ACP.
        assert_eq!(info_a(&ctx, &mut m, is_x64, 0x0415, LOCALE_SDAYNAME1), b"poniedzia\xB3ek");
        assert_eq!(info_a(&ctx, &mut m, is_x64, 0x0415, LOCALE_SDAYNAME1 | LOCALE_USE_CP_ACP), b"poniedzialek");
        assert_eq!(info_a(&ctx, &mut m, is_x64, 0x0415, LOCALE_SABBREVDAYNAME1 + 2), b"\x9Cr.");
        assert_eq!(info_a(&ctx, &mut m, is_x64, 0x0407, LOCALE_SMONTHNAME1 + 2), b"M\xE4rz");
        assert_eq!(info_a(&ctx, &mut m, is_x64, 0x0411, LOCALE_SDAYNAME1 + 6), b"\x93\xFA\x97j\x93\xFA");
        assert_eq!(info_a(&ctx, &mut m, is_x64, 0x0411, LOCALE_S1159), b"\x8C\xDF\x91O");
    }
}

#[test]
fn get_date_format_uses_the_languages_names_and_pictures() {
    for (is_x64, (ctx, mut m)) in [(false, x86()), (true, x64())] {
        // Wednesday 14 October 2026, 09:05:07.
        let words: [u16; 8] = [2026, 10, 3, 14, 9, 5, 7, 0];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        m.write_bytes(TIME, &bytes).unwrap();
        // Long date (DATE_LONGDATE = 2).
        assert_ne!(sys(&ctx, &mut m, is_x64, "GetDateFormatW", &[0x0415, 2, u64::from(TIME), 0, u64::from(OUT), 128]), 0);
        assert_eq!(read_wide(&mut m, OUT), "środa, 14 październik 2026");
        assert_ne!(sys(&ctx, &mut m, is_x64, "GetDateFormatW", &[0x0407, 2, u64::from(TIME), 0, u64::from(OUT), 128]), 0);
        assert_eq!(read_wide(&mut m, OUT), "Mittwoch, 14. Oktober 2026");
        assert_ne!(sys(&ctx, &mut m, is_x64, "GetDateFormatW", &[0x0411, 2, u64::from(TIME), 0, u64::from(OUT), 128]), 0);
        assert_eq!(read_wide(&mut m, OUT), "2026年10月14日");
    }
}
