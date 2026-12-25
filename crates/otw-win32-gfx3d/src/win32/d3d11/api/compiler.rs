//! The D3D compiler's exports on this device's blobs: D3DCompile, D3DReflect, D3DDisassemble and the rest.

use super::*;

// ── d3dcompiler ─────────────────────────────────────────────────────────

/// A new ID3DBlob holding `bytes`.
fn new_blob(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let data = ctx.shared.borrow_mut().heap.alloc((bytes.len() as u32).max(1)).unwrap_or(0);
    if data != 0 {
        let _ = memory.write_bytes(data, bytes);
    }
    new_object(ctx, memory, Object::Blob { data, size: bytes.len() as u32 })
}

// The sources, names, macros, code and outs here are at whole addresses:
// a 64-bit program's may be above 4 GiB, their low halves 0 (#2028). The
// blobs are OTW's own, below 4 GiB.

/// A message as d3dcompiler's error blobs hold it: text and its zero.
fn message_blob(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, text: &str) {
    if out != 0 {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let blob = new_blob(ctx, memory, &bytes);
        put_ptr_at(memory, out, blob);
    }
}

/// D3D_SHADER_MACRO pairs (two pointers each) up to the one whose name
/// is null.
fn shader_macros(memory: &mut dyn GuestMemory, at: u64) -> Vec<(String, String)> {
    let mut defines = Vec::new();
    let p = u64::from(ptr(memory));
    let mut entry = at;
    while at != 0 && defines.len() < 1024 {
        let name = memory.read_ptr_at(entry).unwrap_or(0);
        if name == 0 {
            break;
        }
        let value = memory.read_ptr_at(entry + p).unwrap_or(0);
        defines.push((cstr_at(memory, name), if value == 0 { String::new() } else { cstr_at(memory, value) }));
        entry += 2 * p;
    }
    defines
}

pub(super) fn compiler_export(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    use crate::win32::d3dcompiler;
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    match name {
        // (source, size, source name, defines, include, entry, target,
        // flags1, flags2, [secondary flags, secondary data, its size,]
        // &code, &errors)
        "D3DCompile" | "D3DCompile2" => {
            let (code_out, errors_out) = if name == "D3DCompile" { (w(9), w(10)) } else { (w(12), w(13)) };
            put_ptr_at(memory, code_out, 0);
            put_ptr_at(memory, errors_out, 0);
            let source = String::from_utf8_lossy(&bytes_at(memory, w(0), p(1) as usize)).into_owned();
            let defines = shader_macros(memory, w(3));
            let entry = cstr_at(memory, w(5));
            let target = cstr_at(memory, w(6));
            d3dcompiler::dump(&source, &defines, &entry, &target);
            match d3dcompiler::compile(&source, &defines, &entry, &target, p(7)) {
                Ok(code) => {
                    if code_out == 0 {
                        return E_INVALIDARG;
                    }
                    let blob = new_blob(ctx, memory, &code);
                    put_ptr_at(memory, code_out, blob);
                    S_OK
                }
                Err(message) => {
                    if trace() || d3dcompiler::tracing() {
                        eprintln!("[d3dcompiler] {target} {entry}: {message}");
                    }
                    message_blob(ctx, memory, errors_out, &message);
                    E_FAIL
                }
            }
        }
        // (source, size, source name, defines, include, &text, &errors)
        "D3DPreprocess" => {
            put_ptr_at(memory, w(5), 0);
            put_ptr_at(memory, w(6), 0);
            let source = String::from_utf8_lossy(&bytes_at(memory, w(0), p(1) as usize)).into_owned();
            let defines = shader_macros(memory, w(3));
            match d3dcompiler::preprocess(&source, &defines) {
                Ok(text) => {
                    message_blob(ctx, memory, w(5), &text);
                    S_OK
                }
                Err(message) => {
                    message_blob(ctx, memory, w(6), &message);
                    E_FAIL
                }
            }
        }
        // (code, size, flags, comments, &text)
        "D3DDisassemble" => {
            let code = bytes_at(memory, w(0), p(1) as usize);
            let comments = if w(3) != 0 { Some(cstr_at(memory, w(3))) } else { None };
            match d3dcompiler::disassemble(&code, p(2), comments.as_deref()) {
                Ok(text) => {
                    message_blob(ctx, memory, w(4), &text);
                    S_OK
                }
                Err(_) => {
                    put_ptr_at(memory, w(4), 0);
                    E_FAIL
                }
            }
        }
        // (code, size, iid, &reflection)
        "D3DReflect" => reflection::d3d_reflect(ctx, memory, w(0), p(1), w(2), w(3)),
        "D3DCreateBlob" => {
            // (size, &blob): made in the program's heap and zeroed there,
            // not first as a buffer of its size (#351).
            let size = p(0);
            let data = ctx.shared.borrow_mut().heap.alloc(size.max(1)).unwrap_or(0);
            if data == 0 || memory.fill_bytes(data, 0, size as usize).is_none() {
                if data != 0 {
                    ctx.shared.borrow_mut().heap.free(data);
                }
                put_ptr_at(memory, w(1), 0);
                return E_OUTOFMEMORY;
            }
            let blob = new_object(ctx, memory, Object::Blob { data, size });
            put_ptr_at(memory, w(1), blob);
            S_OK
        }
        // (code, size, part, flags, &blob) and (code, size, flags, &blob):
        // the container as it is.
        "D3DGetBlobPart" | "D3DStripShader" => {
            let out = if name == "D3DGetBlobPart" { w(4) } else { w(3) };
            let code = bytes_at(memory, w(0), p(1) as usize);
            let blob = new_blob(ctx, memory, &code);
            put_ptr_at(memory, out, blob);
            S_OK
        }
        _ => {
            put_ptr_at(memory, w(3), 0);
            E_NOTIMPL
        }
    }
}

#[cfg(test)]
mod high_tests;
