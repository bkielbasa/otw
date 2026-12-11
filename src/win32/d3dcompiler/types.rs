//! HLSL's types: scalars, vectors and matrices of float, int, uint and
//! bool, arrays, structs and the resource objects; how they sit in
//! registers and how a constant buffer packs them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::rc::Rc;

/// A component's kind. half and double are float here; min16 types are
/// their full-size kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum B {
    Float,
    Int,
    Uint,
    Bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<FieldDef>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    pub name: String,
    pub ty: Ty,
    pub semantic: Option<String>,
    /// D3D10_SB_INTERPOLATION_MODE asked for (0: the default).
    pub interpolation: u32,
    pub row_major: bool,
}

/// A texture object's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexInfo {
    /// D3D10_SB_RESOURCE_DIMENSION: 1 buffer, 2 1D, 3 2D, 4 2D MS, 5 3D,
    /// 6 cube, 7 1D array, 8 2D array, 9 2D MS array, 10 cube array.
    pub dim: u32,
    /// What it returns.
    pub ret: B,
    pub comps: u8,
}

impl TexInfo {
    /// Components of a sampling coordinate (array layers included).
    pub fn coord_comps(&self) -> u8 {
        match self.dim {
            1 | 2 => 1,
            3 | 4 | 7 => 2,
            5 | 6 | 8 | 9 => 3,
            _ => 4,
        }
    }

    /// Components of a Load address without the mip level.
    pub fn load_comps(&self) -> u8 {
        self.coord_comps()
    }

    /// Whether Load takes a mip level (all but buffers and multisampled).
    pub fn has_mips(&self) -> bool {
        !matches!(self.dim, 1 | 4 | 9)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Void,
    Scalar(B),
    Vector(B, u8),
    /// Rows, columns.
    Matrix(B, u8, u8),
    Array(Box<Ty>, u32),
    Struct(Rc<StructDef>),
    Texture(TexInfo),
    /// A comparison sampler or not.
    Sampler(bool),
    /// A geometry shader's output stream of vertices of a type: 1 points,
    /// 2 lines, 3 triangles.
    Stream(Box<Ty>, u8),
    /// A buffer read or written by address: a UAV (u#, `uav`) or a shader
    /// resource (t#): `RWTexture2D`, `RWBuffer`, `(RW)StructuredBuffer`,
    /// `(RW)ByteAddressBuffer`, `Append`/`ConsumeStructuredBuffer`.
    Buf(bool, Box<BufKind>),
    String,
}

/// What a buffer object holds and how it is addressed.
#[derive(Clone, Debug, PartialEq)]
pub enum BufKind {
    /// Typed elements at integer coordinates (RWTexture*, RWBuffer).
    Typed(TexInfo),
    /// Structures of a type (packed by 4 bytes), by index; the append and
    /// consume kinds keep a counter.
    Structured(Ty, Counter),
    /// Dwords by byte address.
    Raw,
}

/// A structured buffer's hidden counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counter {
    None,
    Append,
    Consume,
}

pub const FLOAT: Ty = Ty::Scalar(B::Float);
pub const INT: Ty = Ty::Scalar(B::Int);
pub const UINT: Ty = Ty::Scalar(B::Uint);
pub const BOOL: Ty = Ty::Scalar(B::Bool);

impl Ty {
    /// A scalar or a vector of `n` components of `b`.
    pub fn vec(b: B, n: u8) -> Ty {
        if n == 1 {
            Ty::Scalar(b)
        } else {
            Ty::Vector(b, n)
        }
    }

    pub fn base(&self) -> Option<B> {
        match self {
            Ty::Scalar(b) | Ty::Vector(b, _) | Ty::Matrix(b, _, _) => Some(*b),
            Ty::Array(e, _) => e.base(),
            _ => None,
        }
    }

    /// Components of a scalar or a vector (0 for the rest).
    pub fn comps(&self) -> u8 {
        match self {
            Ty::Scalar(_) => 1,
            Ty::Vector(_, n) => *n,
            _ => 0,
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Scalar(_) | Ty::Vector(..) | Ty::Matrix(..))
    }

    pub fn is_scalar(&self) -> bool {
        matches!(self, Ty::Scalar(_))
    }

    /// Scalars and vectors: one register.
    pub fn is_vector_like(&self) -> bool {
        matches!(self, Ty::Scalar(_) | Ty::Vector(..))
    }

    pub fn is_object(&self) -> bool {
        match self {
            Ty::Texture(_) | Ty::Sampler(_) | Ty::Buf(..) | Ty::Stream(..) => true,
            Ty::Array(e, _) => e.is_object(),
            _ => false,
        }
    }

    /// The same shape with components of `b`.
    pub fn with_base(&self, b: B) -> Ty {
        match self {
            Ty::Scalar(_) => Ty::Scalar(b),
            Ty::Vector(_, n) => Ty::Vector(b, *n),
            Ty::Matrix(_, r, c) => Ty::Matrix(b, *r, *c),
            Ty::Array(e, n) => Ty::Array(Box::new(e.with_base(b)), *n),
            other => other.clone(),
        }
    }

    /// Every component in order (for constructors, lists and casts).
    pub fn scalar_count(&self) -> u32 {
        match self {
            Ty::Scalar(_) => 1,
            Ty::Vector(_, n) => u32::from(*n),
            Ty::Matrix(_, r, c) => u32::from(*r) * u32::from(*c),
            Ty::Array(e, n) => e.scalar_count().saturating_mul(*n),
            Ty::Struct(s) => s.fields.iter().fold(0u32, |n, f| n.saturating_add(f.ty.scalar_count())),
            _ => 0,
        }
    }

    /// Registers taken in temporaries: a register per scalar/vector, per
    /// matrix row, per array element's registers, struct fields in turn.
    pub fn regs(&self) -> u32 {
        match self {
            Ty::Scalar(_) | Ty::Vector(..) => 1,
            Ty::Matrix(_, r, _) => u32::from(*r),
            Ty::Array(e, n) => e.regs().saturating_mul(*n),
            Ty::Struct(s) => s.fields.iter().fold(0u32, |n, f| n.saturating_add(f.ty.regs())),
            _ => 0,
        }
    }

    pub fn name(&self) -> String {
        let b = |b: &B| match b {
            B::Float => "float",
            B::Int => "int",
            B::Uint => "uint",
            B::Bool => "bool",
        };
        match self {
            Ty::Void => "void".into(),
            Ty::Scalar(x) => b(x).into(),
            Ty::Vector(x, n) => format!("{}{n}", b(x)),
            Ty::Matrix(x, r, c) => format!("{}{r}x{c}", b(x)),
            Ty::Array(e, n) => format!("{}[{n}]", e.name()),
            Ty::Struct(s) => s.name.clone(),
            Ty::Texture(_) => "texture".into(),
            Ty::Sampler(_) => "sampler".into(),
            Ty::Stream(..) => "stream".into(),
            Ty::Buf(..) => "buffer".into(),
            Ty::String => "string".into(),
        }
    }
}

/// The base of a scalar type's name (`float`, `min16float`, `dword`...).
pub fn scalar_base(name: &str) -> Option<B> {
    Some(match name {
        "float" | "half" | "double" | "min16float" | "min10float" => B::Float,
        "int" | "min16int" | "min12int" => B::Int,
        "uint" | "dword" | "min16uint" => B::Uint,
        "bool" => B::Bool,
        _ => return None,
    })
}

/// A built-in numeric type by name (`float`, `int3`, `float4x4`).
pub fn numeric(name: &str) -> Option<Ty> {
    if let Some(b) = scalar_base(name) {
        return Some(Ty::Scalar(b));
    }
    const NAMES: [&str; 11] = ["min16float", "min10float", "min16uint", "min16int", "min12int", "double", "float", "half", "dword", "uint", "int"];
    let prefix = NAMES.iter().chain(["bool"].iter()).find(|n| name.starts_with(**n))?;
    let b = scalar_base(prefix)?;
    let rest = name[prefix.len()..].as_bytes();
    let digit = |c: u8| (b'1'..=b'4').contains(&c).then_some(c - b'0');
    match rest {
        [n] => Some(Ty::Vector(b, digit(*n)?)),
        [r, b'x', c] => Some(Ty::Matrix(b, digit(*r)?, digit(*c)?)),
        _ => None,
    }
}

/// A texture type by name (`Texture2D`, `TextureCubeArray`, `Buffer`).
pub fn texture_dim(name: &str) -> Option<u32> {
    Some(match name {
        "Buffer" => 1,
        "Texture1D" => 2,
        "Texture2D" => 3,
        "Texture2DMS" => 4,
        "Texture3D" => 5,
        "TextureCube" => 6,
        "Texture1DArray" => 7,
        "Texture2DArray" => 8,
        "Texture2DMSArray" => 9,
        "TextureCubeArray" => 10,
        _ => return None,
    })
}

/// A UAV type by name: its kind (`RWTexture2D`, `RWBuffer`) as a texture
/// dimension (see `TexInfo::dim`).
pub fn rw_dim(name: &str) -> Option<u32> {
    Some(match name {
        "RWBuffer" => 1,
        "RWTexture1D" => 2,
        "RWTexture2D" => 3,
        "RWTexture3D" => 5,
        "RWTexture1DArray" => 7,
        "RWTexture2DArray" => 8,
        _ => return None,
    })
}

/// Bytes a value of `ty` takes in a structured buffer or group-shared
/// memory: every component four bytes, nothing padded.
pub fn packed_size(ty: &Ty) -> u32 {
    ty.scalar_count().saturating_mul(4)
}

// ── Constant buffer packing ────────────────────────────────────────────

/// Bytes a value of `ty` spans in a constant buffer (the last register
/// not padded), with matrices `row_major` or by columns.
pub fn cb_size(ty: &Ty, row_major: bool) -> u32 {
    match ty {
        Ty::Scalar(_) => 4,
        Ty::Vector(_, n) => 4 * u32::from(*n),
        Ty::Matrix(_, r, c) => {
            let (lines, comps) = if row_major { (*r, *c) } else { (*c, *r) };
            16 * (u32::from(lines) - 1) + 4 * u32::from(comps)
        }
        Ty::Array(e, n) => {
            let stride = cb_size(e, row_major).next_multiple_of(16);
            stride * (n.saturating_sub(1)) + cb_size(e, row_major)
        }
        Ty::Struct(s) => {
            let mut at = 0;
            for f in &s.fields {
                at = cb_place(at, &f.ty, f.row_major) + cb_size(&f.ty, f.row_major);
            }
            at
        }
        _ => 0,
    }
}

/// Where a value of `ty` goes in a constant buffer when the previous one
/// ended at byte `at`: vectors do not cross a register, aggregates start
/// one.
pub fn cb_place(at: u32, ty: &Ty, row_major: bool) -> u32 {
    let size = cb_size(ty, row_major);
    match ty {
        Ty::Scalar(_) | Ty::Vector(..) => {
            if at % 16 + size > 16 {
                at.next_multiple_of(16)
            } else {
                at
            }
        }
        _ => at.next_multiple_of(16),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_make_types() {
        assert_eq!(numeric("float4"), Some(Ty::Vector(B::Float, 4)));
        assert_eq!(numeric("int"), Some(INT));
        assert_eq!(numeric("float3x4"), Some(Ty::Matrix(B::Float, 3, 4)));
        assert_eq!(numeric("min16float2"), Some(Ty::Vector(B::Float, 2)));
        assert_eq!(numeric("float5"), None);
        assert_eq!(numeric("floaty"), None);
    }

    #[test]
    fn constant_buffers_pack_as_hlsl_does() {
        // float3 then float: one register; float3 then float2: two.
        let at = cb_place(0, &Ty::Vector(B::Float, 3), false);
        assert_eq!(cb_place(at + 12, &FLOAT, false), 12);
        assert_eq!(cb_place(12, &Ty::Vector(B::Float, 2), false), 16);
        // A float4x4 takes four registers; a float4x3 by columns three
        // full ones and a fourth of... three columns of four rows.
        assert_eq!(cb_size(&Ty::Matrix(B::Float, 4, 4), false), 64);
        assert_eq!(cb_size(&Ty::Matrix(B::Float, 4, 3), false), 16 * 2 + 16);
        assert_eq!(cb_size(&Ty::Matrix(B::Float, 3, 4), false), 16 * 3 + 12);
        assert_eq!(cb_size(&Ty::Matrix(B::Float, 3, 4), true), 16 * 2 + 16);
        // Arrays: a register per element, the last one not padded.
        assert_eq!(cb_size(&Ty::Array(Box::new(FLOAT), 3), false), 36);
        assert_eq!(cb_place(4, &Ty::Array(Box::new(FLOAT), 3), false), 16);
    }
}
