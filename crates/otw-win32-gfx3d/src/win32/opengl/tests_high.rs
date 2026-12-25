//! Round 21 of #2028 (#2226): OpenGL, WGL and GLU take a 64-bit
//! program's pointers whole. Their arguments were read with `Args::u`,
//! the low half: the arrays of names (glGen*, glDelete*), buffer data,
//! pixels, client vertex arrays, matrices, uniform arrays, the strings of
//! a shader's source, attribute lists and every out above 4 GiB were read
//! and written at their low halves; and a context or a quadric, small
//! numbers of OTW's own, were found by the low half of a value that is
//! none of them. Each scenario runs three times: below 4 GiB, at
//! 0x8_0000_0000 (its low half is 0: nothing may be written in the low
//! 64 KiB) and at an address whose low half is memory of the program's
//! own (the decoy, which must survive). The three give the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;
/// Above 4 GiB, its low half the decoy's.
const ALIAS: u64 = 0x1_0020_0000;
const LOW: u64 = 0x0040_0000;
/// What a scenario uses at its base, and the decoy's size.
const SPAN: usize = 0x2000;

const GL_ARRAY_BUFFER: u64 = 0x8892;
const GL_TEXTURE_2D: u64 = 0x0DE1;
const GL_RGBA: u64 = 0x1908;
const GL_UNSIGNED_BYTE: u64 = 0x1401;
const GL_FLOAT: u64 = 0x1406;

fn gl() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let m = High::new();
    let thread = m.current_thread();
    super::api::make_current(&ctx, thread, Context::new(4, 4));
    (ctx, m)
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = super::api::call(ctx, m, name, args, true).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn error(ctx: &ApiContext, m: &mut High) -> u64 {
    call(ctx, m, "glGetError", &[])
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn words(m: &mut High, at: u64, values: &[u32]) -> u64 {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    put(m, at, &bytes)
}

fn floats(m: &mut High, at: u64, values: &[f32]) -> u64 {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    put(m, at, &bytes)
}

fn get(m: &mut High, at: u64, len: usize) -> Vec<u8> {
    m.read_bytes_at(at, len).unwrap_or_else(|| panic!("nothing at {at:#x}"))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// `scenario` at each base (its memory there filled with 0xEE first):
/// the same results, nothing in the low 64 KiB for the base whose low
/// half is 0, the decoy at ALIAS's low half kept.
fn at_each_base<R: PartialEq + core::fmt::Debug>(scenario: impl Fn(&ApiContext, &mut High, u64) -> R) {
    let run = |base: u64, decoy: bool| {
        let (ctx, mut m) = gl();
        m.write_bytes_at(base, &vec![0xEE; SPAN]).unwrap();
        if decoy {
            m.write_bytes_at(base & 0xFFFF_FFFF, &vec![0xDD; SPAN]).unwrap();
        }
        let result = scenario(&ctx, &mut m, base);
        (result, m)
    };
    let (low, _) = run(LOW, false);
    let (heap, m) = run(HEAP, false);
    assert_eq!(heap, low, "at 0x8_0000_0000");
    nothing_low(&m);
    let (alias, mut m) = run(ALIAS, true);
    assert_eq!(alias, low, "above 4 GiB, memory of the program's own at the low half");
    assert_eq!(get(&mut m, ALIAS & 0xFFFF_FFFF, SPAN), vec![0xDD; SPAN], "the memory at the low half");
}

#[test]
fn the_arrays_of_names_and_a_buffers_data_are_used_whole() {
    at_each_base(|ctx, m, b| {
        let mut seen = Vec::new();
        // glGenTextures and glDeleteTextures: the names' array.
        call(ctx, m, "glGenTextures", &[3, b]);
        let textures = get(m, b, 12);
        assert_ne!(textures, vec![0xEE; 12], "the names written");
        let first = u64::from(u32::from_le_bytes([textures[8], textures[9], textures[10], textures[11]]));
        assert_ne!(first, 0);
        call(ctx, m, "glBindTexture", &[GL_TEXTURE_2D, first]);
        assert_eq!(call(ctx, m, "glIsTexture", &[first]), 1);
        call(ctx, m, "glBindTexture", &[GL_TEXTURE_2D, 0]);
        call(ctx, m, "glDeleteTextures", &[1, b + 8]);
        assert_eq!(call(ctx, m, "glIsTexture", &[first]), 0, "deleted by the name in the array");
        seen.push(textures);
        // Buffers: their names, their data in and out, a parameter.
        call(ctx, m, "glGenBuffers", &[2, b + 0x40]);
        let buffers = get(m, b + 0x40, 8);
        assert_ne!(buffers, vec![0xEE; 8]);
        let (one, two) = (u64::from(u32::from_le_bytes([buffers[0], buffers[1], buffers[2], buffers[3]])), u64::from(u32::from_le_bytes([buffers[4], buffers[5], buffers[6], buffers[7]])));
        call(ctx, m, "glBindBuffer", &[GL_ARRAY_BUFFER, two]);
        call(ctx, m, "glBindBuffer", &[GL_ARRAY_BUFFER, one]);
        let data: Vec<u8> = (1..=16).collect();
        put(m, b + 0x100, &data);
        call(ctx, m, "glBufferData", &[GL_ARRAY_BUFFER, 16, b + 0x100, 0x88E4]);
        put(m, b + 0x180, &[0xA1, 0xA2, 0xA3, 0xA4]);
        call(ctx, m, "glBufferSubData", &[GL_ARRAY_BUFFER, 4, 4, b + 0x180]);
        call(ctx, m, "glGetBufferSubData", &[GL_ARRAY_BUFFER, 0, 16, b + 0x200]);
        assert_eq!(get(m, b + 0x200, 16), [1, 2, 3, 4, 0xA1, 0xA2, 0xA3, 0xA4, 9, 10, 11, 12, 13, 14, 15, 16]);
        call(ctx, m, "glGetBufferParameteriv", &[GL_ARRAY_BUFFER, 0x8764, b + 0x240]);
        assert_eq!(get(m, b + 0x240, 4), 16u32.to_le_bytes());
        assert_eq!(error(ctx, m), 0);
        // glDeleteBuffers: the second name, read at the array's second
        // element.
        assert_eq!(call(ctx, m, "glIsBuffer", &[two]), 1);
        call(ctx, m, "glDeleteBuffers", &[1, b + 0x44]);
        assert_eq!((call(ctx, m, "glIsBuffer", &[one]), call(ctx, m, "glIsBuffer", &[two])), (1, 0));
        seen.push(buffers);
        // Vertex arrays, framebuffers, queries: generated where asked.
        for (name, at) in [("glGenVertexArrays", 0x280), ("glGenFramebuffers", 0x2A0), ("glGenRenderbuffers", 0x2C0), ("glGenQueries", 0x2E0), ("glGenSamplers", 0x300)] {
            call(ctx, m, name, &[2, b + at]);
            let names = get(m, b + at, 12);
            assert_eq!(names[8..], [0xEE; 4], "{name}: two names");
            assert_ne!(names[..8], [0xEE; 8], "{name}");
            seen.push(names);
        }
        seen
    });
}

#[test]
fn pixels_matrices_and_client_arrays_are_read_and_written_whole() {
    at_each_base(|ctx, m, b| {
        let mut seen = Vec::new();
        // A texture's pixels in, and out again.
        let pixels: Vec<u8> = (0..16).map(|i| 0x10 + i * 7).collect();
        put(m, b, &pixels);
        call(ctx, m, "glBindTexture", &[GL_TEXTURE_2D, 1]);
        call(ctx, m, "glTexImage2D", &[GL_TEXTURE_2D, 0, GL_RGBA, 2, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, b]);
        call(ctx, m, "glGetTexImage", &[GL_TEXTURE_2D, 0, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x40]);
        assert_eq!(get(m, b + 0x40, 16), pixels, "the texture's pixels");
        call(ctx, m, "glGetTexLevelParameteriv", &[GL_TEXTURE_2D, 0, 0x1000, b + 0x60]);
        assert_eq!(get(m, b + 0x60, 4), 2u32.to_le_bytes(), "its width");
        put(m, b + 0x70, &[1, 2, 3, 4]);
        call(ctx, m, "glTexSubImage2D", &[GL_TEXTURE_2D, 0, 1, 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x70]);
        call(ctx, m, "glGetTexImage", &[GL_TEXTURE_2D, 0, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x80]);
        let mut changed = pixels.clone();
        changed[12..].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(get(m, b + 0x80, 16), changed, "one texel replaced");
        call(ctx, m, "glBindTexture", &[GL_TEXTURE_2D, 0]);
        // A matrix in (glLoadMatrixf) and out (glGetFloatv).
        let matrix: Vec<f32> = (0..16).map(|i| if i % 5 == 0 { 1.0 } else { 0.0 }).collect();
        floats(m, b + 0x100, &matrix);
        call(ctx, m, "glLoadMatrixf", &[b + 0x100]);
        call(ctx, m, "glGetFloatv", &[0x0BA6, b + 0x180]);
        assert_eq!(get(m, b + 0x180, 64), get(m, b + 0x100, 64), "the modelview matrix");
        call(ctx, m, "glGetIntegerv", &[0x0BA2, b + 0x200]);
        seen.push(get(m, b + 0x200, 16));
        assert_eq!(seen[0][8..], [4, 0, 0, 0, 4, 0, 0, 0], "the viewport");
        // A client array: its pointer comes back whole, and a triangle
        // from it covers the window in the current colour (white).
        floats(m, b + 0x300, &[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
        call(ctx, m, "glVertexPointer", &[2, GL_FLOAT, 0, b + 0x300]);
        call(ctx, m, "glGetPointerv", &[0x808E, b + 0x340]);
        assert_eq!(get(m, b + 0x340, 8), (b + 0x300).to_le_bytes(), "the array's pointer");
        call(ctx, m, "glEnableClientState", &[0x8074]);
        call(ctx, m, "glDrawArrays", &[4, 0, 3]);
        call(ctx, m, "glReadPixels", &[0, 0, 4, 4, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x400]);
        assert_eq!(get(m, b + 0x400, 64), vec![0xFF; 64], "the triangle, read back");
        // The same by indices in the program's memory.
        call(ctx, m, "glClear", &[0x4000]);
        words(m, b + 0x480, &[0, 1, 2]);
        call(ctx, m, "glDrawElements", &[4, 3, 0x1405, b + 0x480]);
        call(ctx, m, "glReadPixels", &[0, 0, 4, 4, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x500]);
        assert_eq!(get(m, b + 0x500, 64), vec![0xFF; 64], "by indices");
        assert_eq!(error(ctx, m), 0);
        seen
    });
}

#[test]
fn a_shaders_source_and_a_uniforms_array_are_read_whole() {
    at_each_base(|ctx, m, b| {
        // The strings of a source, the array of them and their lengths.
        let shader = call(ctx, m, "glCreateShader", &[0x8B30]);
        put(m, b + 0x100, b"void main() \0");
        put(m, b + 0x140, b"{ gl_FragColor = vec4(1.0); }ignored");
        put(m, b, &[(b + 0x100).to_le_bytes(), (b + 0x140).to_le_bytes()].concat());
        words(m, b + 0x40, &[u32::MAX, 29]);
        call(ctx, m, "glShaderSource", &[shader, 2, b, b + 0x40]);
        call(ctx, m, "glGetShaderSource", &[shader, 128, b + 0x80, b + 0x200]);
        let length = get(m, b + 0x80, 4);
        assert_eq!(length, 41u32.to_le_bytes(), "the source's length");
        let source = get(m, b + 0x200, 42);
        assert_eq!(source, b"void main() { gl_FragColor = vec4(1.0); }\0");
        call(ctx, m, "glGetShaderiv", &[shader, 0x8B4F, b + 0x90]);
        assert_eq!(get(m, b + 0x90, 4), 0x8B30u32.to_le_bytes(), "its type");
        // A linked program's uniform: its name, its values and its
        // values out.
        let thread = m.current_thread();
        let program = super::api::with_current(ctx, thread, |c, _| {
            let mut s = ShaderObject { kind: GL_FRAGMENT_SHADER, source: "uniform vec4 tint; void main() { gl_FragColor = tint; }".to_string(), ..ShaderObject::default() };
            s.compile();
            assert!(s.status, "{}", s.log);
            let mut p = ProgramObject::default();
            p.link(&[(s.stage(), s.compiled.clone())]);
            assert!(p.status, "{}", p.log);
            c.objects.next_shader += 1;
            let name = c.objects.next_shader;
            c.objects.programs.insert(name, p);
            c.program = name;
            name
        })
        .unwrap();
        put(m, b + 0x300, b"tint\0");
        let location = call(ctx, m, "glGetUniformLocation", &[u64::from(program), b + 0x300]) as u32 as i32;
        assert!(location >= 0, "the uniform, by its name");
        floats(m, b + 0x340, &[0.25, 0.5, 0.75, 1.0]);
        call(ctx, m, "glUniform4fv", &[u64::from(location as u32), 1, b + 0x340]);
        call(ctx, m, "glGetUniformfv", &[u64::from(program), u64::from(location as u32), b + 0x380]);
        assert_eq!(get(m, b + 0x380, 16), get(m, b + 0x340, 16), "the uniform's values");
        assert_eq!(error(ctx, m), 0);
        (length, source)
    });
}

#[test]
fn wgl_and_glu_read_their_lists_whole_and_a_handle_above_4_gib_is_none_of_otws() {
    at_each_base(|ctx, m, b| {
        // An attribute list, and the formats and their count out.
        words(m, b, &[0x2011, 1, 0]);
        assert_eq!(call(ctx, m, "wglChoosePixelFormatARB", &[0, b, 0, 4, b + 0x40, b + 0x80]), 1);
        let (formats, count) = (get(m, b + 0x40, 4), get(m, b + 0x80, 4));
        assert_ne!(formats, [0xEE; 4]);
        assert_ne!(count, [0xEE; 4]);
        // glGetString: a string of OTW's own, its address whole.
        let vendor = call(ctx, m, "glGetString", &[0x1F00]);
        assert!(vendor != 0 && vendor < 1 << 32);
        assert_eq!(get(m, vendor, 4), b"OTW\0");
        // gluProject: two matrices and a viewport in, three doubles out.
        let identity: Vec<u8> = (0..16).flat_map(|i| (if i % 5 == 0 { 1.0f64 } else { 0.0 }).to_le_bytes()).collect();
        put(m, b + 0x100, &identity);
        put(m, b + 0x180, &identity);
        words(m, b + 0x200, &[0, 0, 4, 4]);
        // (The point: x, y, z are doubles in registers the test's memory
        // gives as 0.)
        assert_eq!(call(ctx, m, "gluProject", &[0, 0, 0, b + 0x100, b + 0x180, b + 0x200, b + 0x240, b + 0x248, b + 0x250]), 1);
        let window = get(m, b + 0x240, 24);
        assert_eq!(window, [2.0f64.to_le_bytes(), 2.0f64.to_le_bytes(), 0.5f64.to_le_bytes()].concat(), "the origin, in the window");
        // A context and a quadric are small numbers of OTW's own: a
        // value above 4 GiB with one in its low half is none.
        let context = call(ctx, m, "wglGetCurrentContext", &[]);
        assert!(context != 0 && context < 1 << 32);
        assert_eq!(call(ctx, m, "wglDeleteContext", &[0x7_0000_0000 | context]), 0);
        assert_eq!(call(ctx, m, "wglGetCurrentContext", &[]), context, "the context at the low half lives");
        assert_eq!(call(ctx, m, "wglMakeCurrent", &[0, 0x7_0000_0000]), 0, "no context, though its low half is 0");
        assert_eq!(call(ctx, m, "wglGetCurrentContext", &[]), context);
        let quadric = call(ctx, m, "gluNewQuadric", &[]);
        assert!(quadric != 0 && quadric < 1 << 32);
        call(ctx, m, "gluDeleteQuadric", &[0x7_0000_0000 | quadric]);
        assert!(ctx.shared.borrow().ext.get::<super::api::State>().quadric(quadric as u32).is_some(), "the quadric at the low half lives");
        call(ctx, m, "gluDeleteQuadric", &[quadric]);
        assert!(ctx.shared.borrow().ext.get::<super::api::State>().quadric(quadric as u32).is_none());
        (formats, count, window)
    });
}
