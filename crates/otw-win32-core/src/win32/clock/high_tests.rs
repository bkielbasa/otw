//! A 64-bit program's SYSTEMTIMEs, FILETIMEs and time zone structures
//! above 4 GiB are read and written whole (#2065): GetLocalTime's out was
//! written at its low half in the arm a 64-bit program reaches first.
//! Nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn clock(ctx: &ApiContext, m: &mut High, name: &str, wide: &[u64]) -> u32 {
    let narrow: Vec<u32> = wide.iter().map(|&v| v as u32).collect();
    let outcome = crate::win32::x64::as_call(ctx, wide, || super::api::dispatch(ctx, m, name, &narrow));
    outcome.unwrap_or_else(|| panic!("{name} not handled")).value
}

fn word(m: &mut High, at: u64) -> u16 {
    m.read_u16_at(at).unwrap()
}

#[test]
fn time_and_zone_structures_above_4_gib_are_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP, &[0xAA; 0x400]);
    // GetLocalTime, GetSystemTime: a SYSTEMTIME with a year and a month.
    for (name, at) in [("GetLocalTime", HEAP), ("GetSystemTime", HEAP + 0x20)] {
        clock(&ctx, &mut m, name, &[at]);
        assert!(word(&mut m, at) >= 1601, "{name}'s wYear");
        assert!((1..=12).contains(&word(&mut m, at + 2)), "{name}'s wMonth");
    }
    // GetSystemTimeAsFileTime: past 1601.
    clock(&ctx, &mut m, "GetSystemTimeAsFileTime", &[HEAP + 0x40]);
    assert_ne!(m.read_u64_at(HEAP + 0x40), Some(0xAAAA_AAAA_AAAA_AAAA));
    // A zone of bias 0 and no daylight time up there: the time converted
    // through it is the same time.
    let zone = HEAP + 0x100;
    m.write_bytes_at(zone, &[0; 172]).unwrap();
    let time = HEAP + 0x200;
    let mut systemtime = Vec::new();
    // 15 March 2024, a Friday.
    for value in [2024u16, 3, 5, 15, 10, 20, 30, 0] {
        systemtime.extend_from_slice(&value.to_le_bytes());
    }
    m.write_bytes_at(time, &systemtime).unwrap();
    let local = HEAP + 0x220;
    assert_eq!(clock(&ctx, &mut m, "SystemTimeToTzSpecificLocalTime", &[zone, time, local]), 1);
    assert_eq!(m.read_bytes_at(local, 16).map(|b| b[..14].to_vec()), Some(systemtime[..14].to_vec()));
    // GetTimeZoneInformation and the year's rule: the bias and names
    // written whole (a TIME_ZONE_INFORMATION of 172 bytes).
    let tzi = HEAP + 0x300;
    clock(&ctx, &mut m, "GetTimeZoneInformation", &[tzi]);
    assert_eq!(m.read_bytes_at(tzi + 172, 1), Some(vec![0xAA]), "nothing past it");
    assert_ne!(m.read_bytes_at(tzi, 4), Some(vec![0xAA; 4]));
    let year = HEAP + 0x3B0;
    m.write_bytes_at(year, &[0xAA; 4]).unwrap();
    assert_eq!(clock(&ctx, &mut m, "GetTimeZoneInformationForYear", &[2024, 0, year]), 1);
    assert_ne!(m.read_bytes_at(year, 4), Some(vec![0xAA; 4]));
    // FileTimeToLocalFileTime, there and back.
    let (file, out, back) = (HEAP + 0x40, HEAP + 0x60, HEAP + 0x68);
    m.write_u64_at(file, 133_000_000_000_000_000).unwrap();
    assert_eq!(clock(&ctx, &mut m, "FileTimeToLocalFileTime", &[file, out]), 1);
    assert_eq!(clock(&ctx, &mut m, "LocalFileTimeToFileTime", &[out, back]), 1);
    assert_eq!(m.read_u64_at(back), Some(133_000_000_000_000_000));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
