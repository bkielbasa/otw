//! A double as text in a buffer of the program's (#2480): `_ecvt_s`,
//! `_fcvt_s`, `_gcvt` and `_gcvt_s`, as Windows answered `inv2424.c` and
//! `crt2480.c` (testdata/inv2424-windows.txt, crt2480-windows.txt):
//!
//! - `_ecvt_s(buffer, size, value, digits, &point, &sign)` and
//!   `_fcvt_s` write `_ecvt`'s and `_fcvt`'s digits: 0. The digits are
//!   followed by two NULs, which the buffer must hold too (`_fcvt_s`
//!   writes one where rounding made the number a digit longer: 0.5 with
//!   no decimals is "1"). A NULL buffer or a size of 0 is EINVAL; then
//!   the buffer is emptied, and a NULL place for the point or the sign is
//!   EINVAL, digits that do not fit ERANGE (`_ecvt_s` leaves a NUL where
//!   the digits that fit would end).
//! - `_gcvt(value, digits, buffer)` writes the value with that many
//!   significant digits: with an exponent of three digits ("1.23e+005")
//!   when the value's own is below -2 or not below `digits`, else as a
//!   plain number; then the zeros that end the fraction are cut, the
//!   point stays ("100.", "1.e+010"). What was written before the cut
//!   stays behind the NUL. It answers the buffer; a NULL one is EINVAL
//!   and NULL.
//! - `_gcvt_s(buffer, size, value, digits)` is that: 0. A NULL buffer or
//!   a size of 0 is EINVAL; digits not below the size, or text that does
//!   not fit before the cut, ERANGE, the buffer emptied.
//!
//! All of these call the invalid-parameter handler before they set
//! errno.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_gcvt" => 3,
        "_gcvt_s" => 4,
        "_ecvt_s" | "_fcvt_s" => 6,
        _ => return None,
    })
}

/// The double at argument `at` and the other arguments in their order: an
/// x64 program passes it in the XMM register of its place, an ARM64 one
/// in the first floating-point register, the others closed up.
fn split(memory: &mut dyn GuestMemory, a: &[u64], at: usize) -> (f64, Vec<u64>) {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if memory.is_arm64() {
        return (f64_arg(memory, 0), (0..a.len().max(6)).map(arg).collect());
    }
    (f64_arg(memory, at), (0..a.len().max(6)).filter(|&i| i != at).map(arg).collect())
}

/// The decimal exponent of a value: 2 for 123.456, -5 for 0.000012345.
fn exponent(value: f64) -> i32 {
    let text = format!("{:e}", value.abs());
    text.split_once('e').and_then(|(_, exponent)| exponent.parse().ok()).unwrap_or(0)
}

/// `_gcvt`'s text: as it is first written, and with the fraction's last
/// zeros cut. `extra`: a second NUL follows (a plain number without
/// fraction).
fn gcvt(value: f64, digits: i32) -> (Vec<u8>, Vec<u8>, bool) {
    let point = if value == 0.0 || !value.is_finite() { 0 } else { exponent(value) + 1 };
    let magnitude = point - 1;
    let scientific = magnitude < -1 || magnitude > digits - 1;
    let written = if scientific {
        let (mantissa, exponent) = if digits < 1 {
            (String::new(), exponent(value))
        } else {
            let text = format!("{:.*e}", (digits - 1) as usize, value.abs());
            let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
            (mantissa.to_string(), exponent.parse().unwrap_or(0))
        };
        let sign = if value.is_sign_negative() && !mantissa.is_empty() { "-" } else { "" };
        format!("{sign}{mantissa}e{}{:03}", if exponent < 0 { '-' } else { '+' }, exponent.abs())
    } else {
        format!("{:.*}", (digits - point).max(0) as usize, value)
    };
    let written = written.into_bytes();
    let mut cut = written.clone();
    if let Some(dot) = cut.iter().position(|&byte| byte == b'.') {
        let stop = cut[dot..].iter().position(|&byte| byte == b'e').map_or(cut.len(), |at| dot + at);
        let mut keep = stop;
        while cut[keep - 1] == b'0' {
            keep -= 1;
        }
        cut.drain(keep..stop);
    }
    let extra = !scientific && !written.contains(&b'.');
    (written, cut, extra)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let fail = |memory: &mut dyn GuestMemory, errno: u32| {
        invalid::parameter_first(ctx, memory, errno);
        u64::from(errno)
    };
    let value = match name {
        "_gcvt" => {
            let (value, rest) = split(memory, a, 0);
            let (digits, buffer) = (rest[0] as u32 as i32, rest[1]);
            if buffer == 0 {
                fail(memory, EINVAL);
                0
            } else {
                let (mut written, mut cut, extra) = gcvt(value, digits);
                let point = numtext::point(ctx, memory);
                numtext::pointed(&mut written, point);
                numtext::pointed(&mut cut, point);
                put_c(memory, buffer, &written);
                if extra {
                    let _ = memory.write_bytes_at(buffer + written.len() as u64 + 1, &[0]);
                }
                put_c(memory, buffer, &cut);
                buffer
            }
        }
        "_gcvt_s" => {
            let (value, rest) = split(memory, a, 2);
            let (buffer, size, digits) = (rest[0], rest[1], rest[2] as u32 as i32);
            if buffer == 0 || size == 0 {
                return Some(ApiOutcome::wide(fail(memory, EINVAL), count));
            }
            let _ = memory.write_bytes_at(buffer, &[0]);
            let (mut written, mut cut, extra) = gcvt(value, digits.max(0));
            let point = numtext::point(ctx, memory);
            numtext::pointed(&mut written, point);
            numtext::pointed(&mut cut, point);
            if digits < 0 || digits as u64 >= size || (written.len() + 1 + usize::from(extra)) as u64 > size {
                fail(memory, ERANGE)
            } else {
                put_c(memory, buffer, &written);
                if extra {
                    let _ = memory.write_bytes_at(buffer + written.len() as u64 + 1, &[0]);
                }
                put_c(memory, buffer, &cut);
                0
            }
        }
        _ => {
            // _ecvt_s and _fcvt_s: (buffer, size, value, digits, &point, &sign).
            let (value, rest) = split(memory, a, 2);
            let (buffer, size, digits, point_at, sign_at) = (rest[0], rest[1], rest[2] as u32 as i32, rest[3], rest[4]);
            if buffer == 0 || size == 0 {
                return Some(ApiOutcome::wide(fail(memory, EINVAL), count));
            }
            let _ = memory.write_bytes_at(buffer, &[0]);
            if point_at == 0 || sign_at == 0 {
                return Some(ApiOutcome::wide(fail(memory, EINVAL), count));
            }
            let exact = name == "_ecvt_s";
            let (text, point) = if exact { fcvt::ecvt(value, digits) } else { fcvt::fcvt(value, digits) };
            // (The digits before any rounding made them one more.)
            let plain = if exact || value == 0.0 || !value.is_finite() {
                text.len()
            } else {
                (exponent(value) + 1).saturating_add(digits).max(0) as usize
            };
            if (plain as u64).saturating_add(2) > size {
                if exact && size >= 2 {
                    let _ = memory.write_bytes_at(buffer + (plain as u64).min(size - 2), &[0]);
                }
                fail(memory, ERANGE)
            } else {
                let mut bytes = text.into_bytes();
                bytes.resize(plain.max(bytes.len()) + 1, 0);
                bytes.resize(plain + 2, 0);
                let _ = memory.write_bytes_at(buffer, &bytes);
                let _ = memory.write_u32_at(point_at, point as u32);
                let _ = memory.write_u32_at(sign_at, u32::from(value.is_sign_negative() && value != 0.0));
                0
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}

#[cfg(test)]
mod tests {
    use super::gcvt;

    fn text(value: f64, digits: i32) -> String {
        String::from_utf8(gcvt(value, digits).1).unwrap()
    }

    #[test]
    fn gcvt_cuts_the_fractions_zeros_and_keeps_the_point() {
        assert_eq!(text(1.5, 3), "1.5");
        assert_eq!(text(100.0, 5), "100.");
        assert_eq!(text(1.0e10, 5), "1.e+010");
        assert_eq!(text(0.000012345, 3), "1.23e-005");
        assert_eq!(text(-123.456, 4), "-123.5");
        assert_eq!(text(0.0, 3), "0.");
        assert_eq!(text(123456.0, 3), "1.23e+005");
        assert_eq!(text(123456.0, 6), "123456");
        assert_eq!(text(999.96, 4), "1000.");
        assert_eq!(text(0.001, 5), "1.e-003");
        assert_eq!(text(-1.0e-100, 3), "-1.e-100");
        assert_eq!(text(0.1, 20), "0.10000000000000000555");
        assert_eq!(text(1.5, 0), "e+000");
    }

    #[test]
    fn gcvt_leaves_what_it_wrote_before_the_cut() {
        let (written, cut, extra) = gcvt(1.0e10, 5);
        assert_eq!((written.as_slice(), cut.as_slice(), extra), (&b"1.0000e+010"[..], &b"1.e+010"[..], false));
        assert!(gcvt(12.0, 2).2, "a plain number with no fraction: two NULs");
    }
}
