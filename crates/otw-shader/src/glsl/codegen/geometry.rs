//! The geometry stage of GLSL 1.50: its primitives from the `layout`
//! declarations, its inputs as arrays with an element for each vertex of
//! the primitive (`gl_in[]` among them), and EmitVertex and EndPrimitive
//! as the interpreter's `emit` and `cut`.
//!
//! An input `in float s[];` of a shader that takes lines is two registers,
//! `s[0]` and `s[1]`, one after the other; `gl_in[]` is an array of a
//! struct. Whoever runs the stage fills them by the stage's inputs
//! ([`Interface`]: an array type, its element `k` the value of vertex
//! `k`).

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A geometry shader's primitives, as the interpreter's programs name
/// them: the input primitive (1 points, 2 lines, 3 triangles, 6 lines
/// with adjacency, 7 triangles with adjacency), the output topology (1
/// points, 3 a line strip, 5 a triangle strip) and the most vertices a run
/// emits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Primitives {
    pub input: u32,
    pub output: u32,
    pub max_vertices: u32,
}

impl Primitives {
    /// Take `layout(lines) in;` or `layout(triangle_strip, max_vertices =
    /// 4) out;`.
    pub fn declare(&mut self, q: &Qualifiers) {
        for (name, value) in &q.layout {
            match (q.storage, name.as_str()) {
                (Storage::In, "points") => self.input = 1,
                (Storage::In, "lines") => self.input = 2,
                (Storage::In, "triangles") => self.input = 3,
                (Storage::In, "lines_adjacency") => self.input = 6,
                (Storage::In, "triangles_adjacency") => self.input = 7,
                (Storage::Out, "points") => self.output = 1,
                (Storage::Out, "line_strip") => self.output = 3,
                (Storage::Out, "triangle_strip") => self.output = 5,
                (Storage::Out, "max_vertices") => self.max_vertices = value.unwrap_or(0).clamp(0, 1024) as u32,
                _ => {}
            }
        }
    }

    /// The vertices of an input primitive.
    pub fn vertices(&self) -> u32 {
        match self.input {
            2 => 2,
            3 => 3,
            6 => 4,
            7 => 6,
            _ => 1,
        }
    }

    /// What a shader must have declared before it links.
    pub fn check(&self) -> R<()> {
        if self.input == 0 {
            return Err("a geometry shader declares no input primitive".into());
        }
        if self.output == 0 || self.max_vertices == 0 {
            return Err("a geometry shader declares no output primitive or max_vertices".into());
        }
        Ok(())
    }
}

impl Gen<'_> {
    /// An input of the geometry stage: `ty` is an array (its size given,
    /// or the primitive's vertices).
    pub(super) fn geometry_input(&mut self, name: &str, ty: Type, flat: bool) -> R<Val> {
        let vertices = self.primitives.vertices();
        let ty = match ty {
            Type::Array(t, 0) => Type::Array(t, vertices),
            Type::Array(t, n) if n == vertices => Type::Array(t, n),
            Type::Array(_, n) => return Err(format!("'{name}': {n} elements, the input primitive has {vertices} vertices")),
            _ => return Err(format!("'{name}': a geometry shader's inputs are arrays")),
        };
        Ok(self.builtin_input(name, ty, flat))
    }

    /// The geometry stage's own variables.
    pub(super) fn geometry_builtin(&mut self, name: &str) -> R<Option<Var>> {
        let vec4 = Type::Vec(Base::Float, 4);
        Ok(match name {
            "gl_in" => {
                let vertex = struct_type(
                    "gl_PerVertex",
                    vec![("gl_Position".into(), vec4), ("gl_PointSize".into(), FLOAT), ("gl_ClipDistance".into(), Type::Array(Box::new(FLOAT), 8))],
                );
                let val = self.geometry_input(name, Type::Array(Box::new(vertex), 0), false)?;
                Some(Var { val, writable: false })
            }
            "gl_Position" => Some(Var { val: Val::at(vec4, file::OUTPUT, 0), writable: true }),
            "gl_PointSize" => Some(Var { val: self.builtin_output(name, FLOAT), writable: true }),
            "gl_ClipDistance" => Some(Var { val: self.builtin_output(name, Type::Array(Box::new(FLOAT), 8)), writable: true }),
            "gl_PrimitiveID" | "gl_Layer" => Some(Var { val: self.builtin_output(name, INT), writable: true }),
            "gl_PrimitiveIDIn" => Some(Var { val: Val::at(INT, file::INPUT_PRIMITIVEID, 0), writable: false }),
            _ => None,
        })
    }

    /// EmitVertex() and EndPrimitive(); None when `name` is neither.
    pub(super) fn geometry_call(&mut self, name: &str, args: usize) -> Option<R<Val>> {
        let opcode = match name {
            "EmitVertex" => op::EMIT,
            "EndPrimitive" => op::CUT,
            _ => return None,
        };
        if self.stage != StageKind::Geometry {
            return Some(Err(format!("'{name}': only in a geometry shader")));
        }
        if args != 0 {
            return Some(Err(format!("'{name}': takes no arguments")));
        }
        self.emit(opcode, &[]);
        Some(Ok(Val::imm(Type::Void, [0; 4])))
    }
}
