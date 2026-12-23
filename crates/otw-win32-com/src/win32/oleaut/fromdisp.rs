//! An object's value: the Var*FromDisp functions and VariantChangeType(Ex)
//! of a VT_DISPATCH or VT_UNKNOWN VARIANT, as measured on Windows (sa1609.c
//! round dp1634, #1634).
//!
//! The value is the object's DISPID_VALUE property: one
//! IDispatch::Invoke(0, &IID_NULL, lcid, DISPATCH_PROPERTYGET, an empty
//! DISPPARAMS, a VT_EMPTY result, no EXCEPINFO, no argument index), the
//! object neither AddRef'd nor released around it; then the result is
//! converted as VariantChangeTypeEx converts and cleared. Anything but
//! S_OK from Invoke (S_FALSE too), a result that is an object again and a
//! NULL object are DISP_E_TYPEMISMATCH. VariantChangeType asks nothing of
//! the object for VT_EMPTY and VT_NULL, asks QueryInterface for
//! VT_UNKNOWN (IID_IUnknown) and from a VT_UNKNOWN for VT_DISPATCH
//! (IID_IDispatch, its failure given back as it is), and refuses
//! VARIANT_NOVALUEPROP and types that are no scalar without a call. A
//! VT_UNKNOWN converts to nothing else.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::convert::{self, Ctx, VARIANT_NOVALUEPROP};
use super::value::*;
use super::variant;

/// IID_IUnknown and IID_IDispatch: {000000xx-0000-0000-C000-000000000046}.
fn iid(data1: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&data1.to_le_bytes());
    out[8] = 0xC0;
    out[15] = 0x46;
    out
}
const IID_IUNKNOWN: u32 = 0;
const IID_IDISPATCH: u32 = 0x0002_0400;

/// IDispatch::Invoke's slot and DISPATCH_PROPERTYGET.
const INVOKE: u64 = 6;
const DISPATCH_PROPERTYGET: u64 = 2;

/// The type a Var{T}FromDisp function gives.
pub fn target(name: &str) -> Option<u16> {
    let t = name.strip_prefix("Var")?.strip_suffix("FromDisp")?;
    if t == "Str" {
        return None;
    }
    super::type_named(t)
}

pub fn signature(name: &str) -> Option<&'static str> {
    let to = target(name)?;
    Some(if to == VT_BSTR { "puup" } else { "pup" })
}

/// QueryInterface of `object` for IID `data1`: the interface or the
/// failure.
fn query(mem: &mut Mem, object: u64, data1: u32) -> Result<u64, u32> {
    let block = mem.alloc(24);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    mem.write(block, &iid(data1));
    let hr = mem.call_method(object, 0, &[block, block + 16]) as u32;
    let out = mem.ptr_at(block + 16);
    mem.free(block);
    if hr & 0x8000_0000 != 0 {
        return Err(hr);
    }
    Ok(out)
}

/// The DISPID_VALUE property of the IDispatch at `object`.
pub fn value_of(mem: &mut Mem, object: u64, lcid: u32) -> Result<Value, u32> {
    if object == 0 {
        return Err(DISP_E_TYPEMISMATCH);
    }
    let ptr = u64::from(mem.ptr);
    let size = variant_size(mem.ptr);
    // IID_NULL, then DISPPARAMS (two pointers, two counts), then the
    // result.
    let params_size = 2 * ptr + 8;
    let block = mem.alloc((16 + params_size) as u32 + size);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let (riid, params, result) = (block, block + 16, block + 16 + params_size);
    let hr = mem.call_method(object, INVOKE, &[0, riid, u64::from(lcid), DISPATCH_PROPERTYGET, params, result, 0, 0]) as u32;
    let (_, value) = read_variant(mem, result);
    let value = value.filter(|v| hr == S_OK && !matches!(v, Value::Object(..)));
    variant::clear(mem, result);
    mem.free(block);
    value.ok_or(DISP_E_TYPEMISMATCH)
}

/// The conversions' context for `lcid` and VARIANT_* `flags`.
fn converted(mem: &mut Mem, value: &Value, to: u16, lcid: u32, flags: u16) -> Result<Value, u32> {
    let locale = variant::locale(mem, lcid);
    let year = if matches!(value, Value::Str(_)) && to == VT_DATE { variant::current_year(mem) } else { 2026 };
    let ctx = Ctx { locale: &locale, flags, wide: mem.ptr == 8, year, var_flags: 0, bool_words: false };
    convert::change(value, to, &ctx)
}

/// Var{T}FromDisp(object, lcid, [flags,] out): `a` the arguments. A
/// VarBstrFromDisp's flags change nothing (a VARIANT_BOOL is -1 as text
/// with VARIANT_ALPHABOOL too); a NULL `out` is DISP_E_BADVARTYPE after
/// the call, as 32-bit Windows answers it.
pub fn var_from_disp(mem: &mut Mem, to: u16, a: &[u64]) -> u32 {
    let (object, lcid, out) = (a[0], a[1] as u32, a[a.len() - 1]);
    let value = match value_of(mem, object, lcid) {
        Ok(value) => value,
        Err(hr) => return hr,
    };
    if out == 0 {
        return DISP_E_BADVARTYPE;
    }
    match converted(mem, &value, to, lcid, 0) {
        Ok(result) => variant::put_result(mem, out, &result),
        Err(hr) => hr,
    }
}

/// VariantChangeTypeEx of an object (`value`, of type VT_DISPATCH or
/// VT_UNKNOWN) into the VARIANT `dst` (which may be the source; the caller
/// checked `to` is known and no reference, and copied an object to its
/// own type).
pub fn change(mem: &mut Mem, dst: u64, vt: u16, object: u64, lcid: u32, flags: u16, to: u16) -> u32 {
    let result = match (vt, to) {
        (VT_DISPATCH, VT_EMPTY) => Ok(Value::Empty),
        (VT_DISPATCH, VT_NULL) => Ok(Value::Null),
        (VT_DISPATCH, VT_UNKNOWN) if object != 0 => query(mem, object, IID_IUNKNOWN).map(|p| Value::Object(VT_UNKNOWN, p)),
        (VT_UNKNOWN, VT_DISPATCH) if object != 0 => query(mem, object, IID_IDISPATCH).map(|p| Value::Object(VT_DISPATCH, p)),
        (VT_DISPATCH, _) if flags & VARIANT_NOVALUEPROP == 0 && convert::is_scalar(to) => value_of(mem, object, lcid).and_then(|value| converted(mem, &value, to, lcid, flags)),
        _ => Err(DISP_E_TYPEMISMATCH),
    };
    let result = match result {
        Ok(result) => result,
        Err(hr) => return hr,
    };
    let hr = variant::clear(mem, dst);
    if hr != S_OK {
        return hr;
    }
    write_variant(mem, dst, &result);
    S_OK
}
