//! `icuin.dll`'s calendar functions, `ucal_*`, and the enumeration and
//! string functions of `icuuc.dll` that go with them: what the MariaDB
//! 11.4 server imports to name its time zone and to print local times
//! (#2877). Windows' answers are the measure
//! (`scripts/windows-oracle/icu2877.c`, testdata/icu2877-windows.txt).
//!
//! A calendar and an enumeration are blocks of the process heap, as a
//! converter is (`super::block`): the calendar its moment, its zone's id
//! and its locale's week; the enumeration the ids it goes through, as
//! indexes of `zones::all`. The zones are OTW's own (`zones`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::zones::{self, IcuZone};
use super::{codec, guest_string, names, read, read_err, read_name, read_u32, read_u64, set_err, write};
use super::{ENCODINGS, U_BUFFER_OVERFLOW_ERROR, U_ILLEGAL_ARGUMENT_ERROR};
use crate::win32::clock::{self, zone};
use crate::win32::{ApiContext, GuestMemory};

pub const U_STRING_NOT_TERMINATED_WARNING: i32 = -124;
const U_MEMORY_ALLOCATION_ERROR: i32 = 7;

/// The zone new calendars get: the machine's when it is first asked for
/// (ICU reads it once), or what the program set.
#[derive(Default)]
struct DefaultZone(core::cell::RefCell<Option<String>>);

fn default_zone(ctx: &ApiContext) -> String {
    if let Some(id) = ctx.shared.borrow().ext.get::<DefaultZone>().0.borrow().clone() {
        return id;
    }
    let id = zones::machine_id(&zone::current());
    set_default_zone(ctx, id.clone());
    id
}

fn set_default_zone(ctx: &ApiContext, id: String) {
    *ctx.shared.borrow().ext.get::<DefaultZone>().0.borrow_mut() = Some(id);
}

// ── The calendar ─────────────────────────────────────────────────────────

mod cal {
    pub const MAGIC: u64 = 0;
    pub const FIRST_DAY: u64 = 4;
    pub const MIN_DAYS: u64 = 5;
    pub const MILLIS: u64 = 8;
    pub const ZONE_LEN: u64 = 16;
    pub const ZONE: u64 = 17;
    pub const ZONE_MAX: usize = 63;
    pub const SIZE: u32 = 80;
    /// "UCAL".
    pub const TAG: u32 = 0x4C41_4355;
}

/// An enumeration's block: its tag, then these.
mod list {
    pub const COUNT: u64 = 4;
    pub const NEXT: u64 = 8;
    pub const INDEXES: u64 = 12;
    /// "UENU".
    pub const TAG: u32 = 0x554E_4555;
}

/// A locale's week: its first day (1 Sunday) and how many days its first
/// week of a year has at least.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Week {
    pub first_day: i64,
    pub min_days: i64,
}

/// The weeks of the locales measured on Windows: the United States' ("en"
/// and "" are its too) and those of Britain, Poland and Germany; others get
/// the world's.
pub fn week_of(locale: Option<&[u8]>) -> Week {
    let locale = locale.unwrap_or(b"en_US");
    let mut parts = locale.split(|&b| b == b'_' || b == b'-');
    let language = parts.next().unwrap_or_default().to_ascii_lowercase();
    let region = parts.next().unwrap_or_default().to_ascii_uppercase();
    let region = match (language.as_slice(), region.as_slice()) {
        (b"" | b"en", b"") => b"US",
        (b"de", b"") => b"DE",
        (b"pl", b"") => b"PL",
        (_, region) => region,
    };
    match region {
        b"US" => Week { first_day: 1, min_days: 1 },
        b"GB" | b"PL" | b"DE" => Week { first_day: 2, min_days: 4 },
        _ => Week { first_day: 2, min_days: 1 },
    }
}

/// Whether zone names in `locale` are American English's.
fn is_english(locale: Option<&[u8]>) -> bool {
    locale.is_none_or(|locale| [&b"en"[..], b"en_US", b"en-US", b"C", b"en_US_POSIX"].contains(&locale))
}

/// The moments ICU's calendar keeps to.
const MIN_MILLIS: f64 = -184_303_902_528_000_000.0;
const MAX_MILLIS: f64 = 183_882_168_921_600_000.0;

/// The first day of the Gregorian calendar, 15 October 1582, as a Julian
/// day number; the Julian calendar is before it.
const GREGORIAN: i64 = 2_299_161;
const EPOCH: i64 = 2_440_588;

/// The Julian day number of a year's first day.
fn year_start(year: i64) -> i64 {
    if year > 1582 {
        clock::days_from_civil(year, 1, 1) + EPOCH
    } else {
        let y = year + 4799;
        365 * y + y.div_euclid(4) - 31_776
    }
}

fn year_length(year: i64) -> i64 {
    let leap = year.rem_euclid(4) == 0 && (year < 1582 || year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0);
    365 + i64::from(leap)
}

/// (year, month 1-12, day) of a Julian day number.
fn civil(day: i64) -> (i64, i64, i64) {
    if day >= GREGORIAN {
        return clock::civil_from_days(day - EPOCH);
    }
    let c = day + 32_082;
    let d = (4 * c + 3).div_euclid(1461);
    let e = c - (1461 * d).div_euclid(4);
    let m = (5 * e + 2) / 153;
    (d - 4800 + m / 10, m + 3 - 12 * (m / 10), e - (153 * m + 2) / 5 + 1)
}

/// The week a day is in, of a month or a year: `day` counted from 1 in it.
fn week_number(week: Week, day: i64, weekday: i64) -> i64 {
    let first = (weekday - week.first_day - day + 1).rem_euclid(7);
    (day + first - 1) / 7 + i64::from(7 - first >= week.min_days)
}

/// UCalendarDateFields, all 23, of a moment (Unix milliseconds).
pub fn fields(zone: &IcuZone, week: Week, millis: f64) -> [i32; 23] {
    let millis = floor(millis);
    let (raw, summer) = zone.offsets_at(millis.div_euclid(1000));
    let local = millis + i64::from(raw) + i64::from(summer);
    let (days, in_day) = (local.div_euclid(86_400_000), local.rem_euclid(86_400_000));
    let julian = days + EPOCH;
    let (year, month, date) = civil(julian);
    let of_year = julian - year_start(year) + 1;
    let weekday = (julian + 1).rem_euclid(7) + 1;
    let from_first = (weekday - week.first_day).rem_euclid(7);
    let (mut week_year, mut week_of_year) = (year, week_number(week, of_year, weekday));
    if week_of_year == 0 {
        // The last week of the year before.
        week_of_year = week_number(week, of_year + year_length(year - 1), weekday);
        week_year -= 1;
    } else {
        // The first of the next: that many of its days are in it.
        let left = year_length(year) - of_year;
        if left < 6 - from_first + 1 && 6 - from_first - left >= week.min_days {
            week_of_year = 1;
            week_year += 1;
        }
    }
    let (hour, minute) = (in_day / 3_600_000, in_day / 60_000 % 60);
    [
        i64::from(year > 0),
        if year > 0 { year } else { 1 - year },
        month - 1,
        week_of_year,
        week_number(week, date, weekday),
        date,
        of_year,
        weekday,
        (date - 1) / 7 + 1,
        i64::from(hour >= 12),
        hour % 12,
        hour,
        minute,
        in_day / 1000 % 60,
        in_day % 1000,
        i64::from(raw),
        i64::from(summer),
        week_year,
        from_first + 1,
        year,
        julian,
        in_day,
        0,
    ]
    .map(|value| value as i32)
}

fn floor(millis: f64) -> i64 {
    // (No f64::floor without std.) A NaN is the epoch.
    let whole = millis as i64;
    whole - i64::from((whole as f64) > millis)
}

// ── Strings ──────────────────────────────────────────────────────────────

/// A string handed out ICU's way: its length whatever the room, with an
/// error and nothing written when it does not fit, a warning when its
/// terminator does not.
fn hand_out(memory: &mut dyn GuestMemory, text: &str, out: u64, room: u64, err_at: u64) -> u64 {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let (len, room) = (units.len(), (room as u32 as i32).max(0) as usize);
    if len > room {
        set_err(memory, err_at, U_BUFFER_OVERFLOW_ERROR);
        return len as u64;
    }
    if len == room {
        set_err(memory, err_at, U_STRING_NOT_TERMINATED_WARNING);
    } else {
        units.push(0);
    }
    let bytes: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();
    write(memory, out, &bytes);
    len as u64
}

/// At most `max` UTF-16 units at `at`, up to a terminator.
fn read_units(memory: &mut dyn GuestMemory, at: u64, max: usize) -> Vec<u16> {
    let mut units = Vec::new();
    while units.len() < max {
        let b = read(memory, at + 2 * units.len() as u64, 2);
        match u16::from_le_bytes([b[0], b[1]]) {
            0 => break,
            unit => units.push(unit),
        }
    }
    units
}

/// A zone's id as a program gives it: `len` units, or up to its terminator.
fn read_id(memory: &mut dyn GuestMemory, at: u64, len: i32) -> String {
    let max = usize::try_from(len).map_or(128, |len| len.min(128));
    String::from_utf16_lossy(&read_units(memory, at, max))
}

fn read_locale(memory: &mut dyn GuestMemory, at: u64) -> Option<Vec<u8>> {
    (at != 0).then(|| read_name(memory, at))
}

/// `u_uastrncpy(out, bytes, n)`: at most `n` characters of the default
/// converter's bytes, terminated when there is room (and at `n` = -1, one
/// unit that is the terminator).
fn from_bytes(memory: &mut dyn GuestMemory, out: u64, source: u64, n: i32) {
    let max = n.max(0) as usize;
    let encoding = &ENCODINGS[names::DEFAULT];
    let mut units: Vec<u16> = Vec::new();
    while units.len() < max {
        let byte = read(memory, source + units.len() as u64, 1);
        if byte[0] == 0 {
            break;
        }
        // (windows-1252: a byte is a unit.)
        units.push(match codec::decode(encoding, false, &byte) {
            codec::Decoded::Char { cp, .. } => cp as u16,
            _ => 0xFFFD,
        });
    }
    if units.len() < max || n < 0 {
        units.push(0);
    }
    let bytes: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();
    write(memory, out, &bytes);
}

/// `u_austrncpy(out, units, n)`: at most `n` units as the default
/// converter's bytes, a pair or a character it has not its substitution
/// byte; terminated when there is room.
fn to_bytes(memory: &mut dyn GuestMemory, out: u64, source: u64, n: i32) {
    let max = n.max(0) as usize;
    let encoding = &ENCODINGS[names::DEFAULT];
    let units = read_units(memory, source, max);
    let mut bytes = Vec::new();
    for c in char::decode_utf16(units) {
        match c.ok().and_then(|c| codec::encode(encoding, false, u32::from(c))) {
            Some(encoded) => bytes.extend(encoded),
            None => bytes.extend_from_slice(encoding.subst),
        }
    }
    if bytes.len() < max || n < 0 {
        bytes.push(0);
    }
    write(memory, out, &bytes);
}

// ── The functions ────────────────────────────────────────────────────────

/// icuin.dll's functions and their arguments; a 32-bit process passes
/// ucal_setMillis's double in two stack slots (`wide`: a 64-bit one).
pub fn arg_count(name: &str, wide: bool) -> Option<usize> {
    Some(match name {
        "ucal_close" => 1,
        "ucal_setDefaultTimeZone" | "ucal_getDSTSavings" => 2,
        "ucal_get" | "ucal_getDefaultTimeZone" => 3,
        "ucal_setMillis" => 3 + usize::from(!wide),
        "ucal_openTimeZoneIDEnumeration" => 4,
        "ucal_open" => 5,
        "ucal_getTimeZoneDisplayName" => 6,
        _ => return None,
    })
}

/// icuuc.dll's functions here.
pub fn common_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "uenum_close" => 1,
        "uenum_next" | "u_uastrncpy" | "u_austrncpy" => 3,
        _ => return None,
    })
}

pub fn common(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "uenum_next" => next(ctx, memory, a[0], a[1], a[2]),
        "uenum_close" => {
            release(ctx, memory, a[0], list::TAG);
            0
        }
        "u_uastrncpy" => {
            from_bytes(memory, a[0], a[1], a[2] as i32);
            a[0]
        }
        "u_austrncpy" => {
            to_bytes(memory, a[0], a[1], a[2] as i32);
            a[0]
        }
        _ => return None,
    })
}

/// Whether the call is to be made: ICU's functions do nothing when the
/// error they are given is one already.
fn may_go_on(memory: &mut dyn GuestMemory, err_at: u64) -> bool {
    read_err(memory, err_at).is_some_and(|err| err <= 0)
}

fn is_a(memory: &mut dyn GuestMemory, at: u64, tag: u32) -> bool {
    at != 0 && read_u32(memory, at) == tag
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, tag: u32) {
    if is_a(memory, at, tag) {
        write(memory, at, &[0; 4]);
        ctx.shared.borrow_mut().heap.free(at as u32);
    }
}

fn allocate(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], err_at: u64) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32) else {
        set_err(memory, err_at, U_MEMORY_ALLOCATION_ERROR);
        return 0;
    };
    write(memory, u64::from(at), bytes);
    u64::from(at)
}

fn zone_of(memory: &mut dyn GuestMemory, calendar: u64) -> IcuZone {
    let len = usize::from(read(memory, calendar + cal::ZONE_LEN, 1)[0]).min(cal::ZONE_MAX);
    let id = read(memory, calendar + cal::ZONE, len);
    IcuZone::of_id(&String::from_utf8_lossy(&id))
}

fn set_millis(memory: &mut dyn GuestMemory, calendar: u64, millis: f64) {
    let millis = if millis.is_nan() { 0.0 } else { millis.clamp(MIN_MILLIS, MAX_MILLIS) };
    write(memory, calendar + cal::MILLIS, &millis.to_bits().to_le_bytes());
}

const FAILED: u64 = u32::MAX as u64;

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let count = arg_count(name, memory.ptr_size() == 8)?;
    let mut a = args.to_vec();
    a.resize(count.max(6), 0);
    Some(match name {
        "ucal_open" => open(ctx, memory, &a),
        "ucal_close" => {
            release(ctx, memory, a[0], cal::TAG);
            0
        }
        "ucal_get" => {
            if !may_go_on(memory, a[2]) {
                return Some(FAILED);
            }
            let field = a[1] as u32 as usize;
            if !is_a(memory, a[0], cal::TAG) || field >= 23 {
                set_err(memory, a[2], U_ILLEGAL_ARGUMENT_ERROR);
                return Some(FAILED);
            }
            let week = read(memory, a[0] + cal::FIRST_DAY, 2);
            let week = Week { first_day: week[0].into(), min_days: week[1].into() };
            let millis = f64::from_bits(read_u64(memory, a[0] + cal::MILLIS));
            let zone = zone_of(memory, a[0]);
            u64::from(fields(&zone, week, millis)[field] as u32)
        }
        // (calendar, a double, error).
        "ucal_setMillis" => {
            let (millis, err_at) = if memory.ptr_size() != 8 {
                (a[1] & 0xFFFF_FFFF | a[2] << 32, a[3])
            } else if memory.is_arm64() {
                // The registers of numbers and of the rest count apart.
                (memory.xmm(0), a[1])
            } else {
                (memory.xmm(1), a[2])
            };
            if may_go_on(memory, err_at) && is_a(memory, a[0], cal::TAG) {
                set_millis(memory, a[0], f64::from_bits(millis));
            }
            0
        }
        "ucal_getDefaultTimeZone" => {
            if !may_go_on(memory, a[2]) {
                return Some(0);
            }
            hand_out(memory, &default_zone(ctx), a[0], a[1], a[2])
        }
        "ucal_setDefaultTimeZone" => {
            if may_go_on(memory, a[1]) {
                let id = read_id(memory, a[0], -1);
                set_default_zone(ctx, IcuZone::of_id(&id).id);
            }
            0
        }
        "ucal_getDSTSavings" => {
            if !may_go_on(memory, a[1]) {
                return Some(0);
            }
            let id = if a[0] == 0 { default_zone(ctx) } else { read_id(memory, a[0], -1) };
            u64::from(IcuZone::of_id(&id).savings(zone::this_year()) as u32)
        }
        // (calendar, style, locale, buffer, its length, error).
        "ucal_getTimeZoneDisplayName" => {
            if !may_go_on(memory, a[5]) {
                return Some(FAILED);
            }
            if !is_a(memory, a[0], cal::TAG) || a[1] as u32 > 3 {
                set_err(memory, a[5], U_ILLEGAL_ARGUMENT_ERROR);
                return Some(FAILED);
            }
            let locale = read_locale(memory, a[2]);
            let text = zone_of(memory, a[0]).display_name(a[1] as u32, is_english(locale.as_deref()), zone::this_year());
            hand_out(memory, &text, a[3], a[4], a[5])
        }
        "ucal_openTimeZoneIDEnumeration" => enumerate(ctx, memory, &a),
        _ => return None,
    })
}

/// `ucal_open(zone, its length, locale, type, error)`: now, in the zone; one
/// ICU does not know opens as UTC, without an error.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    if !may_go_on(memory, a[4]) {
        return 0;
    }
    let id = if a[0] == 0 { default_zone(ctx) } else { IcuZone::of_id(&read_id(memory, a[0], a[1] as i32)).id };
    let locale = read_locale(memory, a[2]);
    let week = week_of(locale.as_deref());
    let mut block = [0; cal::SIZE as usize];
    block[cal::MAGIC as usize..][..4].copy_from_slice(&cal::TAG.to_le_bytes());
    block[cal::FIRST_DAY as usize] = week.first_day as u8;
    block[cal::MIN_DAYS as usize] = week.min_days as u8;
    let len = id.len().min(cal::ZONE_MAX);
    block[cal::ZONE_LEN as usize] = len as u8;
    block[cal::ZONE as usize..][..len].copy_from_slice(&id.as_bytes()[..len]);
    let at = allocate(ctx, memory, &block, a[4]);
    if at != 0 {
        set_millis(memory, at, clock::now_us().div_euclid(1000) as f64);
    }
    at
}

/// `ucal_openTimeZoneIDEnumeration(type, region, offset, error)`: the ids,
/// sorted, of a country ("001": of none) and with an offset (summer time
/// left out), if given. Type 0 is every id, 1 one id for each zone, 2 those
/// of a place.
fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    if !may_go_on(memory, a[3]) {
        return 0;
    }
    let kind = a[0] as u32;
    if kind > 2 {
        set_err(memory, a[3], U_ILLEGAL_ARGUMENT_ERROR);
        return 0;
    }
    let region = read_locale(memory, a[1]);
    let offset = (a[2] != 0).then(|| read_u32(memory, a[2]) as i32);
    let wanted = |&(_, &(id, country, east)): &(usize, &(&str, &str, i32))| {
        (kind != 1 || !["GMT", "UTC"].contains(&id))
            && (kind != 2 || country != "001")
            && region.as_ref().is_none_or(|region| region.eq_ignore_ascii_case(country.as_bytes()))
            && offset.is_none_or(|offset| offset == east)
    };
    let indexes: Vec<u16> = zones::all(zone::this_year()).iter().enumerate().filter(wanted).map(|(index, _)| index as u16).collect();
    let mut block = [list::TAG, indexes.len() as u32, 0].map(u32::to_le_bytes).concat();
    block.extend(indexes.into_iter().flat_map(u16::to_le_bytes));
    allocate(ctx, memory, &block, a[3])
}

/// `uenum_next(list, its length, error)`: the next id, NULL (and no
/// length) after the last.
fn next(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u64, len_at: u64, err_at: u64) -> u64 {
    if !may_go_on(memory, err_at) || !is_a(memory, list, list::TAG) {
        return 0;
    }
    let (count, at) = (read_u32(memory, list + list::COUNT), read_u32(memory, list + list::NEXT));
    if at >= count {
        return 0;
    }
    write(memory, list + list::NEXT, &(at + 1).to_le_bytes());
    let index = read(memory, list + list::INDEXES + 2 * u64::from(at), 2);
    let index = usize::from(u16::from_le_bytes([index[0], index[1]]));
    let Some(id) = zones::ids().get(index).copied() else {
        return 0;
    };
    write(memory, len_at, &(id.len() as u32).to_le_bytes());
    guest_string(ctx, memory, id)
}
