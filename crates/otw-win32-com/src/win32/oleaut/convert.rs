//! VariantChangeTypeEx's conversions between the scalar types, as
//! measured on Windows (sa1609.c rounds ct, fn and r3): integers from
//! floating point, currency and decimals rounded half to even (a
//! currency's negative value to a LONG64 rounded down), DISP_E_OVERFLOW
//! out of range, DISP_E_TYPEMISMATCH for text that is no number and for
//! NULL and errors, DISP_E_BADVARTYPE for a type that is none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::date;
use super::number::{self, Locale};
use super::value::*;

/// VariantChangeTypeEx's flags.
pub const VARIANT_NOVALUEPROP: u16 = 1;
pub const VARIANT_ALPHABOOL: u16 = 2;
pub const VARIANT_LOCALBOOL: u16 = 0x10;

/// What a conversion depends on besides the value.
pub struct Ctx<'a> {
    pub locale: &'a Locale,
    /// VARIANT_* flags (VariantChangeTypeEx), or a Var function's.
    pub flags: u16,
    /// A 64-bit process (its DOUBLEs are written a little differently).
    pub wide: bool,
    /// The year now, for a date written without one.
    pub year: i64,
    /// A Var function's VAR_* flags (VarBstrFromDate, VarDateFromStr).
    pub var_flags: u32,
    /// VarBstrFromBool: True and False as words without
    /// VARIANT_ALPHABOOL.
    pub bool_words: bool,
}

/// A number on the way between types: exactly as the source had it.
#[derive(Clone, Copy, Debug)]
enum Num {
    Int(i128),
    Float(f64, bool),
    Cy(i64),
    Dec(Decimal),
}

/// The types VariantChangeType converts to and from.
pub fn is_scalar(vt: u16) -> bool {
    matches!(vt, VT_EMPTY | VT_NULL | VT_I2 | VT_I4 | VT_R4 | VT_R8 | VT_CY | VT_DATE | VT_BSTR | VT_BOOL | VT_DECIMAL | VT_I1 | VT_UI1 | VT_UI2 | VT_UI4 | VT_I8 | VT_UI8 | VT_INT | VT_UINT)
}

/// A type VariantChangeType knows at all (else DISP_E_BADVARTYPE).
pub fn is_known(vt: u16) -> bool {
    let base = vt & VT_TYPEMASK;
    let flags = vt & !VT_TYPEMASK;
    if flags & !(VT_ARRAY | VT_BYREF) != 0 {
        return false;
    }
    matches!(base, 0..=14 | 16..=23 | 36)
}

fn integer_range(vt: u16) -> (i128, i128) {
    match vt {
        VT_I1 => (i8::MIN.into(), i8::MAX.into()),
        VT_UI1 => (0, u8::MAX.into()),
        VT_I2 => (i16::MIN.into(), i16::MAX.into()),
        VT_UI2 => (0, u16::MAX.into()),
        VT_I4 | VT_INT => (i32::MIN.into(), i32::MAX.into()),
        VT_UI4 | VT_UINT => (0, u32::MAX.into()),
        VT_I8 => (i64::MIN.into(), i64::MAX.into()),
        _ => (0, u64::MAX.into()),
    }
}

fn integer_value(vt: u16, v: i128) -> Value {
    match vt {
        VT_I1 => Value::I1(v as i8),
        VT_UI1 => Value::UI1(v as u8),
        VT_I2 => Value::I2(v as i16),
        VT_UI2 => Value::UI2(v as u16),
        VT_I4 => Value::I4(v as i32),
        VT_INT => Value::Int(v as i32),
        VT_UI4 => Value::UI4(v as u32),
        VT_UINT => Value::UInt(v as u32),
        VT_I8 => Value::I8(v as i64),
        _ => Value::UI8(v as u64),
    }
}

/// `x` rounded half to even, exactly (None: not finite or too large).
fn round_f64(x: f64) -> Option<i128> {
    if !x.is_finite() || x.abs() >= 1.7e38 {
        return None;
    }
    let floor = x.floor();
    let diff = x - floor;
    let base = floor as i128;
    Some(if diff > 0.5 || diff == 0.5 && base % 2 != 0 { base + 1 } else { base })
}

/// `x * 10^power` rounded half to even, worked out on `x`'s exact
/// binary value.
pub(super) fn scaled_f64(x: f64, power: u32) -> Option<i128> {
    if !x.is_finite() {
        return None;
    }
    if x == 0.0 {
        return Some(0);
    }
    let bits = x.abs().to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i32;
    let mantissa = if exponent == 0 { (bits & ((1 << 52) - 1)) << 1 } else { (bits & ((1 << 52) - 1)) | 1 << 52 };
    let shift = exponent.max(1) - 1075;
    let factor = 10u128.pow(power);
    let n = u128::from(mantissa).checked_mul(factor)?;
    let magnitude = if shift >= 0 {
        if shift > 40 {
            return None;
        }
        n.checked_mul(1u128 << shift)?
    } else {
        let s = (-shift) as u32;
        if s >= 128 {
            0
        } else {
            let q = n >> s;
            let r = n - (q << s);
            let half = 1u128 << (s - 1);
            if r > half || r == half && q % 2 == 1 {
                q + 1
            } else {
                q
            }
        }
    };
    let magnitude = i128::try_from(magnitude).ok()?;
    Some(if x < 0.0 { -magnitude } else { magnitude })
}

/// A decimal's value rounded to `scale` places half to even (a larger
/// scale only grows the mantissa).
fn dec_rescale(d: Decimal, scale: u32) -> Option<i128> {
    let s = u32::from(d.scale);
    let m = if s > scale {
        let diff = s - scale;
        if diff > 38 {
            0
        } else {
            number::round_div(d.mantissa, 10u128.pow(diff))
        }
    } else {
        d.mantissa.checked_mul(10u128.checked_pow(scale - s)?)?
    };
    let m = i128::try_from(m).ok()?;
    Some(if d.negative { -m } else { m })
}

/// The decimal of `x` written with `digits` significant digits (a
/// DOUBLE's 15, a FLOAT's 7) counted from its first digit before
/// rounding (a carry makes one more), as many trailing zeros left off
/// as the digits had places after the first (sa1609.c round r3: 0.0001
/// as a FLOAT is 0.00010).
pub(super) fn dec_from_float(x: f64, digits: usize) -> Option<Decimal> {
    if !x.is_finite() {
        return None;
    }
    if x == 0.0 || x.abs() < 1e-29 {
        return Some(Decimal::default());
    }
    let e = number::exponent_of(x);
    let (ds, rounded) = number::significant(x, digits);
    let mut mantissa: u128 = 0;
    for d in &ds {
        mantissa = mantissa * 10 + u128::from(*d);
    }
    if rounded > e {
        mantissa *= 10;
    }
    let mut scale = digits as i32 - 1 - e;
    while scale < 0 {
        mantissa = mantissa.checked_mul(10)?;
        scale += 1;
    }
    if scale > 28 {
        let diff = (scale - 28) as u32;
        mantissa = if diff > 38 { 0 } else { number::round_div(mantissa, 10u128.pow(diff)) };
        scale = 28;
    }
    // A DOUBLE's trailing zeros all go; a FLOAT's at most six of its
    // eight digits when rounding carried (1e-4f: 10 at scale 5, 1e-7f: 1
    // at scale 7; 1e-6: 1 at scale 6).
    let limit = if digits == 7 { digits - 1 } else { usize::MAX };
    let mut stripped = 0;
    while scale > 0 && mantissa != 0 && mantissa % 10 == 0 && stripped < limit {
        mantissa /= 10;
        scale -= 1;
        stripped += 1;
    }
    if mantissa == 0 {
        return Some(Decimal::default());
    }
    if mantissa > DEC_MAX {
        return None;
    }
    Some(Decimal { negative: x < 0.0, scale: scale as u8, mantissa })
}

fn dec_to_f64(d: Decimal) -> f64 {
    let v = d.mantissa as f64 / 10f64.powi(i32::from(d.scale));
    if d.negative {
        -v
    } else {
        v
    }
}

fn cy_to_f64(c: i64) -> f64 {
    c as f64 / 10000.0
}

/// The number a string holds, for a numeric type.
fn parse_number(text: &Option<Vec<u16>>, c: &Ctx) -> Result<number::Parsed, u32> {
    let units = text.clone().unwrap_or_default();
    number::parse(&units, c.locale).ok_or(DISP_E_TYPEMISMATCH)
}

fn num_of(v: &Value, to: u16, c: &Ctx) -> Result<Num, u32> {
    Ok(match v {
        Value::Empty => Num::Int(0),
        Value::Null | Value::Error(_) | Value::Object(..) => return Err(DISP_E_TYPEMISMATCH),
        Value::I1(x) => Num::Int((*x).into()),
        Value::UI1(x) => Num::Int((*x).into()),
        Value::I2(x) => Num::Int((*x).into()),
        Value::UI2(x) => Num::Int((*x).into()),
        Value::I4(x) | Value::Int(x) => Num::Int((*x).into()),
        Value::UI4(x) | Value::UInt(x) => Num::Int((*x).into()),
        Value::I8(x) => Num::Int((*x).into()),
        Value::UI8(x) => Num::Int((*x).into()),
        Value::Bool(x) => Num::Int((*x).into()),
        Value::R4(x) => Num::Float(f64::from(*x), true),
        Value::R8(x) | Value::Date(x) => Num::Float(*x, false),
        Value::Cy(x) => Num::Cy(*x),
        Value::Dec(d) => Num::Dec(*d),
        Value::Str(text) => {
            let parsed = parse_number(text, c)?;
            if let Some(bits) = parsed.radix_bits {
                let mut value: i128 = 0;
                for d in &parsed.digits {
                    value = value * 10 + i128::from(*d);
                }
                // A hexadecimal or octal number's bits are a signed
                // integer's of its width (sa1609.c rounds ct and r4):
                // `&HFFFF` is -1 to an integer of 16 bits or fewer (a
                // UI2's 65535 again, a UI1's overflow) and 65535 to wider
                // ones; `&HFFFFFFFF` is -1 to the integers of 32 bits or
                // fewer and to a DOUBLE (a UI4's 4294967295, an I8's
                // 4294967295); a wider one's low 32 bits are an I2's (an
                // I4's overflow). A FLOAT is taken as a DOUBLE (not
                // measured).
                let low32 = |v: i128| i128::from(v as u32 as i32);
                if bits <= 16 {
                    if value > 0x7FFF && matches!(to, VT_I1 | VT_UI1 | VT_I2) {
                        value -= 0x1_0000;
                    }
                } else if bits <= 32 {
                    if matches!(to, VT_I1 | VT_UI1 | VT_I2 | VT_UI2 | VT_I4 | VT_INT | VT_R4 | VT_R8) {
                        value = low32(value);
                    }
                } else if matches!(to, VT_I1 | VT_UI1 | VT_I2 | VT_UI2) {
                    value = low32(value);
                }
                return Ok(Num::Int(value));
            }
            match parsed.to_decimal() {
                Some(d) if !matches!(to, VT_R4 | VT_R8 | VT_DATE) => Num::Dec(d),
                _ => Num::Float(parsed.to_f64(), false),
            }
        }
    })
}

fn to_integer(n: Num, vt: u16) -> Result<Value, u32> {
    let (min, max) = integer_range(vt);
    let v = match n {
        Num::Int(i) => i,
        Num::Float(f, _) => round_f64(f).ok_or(DISP_E_OVERFLOW)?,
        Num::Cy(c) => {
            if vt == VT_I8 && c < 0 {
                i128::from(c).div_euclid(10000)
            } else {
                let m = i128::from(c);
                let q = number::round_div(m.unsigned_abs(), 10000) as i128;
                if m < 0 {
                    -q
                } else {
                    q
                }
            }
        }
        Num::Dec(d) => dec_rescale(d, 0).ok_or(DISP_E_OVERFLOW)?,
    };
    if v < min || v > max {
        return Err(DISP_E_OVERFLOW);
    }
    Ok(integer_value(vt, v))
}

fn to_f64(n: Num) -> f64 {
    match n {
        Num::Int(i) => i as f64,
        Num::Float(f, _) => f,
        Num::Cy(c) => cy_to_f64(c),
        Num::Dec(d) => dec_to_f64(d),
    }
}

fn to_cy(n: Num) -> Result<i64, u32> {
    let v = match n {
        Num::Int(i) => i.checked_mul(10000).ok_or(DISP_E_OVERFLOW)?,
        Num::Float(f, _) => scaled_f64(f, 4).ok_or(DISP_E_OVERFLOW)?,
        Num::Cy(c) => c.into(),
        Num::Dec(d) => dec_rescale(d, 4).ok_or(DISP_E_OVERFLOW)?,
    };
    i64::try_from(v).map_err(|_| DISP_E_OVERFLOW)
}

fn to_dec(n: Num) -> Result<Decimal, u32> {
    match n {
        Num::Int(i) => Ok(Decimal { negative: i < 0, scale: 0, mantissa: i.unsigned_abs() }),
        Num::Float(f, r4) => dec_from_float(f, if r4 { 7 } else { 15 }).ok_or(DISP_E_OVERFLOW),
        Num::Cy(c) => Ok(Decimal { negative: c < 0, scale: 4, mantissa: u128::from(c.unsigned_abs()) }),
        Num::Dec(d) => Ok(d),
    }
}

fn units(text: &str) -> Option<Vec<u16>> {
    Some(text.encode_utf16().collect())
}

fn bool_text(b: i16, c: &Ctx) -> String {
    if c.flags & VARIANT_LOCALBOOL != 0 {
        return if b != 0 { c.locale.true_name.clone() } else { c.locale.false_name.clone() };
    }
    if c.flags & VARIANT_ALPHABOOL != 0 || c.bool_words {
        return if b != 0 { "True".into() } else { "False".into() };
    }
    b.to_string()
}

fn to_bstr(v: &Value, c: &Ctx) -> Result<Value, u32> {
    let text = match v {
        Value::Empty => String::new(),
        Value::Null | Value::Error(_) | Value::Object(..) => return Err(DISP_E_TYPEMISMATCH),
        Value::Str(s) => return Ok(Value::Str(Some(s.clone().unwrap_or_default()))),
        Value::I1(x) => x.to_string(),
        Value::UI1(x) => x.to_string(),
        Value::I2(x) => x.to_string(),
        Value::UI2(x) => x.to_string(),
        Value::I4(x) | Value::Int(x) => x.to_string(),
        Value::UI4(x) | Value::UInt(x) => x.to_string(),
        Value::I8(x) => x.to_string(),
        Value::UI8(x) => x.to_string(),
        Value::Bool(b) => bool_text(*b, c),
        Value::R4(x) => number::format_float(f64::from(*x), 7, c.locale, c.wide),
        Value::R8(x) => number::format_float(*x, 15, c.locale, c.wide),
        Value::Cy(x) => number::format_scaled(*x < 0, u128::from(x.unsigned_abs()), 4, c.locale),
        Value::Dec(d) => number::format_scaled(d.negative, d.mantissa, u32::from(d.scale), c.locale),
        Value::Date(d) => date::format(*d, c.var_flags, c.locale).ok_or(E_INVALIDARG)?,
    };
    Ok(Value::Str(units(&text)))
}

fn bool_from_text(text: &Option<Vec<u16>>, c: &Ctx) -> Result<i16, u32> {
    let units = text.clone().unwrap_or_default();
    let s: String = char::decode_utf16(units.iter().copied()).map(|ch| ch.unwrap_or('\u{FFFD}')).collect();
    let word = s.trim();
    let english = c.flags & VARIANT_LOCALBOOL == 0 || c.locale.true_name == "True";
    let names: [(&str, i16); 4] = if english {
        [("True", -1), ("False", 0), ("#TRUE#", -1), ("#FALSE#", 0)]
    } else {
        [(c.locale.true_name.as_str(), -1), (c.locale.false_name.as_str(), 0), ("#TRUE#", -1), ("#FALSE#", 0)]
    };
    for (name, value) in names {
        if word.eq_ignore_ascii_case(name) {
            return Ok(value);
        }
    }
    let n = parse_number(text, c)?;
    Ok(if n.digits.is_empty() { 0 } else { -1 })
}

fn to_date(v: &Value, c: &Ctx) -> Result<f64, u32> {
    let d = match v {
        Value::Str(text) => {
            let units = text.clone().unwrap_or_default();
            return date::parse(&units, c.var_flags, c.locale, c.year).ok_or(DISP_E_TYPEMISMATCH);
        }
        Value::Date(d) => return Ok(*d),
        _ => to_f64(num_of(v, VT_DATE, c)?),
    };
    if !date::in_range(d) {
        return Err(DISP_E_OVERFLOW);
    }
    Ok(d)
}

/// `v` as type `to`.
pub fn change(v: &Value, to: u16, c: &Ctx) -> Result<Value, u32> {
    if !is_known(to) {
        return Err(DISP_E_BADVARTYPE);
    }
    if matches!(v, Value::Error(_)) {
        return Err(DISP_E_TYPEMISMATCH);
    }
    if !is_scalar(to) {
        return Err(DISP_E_TYPEMISMATCH);
    }
    if v.vt() == to {
        return Ok(v.clone());
    }
    match to {
        VT_EMPTY => {
            if matches!(v, Value::Null) {
                Err(DISP_E_TYPEMISMATCH)
            } else {
                Ok(Value::Empty)
            }
        }
        VT_NULL => Ok(Value::Null),
        VT_BSTR => to_bstr(v, c),
        VT_BOOL => match v {
            Value::Str(text) => bool_from_text(text, c).map(Value::Bool),
            _ => {
                let n = num_of(v, to, c)?;
                let zero = match n {
                    Num::Int(i) => i == 0,
                    Num::Float(f, _) => f == 0.0,
                    Num::Cy(c) => c == 0,
                    Num::Dec(d) => d.is_zero(),
                };
                Ok(Value::Bool(if zero { 0 } else { -1 }))
            }
        },
        VT_DATE => to_date(v, c).map(Value::Date),
        VT_R8 => {
            let f = to_f64(num_of(v, to, c)?);
            if !f.is_finite() {
                return Err(DISP_E_OVERFLOW);
            }
            Ok(Value::R8(f))
        }
        VT_R4 => {
            let f = to_f64(num_of(v, to, c)?);
            if !f.is_finite() || f.abs() > f64::from(f32::MAX) {
                return Err(DISP_E_OVERFLOW);
            }
            Ok(Value::R4(f as f32))
        }
        VT_CY => to_cy(num_of(v, to, c)?).map(Value::Cy),
        VT_DECIMAL => to_dec(num_of(v, to, c)?).map(Value::Dec),
        _ => {
            // VT_INT is no 64-bit integer's source (VT_UINT is).
            if matches!(v, Value::Int(_)) && matches!(to, VT_I8 | VT_UI8) {
                return Err(DISP_E_TYPEMISMATCH);
            }
            let n = num_of(v, to, c)?;
            if let (Num::Int(i), Some(width)) = (n, wraps(v, to)) {
                return Ok(integer_value(to, wrap(i, width, to)));
            }
            to_integer(n, to)
        }
    }
}

/// The width in bits a source's integer is taken modulo for target `to`:
/// a signed and an unsigned integer of one width are each other's bits,
/// and a VARIANT_BOOL's bits fill any unsigned integer (-1: all ones).
fn wraps(v: &Value, to: u16) -> Option<u32> {
    let width = |vt: u16| match vt {
        VT_I1 | VT_UI1 => 8,
        VT_I2 | VT_UI2 => 16,
        VT_I4 | VT_UI4 | VT_INT | VT_UINT => 32,
        _ => 64,
    };
    let signed = |vt: u16| matches!(vt, VT_I1 | VT_I2 | VT_I4 | VT_INT | VT_I8);
    let from = v.vt();
    let integer = matches!(from, VT_I1 | VT_UI1 | VT_I2 | VT_UI2 | VT_I4 | VT_UI4 | VT_INT | VT_UINT | VT_I8 | VT_UI8);
    if integer && width(from) == width(to) && signed(from) != signed(to) {
        return Some(width(to));
    }
    if from == VT_BOOL && !signed(to) {
        return Some(width(to));
    }
    None
}

/// `i`'s low `width` bits as an integer of type `to`.
fn wrap(i: i128, width: u32, to: u16) -> i128 {
    let bits = (i as u128) & ((1u128 << width) - 1);
    let signed = matches!(to, VT_I1 | VT_I2 | VT_I4 | VT_INT | VT_I8);
    if signed && bits >> (width - 1) == 1 {
        bits as i128 - (1i128 << width)
    } else {
        bits as i128
    }
}
