//! d3dcompiler: HLSL, Direct3D's shading language, compiled into shader
//! bytecode (DXBC, shader model 4 and 5) that OTW's Direct3D 11 device
//! runs (`d3d11::dxbc`). Programs reach it through `D3DCompile`;
//! ANGLE, the OpenGL ES that Firefox's WebGL runs on, translates GLSL
//! into HLSL and compiles it with it at run time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod disasm;
pub mod dxbc;
mod expr;
mod gen;
mod intrinsics;
mod objects;
pub mod parse;
pub mod reflect;
pub mod types;
#[cfg(test)]
mod disasm_tests;
#[cfg(test)]
mod stage_tests;
#[cfg(test)]
mod tests;

use crate::win32::d3d11::dxbc::Stage;
use crate::win32::opengl::glsl::lex;

/// Whether to say why a compile failed (`OTW_TRACE_D3DCOMPILER`).
pub fn tracing() -> bool {
    std::env::var_os("OTW_TRACE_D3DCOMPILER").is_some()
}

/// Write a program's HLSL into the folder `OTW_DUMP_HLSL` names, one file
/// per compile, its macros first.
pub fn dump(source: &str, defines: &[(String, String)], entry: &str, target: &str) {
    use core::sync::atomic::{AtomicU32, Ordering};
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let Some(dir) = std::env::var_os("OTW_DUMP_HLSL") else { return };
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut text = format!("// entry {entry}, target {target}\n");
    for (name, value) in defines {
        text.push_str(&format!("// define {name}={value}\n"));
    }
    text.push_str(source);
    let path = std::path::Path::new(&dir).join(format!("{n:04}-{target}.hlsl"));
    let _ = std::fs::write(path, text);
}

/// A target profile (`vs_5_0`, `ps_4_0_level_9_3`): its stage and model.
pub fn profile(target: &str) -> Result<(Stage, u32, u32), String> {
    let mut parts = target.split('_');
    let stage = match parts.next().unwrap_or("") {
        "vs" => Stage::Vertex,
        "ps" => Stage::Pixel,
        "gs" => Stage::Geometry,
        "hs" => Stage::Hull,
        "ds" => Stage::Domain,
        "cs" => Stage::Compute,
        _ => return Err(format!("error X3501: invalid target '{target}'")),
    };
    let major = parts.next().and_then(|m| m.parse().ok()).ok_or_else(|| format!("error X3501: invalid target '{target}'"))?;
    let minor = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    if !(4..=5).contains(&major) {
        return Err(format!("error X3501: target '{target}' is not shader model 4 or 5"));
    }
    Ok((stage, major, minor))
}

/// Compile `source` for `target` (vs_4_0, ps_5_0, ...) from `entry`.
pub fn compile(source: &str, defines: &[(String, String)], entry: &str, target: &str, flags: u32) -> Result<Vec<u8>, String> {
    let (stage, major, _minor) = profile(target)?;
    if matches!(stage, Stage::Hull | Stage::Domain) && major < 5 {
        return Err(format!("error X3501: '{target}': hull and domain shaders are shader model 5"));
    }
    if stage == Stage::Compute && major < 5 {
        // cs_4_x is a restricted model of its own (one UAV, no atomics
        // on typed UAVs): not compiled.
        return Err(format!("error X3501: '{target}': compute shaders are compiled for cs_5_0"));
    }
    let defines: Vec<(&str, &str)> = defines.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let pre = lex::preprocess(&without_quoted_directives(source), &defines)?;
    let tree = parse::parse_packed(&pre.tokens, &pack_matrix_lines(source))?;
    let mut g = gen::Gen::new(stage, major);
    g.flags = flags;
    g.program(&tree, entry)?;
    g.finish()
}

/// `#pragma` and `#line` lines made empty (they may hold strings, which
/// GLSL's tokens have not; line numbers stay).
fn without_quoted_directives(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.split('\n') {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix('#') {
            let word = rest.trim_start();
            if word.starts_with("pragma") || word.starts_with("line") {
                out.push('\n');
                continue;
            }
        }
        out.push_str(&unquoted_words(line));
        out.push('\n');
    }
    out
}

/// A line with its quoted words unquoted: `[domain("quad")]` as
/// `[domain(quad)]`. GLSL's tokens have no strings; the attributes of
/// hull and domain shaders take them (domain, partitioning, output
/// topology, patch constant function). Other strings stay as they are.
fn unquoted_words(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('"') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('"') else { break };
        let word = &after[..close];
        let is_word = word.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(&rest[..open]);
        if is_word {
            out.push_str(word);
        } else {
            out.push_str(&rest[open..open + close + 2]);
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Each `#pragma pack_matrix(...)` line of the source and whether it
/// packs matrices by rows. A pragma holds for the declarations after it,
/// up to the next one: ANGLE turns `row_major` on for its row-major
/// copies of each struct and back off after them, so the uniforms after
/// those structs are by columns again (#234).
fn pack_matrix_lines(source: &str) -> Vec<(u32, bool)> {
    let mut out = Vec::new();
    for (index, l) in source.split('\n').enumerate() {
        let t: String = l.chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(rest) = t.strip_prefix("#pragmapack_matrix(") {
            if rest.starts_with("row_major") {
                out.push((index as u32 + 1, true));
            } else if rest.starts_with("column_major") {
                out.push((index as u32 + 1, false));
            }
        }
    }
    out
}

/// The source with its directives done.
pub fn preprocess(source: &str, defines: &[(String, String)]) -> Result<String, String> {
    let defines: Vec<(&str, &str)> = defines.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let pre = lex::preprocess(&without_quoted_directives(source), &defines)?;
    let mut out = String::new();
    let mut line = 0;
    for t in &pre.tokens {
        if t.line != line {
            if line != 0 {
                out.push('\n');
            }
            line = t.line;
        } else {
            out.push(' ');
        }
        match &t.tok {
            lex::Tok::Ident(s) => out.push_str(s),
            lex::Tok::Int(v, u) => out.push_str(&format!("{v}{}", if *u { "u" } else { "" })),
            lex::Tok::Float(v) => out.push_str(&format!("{v:?}")),
            lex::Tok::Punct(p) => out.push_str(p),
        }
    }
    out.push('\n');
    Ok(out)
}

/// A listing of compiled code, as fxc writes one (see `disasm`):
/// `flags` are D3D_DISASM_*, `comments` go first.
pub fn disassemble(code: &[u8], flags: u32, comments: Option<&str>) -> Result<String, String> {
    disasm::disassemble(code, flags, comments)
}
