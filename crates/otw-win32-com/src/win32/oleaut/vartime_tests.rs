//! SystemTimeToVariantTime and VariantTimeToSystemTime against Windows'
//! answers to `conf2229.c` (testdata/conf2229-variant-windows.txt, the
//! same for x86 and x64), as a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::{call, context, Probe};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/conf2229-variant-windows.txt");
/// The probe's SYSTEMTIMEs (year, month, day, hour, minute, second, ms).
const TIMES: [[u16; 7]; 22] = [
    [2000, 1, 1, 0, 0, 0, 0], [2000, 1, 1, 12, 0, 0, 0], [2000, 1, 1, 12, 0, 0, 500], [1899, 12, 30, 0, 0, 0, 0],
    [1899, 12, 29, 6, 0, 0, 0], [100, 1, 1, 0, 0, 0, 0], [99, 1, 1, 0, 0, 0, 0], [9999, 12, 31, 23, 59, 59, 0],
    [2000, 13, 1, 0, 0, 0, 0], [2000, 2, 30, 0, 0, 0, 0], [2000, 1, 1, 24, 0, 0, 0], [2000, 1, 1, 0, 60, 0, 0],
    [2000, 0, 1, 0, 0, 0, 0], [2000, 1, 0, 0, 0, 0, 0], [1, 1, 1, 0, 0, 0, 0], [30, 1, 1, 0, 0, 0, 0],
    [31, 1, 1, 0, 0, 0, 0], [49, 1, 1, 0, 0, 0, 0], [50, 1, 1, 0, 0, 0, 0], [0, 1, 1, 0, 0, 0, 0],
    [2000, 1, 1, 0, 0, 60, 0], [2000, 1, 40, 0, 0, 0, 0],
];
const VALUES: [f64; 10] = [0.0, 36526.5, -1.25, -0.5, 2958465.999988426, 2958466.0, -657434.0, -657435.0, 1.0 / 86400.0 / 2.0, 36526.99999999];
const ST: u64 = 0x4000;
const OUT: u64 = 0x4100;

fn answer(case: &str) -> &'static str {
    let prefix = format!("variant {case}: ");
    WINDOWS.lines().find_map(|l| l.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

#[test]
fn a_system_time_is_the_ole_date_windows_makes_of_it() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut probe = Probe::new(&ctx, ptr);
        for (i, time) in TIMES.iter().enumerate() {
            let [year, month, day, hour, minute, second, ms] = *time;
            let fields = [year, month, 6, day, hour, minute, second, ms];
            let bytes: Vec<u8> = fields.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = probe.memory.write_bytes(ST as u32, &bytes);
            let _ = probe.memory.write_bytes(OUT as u32, &(-12345.0f64).to_bits().to_le_bytes());
            let ok = call(&mut probe, "SystemTimeToVariantTime", &[ST, OUT]);
            let v = f64::from_bits(u64::from_le_bytes(probe.memory.read_bytes(OUT as u32, 8).unwrap().try_into().unwrap()));
            let windows = answer(&format!("SystemTimeToVariantTime {i}"));
            let (ok_text, v_text) = windows.split_once(' ').unwrap();
            assert_eq!(format!("ok={ok}"), ok_text, "{ptr} {i}");
            let expected: f64 = v_text["v=".len()..].parse().unwrap();
            assert!((v - expected).abs() < 1e-9, "{ptr} {i}: {v} for {windows}");
        }
    }
}

#[test]
fn an_ole_date_is_the_system_time_windows_makes_of_it() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut probe = Probe::new(&ctx, ptr);
        for (i, &value) in VALUES.iter().enumerate() {
            let _ = probe.memory.write_bytes(OUT as u32, &[0xAB; 16]);
            let ok = call(&mut probe, "VariantTimeToSystemTime", &[value.to_bits(), OUT]);
            let f: Vec<u16> = (0..8).map(|k| u16::from_le_bytes(probe.memory.read_bytes(OUT as u32 + 2 * k, 2).unwrap().try_into().unwrap())).collect();
            let got = format!("ok={ok} {}-{}-{} {}:{}:{}.{} dow={}", f[0], f[1], f[3], f[4], f[5], f[6], f[7], f[2]);
            assert_eq!(got, answer(&format!("VariantTimeToSystemTime {i}")), "{ptr} {i}");
        }
    }
}
