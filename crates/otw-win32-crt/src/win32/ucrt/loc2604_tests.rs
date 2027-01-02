//! Locale time names in MSVCRT's `_Gettnames` and `lc_time_curr`,
//! `_Getdays` / `_Getmonths`, and `strftime` / `wcsftime` (#2604), against
//! `scripts/windows-oracle/loc2390.c` (run 52408449204, section `names`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/loc2390-windows.txt");
const MSVCRT: &str = "msvcrt.dll";
const UCRT: &str = "ucrtbase.dll";
const TEXT: u64 = 0x2000;
const FMT: u64 = 0x2200;
const TM: u64 = 0x2400;
const OUT: u64 = 0x2600;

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

struct Program {
    ctx: ApiContext,
    m: Threads,
}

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

    fn choose(&mut self, dll: &str, category: u64, name: &str) -> String {
        self.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
        let given = self.call(dll, "setlocale", &[category, TEXT]);
        assert_ne!(given, 0, "{dll} setlocale({category}, {name})");
        String::from_utf8_lossy(&super::cstr(&mut self.m, given)).into_owned()
    }

    fn create(&mut self, dll: &str, category: u64, name: &str) -> u64 {
        self.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
        let made = self.call(dll, "_create_locale", &[category, TEXT]);
        assert_ne!(made, 0, "{dll} _create_locale({category}, {name})");
        made
    }

    fn pointer(&mut self, at: u64) -> u64 {
        self.m.read_ptr(at as u32).unwrap()
    }

    fn probe_bytes(&mut self, at: u64) -> String {
        let mut out = String::new();
        for b in super::cstr(&mut self.m, at) {
            if (0x20..0x7F).contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("<{b:x}>"));
            }
        }
        out
    }

    fn probe_wide(&mut self, at: u64) -> String {
        let mut out = String::new();
        for u in super::wstr(&mut self.m, at) {
            if (0x20..0x7F).contains(&u) {
                out.push(u as u8 as char);
            } else {
                out.push_str(&format!("<{u:x}>"));
            }
        }
        out
    }

    fn strf(&mut self, dll: &str, fmt: &str) -> Vec<u8> {
        self.m.write_bytes_at(FMT, &[fmt.as_bytes(), &[0]].concat()).unwrap();
        let n = self.call(dll, "strftime", &[OUT, 128, FMT, TM]);
        let bytes = super::cstr(&mut self.m, OUT);
        assert_eq!(n as usize, bytes.len(), "{dll} strftime({fmt})");
        bytes
    }

    fn wcsf(&mut self, dll: &str, fmt: &str) -> String {
        let wide_fmt: Vec<u8> = fmt.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes_at(FMT, &wide_fmt).unwrap();
        let n = self.call(dll, "wcsftime", &[OUT, 128, FMT, TM]);
        let units = super::wstr(&mut self.m, OUT);
        assert_eq!(n as usize, units.len(), "{dll} wcsftime({fmt})");
        String::from_utf16(&units).unwrap()
    }
}

fn answer(key: &str) -> &'static str {
    let prefix = format!("{key}:");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no line {key}")).trim()
}

/// Every kept line of `loc2390.c`'s `names` section (C, English, Polish,
/// German and Japanese) in both 32-bit and 64-bit programs: all 43 narrow
/// names and their byte offsets, the three numbers, all 43 UTF-16 names,
/// and `locinfo->lc_time_curr` of `_get_current_locale` and `_create_locale`.
#[test]
fn gettnames_and_lc_time_curr_replay_windows_names_section() {
    let locales = [
        ("C", "C"),
        ("English_United States.1252", "en-US"),
        ("Polish_Poland.1250", "pl-PL"),
        ("German_Germany.1252", "de-DE"),
        ("Japanese_Japan.932", "ja-JP"),
    ];
    for mut p in programs() {
        let size = u64::from(p.m.ptr_size());
        let bits = size * 8;
        let time_offset = 72 + 24 * size + 8 + 9 * size;
        for (name, tag) in locales {
            p.choose(MSVCRT, 0, name);
            let key = |what: &str| answer(&format!("msvcrt.dll [{tag}] {what}"));
            let block = p.call(MSVCRT, "_Gettnames", &[]);
            assert_ne!(block, 0);

            for index in 0..43u64 {
                if matches!(tag, "C" | "en-US") && index < 40 {
                    continue;
                }
                let at = p.pointer(block + index * size);
                let place = if size == 8 { at - block } else { at - block + 704 - 356 };
                let got = format!("\"{}\" at {place}", p.probe_bytes(at));
                assert_eq!(got, key(&format!("name {index}")), "{bits}-bit [{tag}] name {index}");
            }

            let after = (block + 43 * size) as u32;
            let numbers: Vec<String> = (0..3).map(|k| format!("{:x}", p.m.read_u32(after + 4 * k).unwrap())).collect();
            assert_eq!(numbers.join(" "), key("numbers"), "{bits}-bit [{tag}] numbers");

            let wide = (u64::from(after) + 12).next_multiple_of(size);
            for index in 0..43u64 {
                if matches!(tag, "C" | "en-US") && !matches!(index, 7 | 40) {
                    continue;
                }
                let at = p.pointer(wide + index * size);
                assert_ne!(at, 0, "{bits}-bit [{tag}] wide {index}");
                assert_eq!(format!("\"{}\"", p.probe_wide(at)), key(&format!("wide {index}")), "{bits}-bit [{tag}] wide {index}");
            }
            p.call(MSVCRT, "free", &[block]);

            // Current locale's lc_time_curr and created locale's lc_time_curr.
            for (kind, locale) in [("current", p.call(MSVCRT, "_get_current_locale", &[])), ("created", p.create(MSVCRT, 0, name))] {
                let info = p.pointer(locale);
                let time_curr = p.pointer(info + time_offset);
                let mut current_names = Vec::with_capacity(43);
                for index in 0..43u64 {
                    let at = p.pointer(time_curr + index * size);
                    current_names.push(format!("\"{}\"", p.probe_bytes(at)));
                }
                assert_eq!(current_names.join(" "), key("current time names"), "{bits}-bit [{tag}] {kind} lc_time_curr");
                p.call(MSVCRT, "_free_locale", &[locale]);
            }
        }
    }
}

/// `_Gettnames`, `_Getdays` and `_Getmonths` follow `LC_TIME` specifically
/// (including per-thread locales and UTF-8 locales).
#[test]
fn gettnames_and_getdays_follow_lc_time_and_thread_locale() {
    for mut p in programs() {
        let size = u64::from(p.m.ptr_size());
        // LC_TIME = Polish while LC_CTYPE = C.
        p.choose(MSVCRT, 0, "C");
        p.choose(MSVCRT, 5, "Polish_Poland.1250");
        let block = p.call(MSVCRT, "_Gettnames", &[]);
        let at = p.pointer(block + 8 * size);
        assert_eq!(p.probe_bytes(at), "poniedzia<b3>ek");
        p.call(MSVCRT, "free", &[block]);

        // _create_locale(LC_CTYPE, Polish) leaves LC_TIME as C; _create_locale(LC_TIME, Polish) sets it.
        let time_offset = 72 + 24 * size + 8 + 9 * size;
        let ctype_only = p.create(MSVCRT, 2, "Polish_Poland.1250");
        let ctype_info = p.pointer(ctype_only);
        let ctype_time = p.pointer(ctype_info + time_offset);
        let at = p.pointer(ctype_time + 8 * size);
        assert_eq!(p.probe_bytes(at), "Monday");
        p.call(MSVCRT, "_free_locale", &[ctype_only]);

        let time_only = p.create(MSVCRT, 5, "Polish_Poland.1250");
        let only_info = p.pointer(time_only);
        let only_time = p.pointer(only_info + time_offset);
        let at = p.pointer(only_time + 8 * size);
        assert_eq!(p.probe_bytes(at), "poniedzia<b3>ek");
        p.call(MSVCRT, "_free_locale", &[time_only]);

        // Per-thread locale: thread 2 has German while thread 1 has Polish.
        p.m.thread = 2;
        p.call(UCRT, "_configthreadlocale", &[1]);
        p.choose(UCRT, 0, "de-DE");
        let de_days = p.call(UCRT, "_W_Getdays", &[]);
        let de_days_text = String::from_utf16_lossy(&super::wstr(&mut p.m, de_days));
        assert!(de_days_text.starts_with(":So:Sonntag:Mo:Montag:"), "{de_days_text}");
        p.call(UCRT, "free", &[de_days]);
        let de_months = p.call(UCRT, "_Getmonths", &[]);
        assert!(super::cstr(&mut p.m, de_months).windows(9).any(|w| w == b":Mrz:M\xE4rz"));
        p.call(UCRT, "free", &[de_months]);

        // Back on thread 1 (Polish): _Getdays is in 1250, and in UTF-8 after pl-PL.UTF-8.
        p.m.thread = 1;
        let pl_days = p.call(MSVCRT, "_Getdays", &[]);
        assert!(super::cstr(&mut p.m, pl_days).starts_with(b":niedz.:niedziela:pon.:poniedzia\xB3ek:"));
        p.call(MSVCRT, "free", &[pl_days]);

        p.choose(UCRT, 0, "pl-PL.UTF-8");
        let utf8_days = p.call(UCRT, "_Getdays", &[]);
        let utf8_text = String::from_utf8(super::cstr(&mut p.m, utf8_days)).unwrap();
        assert!(utf8_text.starts_with(":niedz.:niedziela:pon.:poniedziałek:wt.:wtorek:śr.:środa:"));
        p.call(UCRT, "free", &[utf8_days]);
    }
}

#[test]
fn strftime_and_wcsftime_format_in_the_chosen_or_given_locale() {
    // Wednesday 14 October 2026, 14:05:09: sec=9, min=5, hour=14, mday=14, mon=9, year=126, wday=3, yday=286, isdst=0.
    let tm_fields: [i32; 9] = [9, 5, 14, 14, 9, 126, 3, 286, 0];
    let tm_bytes: Vec<u8> = tm_fields.iter().flat_map(|v| v.to_le_bytes()).collect();

    for mut p in programs() {
        p.m.write_bytes_at(TM, &tm_bytes).unwrap();

        for dll in [UCRT, MSVCRT] {
            // "C" stays "C".
            p.choose(dll, 0, "C");
            assert_eq!(p.strf(dll, "%a|%A|%b|%B|%p|%x|%X"), b"Wed|Wednesday|Oct|October|PM|10/14/26|14:05:09");

            // Polish (CP1250 narrow, UTF-16 wide).
            p.choose(dll, 0, "Polish_Poland.1250");
            assert_eq!(p.strf(dll, "%a|%A|%b|%B|%x|%X"), b"\x9Cr.|\x9Croda|pa\x9F|pa\x9Fdziernik|14.10.2026|14:05:09");
            assert_eq!(p.wcsf(dll, "%a|%A|%b|%B|%#x"), "śr.|środa|paź|październik|środa, 14 październik 2026");

            // German (empty %p, dd.MM.yyyy).
            p.choose(dll, 0, "German_Germany.1252");
            assert_eq!(p.strf(dll, "%a|%A|%b|%B|[%p]|%x"), b"Mi|Mittwoch|Okt|Oktober|[]|14.10.2026");
            assert_eq!(p.wcsf(dll, "%#x"), "Mittwoch, 14. Oktober 2026");

            // Japanese (CP932 narrow, UTF-16 wide).
            p.choose(dll, 0, "Japanese_Japan.932");
            assert_eq!(p.strf(dll, "%a|%b|%B|%p|%x|%X"), b"\x90\x85|10|10\x8C\x8E|\x8C\xDF\x8C\xE3|2026/10/14|14:05:09");
            assert_eq!(p.wcsf(dll, "%A|%p|%#x"), "水曜日|午後|2026年10月14日");
        }

        // _strftime_l and _wcsftime_l use the passed _locale_t, leaving the thread's "C" untouched.
        p.choose(UCRT, 0, "C");
        let pl = p.create(UCRT, 0, "pl-PL.UTF-8");
        let de_time = p.create(UCRT, 5, "de-DE");
        p.m.write_bytes_at(FMT, b"%A %B\0").unwrap();
        let n = p.call(UCRT, "_strftime_l", &[OUT, 128, FMT, TM, pl]);
        let bytes = super::cstr(&mut p.m, OUT);
        assert_eq!(n as usize, bytes.len());
        assert_eq!(String::from_utf8(bytes).unwrap(), "środa październik");

        let wide_fmt: Vec<u8> = "%A %B".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        p.m.write_bytes_at(FMT, &wide_fmt).unwrap();
        let n = p.call(UCRT, "_wcsftime_l", &[OUT, 128, FMT, TM, de_time]);
        let units = super::wstr(&mut p.m, OUT);
        assert_eq!(n as usize, units.len());
        assert_eq!(String::from_utf16(&units).unwrap(), "Mittwoch Oktober");

        p.call(UCRT, "_free_locale", &[pl]);
        p.call(UCRT, "_free_locale", &[de_time]);
    }
}
