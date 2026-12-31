//! The maths functions and the runtime's own of #2256 and #2257 that the
//! kept lines of `crt2256.c` (`crt2256_tests`) do not reach.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::invalid2424_tests::{Arg, Program, Runtime, BUF, IP};
use super::maths_more::{next_towards, remquo, tgamma};
use crate::win32::{GuestMemory, GuestMemoryAt};

#[test]
fn the_gamma_function_is_the_factorial_of_whole_numbers() {
    assert_eq!([1.0, 2.0, 3.0, 11.0].map(|x| tgamma(x).0), [1.0, 1.0, 2.0, 3_628_800.0]);
    let (large, error) = tgamma(171.5);
    assert!(large.is_finite() && large > 1e307 && error.is_none(), "{large}");
    assert_eq!(tgamma(172.0), (f64::INFINITY, Some(34)));
    assert_eq!(tgamma(-0.0).0, f64::NEG_INFINITY);
    assert!(tgamma(-1.0).0.is_nan() && tgamma(f64::NEG_INFINITY).0.is_nan());
    // Its recurrence, on both sides of 0.
    for x in [0.25, 1.75, 9.5, -0.3, -2.6] {
        let (next, here) = (tgamma(x + 1.0).0, x * tgamma(x).0);
        assert!((next - here).abs() < 1e-13 * next.abs(), "{x}: {next} {here}");
    }
}

#[test]
fn a_remainder_comes_with_its_multiple() {
    assert_eq!(remquo(5.0, 2.0), Some((1.0, 2)), "of two as near the even one");
    assert_eq!(remquo(7.0, 2.0), Some((-1.0, 4)));
    assert_eq!(remquo(-29.0, 3.0), Some((1.0, -10)));
    assert_eq!(remquo(29.0, -3.0), Some((-1.0, -10)));
    assert_eq!(remquo(1e300, 3.0).map(|(rest, _)| rest.abs() <= 1.5), Some(true));
    assert_eq!(remquo(4.0, f64::INFINITY), Some((4.0, 0)));
    assert_eq!((remquo(1.0, 0.0), remquo(f64::INFINITY, 1.0)), (None, None));
}

#[test]
fn the_next_float_is_one_bit_away() {
    assert_eq!(next_towards(1.0, 1.0 + 1e-12), f32::from_bits(1.0f32.to_bits() + 1));
    assert_eq!(next_towards(1.0, 0.0), f32::from_bits(1.0f32.to_bits() - 1));
    assert_eq!(next_towards(-1.0, 0.0), f32::from_bits((-1.0f32).to_bits() - 1));
    assert_eq!(next_towards(0.0, -1.0), -f32::from_bits(1));
    assert_eq!(next_towards(2.0, 2.0), 2.0);
}

#[test]
fn a_complex_numbers_size_is_read_from_where_it_is() {
    let mut p = Program::new(true, Runtime::Msvcrt);
    let z: Vec<u8> = [3.0f64, -4.0].iter().flat_map(|part| part.to_le_bytes()).collect();
    p.m.m.write_bytes_at(BUF, &z).unwrap();
    p.value("_cabs", &[BUF]);
    assert_eq!(p.m.result.map(f64::from_bits), Some(5.0));
    let mut p = Program::new(false, Runtime::Msvcrt);
    let outcome = p.outcome("_cabs", &[Arg::Double(3.0f64.to_bits()), Arg::Double(4.0f64.to_bits())]).unwrap();
    assert_eq!(outcome.wide.map(f64::from_bits), Some(5.0));
}

#[test]
fn a_pure_calls_handler_is_kept_and_run() {
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Ucrt);
        assert_eq!(p.value("_get_purecall_handler", &[]), 0);
        assert_eq!(p.value("_set_purecall_handler", &[super::invalid2424_tests::HANDLER]), 0);
        assert_eq!(p.value("_get_purecall_handler", &[]), super::invalid2424_tests::HANDLER);
        assert_eq!(p.m.runs, 0);
        assert!(p.outcome("_purecall", &[]).unwrap().exit_code.is_some());
        assert_eq!(p.m.runs, 1, "the handler, then the end");
    }
}

#[test]
fn an_assertion_ends_the_program() {
    let mut p = Program::new(true, Runtime::Ucrt);
    let (message, file) = (p.literal(b"x > 0\0"), p.literal(b"main.c\0"));
    let args = [message, file, 7].map(Arg::Word);
    assert_eq!(p.outcome("_assert", &args).unwrap().exit_code, Some(3));
}

#[test]
fn a_programs_multibyte_tables_are_where_it_is_told() {
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Ucrt);
        p.value("_setmbcp", &[932]);
        let (types, cases) = (p.value("__p__mbctype", &[]), p.value("__p__mbcasemap", &[]));
        // (The entry of byte 0x82, a lead and a trail byte.)
        assert_eq!(p.m.m.read_bytes_at(types + 0x83, 1).map(|entry| entry[0] & 0xC), Some(0xC));
        assert_eq!(p.m.m.read_bytes_at(cases + 0x41, 1), Some(b"a".to_vec()));
    }
}

#[test]
fn a_programs_windows_version_is_answered() {
    let mut p = Program::new(true, Runtime::Msvcrt);
    let version = crate::win32::unicode::compat_version(&p.ctx);
    assert_eq!(p.value("_get_winmajor", &[IP]), 0);
    assert_eq!(p.m.m.read_u32_at(IP), Some(version.major));
    assert_eq!(p.value("_get_winver", &[IP]), 0);
    assert_eq!(p.m.m.read_u32_at(IP), Some(version.major << 8 | version.minor));
    assert_eq!(p.value("_get_osver", &[0]), 22);
}
