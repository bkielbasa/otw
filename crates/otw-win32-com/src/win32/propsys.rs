//! PROPSYS.dll's conversions of a PROPVARIANT: `PropVariantToString`,
//! `PropVariantToStringAlloc`, `PropVariantToGUID` and
//! `PropVariantToUInt32` (#2773). Telegram Desktop reads a property of the
//! default audio device with the first as it starts; Shotcut and Wireshark
//! import the others. A property key as text (`key`, #2885).
//! `InitPropVariantFromCLSID` makes one: LosslessCut's notification that an
//! export is done calls it (#3020).
//!
//! As measured (`scripts/windows-oracle/propv2773.cpp`, Server 2025 and
//! 2022, x64 and x86; `propsys/testdata/propv2773-windows.txt`):
//!
//! - every out is cleared first: an empty string, a NULL pointer, a zero
//!   GUID, 0;
//! - a buffer too small gets what fits, ended, and
//!   `HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)`;
//! - no value (VT_EMPTY, VT_NULL) is an empty string, a zero GUID, 0;
//! - numbers are written without regard to the locale, a truth value as
//!   its number, times as `2025/07/28:20:41:31.427`; a counted array or a
//!   SAFEARRAY as its elements with `; ` between;
//! - a number is a UINT32 when it fits (a DOUBLE rounded, a half to the
//!   even one), an array when it has one element (or none: 0);
//! - text is read as a C number: `0x1F`, and `010` is 8;
//! - a GUID is only a VT_CLSID or text that starts with one in braces.
//!
//! Where Windows reads through a NULL pointer (a VT_LPWSTR of NULL as a
//! string, a VT_CLSID of NULL as a GUID, no buffer) these give
//! E_INVALIDARG. A BLOB is its bytes in hex; Windows adds one byte from
//! beyond its end, which is not copied here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::oleaut::abi::Mem;
use crate::win32::oleaut::value::{self, Value};
use crate::win32::oleaut::{date, number};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const INSUFFICIENT_BUFFER: u32 = 0x8007_007A;
const ARITHMETIC_OVERFLOW: u32 = 0x8007_0216;
const DISP_E_OVERFLOW: u32 = 0x8002_000A;
const TYPE_E_TYPEMISMATCH: u32 = 0x8002_8CA0;

const VT_LPSTR: u16 = 30;
const VT_LPWSTR: u16 = 31;
const VT_FILETIME: u16 = 64;
const VT_BLOB: u16 = 65;
const VT_CLSID: u16 = 72;
const VT_VECTOR: u16 = 0x1000;
const VT_ARRAY: u16 = 0x2000;
const VT_BYREF: u16 = 0x4000;

/// The most elements or bytes of one value read: a count that is garbage
/// must not take the memory.
const MOST: u32 = 1 << 20;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PropVariantToString" => 3,
        "PropVariantToStringAlloc" | "PropVariantToGUID" | "PropVariantToUInt32" | "PSPropertyKeyFromString" => 2,
        "PSStringFromPropertyKey" => 3,
        "InitPropVariantFromCLSID" => 2,
        _ => return None,
    })
}

/// One value of a PROPVARIANT: its own, or an element of its array.
enum Item {
    /// A type OLEAUT32 has too.
    Plain(Value),
    Text(Vec<u16>),
    /// A VT_LPWSTR of NULL.
    NoText,
    Time(u64),
    Guid([u8; 16]),
    Blob(Vec<u8>),
}

/// What a PROPVARIANT holds.
enum Held {
    One(Item),
    Many(Vec<Item>),
}

/// The value of type `vt` stored at `at`.
fn item(mem: &mut Mem, vt: u16, at: u64) -> Result<Item, u32> {
    Ok(match vt {
        VT_LPWSTR => {
            let text = mem.ptr_at(at);
            mem.wide(text).map_or(Item::NoText, Item::Text)
        }
        VT_LPSTR => match mem.ptr_at(at) {
            0 => return Err(E_INVALIDARG),
            text => Item::Text(crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(mem.memory, text))),
        },
        value::VT_BSTR => {
            let text = mem.ptr_at(at);
            Item::Text(mem.bstr(text).unwrap_or_default())
        }
        VT_FILETIME => Item::Time(mem.u64(at)),
        VT_CLSID => match mem.ptr_at(at) {
            0 => return Err(E_INVALIDARG),
            guid => Item::Guid(guid_at(mem, guid)),
        },
        VT_BLOB => {
            let size = mem.u32(at).min(MOST);
            let bytes = mem.ptr_at(at + u64::from(mem.ptr));
            Item::Blob(if bytes == 0 { Vec::new() } else { mem.read(bytes, size as usize) })
        }
        value::VT_DISPATCH | value::VT_UNKNOWN | value::VT_DECIMAL => return Err(E_INVALIDARG),
        _ => {
            let bytes = mem.read(at, 8);
            Item::Plain(value::scalar_from(vt, &bytes, mem).ok_or(E_INVALIDARG)?)
        }
    })
}

fn guid_at(mem: &mut Mem, at: u64) -> [u8; 16] {
    mem.read(at, 16).try_into().unwrap_or_default()
}

/// The bytes one element of a counted array of `vt` takes.
fn element_size(vt: u16, ptr: u32) -> Option<u32> {
    match vt {
        VT_LPSTR | VT_LPWSTR => Some(ptr),
        VT_FILETIME => Some(8),
        _ => Some(value::element_size(vt, ptr)).filter(|&size| size != 0),
    }
}

/// `count` elements of `vt` at `at`.
fn items(mem: &mut Mem, vt: u16, at: u64, count: u32) -> Result<Held, u32> {
    if count == 0 {
        return Ok(Held::Many(Vec::new()));
    }
    let size = element_size(vt, mem.ptr).ok_or(TYPE_E_TYPEMISMATCH)?;
    if at == 0 || count > MOST {
        return Err(E_INVALIDARG);
    }
    let each = (0..u64::from(count)).map(|i| item(mem, vt, at + i * u64::from(size)));
    each.collect::<Result<Vec<Item>, u32>>().map(Held::Many)
}

/// The PROPVARIANT at `at`.
fn read(mem: &mut Mem, at: u64) -> Result<Held, u32> {
    if at == 0 {
        return Err(E_INVALIDARG);
    }
    let ptr = u64::from(mem.ptr);
    let vt = mem.u16(at);
    let base = vt & 0x0FFF;
    let field = at + 8;
    match vt & 0xF000 {
        0 => item(mem, vt, field).map(Held::One),
        VT_VECTOR => {
            let count = mem.u32(field);
            let elements = mem.ptr_at(field + ptr);
            items(mem, base, elements, count)
        }
        VT_ARRAY => {
            let array = mem.ptr_at(field);
            // (Its data after two WORDs and two DWORDs, then the bounds.)
            let data = array + if ptr == 8 { 16 } else { 12 };
            if array == 0 || mem.u16(array) != 1 {
                return Err(E_INVALIDARG);
            }
            let (elements, count) = (mem.ptr_at(data), mem.u32(data + ptr));
            items(mem, base, elements, count)
        }
        VT_BYREF => match mem.ptr_at(field) {
            0 => Err(E_INVALIDARG),
            to => item(mem, base, to).map(Held::One),
        },
        _ => Err(E_INVALIDARG),
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A DOUBLE as text: with 15 digits when those are the number, as
/// VarBstrFromR8 writes it, else with 18 as C's `%.18g` does.
fn double_text(x: f64, wide: bool) -> String {
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x.is_nan() {
        return "1.#QNAN".into();
    }
    if x.is_infinite() {
        return format!("{sign}{}", if wide { "inf" } else { "1.#INF" });
    }
    let short = number::format_float(x, 15, &number::Locale::en_us(), wide);
    if short.parse::<f64>() == Ok(x) {
        return short;
    }
    let (digits, exponent) = number::significant(x, 18);
    let mut text: String = digits.iter().map(|&d| char::from(b'0' + d)).collect();
    if (-4..18).contains(&exponent) {
        if exponent < 0 {
            text.insert_str(0, &"0".repeat(-exponent as usize));
        }
        text.insert(exponent.max(0) as usize + 1, '.');
        return format!("{sign}{}", text.trim_end_matches('0').trim_end_matches('.'));
    }
    text.insert(1, '.');
    let mantissa = text.trim_end_matches('0').trim_end_matches('.');
    format!("{sign}{mantissa}e{}{:03}", if exponent < 0 { '-' } else { '+' }, exponent.unsigned_abs())
}

fn time_text(year: i64, month: u32, day: u32, seconds: u32, milliseconds: u32) -> String {
    format!("{year:04}/{month:02}/{day:02}:{:02}:{:02}:{:02}.{milliseconds:03}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

impl Item {
    fn text(&self, wide: bool) -> Result<Vec<u16>, u32> {
        Ok(units(&match self {
            Item::Text(text) => return Ok(text.clone()),
            Item::NoText => return Err(E_INVALIDARG),
            Item::Guid(guid) => crate::win32::shell::guid_text(guid),
            Item::Blob(bytes) => bytes.iter().map(|b| format!("{b:02X}")).collect(),
            Item::Time(ticks) => {
                // A signed count of 100 ns since 1601.
                let ticks = i64::try_from(*ticks).map_err(|_| E_INVALIDARG)?;
                let (day, rest) = (ticks / 864_000_000_000, ticks % 864_000_000_000);
                let (year, month, day) = date::civil(day + date::serial(1601, 1, 1));
                time_text(year, month, day, (rest / 10_000_000) as u32, (rest / 10_000 % 1000) as u32)
            }
            Item::Plain(value) => match value {
                Value::Empty | Value::Null => String::new(),
                Value::I1(x) => x.to_string(),
                Value::UI1(x) => x.to_string(),
                Value::I2(x) | Value::Bool(x) => x.to_string(),
                Value::UI2(x) => x.to_string(),
                Value::I4(x) | Value::Int(x) => x.to_string(),
                Value::UI4(x) | Value::UInt(x) => x.to_string(),
                Value::I8(x) => x.to_string(),
                Value::UI8(x) => x.to_string(),
                Value::R4(x) => double_text(f64::from(*x), wide),
                Value::R8(x) => double_text(*x, wide),
                Value::Date(x) => {
                    if !date::in_range(*x) {
                        return Err(E_FAIL);
                    }
                    let parts = date::split(*x);
                    time_text(parts.year, parts.month, parts.day, parts.second, 0)
                }
                _ => return Err(TYPE_E_TYPEMISMATCH),
            },
        }))
    }

    fn u32(&self) -> Result<u32, u32> {
        let whole = |x: i128| u32::try_from(x).map_err(|_| ARITHMETIC_OVERFLOW);
        match self {
            Item::Text(text) => number_of(text),
            Item::NoText | Item::Time(_) | Item::Guid(_) | Item::Blob(_) => Err(TYPE_E_TYPEMISMATCH),
            Item::Plain(value) => match value {
                Value::Empty | Value::Null => Ok(0),
                Value::I1(x) => whole((*x).into()),
                Value::UI1(x) => whole((*x).into()),
                Value::I2(x) => whole((*x).into()),
                Value::UI2(x) => whole((*x).into()),
                Value::I4(x) | Value::Int(x) => whole((*x).into()),
                Value::UI4(x) | Value::UInt(x) => Ok(*x),
                Value::I8(x) => whole((*x).into()),
                Value::UI8(x) => whole((*x).into()),
                Value::Bool(x) => Ok(i32::from(*x) as u32),
                Value::R4(x) => rounded(f64::from(*x)),
                Value::R8(x) => rounded(*x),
                Value::Date(x) if !date::in_range(*x) => Err(E_FAIL),
                _ => Err(TYPE_E_TYPEMISMATCH),
            },
        }
    }
}

/// A DOUBLE as a UINT32: to the nearest, a half to the even one.
fn rounded(x: f64) -> Result<u32, u32> {
    if x.is_nan() || x.abs() > 4_294_967_296.0 {
        return Err(DISP_E_OVERFLOW);
    }
    let mut whole = x as i64;
    let rest = (x - whole as f64).abs();
    if rest > 0.5 || rest == 0.5 && whole % 2 != 0 {
        whole += if x < 0.0 { -1 } else { 1 };
    }
    u32::try_from(whole).map_err(|_| DISP_E_OVERFLOW)
}

/// Text as a UINT32: a C number (decimal, `0x`, octal after a 0) with a
/// plus or no sign, spaces before it but nothing after. One of up to 64
/// bits is out of range; a longer one is no number.
fn number_of(text: &[u16]) -> Result<u32, u32> {
    let text = String::from_utf16_lossy(text);
    let text = text.trim_start_matches([' ', '\t']);
    let digits = text.strip_prefix('+').unwrap_or(text);
    let (digits, radix) = match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None if digits.len() > 1 && digits.starts_with('0') => (&digits[1..], 8),
        None => (digits, 10),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return Err(TYPE_E_TYPEMISMATCH);
    }
    let value = u64::from_str_radix(digits, radix).map_err(|_| TYPE_E_TYPEMISMATCH)?;
    u32::try_from(value).map_err(|_| ARITHMETIC_OVERFLOW)
}

impl Held {
    fn text(&self, wide: bool) -> Result<Vec<u16>, u32> {
        let items = match self {
            Held::One(item) => return item.text(wide),
            Held::Many(items) => items,
        };
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                out.extend(units("; "));
            }
            out.extend(item.text(wide)?);
        }
        Ok(out)
    }

    fn u32(&self) -> Result<u32, u32> {
        match self {
            Held::One(item) => item.u32(),
            Held::Many(items) if items.iter().any(|item| matches!(item, Item::NoText)) => Err(E_INVALIDARG),
            Held::Many(items) => match items.as_slice() {
                [] => Ok(0),
                [item] => item.u32(),
                _ => Err(TYPE_E_TYPEMISMATCH),
            },
        }
    }
}

/// The function's HRESULT.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u32> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    debug_assert!(count <= 3);
    let mut mem = Mem::new(ctx, memory);
    let (from, out) = (arg(0), arg(1));
    match name {
        "PSPropertyKeyFromString" => return Some(key::from_string(&mut mem, from, out)),
        "PSStringFromPropertyKey" => return Some(key::to_string(&mut mem, from, out, arg(2) as u32)),
        _ => {}
    }
    if out == 0 {
        return Some(E_INVALIDARG);
    }
    Some(match name {
        "InitPropVariantFromCLSID" => from_clsid(&mut mem, from, out),
        "PropVariantToString" => to_string(&mut mem, from, out, arg(2) as u32),
        "PropVariantToStringAlloc" => {
            mem.put_ptr(out, 0);
            let wide = mem.ptr == 8;
            match read(&mut mem, from).and_then(|held| held.text(wide)) {
                Ok(text) => {
                    let block = mem.alloc(2 * (text.len() as u32 + 1));
                    put_text(&mut mem, block, &text);
                    mem.put_ptr(out, block);
                    S_OK
                }
                Err(error) => error,
            }
        }
        "PropVariantToGUID" => to_guid(&mut mem, from, out),
        _ => {
            let result = read(&mut mem, from).and_then(|held| held.u32());
            mem.put_u32(out, result.unwrap_or(0));
            result.err().unwrap_or(S_OK)
        }
    })
}

/// The PROPVARIANT at `out` made a VT_CLSID holding its own copy of the
/// GUID at `clsid`, the caller's to clear (#3020). No GUID is refused.
fn from_clsid(mem: &mut Mem, clsid: u64, out: u64) -> u32 {
    if clsid == 0 {
        return E_INVALIDARG;
    }
    let guid = guid_at(mem, clsid);
    let size = 8 + 2 * mem.ptr as usize;
    mem.write(out, &vec![0; size]);
    let copy = mem.alloc(16);
    if copy == 0 {
        return E_OUTOFMEMORY;
    }
    mem.write(copy, &guid);
    mem.put_u16(out, VT_CLSID);
    mem.put_ptr(out + 8, copy);
    S_OK
}

/// `text` and its end at `at` (0: nowhere).
fn put_text(mem: &mut Mem, at: u64, text: &[u16]) {
    if at != 0 {
        let bytes: Vec<u8> = text.iter().chain(&[0]).flat_map(|unit| unit.to_le_bytes()).collect();
        mem.write(at, &bytes);
    }
}

fn to_string(mem: &mut Mem, from: u64, buffer: u64, count: u32) -> u32 {
    // (Written whatever the count says, as Windows does.)
    mem.put_u16(buffer, 0);
    let wide = mem.ptr == 8;
    let held = read(mem, from);
    if count == 0 {
        return if matches!(&held, Ok(Held::Many(items)) if items.is_empty()) { S_OK } else { E_INVALIDARG };
    }
    match held.and_then(|held| held.text(wide)) {
        Ok(text) => {
            let room = count as usize - 1;
            put_text(mem, buffer, &text[..text.len().min(room)]);
            if text.len() > room { INSUFFICIENT_BUFFER } else { S_OK }
        }
        Err(error) => error,
    }
}

fn to_guid(mem: &mut Mem, from: u64, out: u64) -> u32 {
    mem.write(out, &[0; 16]);
    match read(mem, from) {
        Ok(Held::One(Item::Guid(guid))) => {
            mem.write(out, &guid);
            S_OK
        }
        Ok(Held::One(Item::Plain(Value::Empty | Value::Null))) => S_OK,
        // The GUID in braces the text starts with; what was read before a
        // mistake stays written.
        Ok(Held::One(Item::Text(text))) if text.first() == Some(&u16::from(b'{')) => {
            let text = &text[..text.len().min(38)];
            let result = crate::win32::nt6::clsid_from_string(Some(text), &mut |at, bytes| mem.write(out + at as u64, bytes));
            if result == 0 { S_OK } else { E_INVALIDARG }
        }
        _ => E_INVALIDARG,
    }
}

/// PROPSYS.dll here, registered with the core.
pub struct PropSys;

/// What `leaves` registers.
pub static DLL: PropSys = PropSys;

/// The function an import of PROPSYS names, if it is one of these.
fn named<'a>(dll: &str, name: &'a ImportName) -> Option<(&'a str, usize)> {
    match name {
        ImportName::ByName(text) if dll.eq_ignore_ascii_case("propsys.dll") => arg_count(text).map(|count| (text.as_str(), count)),
        _ => None,
    }
}

impl crate::win32::dlls::Dll for PropSys {
    fn name(&self) -> &'static str {
        "propsys"
    }

    fn order(&self) -> u8 {
        121
    }

    fn late32_arg_count(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        named(dll, name).map(|(_, count)| Some(count))
    }

    fn late32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let (name, count) = named(dll, name)?;
        let args: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        Some(call(ctx, memory, name, &args).map(|value| ApiOutcome::new(value, count)))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        self.late32_arg_count(dll, name)
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let (name, count) = named(dll, name)?;
        Some(call(ctx, memory, name, args).map(|value| ApiOutcome::wide(u64::from(value), count)))
    }
}

mod key;

#[cfg(test)]
mod tests;
