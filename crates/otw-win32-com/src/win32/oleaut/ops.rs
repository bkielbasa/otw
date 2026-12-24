//! The arithmetic exports on guest values (`arith` does the sums), and
//! VarBstrCat and VarBstrCmp (sa1609.c round ar1633, #1633): DECIMALs by
//! pointer, CURRENCY, LONG64 and DOUBLE by value, the result through the
//! last pointer, a comparison's VARCMP_* as the HRESULT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::arith::{self, varcmp};
use super::value::*;
use crate::win32::collate::nls;

/// The arguments' kinds of each (see `abi::kinds`).
pub fn signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "VarDecAdd" | "VarDecSub" | "VarDecMul" | "VarDecDiv" => "ppp",
        "VarDecAbs" | "VarDecFix" | "VarDecInt" | "VarDecNeg" | "VarDecCmp" => "pp",
        "VarDecRound" => "pup",
        "VarDecCmpR8" => "pd",
        "VarCyAdd" | "VarCySub" | "VarCyMul" | "VarCyMulI8" => "qqp",
        "VarCyMulI4" | "VarCyRound" => "qup",
        "VarCyAbs" | "VarCyFix" | "VarCyInt" | "VarCyNeg" => "qp",
        "VarCyCmp" => "qq",
        "VarCyCmpR8" => "qd",
        "VarR8Round" => "dup",
        "VarR8Pow" => "ddp",
        "VarR4CmpR8" => "fd",
        "VarBstrCat" => "ppp",
        "VarBstrCmp" => "ppuu",
        _ => return None,
    })
}

fn read_dec(mem: &mut Mem, at: u64) -> Decimal {
    let bytes = mem.read(at, 16);
    Decimal::from_bytes(&bytes)
}

fn put_dec(mem: &mut Mem, at: u64, d: Decimal) -> u32 {
    let mut bytes = [0u8; 16];
    bytes[2..].copy_from_slice(&d.to_bytes());
    mem.write(at, &bytes);
    S_OK
}

fn put_u64(mem: &mut Mem, at: u64, v: u64) -> u32 {
    mem.write(at, &v.to_le_bytes());
    S_OK
}

/// A result written through `out` (E_INVALIDARG for none), or the error.
fn give<T>(mem: &mut Mem, out: u64, result: Result<T, u32>, put: impl FnOnce(&mut Mem, u64, T) -> u32) -> u32 {
    match result {
        Ok(_) if out == 0 => E_INVALIDARG,
        Ok(v) => put(mem, out, v),
        Err(hr) => hr,
    }
}

fn cy_out(mem: &mut Mem, out: u64, result: Result<i64, u32>) -> u32 {
    give(mem, out, result, |mem, at, v| put_u64(mem, at, v as u64))
}

fn r8_out(mem: &mut Mem, out: u64, result: Result<f64, u32>) -> u32 {
    give(mem, out, result, |mem, at, v| put_u64(mem, at, v.to_bits()))
}

/// The bytes of the BSTR at `at` (a NULL one has none).
fn bstr_bytes(mem: &mut Mem, at: u64) -> Vec<u8> {
    if at == 0 {
        return Vec::new();
    }
    let len = mem.u32(at - 4).min(1 << 26) as usize;
    mem.read(at, len)
}

/// VarBstrCat: a new BSTR of both strings' bytes (a NULL one empty; odd
/// byte lengths add up as they are).
fn bstr_cat(mem: &mut Mem, a: u64, b: u64, out: u64) -> u32 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let mut bytes = bstr_bytes(mem, a);
    bytes.extend(bstr_bytes(mem, b));
    let block = mem.alloc(bytes.len() as u32 + 6);
    if block == 0 {
        return E_OUTOFMEMORY;
    }
    mem.put_u32(block, bytes.len() as u32);
    mem.write(block + 4, &bytes);
    mem.put_ptr(out, block + 4);
    S_OK
}

/// Up to the first NUL (VarBstrCmp's flag 0x10000000).
const UP_TO_NUL: u32 = 0x1000_0000;

/// VarBstrCmp: LCID 0 compares the units, anything else as CompareString
/// with `flags` (a NULL string is empty; E_INVALIDARG for flags or an LCID
/// it does not take).
fn bstr_cmp(mem: &mut Mem, a: u64, b: u64, lcid: u32, flags: u32) -> u32 {
    let mut x = mem.bstr(a).unwrap_or_default();
    let mut y = mem.bstr(b).unwrap_or_default();
    if flags & UP_TO_NUL != 0 {
        for s in [&mut x, &mut y] {
            if let Some(at) = s.iter().position(|&u| u == 0) {
                s.truncate(at);
            }
        }
    }
    // An empty string is before any other, whatever the LCID and flags
    // (even ones refused otherwise); LCID 0 compares the units.
    if lcid == 0 || x.is_empty() || y.is_empty() {
        return varcmp(x.cmp(&y));
    }
    let flags = flags & !UP_TO_NUL;
    if lcid & 0x3FF >= 0x100 || flags & !nls::COMPARE_FLAGS != 0 {
        return E_INVALIDARG;
    }
    varcmp(nls::compare_in(&x, &y, flags, crate::win32::collate::tailor::of_lcid(lcid)))
}

/// The function's HRESULT (a comparison's VARCMP_*).
pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    let wide = mem.ptr == 8;
    let hr = match name {
        "VarDecAdd" | "VarDecSub" | "VarDecMul" | "VarDecDiv" => {
            let (x, y) = (read_dec(mem, a[0]), read_dec(mem, a[1]));
            let r = match name {
                "VarDecAdd" => arith::dec_add(x, y, wide),
                "VarDecSub" => arith::dec_add(x, arith::dec_neg(y), wide),
                "VarDecMul" => arith::dec_mul(x, y),
                _ => arith::dec_div(x, y, wide),
            };
            give(mem, a[2], r, put_dec)
        }
        "VarDecAbs" | "VarDecFix" | "VarDecInt" | "VarDecNeg" => {
            let x = read_dec(mem, a[0]);
            let r = match name {
                "VarDecAbs" => Decimal { negative: false, ..x },
                "VarDecFix" => arith::dec_fix(x),
                "VarDecInt" => arith::dec_int(x),
                _ => arith::dec_neg(x),
            };
            give(mem, a[1], Ok(r), put_dec)
        }
        "VarDecRound" => {
            let x = read_dec(mem, a[0]);
            give(mem, a[2], arith::dec_round(x, a[1] as u32 as i32), put_dec)
        }
        "VarDecCmp" => {
            let (x, y) = (read_dec(mem, a[0]), read_dec(mem, a[1]));
            arith::dec_cmp(x, y)
        }
        "VarDecCmpR8" => {
            let x = read_dec(mem, a[0]);
            arith::dec_cmp_r8(x, f64::from_bits(a[1]))
        }
        "VarCyAdd" | "VarCySub" | "VarCyMul" | "VarCyMulI8" | "VarCyMulI4" => {
            let x = a[0] as i64;
            let r = match name {
                "VarCyAdd" => x.checked_add(a[1] as i64).ok_or(DISP_E_OVERFLOW),
                "VarCySub" => x.checked_sub(a[1] as i64).ok_or(DISP_E_OVERFLOW),
                "VarCyMul" => arith::cy_mul(x, a[1] as i64),
                "VarCyMulI8" => arith::cy_mul_i8(x, a[1] as i64),
                _ => x.checked_mul(i64::from(a[1] as u32 as i32)).ok_or(DISP_E_OVERFLOW),
            };
            cy_out(mem, a[2], r)
        }
        "VarCyAbs" | "VarCyFix" | "VarCyInt" | "VarCyNeg" => {
            let x = a[0] as i64;
            let r = match name {
                "VarCyAbs" => x.checked_abs().ok_or(DISP_E_OVERFLOW),
                "VarCyFix" => Ok(x / 10000 * 10000),
                "VarCyInt" => x.div_euclid(10000).checked_mul(10000).ok_or(DISP_E_OVERFLOW),
                _ => x.checked_neg().ok_or(DISP_E_OVERFLOW),
            };
            cy_out(mem, a[1], r)
        }
        "VarCyRound" => cy_out(mem, a[2], arith::cy_round(a[0] as i64, a[1] as u32 as i32)),
        "VarCyCmp" => varcmp((a[0] as i64).cmp(&(a[1] as i64))),
        "VarCyCmpR8" => arith::cy_cmp_r8(a[0] as i64, f64::from_bits(a[1])),
        "VarR8Round" => r8_out(mem, a[2], arith::r8_round(f64::from_bits(a[0]), a[1] as u32 as i32, wide)),
        "VarR8Pow" => r8_out(mem, a[2], arith::r8_pow(f64::from_bits(a[0]), f64::from_bits(a[1]))),
        "VarR4CmpR8" => arith::r4_cmp_r8(f32::from_bits(a[0] as u32), f64::from_bits(a[1])),
        "VarBstrCat" => bstr_cat(mem, a[0], a[1], a[2]),
        "VarBstrCmp" => bstr_cmp(mem, a[0], a[1], a[2] as u32, a[3] as u32),
        _ => return None,
    };
    Some(u64::from(hr))
}
