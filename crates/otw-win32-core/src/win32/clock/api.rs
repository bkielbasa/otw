//! KERNEL32's clock and time zone functions: the time in UTC and local
//! time, setting it (an administrator's, elevated: SeSystemtimePrivilege
//! and SeTimeZonePrivilege), and the time zone's description
//! (TIME_ZONE_INFORMATION, DYNAMIC_TIME_ZONE_INFORMATION).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::zone::{self, Tzi, Zone};
use super::SystemTime;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;
/// TIME_ZONE_INFORMATION's size, and DYNAMIC_TIME_ZONE_INFORMATION's.
pub const TZI_SIZE: usize = 172;
pub const DTZI_SIZE: usize = 432;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" | "GetSystemTime" | "GetLocalTime" | "SetSystemTime"
        | "SetLocalTime" | "GetTimeZoneInformation" | "SetTimeZoneInformation" | "GetDynamicTimeZoneInformation"
        | "SetDynamicTimeZoneInformation" => 1,
        "FileTimeToLocalFileTime" | "LocalFileTimeToFileTime" | "EnumDynamicTimeZoneInformation" => 2,
        "GetTimeZoneInformationForYear" | "SystemTimeToTzSpecificLocalTime" | "SystemTimeToTzSpecificLocalTimeEx"
        | "TzSpecificLocalTimeToSystemTime" | "TzSpecificLocalTimeToSystemTimeEx" => 3,
        _ => return None,
    })
}

/// Whether the caller may set the clock and the zone: an administrator
/// with full rights (or the legacy user, who has them all).
fn may_set(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    shared.token.is_admin() || shared.token.is_legacy()
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    0
}

// The addresses below are whole: a 64-bit program's may be above 4 GiB
// (#2065).
fn read_u64(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    memory.read_bytes_at(va, 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()))
}

fn write_u64(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    let _ = memory.write_bytes_at(va, &value.to_le_bytes());
}

fn read_systemtime(memory: &mut dyn GuestMemory, va: u64) -> SystemTime {
    SystemTime::from_bytes(&memory.read_bytes_at(va, 16).unwrap_or_else(|| vec![0; 16]))
}

/// A WCHAR[n] field: the text, cut to fit with its terminator.
fn fixed_wide(text: &str, units: usize) -> Vec<u8> {
    let mut out = vec![0u8; units * 2];
    for (i, unit) in text.encode_utf16().take(units - 1).enumerate() {
        out[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    out
}

fn read_fixed_wide(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// TIME_ZONE_INFORMATION of a zone (with no rules when it keeps standard
/// time all year, as Windows gives them).
pub fn tzi_bytes(zone: &Zone) -> Vec<u8> {
    let mut out = vec![0u8; TZI_SIZE];
    let tzi = &zone.tzi;
    let observes = zone.observes_daylight();
    out[0..4].copy_from_slice(&tzi.bias.to_le_bytes());
    out[4..68].copy_from_slice(&fixed_wide(&zone.standard_name, 32));
    if observes {
        out[68..84].copy_from_slice(&tzi.standard.to_bytes());
        out[152..168].copy_from_slice(&tzi.daylight.to_bytes());
        out[168..172].copy_from_slice(&tzi.daylight_bias.to_le_bytes());
    }
    out[84..88].copy_from_slice(&tzi.standard_bias.to_le_bytes());
    out[88..152].copy_from_slice(&fixed_wide(&zone.daylight_name, 32));
    out
}

/// DYNAMIC_TIME_ZONE_INFORMATION: the above, its key name and whether
/// daylight saving is turned off.
pub fn dtzi_bytes(zone: &Zone) -> Vec<u8> {
    let mut out = tzi_bytes(zone);
    out.resize(DTZI_SIZE, 0);
    out[172..428].copy_from_slice(&fixed_wide(&zone.key, 128));
    out[428] = u8::from(zone.daylight_disabled);
    out
}

/// A zone from a TIME_ZONE_INFORMATION (or DYNAMIC_, `bytes` longer).
pub fn zone_of_bytes(bytes: &[u8]) -> Zone {
    let long = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let standard_name = read_fixed_wide(&bytes[4..68]);
    let tzi = Tzi {
        bias: long(0),
        standard_bias: long(84),
        daylight_bias: long(168),
        standard: SystemTime::from_bytes(&bytes[68..84]),
        daylight: SystemTime::from_bytes(&bytes[152..168]),
    };
    let dynamic = bytes.len() >= DTZI_SIZE;
    let mut key = if dynamic { read_fixed_wide(&bytes[172..428]) } else { String::new() };
    if key.is_empty() {
        // The known zone with this standard name and bias, if any.
        key = zone::zones()
            .into_iter()
            .find(|z| z.standard_name.eq_ignore_ascii_case(&standard_name) && z.tzi.bias == tzi.bias)
            .map(|z| z.key)
            .unwrap_or_else(|| standard_name.clone());
    }
    let known = zone::find(&key);
    Zone {
        display: known.as_ref().map(|z| z.display.clone()).unwrap_or_else(|| key.clone()),
        key,
        standard_name,
        daylight_name: read_fixed_wide(&bytes[88..152]),
        tzi,
        daylight_disabled: dynamic && bytes[428] != 0,
        // A DYNAMIC_TIME_ZONE_INFORMATION names a zone of the database,
        // whose rule of each year applies; a TIME_ZONE_INFORMATION's one
        // rule is for every year.
        dynamic: if dynamic { known.and_then(|z| z.dynamic) } else { None },
    }
}

fn read_zone(memory: &mut dyn GuestMemory, va: u64, size: usize) -> Zone {
    zone_of_bytes(&memory.read_bytes_at(va, size).unwrap_or_else(|| vec![0; size]))
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // A 64-bit program's structures whole: they may be above 4 GiB (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" => {
            write_u64(memory, arg(0), super::now_filetime());
            ok(0)
        }
        "GetSystemTime" => {
            let _ = memory.write_bytes_at(arg(0), &SystemTime::of_us(super::now_us()).to_bytes());
            ok(0)
        }
        "GetLocalTime" => {
            let _ = memory.write_bytes_at(arg(0), &super::local_now().to_bytes());
            ok(0)
        }
        "SetSystemTime" | "SetLocalTime" => {
            if !may_set(ctx) {
                return ok(fail(ctx, ERROR_PRIVILEGE_NOT_HELD));
            }
            let Some(at) = read_systemtime(memory, arg(0)).to_us() else {
                return ok(fail(ctx, ERROR_INVALID_PARAMETER));
            };
            let utc = if name == "SetLocalTime" { zone::to_utc_us(&zone::current(), at) } else { at };
            let set = super::set_now_us(utc);
            if set {
                crate::win32::tell::time_changed(ctx, memory);
            }
            ok(u32::from(set))
        }
        "GetTimeZoneInformation" | "GetDynamicTimeZoneInformation" => {
            // This year's rule (Windows keeps it in TimeZoneInformation).
            let zone = zone::current().in_year(zone::this_year());
            let bytes = if name == "GetTimeZoneInformation" { tzi_bytes(&zone) } else { dtzi_bytes(&zone) };
            let _ = memory.write_bytes_at(arg(0), &bytes);
            ok(zone::zone_id(&zone, super::now_secs()))
        }
        "SetTimeZoneInformation" | "SetDynamicTimeZoneInformation" => {
            if !may_set(ctx) {
                return ok(fail(ctx, ERROR_PRIVILEGE_NOT_HELD));
            }
            let size = if name == "SetTimeZoneInformation" { TZI_SIZE } else { DTZI_SIZE };
            zone::save(&read_zone(memory, arg(0), size));
            crate::win32::tell::time_changed(ctx, memory);
            ok(1)
        }
        // (year, zone or NULL for the machine's, &TIME_ZONE_INFORMATION):
        // the zone's rule that year (its `Dynamic DST` entry).
        "GetTimeZoneInformationForYear" => {
            let zone = if arg(1) == 0 { zone::current() } else { read_zone(memory, arg(1), DTZI_SIZE) };
            let _ = memory.write_bytes_at(arg(2), &tzi_bytes(&zone.in_year(args[0] as u16 as i64)));
            ok(1)
        }
        // (index, &DYNAMIC_TIME_ZONE_INFORMATION): the zones OTW knows.
        "EnumDynamicTimeZoneInformation" => {
            let zones = zone::zones();
            match zones.get(args[0] as usize) {
                Some(zone) if arg(1) != 0 => {
                    let _ = memory.write_bytes_at(arg(1), &dtzi_bytes(zone));
                    ok(0)
                }
                Some(_) => ok(ERROR_INVALID_PARAMETER),
                None => ok(ERROR_NO_MORE_ITEMS),
            }
        }
        // (zone or NULL, &time, &result)
        "SystemTimeToTzSpecificLocalTime" | "SystemTimeToTzSpecificLocalTimeEx" | "TzSpecificLocalTimeToSystemTime"
        | "TzSpecificLocalTimeToSystemTimeEx" => {
            let size = if name.ends_with("Ex") { DTZI_SIZE } else { TZI_SIZE };
            let zone = if arg(0) == 0 { zone::current() } else { read_zone(memory, arg(0), size) };
            let Some(at) = read_systemtime(memory, arg(1)).to_us() else {
                return ok(fail(ctx, ERROR_INVALID_PARAMETER));
            };
            let result = if name.starts_with("SystemTime") { zone::to_local_us(&zone, at) } else { zone::to_utc_us(&zone, at) };
            let _ = memory.write_bytes_at(arg(2), &SystemTime::of_us(result).to_bytes());
            ok(1)
        }
        // By the bias in force now, as Windows does (not the bias at the
        // time given).
        "FileTimeToLocalFileTime" | "LocalFileTimeToFileTime" => {
            let value = read_u64(memory, arg(0)) as i64;
            let zone = zone::current();
            let bias = zone::bias_at(&zone, super::now_secs()) as i64 * 60 * 10_000_000;
            let result = if name == "FileTimeToLocalFileTime" { value - bias } else { value + bias };
            write_u64(memory, arg(1), result.max(0) as u64);
            ok(1)
        }
        _ => None,
    }
}

/// The C runtime's view of the zone (`_timezone`, `_daylight`,
/// `_dstbias`, `_tzname`): standard bias in seconds west of UTC, whether
/// it has daylight time, the daylight bias in seconds, the two names.
pub fn crt_zone() -> (i32, i32, i32, String, String) {
    let zone = zone::current().in_year(zone::this_year());
    let tzi = &zone.tzi;
    let observes = zone.observes_daylight();
    (
        (tzi.bias + tzi.standard_bias) * 60,
        i32::from(observes),
        if observes { (tzi.daylight_bias - tzi.standard_bias) * 60 } else { 0 },
        zone.standard_name.clone(),
        zone.daylight_name.clone(),
    )
}

/// The C runtime's local time of Unix seconds: the local seconds (as if
/// local were UTC) and whether daylight time is in force.
pub fn crt_local(utc_secs: i64) -> (i64, bool) {
    let zone = zone::current();
    let daylight = zone.observes_daylight() && zone::is_daylight(&zone, utc_secs);
    (zone::to_local_us(&zone, utc_secs.saturating_mul(1_000_000)).div_euclid(1_000_000), daylight)
}

/// The last second `_mktime64` gives: 23:59:59 on 31 December 3000, UTC.
pub const CRT_TIME_MAX: i64 = 32_535_215_999;

/// mktime's: Unix seconds of local seconds; `isdst` as struct tm has it
/// (negative: find out, 0: standard time, positive: daylight time). -1
/// for a time before 1970 or after 3000 (UTC), as the C runtime answers
/// it (a struct tm of garbage included).
pub fn crt_utc(local_secs: i64, isdst: i32) -> i64 {
    // A day either side covers every zone's bias.
    if !(-86_400..=CRT_TIME_MAX + 86_400).contains(&local_secs) {
        return -1;
    }
    let utc = crt_utc_in_range(local_secs, isdst);
    if (0..=CRT_TIME_MAX).contains(&utc) { utc } else { -1 }
}

fn crt_utc_in_range(local_secs: i64, isdst: i32) -> i64 {
    let zone = zone::current();
    if isdst < 0 {
        return zone::to_utc_us(&zone, local_secs * 1_000_000).div_euclid(1_000_000);
    }
    // The rule of the local time's year.
    let zone = zone.in_year(super::civil_from_days(local_secs.div_euclid(86_400)).0);
    let tzi = &zone.tzi;
    if !zone.observes_daylight() {
        return zone::to_utc_us(&zone, local_secs * 1_000_000).div_euclid(1_000_000);
    }
    let bias = tzi.bias + if isdst > 0 { tzi.daylight_bias } else { tzi.standard_bias };
    local_secs + bias as i64 * 60
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;
    use crate::win32::unicode;

    struct Drive(std::path::PathBuf);

    impl Drive {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("otw-tzapi-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
            Self(root)
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        dispatch(ctx, memory, name, args).unwrap().value
    }

    fn wide_at(memory: &mut Sparse, va: u32) -> String {
        String::from_utf16_lossy(&unicode::read_wstr(memory, va))
    }

    fn elevated() -> ApiContext {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = crate::win32::security::Token::legacy();
        ctx
    }

    #[test]
    fn programs_see_the_zone_chosen() {
        let _drive = Drive::new("get");
        zone::save(&zone::find("Pacific Standard Time").unwrap());
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let id = call(&ctx, &mut m, "GetTimeZoneInformation", &[0x1000]);
        assert!(id == 1 || id == 2);
        assert_eq!(m.read_u32(0x1000), Some(480));
        assert_eq!(wide_at(&mut m, 0x1004), "Pacific Standard Time");
        assert_eq!(wide_at(&mut m, 0x1000 + 88), "Pacific Daylight Time");
        assert_eq!(m.read_u32(0x1000 + 168), Some(-60i32 as u32));
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x1000 + 152, 16).unwrap()).month, 3);
        call(&ctx, &mut m, "GetDynamicTimeZoneInformation", &[0x2000]);
        assert_eq!(wide_at(&mut m, 0x2000 + 172), "Pacific Standard Time");
        assert_eq!(m.read_bytes(0x2000 + 428, 1).unwrap(), [0]);
        // UTC: no daylight rules, TIME_ZONE_ID_UNKNOWN.
        zone::save(&zone::utc());
        assert_eq!(call(&ctx, &mut m, "GetTimeZoneInformation", &[0x1000]), 0);
        assert_eq!(wide_at(&mut m, 0x1004), "Coordinated Universal Time");
        assert_eq!(m.read_bytes(0x1000 + 68, 16).unwrap(), vec![0; 16]);
    }

    #[test]
    fn local_and_utc_convert_with_the_zone_given_or_the_machines() {
        let _drive = Drive::new("convert");
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let berlin = zone::find("W. Europe Standard Time").unwrap();
        let _ = m.write_bytes(0x1000, &tzi_bytes(&berlin));
        let summer = SystemTime { year: 2026, month: 7, weekday: 3, day: 1, hour: 10, minute: 0, second: 0, millis: 0 };
        let _ = m.write_bytes(0x2000, &summer.to_bytes());
        assert_eq!(call(&ctx, &mut m, "SystemTimeToTzSpecificLocalTime", &[0x1000, 0x2000, 0x3000]), 1);
        let local = SystemTime::from_bytes(&m.read_bytes(0x3000, 16).unwrap());
        assert_eq!((local.hour, local.day), (12, 1));
        assert_eq!(call(&ctx, &mut m, "TzSpecificLocalTimeToSystemTime", &[0x1000, 0x3000, 0x4000]), 1);
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x4000, 16).unwrap()), summer);
        // NULL: the machine's (UTC here).
        call(&ctx, &mut m, "SystemTimeToTzSpecificLocalTime", &[0, 0x2000, 0x3000]);
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x3000, 16).unwrap()).hour, 10);
        // A file time moves by the bias in force now.
        zone::save(&zone::find("India Standard Time").unwrap());
        write_u64(&mut m, 0x5000, 1_000_000_000_000);
        call(&ctx, &mut m, "FileTimeToLocalFileTime", &[0x5000, 0x5008]);
        assert_eq!(read_u64(&mut m, 0x5008), 1_000_000_000_000 + 330 * 60 * 10_000_000);
        call(&ctx, &mut m, "LocalFileTimeToFileTime", &[0x5008, 0x5010]);
        assert_eq!(read_u64(&mut m, 0x5010), 1_000_000_000_000);
        // A day that is no date.
        let _ = m.write_bytes(0x2000, &SystemTime { month: 13, ..summer }.to_bytes());
        assert_eq!(call(&ctx, &mut m, "SystemTimeToTzSpecificLocalTime", &[0, 0x2000, 0x3000]), 0);
    }

    #[test]
    fn only_an_elevated_administrator_sets_the_clock_and_the_zone() {
        let _drive = Drive::new("set");
        let mut m = Sparse::new(4);
        let user = ApiContext::default();
        let sid = crate::win32::security::Sid::parse("S-1-5-21-1-2-3-1001").unwrap();
        // An administrator without full rights (not elevated) may not.
        user.shared.borrow_mut().token = crate::win32::security::Token::user("Bob", sid, true, "C:\\Users\\Bob", false);
        let _ = m.write_bytes(0x1000, &SystemTime::of_us(0).to_bytes());
        assert_eq!(call(&user, &mut m, "SetSystemTime", &[0x1000]), 0);
        assert_eq!(user.shared.borrow().last_error, ERROR_PRIVILEGE_NOT_HELD);
        let _ = m.write_bytes(0x3000, &tzi_bytes(&zone::utc()));
        assert_eq!(call(&user, &mut m, "SetTimeZoneInformation", &[0x3000]), 0);
        let admin = elevated();
        let target = SystemTime { year: 2030, month: 1, weekday: 2, day: 1, hour: 8, minute: 0, second: 0, millis: 0 };
        let _ = m.write_bytes(0x1000, &target.to_bytes());
        let before = super::super::now_us();
        assert_eq!(call(&admin, &mut m, "SetSystemTime", &[0x1000]), 1);
        call(&admin, &mut m, "GetSystemTime", &[0x2000]);
        let now = SystemTime::from_bytes(&m.read_bytes(0x2000, 16).unwrap());
        assert_eq!((now.year, now.month, now.day, now.hour), (2030, 1, 1, 8));
        // SetLocalTime goes through the zone: 08:00 in Tokyo is 23:00 UTC.
        let _ = m.write_bytes(0x3000, &tzi_bytes(&zone::find("Tokyo Standard Time").unwrap()));
        assert_eq!(call(&admin, &mut m, "SetTimeZoneInformation", &[0x3000]), 1);
        assert_eq!(zone::current().key, "Tokyo Standard Time", "found by its name");
        assert_eq!(call(&admin, &mut m, "SetLocalTime", &[0x1000]), 1);
        call(&admin, &mut m, "GetSystemTime", &[0x2000]);
        let now = SystemTime::from_bytes(&m.read_bytes(0x2000, 16).unwrap());
        assert_eq!((now.day, now.hour), (31, 23));
        call(&admin, &mut m, "GetLocalTime", &[0x2000]);
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x2000, 16).unwrap()).hour, 8);
        super::super::set_now_us(before);
    }

    #[test]
    fn the_known_zones_are_listed() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        assert_eq!(call(&ctx, &mut m, "EnumDynamicTimeZoneInformation", &[0, 0x1000]), 0);
        assert_eq!(wide_at(&mut m, 0x1000 + 172), zone::zones()[0].key);
        let past = zone::zones().len() as u32;
        assert!(past >= 140);
        assert_eq!(call(&ctx, &mut m, "EnumDynamicTimeZoneInformation", &[past, 0x1000]), ERROR_NO_MORE_ITEMS);
        // A zone goes through the structure and back unchanged.
        let mut sydney = zone::find("AUS Eastern Standard Time").unwrap();
        assert_eq!(zone_of_bytes(&dtzi_bytes(&sydney)), sydney);
        sydney.daylight_disabled = true;
        let back = zone_of_bytes(&dtzi_bytes(&sydney));
        assert!(back.daylight_disabled && back.key == sydney.key);
    }

    #[test]
    fn the_c_runtime_gets_the_zone_and_its_daylight_time() {
        let _drive = Drive::new("crt");
        zone::save(&zone::find("Eastern Standard Time").unwrap());
        let (timezone, daylight, dstbias, std_name, dst_name) = crt_zone();
        assert_eq!((timezone, daylight, dstbias), (18_000, 1, -3600));
        assert_eq!((std_name.as_str(), dst_name.as_str()), ("Eastern Standard Time", "Eastern Daylight Time"));
        // 2026-07-01 16:00 UTC is 12:00 EDT.
        let utc = super::super::days_from_civil(2026, 7, 1) * 86_400 + 16 * 3600;
        let (local, dst) = crt_local(utc);
        assert!(dst);
        assert_eq!(local.rem_euclid(86_400), 12 * 3600);
        assert_eq!(crt_utc(local, -1), utc);
        assert_eq!(crt_utc(local, 1), utc);
        assert_eq!(crt_utc(local, 0), utc + 3600);
    }

    #[test]
    fn mktime_of_a_time_out_of_range_is_minus_one() {
        let _drive = Drive::new("crt-range");
        zone::save(&zone::find("Eastern Standard Time").unwrap());
        // A struct tm of garbage (Qt's NotepadNext passes one): no
        // overflow, -1 as the C runtime answers.
        for local in [i64::MAX / 2, i64::MIN / 2, 1 << 50, -(1 << 40)] {
            for isdst in [-1, 0, 1] {
                assert_eq!(crt_utc(local, isdst), -1, "{local} {isdst}");
            }
        }
        // 1970 and 3000 are the C runtime's limits, in UTC.
        assert_eq!(crt_utc(0, 0), 5 * 3600);
        assert_eq!(crt_utc(-5 * 3600 - 1, 0), -1, "before 1970 UTC");
        let last = super::super::days_from_civil(3000, 12, 31) * 86_400 + 86_399;
        assert_eq!(last, CRT_TIME_MAX);
        assert_eq!(crt_utc(last - 5 * 3600, 0), CRT_TIME_MAX);
        assert_eq!(crt_utc(last - 5 * 3600 + 1, 0), -1, "after 3000");
    }

    fn date_at(memory: &mut Sparse, va: u32) -> (u16, u16, u16, u16) {
        let t = SystemTime::from_bytes(&memory.read_bytes(va, 16).unwrap());
        (t.month, t.weekday, t.day, t.hour)
    }

    #[test]
    fn a_years_rule_is_that_years_dynamic_dst_entry() {
        let _drive = Drive::new("year");
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let pacific = zone::find("Pacific Standard Time").unwrap();
        let _ = m.write_bytes(0x1000, &dtzi_bytes(&pacific));
        // 2006: the first Sunday of April to the last of October, 02:00.
        assert_eq!(call(&ctx, &mut m, "GetTimeZoneInformationForYear", &[2006, 0x1000, 0x2000]), 1);
        assert_eq!(m.read_u32(0x2000), Some(480));
        assert_eq!(date_at(&mut m, 0x2000 + 152), (4, 0, 1, 2));
        assert_eq!(date_at(&mut m, 0x2000 + 68), (10, 0, 5, 2));
        // 2007 on: the second Sunday of March to the first of November.
        call(&ctx, &mut m, "GetTimeZoneInformationForYear", &[2007, 0x1000, 0x2000]);
        assert_eq!((date_at(&mut m, 0x2000 + 152), date_at(&mut m, 0x2000 + 68)), ((3, 0, 2, 2), (11, 0, 1, 2)));
        // Mexico City in 2023: no daylight time, no dates.
        let _ = m.write_bytes(0x1000, &dtzi_bytes(&zone::find("Central Standard Time (Mexico)").unwrap()));
        call(&ctx, &mut m, "GetTimeZoneInformationForYear", &[2023, 0x1000, 0x2000]);
        assert_eq!(m.read_bytes(0x2000 + 152, 16).unwrap(), vec![0; 16]);
        call(&ctx, &mut m, "GetTimeZoneInformationForYear", &[2022, 0x1000, 0x2000]);
        assert_eq!(date_at(&mut m, 0x2000 + 152), (4, 0, 1, 2));
        // NULL: the machine's zone.
        zone::save(&pacific);
        call(&ctx, &mut m, "GetTimeZoneInformationForYear", &[2006, 0, 0x2000]);
        assert_eq!(date_at(&mut m, 0x2000 + 152), (4, 0, 1, 2));
    }

    #[test]
    fn the_ex_conversions_use_the_years_rule_and_the_plain_ones_the_rule_given() {
        let _drive = Drive::new("ex");
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let pacific = zone::find("Pacific Standard Time").unwrap();
        let _ = m.write_bytes(0x1000, &dtzi_bytes(&pacific));
        // 2006-03-20 20:00 UTC: 12:00 PST that year (13:00 PDT by today's rule).
        let at = SystemTime { year: 2006, month: 3, weekday: 1, day: 20, hour: 20, minute: 0, second: 0, millis: 0 };
        let _ = m.write_bytes(0x2000, &at.to_bytes());
        assert_eq!(call(&ctx, &mut m, "SystemTimeToTzSpecificLocalTimeEx", &[0x1000, 0x2000, 0x3000]), 1);
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x3000, 16).unwrap()).hour, 12);
        assert_eq!(call(&ctx, &mut m, "TzSpecificLocalTimeToSystemTimeEx", &[0x1000, 0x3000, 0x4000]), 1);
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x4000, 16).unwrap()), at);
        // The plain function has only the TIME_ZONE_INFORMATION's one rule.
        let _ = m.write_bytes(0x1000, &tzi_bytes(&pacific));
        call(&ctx, &mut m, "SystemTimeToTzSpecificLocalTime", &[0x1000, 0x2000, 0x3000]);
        assert_eq!(SystemTime::from_bytes(&m.read_bytes(0x3000, 16).unwrap()).hour, 13);
    }
}
