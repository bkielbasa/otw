//! GLSL, OpenGL's shading language (versions 1.10 to 3.30 as programs
//! use them), compiled for the shader interpreter Direct3D 11 runs
//! (`d3d11::dxbc`): a preprocessor and tokens (`lex`), a parser
//! (`parse`), types (`types`) and the translation of each stage into the
//! interpreter's program form (`codegen`).
//!
//! glCompileShader parses a shader and translates it alone, for its
//! errors; glLinkProgram translates the vertex and fragment shaders again
//! with one uniform layout for both ([`link`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

pub mod codegen;
pub mod lex;
pub mod parse;
pub mod types;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_geometry;

pub use codegen::{BlockEntry, Interface, Layout, SamplerEntry, StageCode, StageKind, UniformEntry};
pub use types::{Base, SamplerKind, Type};

/// A compiled (parsed) shader.
#[derive(Clone, Debug)]
pub struct Unit {
    pub stage: StageKind,
    pub version: u32,
    pub tree: Vec<parse::External>,
}

/// Parse a shader and check that it translates.
pub fn compile(stage: StageKind, source: &str) -> Result<Unit, String> {
    let pre = lex::preprocess(source, &[])?;
    let tree = parse::parse(&pre.tokens)?;
    let unit = Unit { stage, version: pre.version, tree };
    let mut layout = Layout::default();
    codegen::translate(stage, unit.version, &unit.tree, &mut layout, &HashMap::new())?;
    Ok(unit)
}

/// A linked program: its stages (either may be missing: the fixed
/// function does that part) and their uniforms.
#[derive(Clone, Debug)]
pub struct Linked {
    pub vertex: Option<StageCode>,
    pub fragment: Option<StageCode>,
    /// The geometry stage between them (GLSL 1.50), when the program has
    /// one: the fragment shader's inputs are then its outputs.
    pub geometry: Option<StageCode>,
    pub layout: Layout,
}

/// Translate a program's stages with a shared uniform layout and check
/// that their varyings meet.
pub fn link(vertex: Option<&Unit>, fragment: Option<&Unit>, frag_locations: &HashMap<String, u32>) -> Result<Linked, String> {
    link_stages(vertex, None, fragment, frag_locations)
}

/// [`link`] with a geometry shader between the two.
pub fn link_stages(vertex: Option<&Unit>, geometry: Option<&Unit>, fragment: Option<&Unit>, frag_locations: &HashMap<String, u32>) -> Result<Linked, String> {
    let mut layout = Layout::default();
    let vertex = match vertex {
        Some(u) => Some(codegen::translate(StageKind::Vertex, u.version, &u.tree, &mut layout, frag_locations)?),
        None => None,
    };
    let geometry = match geometry {
        Some(_) if vertex.is_none() => return Err("a geometry shader needs a vertex shader".into()),
        Some(u) => Some(codegen::translate(StageKind::Geometry, u.version, &u.tree, &mut layout, frag_locations)?),
        None => None,
    };
    let fragment = match fragment {
        Some(u) => Some(codegen::translate(StageKind::Fragment, u.version, &u.tree, &mut layout, frag_locations)?),
        None => None,
    };
    if let (Some(vs), Some(gs)) = (&vertex, &geometry) {
        for input in gs.inputs.iter().filter(|i| !i.name.starts_with("gl_")) {
            let Type::Array(element, _) = &input.ty else { continue };
            if let Some(o) = vs.outputs.iter().find(|o| o.name == input.name).filter(|o| o.ty != **element) {
                return Err(format!("varying '{}' is {} in the vertex shader and {} in the geometry shader", input.name, o.ty.name(), element.name()));
            }
        }
    }
    // What the fragment shader's inputs come from.
    if let (Some(vs), Some(fs)) = (geometry.as_ref().or(vertex.as_ref()), &fragment) {
        for input in &fs.inputs {
            if input.name.starts_with("gl_") {
                continue;
            }
            match vs.outputs.iter().find(|o| o.name == input.name) {
                Some(o) if o.ty != input.ty => {
                    return Err(format!("varying '{}' is {} in the vertex shader and {} in the fragment shader", input.name, o.ty.name(), input.ty.name()))
                }
                // Not written: it reads zeros (drivers accept a varying
                // that is declared but not used).
                _ => {}
            }
        }
    }
    Ok(Linked { vertex, fragment, geometry, layout })
}
