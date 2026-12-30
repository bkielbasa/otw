//! icuin.dll's calendars and icuuc.dll's functions beside them against
//! Windows' answers (`icu2877.c`, run 52715041899), in 64-bit and 32-bit
//! processes. Years are given, not today's, where an answer depends on
//! one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::calendar::{self, fields, week_of};
use super::test_support::*;
use super::zones::{self, IcuZone};
use super::{is_icu, is_icuin, DLL};
use crate::kernel::pe::ImportName;
use crate::win32::clock::zone;
use crate::win32::dlls::Dll;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/icu2877-windows.txt");
/// The year of the probe's answers.
const YEAR: i64 = 2026;

fn lines(kind: &str) -> Vec<&'static str> {
    let found: Vec<_> = WINDOWS.lines().filter_map(|line| line.strip_prefix(kind)?.strip_prefix(' ')).collect();
    assert!(!found.is_empty(), "{kind}");
    found
}

/// An id Windows knows and OTW's table has not (another name of a zone it
/// has, or a place that keeps its main city's time, as Dublin London's):
/// answered as unknown.
fn not_otws(id: &str) -> bool {
    let known = !["Asia/Kolkata", "Asia/Kathmandu", "Africa/Abidjan", "Europe/Dublin", "EST5EDT", "CET"].contains(&id);
    assert!(known || IcuZone::of_id(id).id == zones::UNKNOWN, "{id} is OTW's now");
    !known
}

fn calendar_call(ctx: &ApiContext, guest: &mut Guest, name: &str, args: &[u64]) -> u64 {
    calendar::call(ctx, guest, name, args).unwrap_or_else(|| panic!("{name} is icuin.dll's"))
}

fn wide_string(guest: &mut Guest, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    put(guest, at, &units);
    at
}

/// `cap` units' room of "~" and what is in the first 16 after `call`, as
/// the probe shows it.
fn shown_units(guest: &mut Guest, at: u64) -> String {
    let mut text = String::from("\"");
    for unit in get(guest, at, 32).chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])) {
        match unit {
            32..=126 => text.push(char::from(unit as u8)),
            _ => text.push_str(&format!("\\{unit:04x}")),
        }
    }
    text + "\""
}

fn default_line(ctx: &ApiContext, guest: &mut Guest, cap: i32) -> String {
    put(guest, TARGET, &[0x7E, 0].repeat(64));
    set_err(guest, 0);
    let (at, room) = if cap < 0 { (0, 0) } else { (TARGET, cap as u64) };
    let len = calendar_call(ctx, guest, "ucal_getDefaultTimeZone", &[at, room, ERR]);
    let code = err(guest);
    format!("cap={cap} len={len} err={code} {}", shown_units(guest, TARGET))
}

#[test]
fn each_dll_has_the_functions_windows_dll_has() {
    for line in lines("E").into_iter().filter(|line| !line.starts_with("icu.dll")) {
        let mut words = line.split(' ');
        let dll = words.next().unwrap();
        for word in words.skip(1).filter(|word| !word.starts_with("udat_")) {
            let (name, there) = word.split_once('=').unwrap();
            let import = ImportName::ByName(name.to_owned());
            assert_eq!(DLL.arg_count64(dll, &import).unwrap().is_some(), there == "1", "{dll} {name}");
            assert_eq!(DLL.arg_count32(dll, name).unwrap().is_some(), there == "1", "{dll} {name}");
        }
    }
    assert!(is_icuin(r"C:\Windows\System32\icuin.dll") && !is_icu("icuin.dll") && !is_icuin("icuin72.dll"));
    assert!(DLL.arg_count32("icu.dll", "ucal_open").is_none(), ".NET would take icu.dll for the whole of ICU");
}

/// What the machine's zone is called, whichever it is set to, and its
/// offsets in January and July 2025.
#[test]
fn a_windows_zone_is_the_iana_zone_of_its_main_city() {
    // Zones whose rules or main city changed since the data Windows' ICU
    // had: OTW's IANA data is newer.
    let newer = [
        "British Columbia Standard Time", "Alberta Standard Time", "Manitoba Standard Time", "Mountain Standard Time (Mexico)",
        "Central Asia Standard Time", "Paraguay Standard Time",
    ];
    for line in lines("Z") {
        let (key, answers) = line.split_once(": ").unwrap();
        if newer.contains(&key) {
            continue;
        }
        let (name, off) = key.strip_suffix("_dstoff").map_or((key, false), |name| (name, true));
        let mut zone = zone::find(name).unwrap_or_else(|| panic!("{name}"));
        zone.daylight_disabled = off;
        let id = zones::machine_id(&zone);
        let icu = IcuZone::of_id(&id);
        let pair = |secs| {
            let (raw, summer) = icu.offsets_at(secs);
            format!("{raw}+{summer}")
        };
        let savings = icu.savings(2025);
        assert_eq!(format!("\"{id}\" {savings} {} {}", pair(1_736_942_400), pair(1_752_580_800)), answers, "{key}");
    }
}

#[test]
fn summer_times_share_and_the_short_names_are_windows() {
    for line in lines("S") {
        let mut words = line.split(' ');
        let (id, savings) = (words.next().unwrap(), words.next().unwrap());
        if !not_otws(id) {
            assert_eq!(IcuZone::of_id(id).savings(YEAR).to_string(), savings, "{id}");
        }
    }
    for line in lines("N") {
        let mut words = line.split(' ');
        let (id, locale) = (words.next().unwrap(), words.next().unwrap());
        if not_otws(id) {
            continue;
        }
        let zone = IcuZone::of_id(id);
        let english = locale != "";
        let names = format!("{id} {locale} 1=\"{}\" 3=\"{}\"", zone.display_name(1, english, YEAR), zone.display_name(3, english, YEAR));
        assert_eq!(names, line);
    }
    // The long ones: those with an abbreviation, else the offset in full.
    let long = |id: &str, style| IcuZone::of_id(id).display_name(style, true, YEAR);
    assert_eq!((long("America/New_York", 0).as_str(), long("America/New_York", 2).as_str()), ("Eastern Standard Time", "Eastern Daylight Time"));
    assert_eq!((long("GMT+02:30", 0).as_str(), long("Etc/GMT+12", 0).as_str()), ("GMT+02:30", "GMT-12:00"));
}

#[test]
fn a_moments_fields_are_windows() {
    for line in lines("F") {
        let words: Vec<_> = line.split(' ').collect();
        if not_otws(words[0]) {
            continue;
        }
        let zone = IcuZone::of_id(words[0]);
        let found = fields(&zone, week_of(Some(words[1].as_bytes())), words[3].parse().unwrap());
        assert_eq!(found.map(|value| value.to_string()).join(" "), words[4..].join(" "), "{line}");
    }
    assert_eq!(week_of(None), week_of(Some(b"en_US")));
    // Part of a millisecond is dropped, before 1970 too.
    let utc = IcuZone::of_id("UTC");
    assert_eq!(fields(&utc, week_of(None), 1.5)[14], 1);
    assert_eq!(fields(&utc, week_of(None), -0.5)[14], 999);
}

#[test]
fn the_default_zone_is_handed_out_and_set_as_on_windows() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let set = |guest: &mut Guest, id: &str| {
            let at = wide_string(guest, NAME, id);
            set_err(guest, 0);
            calendar_call(&ctx, guest, "ucal_setDefaultTimeZone", &[at, ERR]);
            assert_eq!(err(guest), 0);
        };
        set(&mut guest, "Etc/UTC");
        for line in lines("D") {
            if line.contains("len=13") {
                set(&mut guest, "Europe/Warsaw");
            }
            let cap = line.split(' ').next().unwrap().strip_prefix("cap=").unwrap().parse().unwrap();
            assert_eq!(default_line(&ctx, &mut guest, cap), line);
        }
        for line in lines("SD") {
            let (id, answer) = line.split_once(" err=0 D ").unwrap();
            set(&mut guest, id);
            assert_eq!(default_line(&ctx, &mut guest, 32), answer, "{id}");
        }
    }
}

/// The ids of one enumeration as the probe's "L" line has them.
fn list_line(ctx: &ApiContext, guest: &mut Guest, line: &str) -> String {
    let mut words = line.split(' ');
    let label = words.next().unwrap();
    let mut value = |name: &str| words.next().unwrap().strip_prefix(name).unwrap().to_owned();
    let (kind, region, offset) = (value("type="), value("region="), value("offset="));
    let region_at = if region == "(null)" { 0 } else { c_string(guest, NAME, &region) };
    let offset_at = match offset.parse::<i32>() {
        Ok(offset) => {
            put(guest, OUT, &offset.to_le_bytes());
            OUT
        }
        Err(_) => 0,
    };
    set_err(guest, 0);
    let list = calendar_call(ctx, guest, "ucal_openTimeZoneIDEnumeration", &[kind.parse().unwrap(), region_at, offset_at, ERR]);
    let mut out = format!("{label} type={kind} region={region} offset={offset} open={}", err(guest));
    if list == 0 {
        return out + " NULL";
    }
    out += " enum";
    let mut count = 0;
    loop {
        put(guest, OFFSETS, &(-7i32).to_le_bytes());
        let id = icu(ctx, guest, "uenum_next", &[list, OFFSETS, ERR]);
        let len = super::read_u32(guest, OFFSETS) as i32;
        let Some(id) = string_at(guest, id) else {
            out += &format!(" end={len},{} count={count}", err(guest));
            break;
        };
        assert_eq!(len as usize, id.len());
        out += &format!(" {id}");
        count += 1;
    }
    icu(ctx, guest, "uenum_close", &[list]);
    assert_eq!(icu(ctx, guest, "uenum_next", &[list, OFFSETS, ERR]), 0, "closed");
    out
}

#[test]
fn zones_are_listed_by_country_and_offset() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        for line in lines("L") {
            // ("Poland" is another name of Europe/Warsaw.)
            let expected = line.replace(" Poland end=-7,0 count=2", " end=-7,0 count=1");
            assert_eq!(list_line(&ctx, &mut guest, line), expected);
        }
        // What MariaDB does with a TZ variable: the zones of an offset.
        let all = list_line(&ctx, &mut guest, "offset type=0 region=(null) offset=3600000");
        assert!(all.contains(" Etc/GMT-1 ") && all.contains(" Europe/Warsaw ") && !all.contains("Europe/London"), "{all}");
    }
    let ids = zones::ids();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "sorted, each once");
    assert!(ids.iter().all(|id| IcuZone::of_id(id).id == *id), "each is known");
}

#[test]
fn bytes_and_units_are_copied_through_the_default_converter() {
    let units = [0x41u16, 0x20AC, 0xE9, 0x141, 0xD83D, 0xDE00, 0x7A, 0];
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        for (kind, name, size) in [("W", "u_uastrncpy", 2), ("B", "u_austrncpy", 1)] {
            for line in lines(kind) {
                let words: Vec<_> = line.splitn(4, ' ').collect();
                match (kind, words[0]) {
                    ("W", "high") => put(&mut guest, SOURCE, b"A\x80\xE9\x81\xFFz\0"),
                    ("W", _) => put(&mut guest, SOURCE, b"Europe\0"),
                    (_, "high") => put(&mut guest, SOURCE, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<_>>()),
                    _ => _ = wide_string(&mut guest, SOURCE, "Europe"),
                }
                put(&mut guest, TARGET, &[0xCC; 24]);
                let n: i32 = words[1].strip_prefix("n=").unwrap().parse().unwrap();
                assert_eq!(icu(&ctx, &mut guest, name, &[TARGET, SOURCE, u64::from(n as u32)]), TARGET);
                let bytes = get(&mut guest, TARGET, 12 * size);
                let found: Vec<_> = bytes.chunks_exact(size).map(|one| one.iter().rev().map(|b| format!("{b:02x}")).collect::<String>()).collect();
                assert_eq!(found.join(" "), words[3], "{kind} {line}");
            }
        }
    }
}

/// A guest whose call has a double in a register: which one, and its bits.
struct Registers<'a>(&'a mut Guest, usize, u64);

impl GuestMemory for Registers<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn is_arm64(&self) -> bool {
        self.1 == 0
    }
    fn xmm(&mut self, index: usize) -> u64 {
        if index == self.1 { self.2 } else { 0 }
    }
}

/// Where a double goes: in a register by its place among all arguments
/// (x64) or among the doubles (ARM64), in two stack slots (x86). And the
/// argument checks, from the probe's "A" lines.
#[test]
fn a_calendar_opens_takes_a_moment_and_gives_its_fields() {
    let bits = 1_752_580_800_000f64.to_bits();
    for machine in ["x64", "arm64", "x86"] {
        let (ctx, mut guest) = process(machine != "x86");
        let zone = wide_string(&mut guest, NAME, "Europe/WarsawXX");
        set_err(&mut guest, 5);
        assert_eq!(calendar_call(&ctx, &mut guest, "ucal_open", &[zone, 13, 0, 1, ERR]), 0, "failed before");
        set_err(&mut guest, 0);
        let cal = calendar_call(&ctx, &mut guest, "ucal_open", &[zone, 13, 0, 1, ERR]);
        assert!(cal != 0 && err(&mut guest) == 0);
        let set = |guest: &mut Guest, bits: u64| match machine {
            "x64" => calendar::call(&ctx, &mut Registers(guest, 1, bits), "ucal_setMillis", &[cal, 0xBAD, ERR]),
            "arm64" => calendar::call(&ctx, &mut Registers(guest, 0, bits), "ucal_setMillis", &[cal, ERR, 0xBAD]),
            _ => calendar::call(&ctx, guest, "ucal_setMillis", &[cal, bits & 0xFFFF_FFFF, bits >> 32, ERR]),
        };
        set(&mut guest, bits);
        let field = |guest: &mut Guest, field: u64| calendar_call(&ctx, guest, "ucal_get", &[cal, field, ERR]) as u32 as i32;
        assert_eq!([1, 2, 5, 11, 15, 16].map(|f| field(&mut guest, f)), [2025, 6, 15, 14, 3_600_000, 3_600_000], "{machine}");
        set_err(&mut guest, 5);
        assert_eq!((field(&mut guest, 1), err(&mut guest)), (-1, 5));
        set_err(&mut guest, 0);
        set(&mut guest, 1e300f64.to_bits());
        assert_eq!((field(&mut guest, 1), err(&mut guest)), (5_828_963, 0));
        for (cap, code) in [(3, 15), (0, 15), (5, -124), (6, 0)] {
            set_err(&mut guest, 0);
            let len = calendar_call(&ctx, &mut guest, "ucal_getTimeZoneDisplayName", &[cal, 1, 0, TARGET, cap, ERR]);
            assert_eq!((len, err(&mut guest)), (5, code), "{cap}");
        }
        set_err(&mut guest, 0);
        calendar_call(&ctx, &mut guest, "ucal_close", &[cal]);
        calendar_call(&ctx, &mut guest, "ucal_close", &[0]);
        icu(&ctx, &mut guest, "uenum_close", &[0]);
        assert_eq!(err(&mut guest), 0);
    }
}

/// The stack slots of each function in a 32-bit process: only the double
/// takes two.
#[test]
fn a_double_is_two_slots_of_a_32_bit_call() {
    assert_eq!((calendar::arg_count("ucal_setMillis", false), calendar::arg_count("ucal_setMillis", true)), (Some(4), Some(3)));
    assert_eq!((calendar::arg_count("ucal_open", false), calendar::arg_count("ucal_open", true)), (Some(5), Some(5)));
}
