//! CertVerifyTimeValidity against what Windows answered `fib2152.c
//! certtime` (`../testdata/fib2152-windows.txt`, Server 2025). The probe's
//! `now-*` lines asked the clock and are left out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing;

const WINDOWS: &str = include_str!("../testdata/fib2152-windows.txt");

fn windows(bits: &str, case: &str) -> i64 {
    let prefix = format!("{bits} certtime {case}: ");
    let line = WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}"));
    line.split(' ').next().unwrap().parse().unwrap()
}

const INFO: u64 = 0x1000;
const TIME: u64 = 0x2000;
const T0: u64 = 132_000_000_000_000_000;
const T1: u64 = 133_000_000_000_000_000;

fn ask(ctx: &ApiContext, m: &mut testing::Sparse, time: u64, not_before: u64, not_after: u64) -> i64 {
    let (before_at, after_at) = validity_offsets(m.ptr_size() == 8);
    m.write_u64_at(INFO + before_at, not_before).unwrap();
    m.write_u64_at(INFO + after_at, not_after).unwrap();
    m.write_u64_at(TIME, time).unwrap();
    i64::from(call(ctx, m, "CertVerifyTimeValidity", &[TIME, INFO]).unwrap() as u32 as i32)
}

#[test]
fn a_time_is_before_within_or_after_a_certificates_validity_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", testing::x64()), ("x86", testing::x86())] {
        for (delta, label) in [(-1i64, "-1"), (0, "+0"), (1, "+1")] {
            let at = |t: u64| t.wrapping_add_signed(delta);
            assert_eq!(ask(&ctx, &mut m, at(T0), T0, T1), windows(bits, &format!("notbefore{label}")), "{bits} notbefore{label}");
            assert_eq!(ask(&ctx, &mut m, at(T1), T0, T1), windows(bits, &format!("notafter{label}")), "{bits} notafter{label}");
        }
        let high = |word: u64, low: u64| word << 32 | (low & 0xFFFF_FFFF);
        let far = high(0x7FFF_FFFF, T1);
        assert_eq!(ask(&ctx, &mut m, far, far, far), windows(bits, "equal-bounds-at"), "{bits} equal");
        assert_eq!(ask(&ctx, &mut m, high(0x1000, T1), far, high(0x10, T1)), windows(bits, "reversed-bounds-between"), "{bits} reversed");
    }
}
