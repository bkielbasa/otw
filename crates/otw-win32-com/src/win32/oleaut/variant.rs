//! VariantInit, VariantClear, VariantCopy, VariantCopyInd,
//! VariantChangeType(Ex) and the Var*From* functions on guest VARIANTs
//! (sa1609.c rounds vc, ct and fn).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::convert::{self, Ctx};
use super::number::Locale;
use super::safearray;
use super::value::*;

/// The year now in the process's local time.
pub fn current_year(mem: &mut Mem) -> i64 {
    if let Some(FixedYear(Some(year))) = mem.ctx.shared.borrow().ext.find::<FixedYear>() {
        return *year;
    }
    i64::from(crate::win32::clock::local_now().year)
}

/// A year that stands for the clock's (the replay of the probe's dates
/// without one, read in 2026).
#[derive(Default)]
pub struct FixedYear(pub Option<i64>);

/// The locale `lcid` names, for the conversions.
pub fn locale(mem: &Mem, lcid: u32) -> Locale {
    let hkcu = mem.ctx.shared.borrow().token.hkcu().join("\\");
    Locale::of(lcid, &hkcu)
}

/// Whether a VARIANT may hold type `vt` (else DISP_E_BADVARTYPE).
fn valid(vt: u16) -> bool {
    convert::is_known(vt)
}

/// The VARIANT at `at` emptied: its string freed, its interface
/// released, its array destroyed (a locked one refused); a reference
/// left alone.
pub fn clear(mem: &mut Mem, at: u64) -> u32 {
    if at == 0 {
        return E_INVALIDARG;
    }
    let vt = mem.u16(at);
    if !valid(vt) {
        return DISP_E_BADVARTYPE;
    }
    let ptr = u64::from(mem.ptr);
    if vt & VT_BYREF == 0 {
        let value = mem.ptr_at(at + 8);
        if vt & VT_ARRAY != 0 {
            let hr = safearray::destroy(mem, value);
            if hr != S_OK {
                return hr;
            }
        } else {
            match vt {
                VT_BSTR => mem.free_bstr(value),
                VT_DISPATCH | VT_UNKNOWN => mem.release(value),
                VT_RECORD => {
                    let info = mem.ptr_at(at + 8 + ptr);
                    if info != 0 {
                        // IRecordInfo::RecordDestroy: the record cleared and freed.
                        mem.call_method(info, 18, &[value]);
                        mem.release(info);
                    }
                }
                _ => {}
            }
        }
    }
    mem.put_u16(at, VT_EMPTY);
    S_OK
}

/// The value field (and a record's second pointer) of `src` copied into
/// `dst` for a VARIANT of type `vt` that is no reference: a new string,
/// a counted interface, a copied array.
fn copy_contents(mem: &mut Mem, dst: u64, src: u64, vt: u16) -> u32 {
    let size = variant_size(mem.ptr) as usize;
    let bytes = mem.read(src, size);
    mem.write(dst, &bytes);
    let value = mem.ptr_at(src + 8);
    if vt & VT_ARRAY != 0 {
        let out = mem.alloc(8);
        let hr = safearray::copy(mem, value, out);
        let copied = mem.ptr_at(out);
        mem.free(out);
        if hr != S_OK {
            mem.put_u16(dst, VT_EMPTY);
            return hr;
        }
        mem.put_ptr(dst + 8, copied);
        return S_OK;
    }
    match vt {
        VT_BSTR if value != 0 => {
            let units = mem.bstr(value).unwrap_or_default();
            let bytes = mem.u32(value - 4);
            let new = mem.alloc_bstr(&units);
            if new != 0 && bytes % 2 == 1 {
                // An odd byte length (SysAllocStringByteLen) kept.
                let last = mem.read(value + u64::from(bytes) - 1, 1);
                mem.put_u32(new - 4, bytes);
                mem.write(new + u64::from(bytes) - 1, &[last[0], 0, 0]);
            }
            mem.put_ptr(dst + 8, new);
        }
        VT_DISPATCH | VT_UNKNOWN => mem.add_ref(value),
        VT_RECORD => {
            let ptr = u64::from(mem.ptr);
            let info = mem.ptr_at(src + 8 + ptr);
            if info != 0 {
                let out = mem.alloc(8);
                mem.call_method(info, 17, &[value, out]);
                let record = mem.ptr_at(out);
                mem.free(out);
                mem.put_ptr(dst + 8, record);
                mem.add_ref(info);
            }
        }
        _ => {}
    }
    S_OK
}

/// VariantCopy(dst, src): `dst` cleared, then a deep copy of `src` (a
/// reference copied as a reference); a bad type refused before `dst` is
/// touched.
pub fn copy(mem: &mut Mem, dst: u64, src: u64) -> u32 {
    if dst == 0 || src == 0 {
        return E_INVALIDARG;
    }
    let vt = mem.u16(src);
    if !valid(vt) {
        return DISP_E_BADVARTYPE;
    }
    if dst == src {
        return S_OK;
    }
    let hr = clear(mem, dst);
    if hr != S_OK {
        return hr;
    }
    if vt & VT_BYREF != 0 {
        let size = variant_size(mem.ptr) as usize;
        let bytes = mem.read(src, size);
        mem.write(dst, &bytes);
        return S_OK;
    }
    copy_contents(mem, dst, src, vt)
}

/// VariantCopyInd(dst, src): a reference's value copied as a value (a
/// VARIANT's through it, one more level of reference to a VARIANT
/// refused with E_INVALIDARG and `dst` left empty); anything else as
/// VariantCopy.
pub fn copy_ind(mem: &mut Mem, dst: u64, src: u64) -> u32 {
    if dst == 0 || src == 0 {
        return E_INVALIDARG;
    }
    let vt = mem.u16(src);
    if vt & VT_BYREF == 0 {
        return copy(mem, dst, src);
    }
    let base = vt & !VT_BYREF;
    if !valid(base) || base == VT_EMPTY || base == VT_NULL {
        return E_INVALIDARG;
    }
    let target = mem.ptr_at(src + 8);
    let size = variant_size(mem.ptr) as usize;
    // Read before `dst` is cleared: `src` may be `dst`.
    let src_bytes = mem.read(src, size);
    if base == VT_VARIANT {
        let inner_vt = mem.u16(target);
        if dst != src {
            let hr = clear(mem, dst);
            if hr != S_OK {
                return hr;
            }
        }
        if inner_vt == VT_VARIANT | VT_BYREF {
            mem.put_u16(dst, VT_EMPTY);
            return E_INVALIDARG;
        }
        let temp = mem.alloc(size as u32);
        let hr = copy_ind(mem, temp, target);
        if hr == S_OK {
            let bytes = mem.read(temp, size);
            mem.write(dst, &bytes);
        }
        mem.free(temp);
        return hr;
    }
    let _ = src_bytes;
    let temp = mem.alloc(size as u32);
    mem.put_u16(temp, base);
    let ptr = u64::from(mem.ptr);
    if base & VT_ARRAY != 0 {
        let array = mem.ptr_at(target);
        mem.put_ptr(temp + 8, array);
    } else if base == VT_DECIMAL {
        let bytes = mem.read(target, 16);
        mem.write(temp, &bytes);
        mem.put_u16(temp, VT_DECIMAL);
    } else if base == VT_RECORD {
        let bytes = mem.read(src + 8, 2 * ptr as usize);
        mem.write(temp + 8, &bytes);
    } else {
        let width = element_size(base, mem.ptr).max(1) as usize;
        let bytes = mem.read(target, width);
        mem.write(temp + 8, &bytes);
    }
    let hr = if dst != src { clear(mem, dst) } else { S_OK };
    if hr != S_OK {
        mem.free(temp);
        return hr;
    }
    let hr = copy_contents(mem, dst, temp, base);
    mem.free(temp);
    hr
}

/// VariantChangeTypeEx(dst, src, lcid, flags, vt).
pub fn change_type(mem: &mut Mem, dst: u64, src: u64, lcid: u32, flags: u16, to: u16) -> u32 {
    if dst == 0 || src == 0 {
        return E_INVALIDARG;
    }
    let vt = mem.u16(src);
    if !valid(vt) || !convert::is_known(to) {
        return DISP_E_BADVARTYPE;
    }
    if to & VT_BYREF != 0 {
        return DISP_E_TYPEMISMATCH;
    }
    let size = variant_size(mem.ptr) as u32;
    let base = vt & !VT_BYREF;
    // The value a reference points to: a copy, an object's pointer as it
    // is (not counted: sa1609.c round dp1634).
    let (source, owned) = if vt & VT_BYREF != 0 && matches!(base, VT_DISPATCH | VT_UNKNOWN) {
        let temp = mem.alloc(size);
        let target = mem.ptr_at(src + 8);
        let object = mem.ptr_at(target);
        mem.put_u16(temp, base);
        mem.put_ptr(temp + 8, object);
        (temp, false)
    } else if vt & VT_BYREF != 0 {
        let temp = mem.alloc(size);
        let hr = copy_ind(mem, temp, src);
        if hr != S_OK {
            mem.free(temp);
            return hr;
        }
        (temp, true)
    } else {
        (src, false)
    };
    let svt = mem.u16(source);
    let done = |mem: &mut Mem, hr: u32| {
        if source != src {
            if owned {
                clear(mem, source);
            }
            mem.free(source);
        }
        hr
    };
    if svt == to && (to & VT_ARRAY != 0 || matches!(to, VT_DISPATCH | VT_UNKNOWN | VT_RECORD)) {
        let hr = if dst == source { S_OK } else { copy(mem, dst, source) };
        return done(mem, hr);
    }
    let (_, value) = read_variant(mem, source);
    let Some(value) = value.filter(|_| svt & VT_ARRAY == 0) else {
        return done(mem, DISP_E_TYPEMISMATCH);
    };
    if let Value::Object(vt, object) = value {
        let hr = super::fromdisp::change(mem, dst, vt, object, lcid, flags, to);
        return done(mem, hr);
    }
    let locale = locale(mem, lcid);
    let year = if matches!(value, Value::Str(_)) && to == VT_DATE { current_year(mem) } else { 2026 };
    let ctx = Ctx { locale: &locale, flags, wide: mem.ptr == 8, year, var_flags: 0, bool_words: false };
    let result = match convert::change(&value, to, &ctx) {
        Ok(result) => result,
        Err(hr) => return done(mem, hr),
    };
    let hr = clear(mem, dst);
    if hr != S_OK {
        return done(mem, hr);
    }
    write_variant(mem, dst, &result);
    done(mem, S_OK)
}

/// A Var{to}From{from} function: `a` its arguments (the value, then the
/// LCID and flags of a string's, then where the result goes).
pub fn var_from(mem: &mut Mem, to: u16, from: u16, a: &[u64]) -> u32 {
    let text = from == VT_BSTR || to == VT_BSTR;
    let (lcid, flags) = if text { (a[1] as u32, a[2] as u32) } else { (0x0409, 0) };
    let out = a[a.len() - 1];
    if out == 0 {
        return E_INVALIDARG;
    }
    let raw = a[0];
    let value = match from {
        VT_UI1 => Value::UI1(raw as u8),
        VT_I1 => Value::I1(raw as u8 as i8),
        VT_I2 => Value::I2(raw as u16 as i16),
        VT_UI2 => Value::UI2(raw as u16),
        VT_I4 => Value::I4(raw as u32 as i32),
        VT_UI4 => Value::UI4(raw as u32),
        VT_BOOL => Value::Bool(raw as u16 as i16),
        VT_R4 => Value::R4(f32::from_bits(raw as u32)),
        VT_R8 => Value::R8(f64::from_bits(raw)),
        VT_DATE => Value::Date(f64::from_bits(raw)),
        VT_CY => Value::Cy(raw as i64),
        VT_I8 => Value::I8(raw as i64),
        VT_UI8 => Value::UI8(raw),
        VT_BSTR => {
            if raw == 0 {
                return E_INVALIDARG;
            }
            Value::Str(mem.wide(raw))
        }
        VT_DECIMAL => {
            if raw == 0 {
                return E_INVALIDARG;
            }
            let bytes = mem.read(raw, 16);
            Value::Dec(Decimal::from_bytes(&bytes))
        }
        _ => return DISP_E_BADVARTYPE,
    };
    let locale = locale(mem, lcid);
    let year = if to == VT_DATE && from == VT_BSTR { current_year(mem) } else { 2026 };
    // VarBstrFromBool writes words; VAR_LOCALBOOL (0x10) the locale's.
    let ctx = Ctx { locale: &locale, flags: (flags & 0xFFFF) as u16, wide: mem.ptr == 8, year, var_flags: flags, bool_words: to == VT_BSTR && from == VT_BOOL };
    match convert::change(&value, to, &ctx) {
        Ok(result) => put_result(mem, out, &result),
        Err(hr) => hr,
    }
}

/// A Var* function's `result` written where `out` points: a DECIMAL's 16
/// bytes, a new BSTR's pointer, a scalar's bytes.
pub fn put_result(mem: &mut Mem, out: u64, result: &Value) -> u32 {
    match result {
        Value::Dec(d) => {
            let mut bytes = [0u8; 16];
            bytes[2..].copy_from_slice(&d.to_bytes());
            mem.write(out, &bytes);
        }
        Value::Str(text) => {
            let at = mem.alloc_bstr(text.as_deref().unwrap_or(&[]));
            if at == 0 {
                return E_OUTOFMEMORY;
            }
            mem.put_ptr(out, at);
        }
        other => {
            let bytes = scalar_bytes(other, mem);
            mem.write(out, &bytes);
        }
    }
    S_OK
}

/// VariantInit, VariantClear, VariantCopy, VariantCopyInd and
/// VariantChangeType(Ex).
pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    Some(u64::from(match name {
        "VariantInit" => {
            if a[0] != 0 {
                mem.put_u16(a[0], VT_EMPTY);
            }
            S_OK
        }
        "VariantClear" => clear(mem, a[0]),
        "VariantCopy" => copy(mem, a[0], a[1]),
        "VariantCopyInd" => copy_ind(mem, a[0], a[1]),
        // In the user's locale (LOCALE_USER_DEFAULT).
        "VariantChangeType" => change_type(mem, a[0], a[1], 0x0400, a[2] as u16, a[3] as u16),
        "VariantChangeTypeEx" => change_type(mem, a[0], a[1], a[2] as u32, a[3] as u16, a[4] as u16),
        _ => return None,
    }))
}
