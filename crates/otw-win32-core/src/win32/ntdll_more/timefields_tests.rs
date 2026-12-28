//! Time fields and the timer resolution against Windows' answers to
//! `conf2255 time`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, call, hex, status, words};
use crate::win32::GuestMemory;

const TIME: u64 = 0x1_0000;
const FIELDS: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;

/// RtlQueryPerformanceFrequency is what KERNEL32's QueryPerformanceFrequency
/// is, for a program that asks NTDLL (#2485: it had no argument count, so
/// an import of it did not resolve).
#[test]
fn the_native_performance_frequency_is_kernel32s() {
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::{Args, SystemCalls};
    for (ctx, mut m, _) in both() {
        let _ = m.write_bytes_at(OUT, &[0; 16]);
        assert_eq!(status(&ctx, &mut m, "RtlQueryPerformanceFrequency", &[OUT]), 1);
        let import = ImportName::ByName("QueryPerformanceFrequency".into());
        let args = if m.1 == 8 { Args::new(vec![OUT + 8], true) } else { Args::narrow(&[OUT as u32 + 8]) };
        let kernel32 = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &args, 0).expect("QueryPerformanceFrequency");
        assert_eq!(kernel32.value, 1);
        let native = m.read_bytes_at(OUT, 8).unwrap();
        assert_ne!(native, vec![0; 8], "a frequency");
        assert_eq!(native, m.read_bytes_at(OUT + 8, 8).unwrap(), "{}-bit", m.1 * 8);
    }
}

#[test]
fn a_time_becomes_its_fields() {
    for (ctx, mut m, windows) in both() {
        for time in [0u64, 864_000_000_000, 132_223_104_000_000_000, 132_223_104_000_000_000 + 37_230_005 * 10_000, 0x7FFF_FFFF_FFFF_FFFF, 125_911_584_000_000_000, 127_252_512_000_000_000, 9999] {
            let _ = m.write_bytes_at(TIME, &time.to_le_bytes());
            let _ = m.write_bytes_at(FIELDS, &[0x7F; 16]);
            call(&ctx, &mut m, "RtlTimeToTimeFields", &[TIME, FIELDS]);
            let f: Vec<i16> = m.read_bytes_at(FIELDS, 16).unwrap().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            let shown = format!("{}-{}-{} {}:{}:{}.{} weekday {}", f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7]);
            assert_eq!(shown, answer(windows, &format!("time RtlTimeToTimeFields {time:016X}")));
        }
    }
}

#[test]
fn fields_become_a_time_only_when_each_is_in_range() {
    let cases: [[i16; 7]; 18] = [
        [2020, 1, 1, 0, 0, 0, 0], [2000, 2, 29, 23, 59, 59, 999], [1900, 2, 29, 0, 0, 0, 0], [1601, 1, 1, 0, 0, 0, 0], [1600, 12, 31, 0, 0, 0, 0],
        [2020, 13, 1, 0, 0, 0, 0], [2020, 0, 1, 0, 0, 0, 0], [2020, 4, 31, 0, 0, 0, 0], [2020, 1, 0, 0, 0, 0, 0], [2020, 1, 1, 24, 0, 0, 0],
        [2020, 1, 1, 0, 60, 0, 0], [2020, 1, 1, 0, 0, 60, 0], [2020, 1, 1, 0, 0, 0, 1000], [30827, 12, 31, 23, 59, 59, 999], [30828, 1, 1, 0, 0, 0, 0],
        [2020, 1, 1, -1, 0, 0, 0], [2100, 2, 29, 0, 0, 0, 0], [2400, 2, 29, 0, 0, 0, 0],
    ];
    for (ctx, mut m, windows) in both() {
        for f in cases {
            let mut bytes: Vec<u8> = f.iter().flat_map(|v| v.to_le_bytes()).collect();
            bytes.extend_from_slice(&9i16.to_le_bytes());
            let _ = m.write_bytes_at(FIELDS, &bytes);
            let _ = m.write_bytes_at(TIME, &0x1111_1111_1111_1111u64.to_le_bytes());
            let ok = call(&ctx, &mut m, "RtlTimeFieldsToTime", &[FIELDS, TIME]) as u8;
            let time = u64::from_le_bytes(m.read_bytes_at(TIME, 8).unwrap().try_into().unwrap());
            let key = format!("time RtlTimeFieldsToTime {}-{}-{} {}:{}:{}.{}", f[0], f[1], f[2], f[3], f[4], f[5], f[6]);
            assert_eq!(format!("{ok} {time:016X}"), answer(windows, &key), "{key}");
        }
    }
}

#[test]
fn the_timer_resolution_is_kept_between_its_bounds() {
    for (ctx, mut m, windows) in both() {
        let read = |m: &mut super::super::testing::Sparse, index: u32| m.read_u32(OUT as u32 + 4 * index).unwrap();
        let line = words(windows, "time NtQueryTimerResolution");
        assert_eq!(status(&ctx, &mut m, "NtQueryTimerResolution", &[OUT, OUT + 4, OUT + 8]), hex(line[0]));
        let (coarse, fine) = (read(&mut m, 0), read(&mut m, 1));
        assert_eq!((coarse.to_string().as_str(), fine.to_string().as_str()), (line[2], line[4]));
        assert_eq!(read(&mut m, 2), coarse, "nothing asked for a finer one");
        // Releasing what was never set fails; the current one is still written.
        let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
        assert_eq!(status(&ctx, &mut m, "NtSetTimerResolution", &[u64::from(coarse), 0, OUT]), hex(words(windows, "time NtSetTimerResolution unset")[0]));
        assert_eq!(read(&mut m, 0), coarse);
        assert_eq!(status(&ctx, &mut m, "NtSetTimerResolution", &[20_000, 1, OUT]), hex(words(windows, "time NtSetTimerResolution set 2ms")[0]));
        assert_eq!(read(&mut m, 0), 20_000);
        assert_eq!(status(&ctx, &mut m, "NtQueryTimerResolution", &[OUT, OUT + 4, OUT + 8]), 0);
        assert_eq!(read(&mut m, 2), 20_000, "the one the process set");
        assert_eq!(status(&ctx, &mut m, "NtSetTimerResolution", &[20_000, 0, OUT]), hex(answer(windows, "time NtSetTimerResolution release")));
        assert_eq!(status(&ctx, &mut m, "NtSetTimerResolution", &[0, 1, OUT]), 0);
        assert_eq!(read(&mut m, 0), fine, "{}", answer(windows, "time NtSetTimerResolution set 0"));
        assert_eq!(status(&ctx, &mut m, "NtSetTimerResolution", &[0, 0, OUT]), 0);
        assert_eq!(status(&ctx, &mut m, "NtSetTimerResolution", &[0xFFFF_FFFF, 1, OUT]), 0);
        assert_eq!(read(&mut m, 0), coarse, "{}", answer(windows, "time NtSetTimerResolution set max"));
    }
}

#[test]
fn the_performance_counter_needs_its_counter_pointer() {
    for (ctx, mut m, windows) in both() {
        let _ = m.write_bytes_at(OUT, &[0; 16]);
        assert_eq!(status(&ctx, &mut m, "NtQueryPerformanceCounter", &[OUT, OUT + 8]), hex(words(windows, "time NtQueryPerformanceCounter")[0]));
        assert_ne!(m.read_bytes_at(OUT + 8, 8).unwrap(), vec![0; 8], "the frequency");
        assert_eq!(status(&ctx, &mut m, "NtQueryPerformanceCounter", &[OUT, 0]), hex(answer(windows, "time NtQueryPerformanceCounter nofrequency")));
        assert_eq!(status(&ctx, &mut m, "NtQueryPerformanceCounter", &[0, 0]), hex(answer(windows, "time NtQueryPerformanceCounter nocounter")));
    }
}
