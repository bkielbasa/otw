//! The smaller OLEAUT32 exports MFC programs import (#1636), as sa1609.c
//! round ms1636 measured them (runs 51330809049 and 51332636442):
//!
//! - LHashValOfNameSys(A): `hash`;
//! - SetOaNoCache: nothing to do (OTW keeps no BSTR cache);
//! - OleCreatePropertyFrame(Indirect): Windows' runners showed no frame
//!   in any case tried (no objects or pages, a counted object, a real
//!   font object with the stock font page, an unregistered page): E_FAIL
//!   after the arguments' checks (a NULL OCPFIPARAMS E_POINTER, objects or
//!   pages counted but not given E_INVALIDARG). OTW answers the same and
//!   shows nothing;
//! - CreateTypeLib and CreateTypeLib2: a NULL file name or out pointer is
//!   E_INVALIDARG as on Windows; OTW has no ICreateTypeLib (no writer of
//!   type library files), so a library is not made: E_NOTIMPL with a
//!   NULL library.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::value::*;

const E_FAIL: u32 = 0x8000_4005;
const E_NOTIMPL: u32 = 0x8000_4001;

pub fn signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "SetOaNoCache" => "",
        "LHashValOfNameSys" | "LHashValOfNameSysA" => "uup",
        "OleCreatePropertyFrameIndirect" => "p",
        // (owner, x, y, caption, objects, &objects, pages, &pages, lcid, reserved, reserved)
        "OleCreatePropertyFrame" => "puupupupuup",
        "CreateTypeLib" | "CreateTypeLib2" => "upp",
        _ => return None,
    })
}

/// A property frame's answer: E_INVALIDARG for objects or pages counted
/// but not given, else E_FAIL.
fn frame(objects: u32, list: u64, pages: u32, clsids: u64) -> u32 {
    if objects != 0 && list == 0 || pages != 0 && clsids == 0 {
        return E_INVALIDARG;
    }
    E_FAIL
}

pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    Some(u64::from(match name {
        "SetOaNoCache" => 0,
        "LHashValOfNameSysA" => {
            if a[2] == 0 {
                return Some(0);
            }
            let mut bytes = Vec::new();
            while bytes.len() < 1 << 16 {
                let b = mem.read(a[2] + bytes.len() as u64, 1)[0];
                if b == 0 {
                    break;
                }
                bytes.push(b);
            }
            super::hash::hash_bytes(a[0] as u32, a[1] as u32, &bytes)
        }
        "LHashValOfNameSys" => match mem.wide(a[2]) {
            Some(units) => super::hash::hash_wide(a[0] as u32, a[1] as u32, &units),
            None => 0,
        },
        "OleCreatePropertyFrameIndirect" => {
            let at = a[0];
            if at == 0 {
                return Some(u64::from(E_POINTER));
            }
            // OCPFIPARAMS: cbStructSize, hWndOwner, x, y, lpszCaption,
            // cObjects, lplpUnk, cPages, lpPages, lcid, dispidInitialProperty.
            let p = u64::from(mem.ptr);
            let (objects_at, pages_at) = if p == 8 { (32, 48) } else { (20, 28) };
            let objects = mem.u32(at + objects_at);
            let list = mem.ptr_at(at + objects_at + p);
            let pages = mem.u32(at + pages_at);
            let clsids = mem.ptr_at(at + pages_at + p);
            frame(objects, list, pages, clsids)
        }
        "OleCreatePropertyFrame" => frame(a[4] as u32, a[5], a[6] as u32, a[7]),
        "CreateTypeLib" | "CreateTypeLib2" => {
            if a[1] == 0 || a[2] == 0 {
                return Some(u64::from(E_INVALIDARG));
            }
            mem.put_ptr(a[2], 0);
            E_NOTIMPL
        }
        _ => return None,
    }))
}

#[cfg(test)]
#[path = "misc_tests.rs"]
mod tests;
