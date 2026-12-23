//! VARIANT values as Rust sees them, and the VARIANT in guest memory: the
//! type at 0, the value at 8 (a DECIMAL fills the 16 bytes with its own
//! fields after the type); 16 bytes in a 32-bit process, 24 in a 64-bit
//! one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;

pub const VT_EMPTY: u16 = 0;
pub const VT_NULL: u16 = 1;
pub const VT_I2: u16 = 2;
pub const VT_I4: u16 = 3;
pub const VT_R4: u16 = 4;
pub const VT_R8: u16 = 5;
pub const VT_CY: u16 = 6;
pub const VT_DATE: u16 = 7;
pub const VT_BSTR: u16 = 8;
pub const VT_DISPATCH: u16 = 9;
pub const VT_ERROR: u16 = 10;
pub const VT_BOOL: u16 = 11;
pub const VT_VARIANT: u16 = 12;
pub const VT_UNKNOWN: u16 = 13;
pub const VT_DECIMAL: u16 = 14;
pub const VT_I1: u16 = 16;
pub const VT_UI1: u16 = 17;
pub const VT_UI2: u16 = 18;
pub const VT_UI4: u16 = 19;
pub const VT_I8: u16 = 20;
pub const VT_UI8: u16 = 21;
pub const VT_INT: u16 = 22;
pub const VT_UINT: u16 = 23;
pub const VT_RECORD: u16 = 36;
pub const VT_INT_PTR: u16 = 37;
pub const VT_UINT_PTR: u16 = 38;
pub const VT_ARRAY: u16 = 0x2000;
pub const VT_BYREF: u16 = 0x4000;
pub const VT_TYPEMASK: u16 = 0x0FFF;

pub const S_OK: u32 = 0;
pub const S_FALSE: u32 = 1;
pub const E_UNEXPECTED: u32 = 0x8000_FFFF;
pub const E_NOINTERFACE: u32 = 0x8000_4002;
pub const E_POINTER: u32 = 0x8000_4003;
pub const E_OUTOFMEMORY: u32 = 0x8007_000E;
pub const E_INVALIDARG: u32 = 0x8007_0057;
pub const DISP_E_TYPEMISMATCH: u32 = 0x8002_0005;
pub const DISP_E_BADVARTYPE: u32 = 0x8002_0008;
pub const DISP_E_OVERFLOW: u32 = 0x8002_000A;
pub const DISP_E_BADINDEX: u32 = 0x8002_000B;
pub const DISP_E_ARRAYISLOCKED: u32 = 0x8002_000D;
pub const TYPE_E_LIBNOTREGISTERED: u32 = 0x8002_801D;

/// A DECIMAL: 96 bits of magnitude, a power of ten to divide by (0-28)
/// and a sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Decimal {
    pub negative: bool,
    pub scale: u8,
    pub mantissa: u128,
}

/// The largest magnitude a DECIMAL holds: 2^96 - 1.
pub const DEC_MAX: u128 = (1 << 96) - 1;

impl Decimal {
    /// The 16 bytes as Windows lays them out: wReserved (the VARIANT's
    /// type), scale, sign (0x80 negative), Hi32, Lo64.
    pub fn from_bytes(bytes: &[u8]) -> Decimal {
        let b = |range: core::ops::Range<usize>| -> u64 {
            let mut out = [0u8; 8];
            out[..range.len()].copy_from_slice(&bytes[range]);
            u64::from_le_bytes(out)
        };
        let hi = b(4..8);
        let lo = b(8..16);
        Decimal { negative: bytes[3] & 0x80 != 0, scale: bytes[2], mantissa: u128::from(hi) << 64 | u128::from(lo) }
    }

    /// The fields after the type (scale, sign, Hi32, Lo64): bytes 2..16.
    pub fn to_bytes(self) -> [u8; 14] {
        let mut out = [0u8; 14];
        out[0] = self.scale;
        out[1] = if self.negative { 0x80 } else { 0 };
        out[2..6].copy_from_slice(&((self.mantissa >> 64) as u32).to_le_bytes());
        out[6..14].copy_from_slice(&(self.mantissa as u64).to_le_bytes());
        out
    }

    pub fn is_zero(self) -> bool {
        self.mantissa == 0
    }
}

/// A VARIANT's value, for the types conversions know.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Null,
    I1(i8),
    UI1(u8),
    I2(i16),
    UI2(u16),
    I4(i32),
    UI4(u32),
    Int(i32),
    UInt(u32),
    I8(i64),
    UI8(u64),
    R4(f32),
    R8(f64),
    Date(f64),
    Cy(i64),
    Bool(i16),
    Error(u32),
    /// A BSTR's characters (None: a NULL BSTR).
    Str(Option<Vec<u16>>),
    Dec(Decimal),
    /// An interface (VT_DISPATCH, VT_UNKNOWN): its type and pointer.
    Object(u16, u64),
}

impl Value {
    pub fn vt(&self) -> u16 {
        match self {
            Value::Empty => VT_EMPTY,
            Value::Null => VT_NULL,
            Value::I1(_) => VT_I1,
            Value::UI1(_) => VT_UI1,
            Value::I2(_) => VT_I2,
            Value::UI2(_) => VT_UI2,
            Value::I4(_) => VT_I4,
            Value::UI4(_) => VT_UI4,
            Value::Int(_) => VT_INT,
            Value::UInt(_) => VT_UINT,
            Value::I8(_) => VT_I8,
            Value::UI8(_) => VT_UI8,
            Value::R4(_) => VT_R4,
            Value::R8(_) => VT_R8,
            Value::Date(_) => VT_DATE,
            Value::Cy(_) => VT_CY,
            Value::Bool(_) => VT_BOOL,
            Value::Error(_) => VT_ERROR,
            Value::Str(_) => VT_BSTR,
            Value::Dec(_) => VT_DECIMAL,
            Value::Object(vt, _) => *vt,
        }
    }
}

/// The size of a VARIANT for the process's pointer size.
pub fn variant_size(ptr: u32) -> u32 {
    if ptr == 8 {
        24
    } else {
        16
    }
}

/// The size of one element of type `vt` in an array (0: none).
pub fn element_size(vt: u16, ptr: u32) -> u32 {
    match vt {
        VT_I1 | VT_UI1 => 1,
        VT_I2 | VT_UI2 | VT_BOOL => 2,
        VT_I4 | VT_UI4 | VT_R4 | VT_INT | VT_UINT | VT_ERROR => 4,
        VT_I8 | VT_UI8 | VT_R8 | VT_CY | VT_DATE => 8,
        VT_BSTR | VT_DISPATCH | VT_UNKNOWN | VT_INT_PTR | VT_UINT_PTR => ptr,
        VT_DECIMAL => 16,
        VT_VARIANT => variant_size(ptr),
        _ => 0,
    }
}

/// The value a scalar of type `vt` has in the `bytes` it is stored in (an
/// array element, a VARIANT's value field, what a VT_BYREF points to).
pub fn scalar_from(vt: u16, bytes: &[u8], mem: &mut Mem) -> Option<Value> {
    let u = |n: usize| -> u64 {
        let mut out = [0u8; 8];
        out[..n].copy_from_slice(&bytes[..n]);
        u64::from_le_bytes(out)
    };
    Some(match vt {
        VT_EMPTY => Value::Empty,
        VT_NULL => Value::Null,
        VT_I1 => Value::I1(bytes[0] as i8),
        VT_UI1 => Value::UI1(bytes[0]),
        VT_I2 => Value::I2(u(2) as u16 as i16),
        VT_UI2 => Value::UI2(u(2) as u16),
        VT_I4 => Value::I4(u(4) as u32 as i32),
        VT_UI4 => Value::UI4(u(4) as u32),
        VT_INT => Value::Int(u(4) as u32 as i32),
        VT_UINT => Value::UInt(u(4) as u32),
        VT_I8 => Value::I8(u(8) as i64),
        VT_UI8 => Value::UI8(u(8)),
        VT_R4 => Value::R4(f32::from_bits(u(4) as u32)),
        VT_R8 => Value::R8(f64::from_bits(u(8))),
        VT_DATE => Value::Date(f64::from_bits(u(8))),
        VT_CY => Value::Cy(u(8) as i64),
        VT_BOOL => Value::Bool(u(2) as u16 as i16),
        VT_ERROR => Value::Error(u(4) as u32),
        VT_BSTR => {
            let at = if mem.ptr == 8 { u(8) } else { u(4) };
            Value::Str(mem.bstr(at))
        }
        VT_DISPATCH | VT_UNKNOWN => Value::Object(vt, if mem.ptr == 8 { u(8) } else { u(4) }),
        _ => return None,
    })
}

/// The bytes a scalar is stored in (`ptr` wide for a pointer), with a
/// BSTR's new string already made.
pub fn scalar_bytes(value: &Value, mem: &mut Mem) -> Vec<u8> {
    let ptr = mem.ptr as usize;
    match value {
        Value::Empty | Value::Null => Vec::new(),
        Value::I1(v) => vec![*v as u8],
        Value::UI1(v) => vec![*v],
        Value::I2(v) => v.to_le_bytes().to_vec(),
        Value::UI2(v) => v.to_le_bytes().to_vec(),
        Value::Bool(v) => v.to_le_bytes().to_vec(),
        Value::I4(v) | Value::Int(v) => v.to_le_bytes().to_vec(),
        Value::UI4(v) | Value::UInt(v) | Value::Error(v) => v.to_le_bytes().to_vec(),
        Value::I8(v) | Value::Cy(v) => v.to_le_bytes().to_vec(),
        Value::UI8(v) => v.to_le_bytes().to_vec(),
        Value::R4(v) => v.to_bits().to_le_bytes().to_vec(),
        Value::R8(v) | Value::Date(v) => v.to_bits().to_le_bytes().to_vec(),
        Value::Str(text) => {
            let at = match text {
                Some(units) => mem.alloc_bstr(units),
                None => 0,
            };
            at.to_le_bytes()[..ptr].to_vec()
        }
        Value::Object(_, at) => at.to_le_bytes()[..ptr].to_vec(),
        Value::Dec(d) => d.to_bytes().to_vec(),
    }
}

/// The VARIANT at `at`: its type and the value of a scalar one (None for
/// arrays, references, records and types not known).
pub fn read_variant(mem: &mut Mem, at: u64) -> (u16, Option<Value>) {
    let bytes = mem.read(at, variant_size(mem.ptr) as usize);
    let vt = u16::from_le_bytes([bytes[0], bytes[1]]);
    if vt == VT_DECIMAL {
        return (vt, Some(Value::Dec(Decimal::from_bytes(&bytes))));
    }
    (vt, scalar_from(vt, &bytes[8..], mem))
}

/// `value` written to the VARIANT at `at` (the old contents not let go
/// of: the caller clears first).
pub fn write_variant(mem: &mut Mem, at: u64, value: &Value) {
    let size = variant_size(mem.ptr) as usize;
    let mut bytes = vec![0u8; size];
    bytes[..2].copy_from_slice(&value.vt().to_le_bytes());
    match value {
        Value::Dec(d) => bytes[2..16].copy_from_slice(&d.to_bytes()),
        _ => {
            let data = scalar_bytes(value, mem);
            bytes[8..8 + data.len()].copy_from_slice(&data);
        }
    }
    mem.write(at, &bytes);
}
