//! IPictureDisp: the picture's properties and Render through IDispatch.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// IPictureDisp's members by name: (name, DISPID).
const MEMBERS: [(&str, i32); 6] =
    [("Handle", DISPID_PICT_HANDLE), ("hPal", DISPID_PICT_HPAL), ("Type", DISPID_PICT_TYPE), ("Width", DISPID_PICT_WIDTH), ("Height", DISPID_PICT_HEIGHT), ("Render", DISPID_PICT_RENDER)];
/// Render's parameters, by position.
const RENDER_PARAMS: [&str; 10] = ["hdc", "x", "y", "cx", "cy", "xSrc", "ySrc", "cxSrc", "cySrc", "prcWBounds"];

pub(super) fn disp_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, method: &str, a: &[u64]) -> u64 {
    match method {
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        // stdole2's description of IPictureDisp (its `Picture`
        // dispinterface), as Windows gives it.
        "GetTypeInfoCount" => out32(memory, a[1], 1),
        // (this, index, lcid, &typeinfo)
        "GetTypeInfo" => {
            if a[3] == 0 {
                return E_POINTER;
            }
            write_ptr(memory, a[3], 0);
            if a[1] as u32 != 0 {
                return DISP_E_BADINDEX;
            }
            match crate::win32::nt6::typeinfo::stdole_type(ctx, memory, &IID_IPICTUREDISP) {
                0 => E_OUTOFMEMORY,
                info => {
                    write_ptr(memory, a[3], u64::from(info));
                    S_OK
                }
            }
        }
        // (this, riid, names, count, lcid, ids)
        "GetIDsOfNames" => {
            let (names, count, ids) = (a[2], a[3] as u32, a[5]);
            if names == 0 || ids == 0 || count == 0 {
                return E_INVALIDARG;
            }
            let ptr = u64::from(memory.ptr_size());
            let name_at = |memory: &mut dyn GuestMemory, n: u32| {
                let at = read_ptr(memory, names + u64::from(n) * ptr);
                String::from_utf16_lossy(&unicode::read_wstr(memory, at as u32))
            };
            let first = name_at(memory, 0);
            let member = MEMBERS.iter().find(|(member, _)| member.eq_ignore_ascii_case(&first)).map(|&(_, id)| id);
            let mut result = S_OK;
            let _ = memory.write_bytes_at(ids, &member.unwrap_or(-1).to_le_bytes());
            if member.is_none() {
                result = DISP_E_UNKNOWNNAME;
            }
            // The other names: the member's parameters (Render's).
            for n in 1..count.min(64) {
                let param = name_at(memory, n);
                let index = (member == Some(DISPID_PICT_RENDER)).then(|| RENDER_PARAMS.iter().position(|p| p.eq_ignore_ascii_case(&param))).flatten();
                let _ = memory.write_bytes_at(ids + 4 * u64::from(n), &index.map_or(-1, |i| i as i32).to_le_bytes());
                if index.is_none() {
                    result = DISP_E_UNKNOWNNAME;
                }
            }
            result
        }
        // (this, dispid, riid, lcid, flags, params, result, excepinfo, argerr)
        "Invoke" => invoke(ctx, memory, object, a[1] as u32 as i32, a[2], a[4] as u32 & 0xFFFF, a[5], a[6]),
        _ => E_NOTIMPL,
    }
}

/// `IPictureDisp::Invoke`: the properties got (hPal put too) and Render.
#[allow(clippy::too_many_arguments)]
pub(super) fn invoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, dispid: i32, riid: u64, flags: u32, params: u64, result: u64) -> u64 {
    if riid != 0 && iid_at(memory, riid) != [0; 16] {
        return DISP_E_UNKNOWNINTERFACE;
    }
    if params == 0 {
        return E_POINTER;
    }
    let ptr = u64::from(memory.ptr_size());
    let variant = if ptr == 8 { 24 } else { 16 };
    let rgvarg = read_ptr(memory, params);
    let count = read_u32(memory, params + 2 * ptr) as u64;
    // A VARIANT's value as an integer (VT_I2, I4, INT, UI4, ... and
    // pointers).
    let argument = |memory: &mut dyn GuestMemory, n: u64| -> Option<i64> {
        let at = rgvarg + n * variant;
        let kind = memory.read_bytes_at(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
        let data = memory.read_bytes_at(at + 8, 8)?;
        let raw = i64::from_le_bytes(data.try_into().ok()?);
        Some(match kind {
            2 => i64::from(raw as i16),
            3 | 22 | 10 => i64::from(raw as i32),
            16 => i64::from(raw as i8),
            17 => i64::from(raw as u8),
            18 => i64::from(raw as u16),
            19 | 23 => i64::from(raw as u32),
            20 | 21 => raw,
            _ => return None,
        })
    };
    let put_result = |memory: &mut dyn GuestMemory, kind: u16, value: i64| {
        let mut bytes = vec![0u8; variant as usize];
        bytes[..2].copy_from_slice(&kind.to_le_bytes());
        bytes[8..16].copy_from_slice(&value.to_le_bytes());
        let _ = memory.write_bytes_at(result, &bytes);
    };
    let kind = get(memory, object, Field::Type) as i32;
    let got = match dispid {
        DISPID_PICT_HANDLE => Some(Field::Handle),
        DISPID_PICT_HPAL => Some(Field::Palette),
        DISPID_PICT_TYPE => Some(Field::Type),
        DISPID_PICT_WIDTH => Some(Field::HimetricWidth),
        DISPID_PICT_HEIGHT => Some(Field::HimetricHeight),
        DISPID_PICT_RENDER => None,
        _ => return DISP_E_MEMBERNOTFOUND,
    };
    match got {
        Some(which) if flags & DISPATCH_PROPERTYGET != 0 => {
            if count != 0 {
                return DISP_E_BADPARAMCOUNT;
            }
            if result == 0 {
                return DISP_E_PARAMNOTOPTIONAL;
            }
            let value = match which {
                Field::Handle if kind == PICTYPE_UNINITIALIZED => 0,
                Field::Type => i64::from(kind),
                _ => i64::from(get(memory, object, which) as i32),
            };
            put_result(memory, if matches!(which, Field::Type) { VT_I2 } else { VT_I4 }, value);
            S_OK
        }
        Some(Field::Palette) if flags & DISPATCH_PROPERTYPUT != 0 => {
            if count != 1 {
                return DISP_E_BADPARAMCOUNT;
            }
            let Some(value) = argument(memory, 0) else { return DISP_E_TYPEMISMATCH };
            if kind != PICTYPE_BITMAP {
                return E_FAIL;
            }
            set(memory, object, Field::Palette, value as u32);
            S_OK
        }
        None if flags & DISPATCH_METHOD != 0 => {
            if count != 10 {
                return DISP_E_BADPARAMCOUNT;
            }
            // The VARIANTs last to first: rgvarg[9] is hdc.
            let mut values = [0i64; 10];
            for (j, value) in values.iter_mut().enumerate() {
                let Some(v) = argument(memory, 9 - j as u64) else { return DISP_E_TYPEMISMATCH };
                *value = v;
            }
            let i = |n: usize| values[n] as i32;
            render(ctx, memory, object, values[0] as u32, i(1), i(2), i(3), i(4), (i(5), i(6), i(7), i(8)))
        }
        _ => DISP_E_MEMBERNOTFOUND,
    }
}
