//! GLSL's types and how values of them sit in registers: a scalar or
//! vector in one four-component register, a matrix in one per column, an
//! array or struct in consecutive registers (samplers in none).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Base {
    Bool,
    Int,
    Uint,
    Float,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SamplerKind {
    /// sampler2D (and what is read as one).
    D2,
    Cube,
    D1,
    D3,
    /// sampler2DRect: coordinates in texels.
    Rect,
    /// sampler1DArray, sampler2DArray: the layer the last coordinate.
    Array1,
    Array2,
    /// The shadow forms: a comparison.
    Shadow,
    /// isampler/usampler: integer texels.
    Integer,
    /// sampler2DMS, sampler2DMSArray: multisample textures, read by
    /// texelFetch with a sample number (and textureSize without a
    /// level); isampler2DMS and usampler2DMS.
    Ms,
    MsArray,
    MsInteger,
    /// samplerBuffer; isamplerBuffer and usamplerBuffer: a buffer's
    /// elements, read by texelFetch with one index.
    Buffer,
    BufferInteger,
}

impl SamplerKind {
    /// Whether its texels are integers.
    pub fn integer(self) -> bool {
        matches!(self, SamplerKind::Integer | SamplerKind::MsInteger | SamplerKind::BufferInteger)
    }

    /// Whether it reads a multisample texture.
    pub fn multisample(self) -> bool {
        matches!(self, SamplerKind::Ms | SamplerKind::MsArray | SamplerKind::MsInteger)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructType {
    pub name: String,
    pub fields: Vec<(String, Type)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Void,
    /// A scalar (1) or vector (2..4).
    Vec(Base, u8),
    /// Columns, rows.
    Mat(u8, u8),
    Sampler(SamplerKind),
    Struct(Rc<StructType>),
    Array(Box<Type>, u32),
}

pub const FLOAT: Type = Type::Vec(Base::Float, 1);
pub const INT: Type = Type::Vec(Base::Int, 1);
pub const BOOL: Type = Type::Vec(Base::Bool, 1);

impl Type {
    /// Registers a value takes.
    pub fn regs(&self) -> u32 {
        match self {
            Type::Void | Type::Sampler(_) => 0,
            Type::Vec(..) => 1,
            Type::Mat(c, _) => u32::from(*c),
            Type::Struct(s) => s.fields.iter().fold(0u32, |n, (_, t)| n.saturating_add(t.regs())),
            Type::Array(t, n) => t.regs().saturating_mul(*n),
        }
    }

    /// Components of a vector (1 for a scalar), rows of a matrix column.
    pub fn size(&self) -> u8 {
        match self {
            Type::Vec(_, n) => *n,
            Type::Mat(_, r) => *r,
            _ => 0,
        }
    }

    pub fn base(&self) -> Option<Base> {
        match self {
            Type::Vec(b, _) => Some(*b),
            Type::Mat(..) => Some(Base::Float),
            _ => None,
        }
    }

    pub fn is_scalar(&self) -> bool {
        matches!(self, Type::Vec(_, 1))
    }

    pub fn is_vector(&self) -> bool {
        matches!(self, Type::Vec(..))
    }

    /// Each register of a value: (register offset, components, base).
    pub fn leaves(&self) -> Vec<(u32, u8, Base)> {
        let mut out = Vec::new();
        self.collect_leaves(0, &mut out);
        out
    }

    fn collect_leaves(&self, at: u32, out: &mut Vec<(u32, u8, Base)>) {
        match self {
            Type::Vec(b, n) => out.push((at, *n, *b)),
            Type::Mat(c, r) => {
                for i in 0..u32::from(*c) {
                    out.push((at + i, *r, Base::Float));
                }
            }
            Type::Struct(s) => {
                let mut offset = at;
                for (_, t) in &s.fields {
                    t.collect_leaves(offset, out);
                    offset += t.regs();
                }
            }
            Type::Array(t, n) => {
                for i in 0..*n {
                    t.collect_leaves(at + i * t.regs(), out);
                }
            }
            Type::Void | Type::Sampler(_) => {}
        }
    }

    /// Whether a value contains a sampler (it cannot be in registers).
    pub fn has_sampler(&self) -> bool {
        match self {
            Type::Sampler(_) => true,
            Type::Array(t, _) => t.has_sampler(),
            Type::Struct(s) => s.fields.iter().any(|(_, t)| t.has_sampler()),
            _ => false,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Type::Void => "void".into(),
            Type::Vec(b, 1) => match b {
                Base::Bool => "bool",
                Base::Int => "int",
                Base::Uint => "uint",
                Base::Float => "float",
            }
            .into(),
            Type::Vec(b, n) => format!(
                "{}vec{n}",
                match b {
                    Base::Bool => "b",
                    Base::Int => "i",
                    Base::Uint => "u",
                    Base::Float => "",
                }
            ),
            Type::Mat(c, r) if c == r => format!("mat{c}"),
            Type::Mat(c, r) => format!("mat{c}x{r}"),
            Type::Sampler(SamplerKind::Cube) => "samplerCube".into(),
            Type::Sampler(SamplerKind::Shadow) => "sampler2DShadow".into(),
            Type::Sampler(SamplerKind::D1) => "sampler1D".into(),
            Type::Sampler(SamplerKind::D3) => "sampler3D".into(),
            Type::Sampler(SamplerKind::Rect) => "sampler2DRect".into(),
            Type::Sampler(SamplerKind::Array1) => "sampler1DArray".into(),
            Type::Sampler(SamplerKind::Array2) => "sampler2DArray".into(),
            Type::Sampler(SamplerKind::Integer) => "isampler2D".into(),
            Type::Sampler(SamplerKind::Ms) => "sampler2DMS".into(),
            Type::Sampler(SamplerKind::MsArray) => "sampler2DMSArray".into(),
            Type::Sampler(SamplerKind::MsInteger) => "isampler2DMS".into(),
            Type::Sampler(SamplerKind::Buffer) => "samplerBuffer".into(),
            Type::Sampler(SamplerKind::BufferInteger) => "isamplerBuffer".into(),
            Type::Sampler(_) => "sampler2D".into(),
            Type::Struct(s) => s.name.clone(),
            Type::Array(t, n) => format!("{}[{n}]", t.name()),
        }
    }

    /// The GL type enum of glGetActiveUniform / glGetActiveAttrib.
    pub fn gl_enum(&self) -> u32 {
        match self {
            Type::Vec(Base::Float, n) => [0x1406, 0x8B50, 0x8B51, 0x8B52][usize::from(*n - 1)],
            Type::Vec(Base::Int, n) => [0x1404, 0x8B53, 0x8B54, 0x8B55][usize::from(*n - 1)],
            Type::Vec(Base::Uint, n) => [0x1405, 0x8DC6, 0x8DC7, 0x8DC8][usize::from(*n - 1)],
            Type::Vec(Base::Bool, n) => [0x8B56, 0x8B57, 0x8B58, 0x8B59][usize::from(*n - 1)],
            Type::Mat(2, 2) => 0x8B5A,
            Type::Mat(3, 3) => 0x8B5B,
            Type::Mat(4, 4) => 0x8B5C,
            Type::Mat(2, 3) => 0x8B65,
            Type::Mat(2, 4) => 0x8B66,
            Type::Mat(3, 2) => 0x8B67,
            Type::Mat(3, 4) => 0x8B68,
            Type::Mat(4, 2) => 0x8B69,
            Type::Mat(4, 3) => 0x8B6A,
            Type::Sampler(SamplerKind::Cube) => 0x8B60,
            Type::Sampler(SamplerKind::Shadow) => 0x8B62,
            Type::Sampler(SamplerKind::Integer) => 0x8DCA,
            Type::Sampler(SamplerKind::D1) => 0x8B5D,
            Type::Sampler(SamplerKind::D3) => 0x8B5F,
            Type::Sampler(SamplerKind::Rect) => 0x8B63,
            Type::Sampler(SamplerKind::Array1) => 0x8DC0,
            Type::Sampler(SamplerKind::Array2) => 0x8DC1,
            Type::Sampler(SamplerKind::Ms) => 0x9108,
            Type::Sampler(SamplerKind::MsInteger) => 0x9109,
            Type::Sampler(SamplerKind::MsArray) => 0x910B,
            Type::Sampler(SamplerKind::Buffer) => 0x8DC2,
            Type::Sampler(SamplerKind::BufferInteger) => 0x8DD0,
            Type::Sampler(_) => 0x8B5E,
            Type::Array(t, _) => t.gl_enum(),
            _ => 0,
        }
    }
}

/// A basic type by name.
pub fn basic(name: &str) -> Option<Type> {
    use Base::*;
    Some(match name {
        "void" => Type::Void,
        "float" | "double" => Type::Vec(Float, 1),
        "int" => Type::Vec(Int, 1),
        "uint" => Type::Vec(Uint, 1),
        "bool" => Type::Vec(Bool, 1),
        "vec2" | "dvec2" => Type::Vec(Float, 2),
        "vec3" | "dvec3" => Type::Vec(Float, 3),
        "vec4" | "dvec4" => Type::Vec(Float, 4),
        "ivec2" => Type::Vec(Int, 2),
        "ivec3" => Type::Vec(Int, 3),
        "ivec4" => Type::Vec(Int, 4),
        "uvec2" => Type::Vec(Uint, 2),
        "uvec3" => Type::Vec(Uint, 3),
        "uvec4" => Type::Vec(Uint, 4),
        "bvec2" => Type::Vec(Bool, 2),
        "bvec3" => Type::Vec(Bool, 3),
        "bvec4" => Type::Vec(Bool, 4),
        "mat2" | "mat2x2" => Type::Mat(2, 2),
        "mat3" | "mat3x3" => Type::Mat(3, 3),
        "mat4" | "mat4x4" => Type::Mat(4, 4),
        "mat2x3" => Type::Mat(2, 3),
        "mat2x4" => Type::Mat(2, 4),
        "mat3x2" => Type::Mat(3, 2),
        "mat3x4" => Type::Mat(3, 4),
        "mat4x2" => Type::Mat(4, 2),
        "mat4x3" => Type::Mat(4, 3),
        "samplerBuffer" => Type::Sampler(SamplerKind::Buffer),
        "isamplerBuffer" | "usamplerBuffer" => Type::Sampler(SamplerKind::BufferInteger),
        "samplerCube" => Type::Sampler(SamplerKind::Cube),
        "isamplerCube" | "usamplerCube" => Type::Sampler(SamplerKind::Cube),
        "sampler1DShadow"
        | "sampler2DShadow"
        | "samplerCubeShadow"
        | "sampler1DArrayShadow"
        | "sampler2DArrayShadow"
        | "sampler2DRectShadow"
        | "samplerCubeArrayShadow" => Type::Sampler(SamplerKind::Shadow),
        "isampler2D" | "usampler2D" | "isampler3D" | "usampler3D" => Type::Sampler(SamplerKind::Integer),
        "sampler1D" => Type::Sampler(SamplerKind::D1),
        "sampler3D" => Type::Sampler(SamplerKind::D3),
        "sampler2DRect" => Type::Sampler(SamplerKind::Rect),
        "sampler1DArray" => Type::Sampler(SamplerKind::Array1),
        "sampler2DArray" => Type::Sampler(SamplerKind::Array2),
        "sampler2DMS" => Type::Sampler(SamplerKind::Ms),
        "sampler2DMSArray" => Type::Sampler(SamplerKind::MsArray),
        "isampler2DMS" | "usampler2DMS" | "isampler2DMSArray" | "usampler2DMSArray" => Type::Sampler(SamplerKind::MsInteger),
        n if n.starts_with("isampler") || n.starts_with("usampler") => Type::Sampler(SamplerKind::Integer),
        n if n.starts_with("sampler") => Type::Sampler(SamplerKind::D2),
        _ => return None,
    })
}

/// std140 placement of a uniform block member: for each register leaf
/// (register offset within the member, components), its byte offset in
/// the buffer. Returns the member's size in bytes.
pub fn std140(ty: &Type, offset: u32, reg: u32, out: &mut Vec<(u32, u32, u8)>) -> u32 {
    let align = |v: u32, a: u32| v.div_ceil(a) * a;
    match ty {
        Type::Vec(_, n) => {
            let a = match n {
                1 => 4,
                2 => 8,
                _ => 16,
            };
            let at = align(offset, a);
            out.push((at, reg, *n));
            at + 4 * u32::from(*n) - offset
        }
        Type::Mat(c, r) => {
            let at = align(offset, 16);
            for i in 0..u32::from(*c) {
                out.push((at + 16 * i, reg + i, *r));
            }
            at + 16 * u32::from(*c) - offset
        }
        Type::Array(t, n) => {
            let at = align(offset, 16);
            let mut probe = Vec::new();
            let element = align(std140(t, 0, 0, &mut probe), 16);
            for i in 0..*n {
                std140(t, at + i * element, reg + i * t.regs(), out);
            }
            at + element * n - offset
        }
        Type::Struct(s) => {
            let mut at = align(offset, 16);
            let start = at;
            let mut r = reg;
            for (_, t) in &s.fields {
                at += std140(t, at, r, out);
                r += t.regs();
            }
            align(at, 16) - start + (start - offset)
        }
        _ => 0,
    }
}
