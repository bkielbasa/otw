//! Every function of OpenGL 1.3, 1.4 and 1.5 is there for wglGetProcAddress
//! (#3056). GLEW asks wglGetProcAddress for every function of a version and
//! takes the version for missing when one is not there.

use super::context::{Cmd, Context, GL_COLOR_BUFFER_BIT, GL_QUADS, GL_TRIANGLES};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The functions OpenGL 1.3 added to 1.2, without the `gl`.
const GL_1_3: &str = "ActiveTexture ClientActiveTexture CompressedTexImage1D CompressedTexImage2D CompressedTexImage3D \
    CompressedTexSubImage1D CompressedTexSubImage2D CompressedTexSubImage3D GetCompressedTexImage LoadTransposeMatrixd \
    LoadTransposeMatrixf MultTransposeMatrixd MultTransposeMatrixf MultiTexCoord1d MultiTexCoord1dv MultiTexCoord1f \
    MultiTexCoord1fv MultiTexCoord1i MultiTexCoord1iv MultiTexCoord1s MultiTexCoord1sv MultiTexCoord2d MultiTexCoord2dv \
    MultiTexCoord2f MultiTexCoord2fv MultiTexCoord2i MultiTexCoord2iv MultiTexCoord2s MultiTexCoord2sv MultiTexCoord3d \
    MultiTexCoord3dv MultiTexCoord3f MultiTexCoord3fv MultiTexCoord3i MultiTexCoord3iv MultiTexCoord3s MultiTexCoord3sv \
    MultiTexCoord4d MultiTexCoord4dv MultiTexCoord4f MultiTexCoord4fv MultiTexCoord4i MultiTexCoord4iv MultiTexCoord4s \
    MultiTexCoord4sv SampleCoverage";

/// The functions OpenGL 1.4 has beyond 1.3 (including BlendColor and
/// BlendEquation promoted from the imaging subset), without the `gl`.
const GL_1_4: &str = "BlendColor BlendEquation BlendFuncSeparate FogCoordPointer FogCoordd FogCoorddv FogCoordf \
    FogCoordfv MultiDrawArrays MultiDrawElements PointParameterf PointParameterfv PointParameteri PointParameteriv \
    SecondaryColor3b SecondaryColor3bv SecondaryColor3d SecondaryColor3dv SecondaryColor3f SecondaryColor3fv \
    SecondaryColor3i SecondaryColor3iv SecondaryColor3s SecondaryColor3sv SecondaryColor3ub SecondaryColor3ubv \
    SecondaryColor3ui SecondaryColor3uiv SecondaryColor3us SecondaryColor3usv SecondaryColorPointer WindowPos2d \
    WindowPos2dv WindowPos2f WindowPos2fv WindowPos2i WindowPos2iv WindowPos2s WindowPos2sv WindowPos3d WindowPos3dv \
    WindowPos3f WindowPos3fv WindowPos3i WindowPos3iv WindowPos3s WindowPos3sv";

/// The functions OpenGL 1.5 added to 1.4, without the `gl`.
const GL_1_5: &str = "BeginQuery BindBuffer BufferData BufferSubData DeleteBuffers DeleteQueries EndQuery GenBuffers \
    GenQueries GetBufferParameteriv GetBufferPointerv GetBufferSubData GetQueryObjectiv GetQueryObjectuiv GetQueryiv \
    IsBuffer IsQuery MapBuffer UnmapBuffer";

const HIGH: u64 = 0x8_0000_1000;
const LOW: u64 = 0x0060_1000;

const GL_BYTE: u64 = 0x1400;
const GL_UNSIGNED_BYTE: u64 = 0x1401;
const GL_FLOAT: u64 = 0x1406;
const GL_DOUBLE: u64 = 0x140A;
const GL_RGBA: u64 = 0x1908;
const GL_MODELVIEW_MATRIX: u64 = 0x0BA6;
const GL_CURRENT_TEXTURE_COORDS: u64 = 0x0B03;
const GL_CURRENT_RASTER_POSITION: u64 = 0x0B07;
const GL_FOG: u64 = 0x0B60;
const GL_FOG_MODE: u64 = 0x0B65;
const GL_FOG_END: u64 = 0x0B64;
const GL_FOG_COLOR: u64 = 0x0B66;
const GL_FOG_COORD_SRC: u64 = 0x8450;
const GL_FOG_COORD: u64 = 0x8451;
const GL_LINEAR: u64 = 0x2601;
const GL_VERTEX_ARRAY: u64 = 0x8074;
const GL_FOG_COORD_ARRAY_TYPE: u64 = 0x8454;
const GL_FOG_COORD_ARRAY_STRIDE: u64 = 0x8455;
const GL_FOG_COORD_ARRAY_POINTER: u64 = 0x8456;
const GL_FOG_COORD_ARRAY: u64 = 0x8457;
const GL_COLOR_SUM: u64 = 0x8458;
const GL_CURRENT_SECONDARY_COLOR: u64 = 0x8459;
const GL_SECONDARY_COLOR_ARRAY_SIZE: u64 = 0x845A;
const GL_SECONDARY_COLOR_ARRAY_TYPE: u64 = 0x845B;
const GL_SECONDARY_COLOR_ARRAY_STRIDE: u64 = 0x845C;
const GL_SECONDARY_COLOR_ARRAY_POINTER: u64 = 0x845D;
const GL_SECONDARY_COLOR_ARRAY: u64 = 0x845E;
const GL_ARRAY_BUFFER: u64 = 0x8892;
const GL_SECONDARY_COLOR_ARRAY_BUFFER_BINDING: u64 = 0x889C;
const GL_FOG_COORD_ARRAY_BUFFER_BINDING: u64 = 0x889D;
const GL_BUFFER_MAP_POINTER: u64 = 0x88BD;
const GL_READ_WRITE: u64 = 0x88BA;
const GL_STATIC_DRAW: u64 = 0x88E4;

struct Mem {
    inner: High,
    xmm: [u64; 4],
    ptr_size: u32,
}

impl GuestMemory for Mem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.ptr_size
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
}

fn setup(x64: bool, w: u32, h: u32) -> (ApiContext, Mem, u64) {
    let mut ctx = ApiContext::default();
    std::rc::Rc::make_mut(&mut ctx.builtin).insert("__dynamic_base".to_owned(), 0x7000_0000);
    ctx.shared.borrow_mut().x64 = x64;
    let m = Mem { inner: High::new(), xmm: [0; 4], ptr_size: if x64 { 8 } else { 4 } };
    let thread = m.current_thread();
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(super::context::GL_PROJECTION));
    c.command(Cmd::LoadMatrix(super::context::ortho(0.0, f64::from(w), 0.0, f64::from(h), -10.0, 10.0)));
    c.command(Cmd::MatrixMode(super::context::GL_MODELVIEW));
    super::api::make_current(&ctx, thread, c);
    (ctx, m, if x64 { HIGH } else { LOW })
}

fn call(ctx: &ApiContext, m: &mut Mem, name: &str, args: &[u64], x64: bool) -> u64 {
    let out = super::api::call(ctx, m, name, args, x64).unwrap_or_else(|| panic!("{name} not handled"));
    out.wide.unwrap_or(u64::from(out.value))
}

/// Call with `f64` values packed as 32-bit stack slot pairs or x64 XMM/GPR args.
fn call_doubles(ctx: &ApiContext, m: &mut Mem, name: &str, doubles: &[f64], x64: bool) {
    if x64 {
        let bits: Vec<u64> = doubles.iter().map(|d| d.to_bits()).collect();
        for (i, &b) in bits.iter().take(4).enumerate() {
            m.xmm[i] = b;
        }
        call(ctx, m, name, &bits, true);
    } else {
        let slots: Vec<u64> = doubles.iter().flat_map(|d| [d.to_bits() & 0xFFFF_FFFF, d.to_bits() >> 32]).collect();
        call(ctx, m, name, &slots, false);
    }
}

fn call_floats(ctx: &ApiContext, m: &mut Mem, name: &str, floats: &[f32], x64: bool) {
    let bits: Vec<u64> = floats.iter().map(|f| u64::from(f.to_bits())).collect();
    if x64 {
        for (i, &b) in bits.iter().take(4).enumerate() {
            m.xmm[i] = b;
        }
    }
    call(ctx, m, name, &bits, x64);
}

fn proc_address(ctx: &ApiContext, m: &mut Mem, name: &str, base: u64, x64: bool) -> u64 {
    let mut cstr = name.as_bytes().to_vec();
    cstr.push(0);
    m.write_bytes_at(base, &cstr).unwrap();
    call(ctx, m, "wglGetProcAddress", &[base], x64)
}

fn read_floats(m: &mut Mem, at: u64, n: usize) -> Vec<f32> {
    (0..n).map(|i| f32::from_bits(m.read_u32_at(at + i as u64 * 4).unwrap())).collect()
}

#[test]
fn every_function_of_opengl_1_3_1_4_and_1_5_is_found_by_wgl_get_proc_address() {
    assert_eq!(GL_1_3.split_whitespace().count(), 46);
    assert_eq!(GL_1_4.split_whitespace().count(), 47);
    assert_eq!(GL_1_5.split_whitespace().count(), 19);
    assert_eq!(super::api::signature("glMultiDrawElements"), Some("iiiii"));
    for x64 in [false, true] {
        let (ctx, mut m, base) = setup(x64, 4, 4);
        for (version, list) in [("1.3", GL_1_3), ("1.4", GL_1_4), ("1.5", GL_1_5)] {
            let missing: Vec<&str> = list
                .split_whitespace()
                .filter(|name| proc_address(&ctx, &mut m, &format!("gl{name}"), base, x64) == 0)
                .collect();
            assert_eq!(missing, [""; 0], "OpenGL {version} (x64 {x64})");
        }
        // OpenGL 1.5's functions are all in `modern`.
        let missing_15: Vec<&str> = GL_1_5.split_whitespace().filter(|n| !super::modern::known(&format!("gl{n}"))).collect();
        assert_eq!(missing_15, [""; 0]);
        for bad in [
            "glSecondaryColor3ub__",
            "glSecondaryColor3ub_",
            "glSecondaryColor3ub_x",
            "glMultiTexCoord3i_",
            "glFogCoordf_",
            "glClientActiveTexture_",
            "glVertexAttrib1f_",
            "glSamplerParameterf_",
            "glTexParameterf_",
            "glDrawArraysInstanced_",
            "glGetQueryiv_",
            "glGetInfoLogARB_",
            "glGetObjectParameterivARB_",
        ] {
            assert!(!super::modern::known(bad), "{bad} should not be known");
            assert_eq!(proc_address(&ctx, &mut m, bad, base, x64), 0, "{bad} (x64 {x64})");
        }
    }
}

#[test]
fn transpose_matrices_load_and_multiply_row_major_floats_and_doubles() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 4, 4);
        // Row-major translation by (3, -5, 7): offsets sit in the fourth column (indices 3, 7, 11).
        let translate_row: [f32; 16] = [1.0, 0.0, 0.0, 3.0, 0.0, 1.0, 0.0, -5.0, 0.0, 0.0, 1.0, 7.0, 0.0, 0.0, 0.0, 1.0];
        let bytes: Vec<u8> = translate_row.iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &bytes).unwrap();
        call(&ctx, &mut m, "glLoadTransposeMatrixf", &[b], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_MODELVIEW_MATRIX, b + 0x100], x64);
        assert_eq!(
            read_floats(&mut m, b + 0x100, 16),
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 3.0, -5.0, 7.0, 1.0],
            "LoadTransposeMatrixf (x64 {x64})"
        );

        // Row-major scale(2, 4, 1) with an extra translation (1, 2, 0) in doubles, multiplied on the right.
        let mult_row: [f64; 16] = [2.0, 0.0, 0.0, 1.0, 0.0, 4.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let dbytes: Vec<u8> = mult_row.iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b + 0x200, &dbytes).unwrap();
        call(&ctx, &mut m, "glMultTransposeMatrixd", &[b + 0x200], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_MODELVIEW_MATRIX, b + 0x100], x64);
        assert_eq!(
            read_floats(&mut m, b + 0x100, 16),
            [2.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 4.0, -3.0, 7.0, 1.0],
            "MultTransposeMatrixd (x64 {x64})"
        );

        // LoadTransposeMatrixd and MultTransposeMatrixf (and ARB suffix).
        call(&ctx, &mut m, "glLoadTransposeMatrixd", &[b + 0x200], x64);
        call(&ctx, &mut m, "glMultTransposeMatrixfARB", &[b], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_MODELVIEW_MATRIX, b + 0x100], x64);
        // scale(2,4,1)*trans(1,2,0) * trans(3,-5,7): column 3 = (2*3+1, 4*-5+2, 7, 1) = (7, -18, 7, 1).
        assert_eq!(read_floats(&mut m, b + 0x100, 16)[12..], [7.0, -18.0, 7.0, 1.0], "x64 {x64}");
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0);
    }
}

#[test]
fn multitexcoord_integer_and_short_vectors_set_each_units_coordinates() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 4, 4);
        let ints: [i32; 4] = [-3, 7, -11, 2];
        let shorts: [i16; 4] = [-5, 9, -32768, 3];
        let ibytes: Vec<u8> = ints.iter().flat_map(|v| v.to_le_bytes()).collect();
        let sbytes: Vec<u8> = shorts.iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &ibytes).unwrap();
        m.write_bytes_at(b + 0x40, &sbytes).unwrap();

        let check = |m: &mut Mem, unit: u64, name: &str, ptr: u64, want: [f32; 4]| {
            call(&ctx, m, name, &[unit, ptr], x64);
            call(&ctx, m, "glActiveTexture", &[unit], x64);
            call(&ctx, m, "glGetFloatv", &[GL_CURRENT_TEXTURE_COORDS, b + 0x100], x64);
            assert_eq!(read_floats(m, b + 0x100, 4), want, "{name} (x64 {x64})");
        };
        check(&mut m, 0x84C0, "glMultiTexCoord1iv", b, [-3.0, 0.0, 0.0, 1.0]);
        check(&mut m, 0x84C1, "glMultiTexCoord2iv", b, [-3.0, 7.0, 0.0, 1.0]);
        check(&mut m, 0x84C2, "glMultiTexCoord3iv", b, [-3.0, 7.0, -11.0, 1.0]);
        check(&mut m, 0x84C3, "glMultiTexCoord4iv", b, [-3.0, 7.0, -11.0, 2.0]);
        check(&mut m, 0x84C0, "glMultiTexCoord1sv", b + 0x40, [-5.0, 0.0, 0.0, 1.0]);
        check(&mut m, 0x84C1, "glMultiTexCoord2sv", b + 0x40, [-5.0, 9.0, 0.0, 1.0]);
        check(&mut m, 0x84C2, "glMultiTexCoord3sv", b + 0x40, [-5.0, 9.0, -32768.0, 1.0]);
        check(&mut m, 0x84C3, "glMultiTexCoord4sv", b + 0x40, [-5.0, 9.0, -32768.0, 3.0]);

        // Scalar short form sign-extends 16-bit values (even when zero-extended in a slot).
        let short = |v: i16| u64::from(v as u16);
        call(&ctx, &mut m, "glMultiTexCoord2s", &[0x84C1, short(-4), short(12)], x64);
        call(&ctx, &mut m, "glActiveTexture", &[0x84C1], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_CURRENT_TEXTURE_COORDS, b + 0x100], x64);
        assert_eq!(read_floats(&mut m, b + 0x100, 4), [-4.0, 12.0, 0.0, 1.0]);
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0);
    }
}

#[test]
fn secondary_color_forms_normalize_integers_and_sum_into_fixed_draws() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 4, 4);
        let read_sec = |m: &mut Mem| -> [f32; 4] {
            call(&ctx, m, "glGetFloatv", &[GL_CURRENT_SECONDARY_COLOR, b + 0x200], x64);
            let v = read_floats(m, b + 0x200, 4);
            [v[0], v[1], v[2], v[3]]
        };
        let approx = |got: [f32; 4], want: [f32; 4], label: &str| {
            for i in 0..4 {
                assert!((got[i] - want[i]).abs() < 1e-5, "{label}[{i}]: got {got:?}, want {want:?} (x64 {x64})");
            }
        };

        // Signed byte: (2c + 1) / 255.0.
        let byte = |v: i8| u64::from(v as u8);
        call(&ctx, &mut m, "glSecondaryColor3b", &[byte(-128), byte(0), byte(127)], x64);
        approx(read_sec(&mut m), [-1.0, 1.0 / 255.0, 1.0, 1.0], "3b");
        m.write_bytes_at(b, &[127u8, (-128i8) as u8, 0]).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3bv", &[b], x64);
        approx(read_sec(&mut m), [1.0, -1.0, 1.0 / 255.0, 1.0], "3bv");

        // Signed short: (2c + 1) / 65535.0.
        let short = |v: i16| u64::from(v as u16);
        call(&ctx, &mut m, "glSecondaryColor3s", &[short(-32768), short(0), short(32767)], x64);
        approx(read_sec(&mut m), [-1.0, 1.0 / 65535.0, 1.0, 1.0], "3s");
        let sbytes: Vec<u8> = [32767i16, -32768, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &sbytes).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3sv", &[b], x64);
        approx(read_sec(&mut m), [1.0, -1.0, 1.0 / 65535.0, 1.0], "3sv");

        // Signed int: (2c + 1) / 4294967295.0.
        let int = |v: i32| u64::from(v as u32);
        call(&ctx, &mut m, "glSecondaryColor3i", &[int(i32::MIN), int(0), int(i32::MAX)], x64);
        approx(read_sec(&mut m), [-1.0, 0.0, 1.0, 1.0], "3i");
        let ibytes: Vec<u8> = [i32::MAX, i32::MIN, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &ibytes).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3iv", &[b], x64);
        approx(read_sec(&mut m), [1.0, -1.0, 0.0, 1.0], "3iv");

        // Unsigned byte, short, int: c / (2^n - 1).
        call(&ctx, &mut m, "glSecondaryColor3ub", &[0, 128, 255], x64);
        approx(read_sec(&mut m), [0.0, 128.0 / 255.0, 1.0, 1.0], "3ub");
        m.write_bytes_at(b, &[255, 64, 0]).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3ubv", &[b], x64);
        approx(read_sec(&mut m), [1.0, 64.0 / 255.0, 0.0, 1.0], "3ubv");

        call(&ctx, &mut m, "glSecondaryColor3us", &[0, 32768, 65535], x64);
        approx(read_sec(&mut m), [0.0, 32768.0 / 65535.0, 1.0, 1.0], "3us");
        let usbytes: Vec<u8> = [65535u16, 0, 32768].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &usbytes).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3usv", &[b], x64);
        approx(read_sec(&mut m), [1.0, 0.0, 32768.0 / 65535.0, 1.0], "3usv");

        call(&ctx, &mut m, "glSecondaryColor3ui", &[0, 0x8000_0000, u64::from(u32::MAX)], x64);
        approx(read_sec(&mut m), [0.0, 0.5, 1.0, 1.0], "3ui");
        let uibytes: Vec<u8> = [u32::MAX, 0, 0x8000_0000].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &uibytes).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3uiv", &[b], x64);
        approx(read_sec(&mut m), [1.0, 0.0, 0.5, 1.0], "3uiv");

        // Float and double forms (scalar and vector).
        call_floats(&ctx, &mut m, "glSecondaryColor3f", &[0.25, 0.5, 0.75], x64);
        approx(read_sec(&mut m), [0.25, 0.5, 0.75, 1.0], "3f");
        let fbytes: Vec<u8> = [0.75f32, 0.25, 0.5].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &fbytes).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3fv", &[b], x64);
        approx(read_sec(&mut m), [0.75, 0.25, 0.5, 1.0], "3fv");

        call_doubles(&ctx, &mut m, "glSecondaryColor3d", &[0.125, 0.5, 0.875], x64);
        approx(read_sec(&mut m), [0.125, 0.5, 0.875, 1.0], "3d");
        let dbytes: Vec<u8> = [0.5f64, 0.0, 0.25].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &dbytes).unwrap();
        call(&ctx, &mut m, "glSecondaryColor3dv", &[b], x64);
        approx(read_sec(&mut m), [0.5, 0.0, 0.25, 1.0], "3dv");

        // Fixed-function Color Sum: primary (0.25, 0, 0.5, 0.5) + secondary (0.5, 0, 0.25) -> (0.75, 0, 0.75, 0.5).
        call(&ctx, &mut m, "glEnable", &[GL_COLOR_SUM], x64);
        call_floats(&ctx, &mut m, "glColor4f", &[0.25, 0.0, 0.5, 0.5], x64);
        call(&ctx, &mut m, "glBegin", &[u64::from(GL_QUADS)], x64);
        for (vx, vy) in [(0.0f32, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
            call_floats(&ctx, &mut m, "glVertex2f", &[vx, vy], x64);
        }
        call(&ctx, &mut m, "glEnd", &[], x64);
        call(&ctx, &mut m, "glReadPixels", &[0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x300], x64);
        let px = m.read_bytes_at(b + 0x300, 4).unwrap();
        assert_eq!(px, [191, 0, 191, 128], "Color Sum adds RGB and keeps primary alpha (x64 {x64})");
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0);
    }
}

#[test]
fn window_pos_short_forms_move_the_raster_position() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 8, 8);
        let short = |v: i16| u64::from(v as u16);

        call(&ctx, &mut m, "glWindowPos2s", &[short(3), short(5)], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_CURRENT_RASTER_POSITION, b + 0x100], x64);
        assert_eq!(read_floats(&mut m, b + 0x100, 4), [3.0, 5.0, 0.0, 1.0], "2s (x64 {x64})");

        let s2: Vec<u8> = [-2i16, 6].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b, &s2).unwrap();
        call(&ctx, &mut m, "glWindowPos2sv", &[b], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_CURRENT_RASTER_POSITION, b + 0x100], x64);
        assert_eq!(read_floats(&mut m, b + 0x100, 4), [-2.0, 6.0, 0.0, 1.0], "2sv (x64 {x64})");

        call(&ctx, &mut m, "glWindowPos3s", &[short(2), short(4), short(1)], x64);
        call(&ctx, &mut m, "glGetFloatv", &[GL_CURRENT_RASTER_POSITION, b + 0x100], x64);
        assert_eq!(read_floats(&mut m, b + 0x100, 4), [2.0, 4.0, 1.0, 1.0], "3s (x64 {x64})");

        let s3: Vec<u8> = [1i16, 3, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b + 0x20, &s3).unwrap();
        call(&ctx, &mut m, "glWindowPos3sv", &[b + 0x20], x64);
        m.write_bytes_at(b + 0x40, &[0xFF, 0x00, 0x80, 0xFF]).unwrap();
        call(&ctx, &mut m, "glDrawPixels", &[1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x40], x64);
        call(&ctx, &mut m, "glReadPixels", &[1, 3, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x80], x64);
        assert_eq!(m.read_bytes_at(b + 0x80, 4).unwrap(), [0xFF, 0x00, 0x80, 0xFF], "3sv draw (x64 {x64})");
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0);
    }
}

#[test]
fn secondary_color_and_fog_coord_arrays_draw_from_memory_and_buffers() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 4, 4);
        let ptr_len = if x64 { 8 } else { 4 };
        let read_ptr = |m: &mut Mem, at: u64| {
            if x64 {
                m.read_u64_at(at).unwrap()
            } else {
                u64::from(m.read_u32_at(at).unwrap())
            }
        };

        // Initial queries.
        call(&ctx, &mut m, "glGetIntegerv", &[GL_SECONDARY_COLOR_ARRAY_SIZE, b], x64);
        assert_eq!(m.read_u32_at(b).unwrap(), 3);
        call(&ctx, &mut m, "glGetIntegerv", &[GL_SECONDARY_COLOR_ARRAY_TYPE, b], x64);
        assert_eq!(m.read_u32_at(b).unwrap(), GL_FLOAT as u32);
        call(&ctx, &mut m, "glGetIntegerv", &[GL_FOG_COORD_ARRAY_TYPE, b], x64);
        assert_eq!(m.read_u32_at(b).unwrap(), GL_FLOAT as u32);

        // Validation errors.
        call(&ctx, &mut m, "glSecondaryColorPointer", &[4, GL_FLOAT, 0, b], x64);
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0x0501); // GL_INVALID_VALUE
        call(&ctx, &mut m, "glFogCoordPointer", &[GL_BYTE, 0, b], x64);
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0x0500); // GL_INVALID_ENUM

        // Quad covering [0..4, 0..4]: primary red (0.5, 0, 0), secondary green (0, 0.5, 0),
        // fog coord = 2.0 halfway to end = 4.0 with fog color blue (0, 0, 1) -> (0.25, 0.25, 0.5).
        let verts: [f32; 8] = [0.0, 0.0, 4.0, 0.0, 4.0, 4.0, 0.0, 4.0];
        let secs: [u8; 12] = [0, 128, 0, 0, 128, 0, 0, 128, 0, 0, 128, 0];
        let fogs: [f64; 4] = [2.0, 2.0, 2.0, 2.0];
        m.write_bytes_at(b + 0x100, &verts.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        m.write_bytes_at(b + 0x200, &secs).unwrap();
        m.write_bytes_at(b + 0x300, &fogs.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();

        call(&ctx, &mut m, "glVertexPointer", &[2, GL_FLOAT, 0, b + 0x100], x64);
        call(&ctx, &mut m, "glSecondaryColorPointer", &[3, GL_UNSIGNED_BYTE, 3, b + 0x200], x64);
        call(&ctx, &mut m, "glFogCoordPointer", &[GL_DOUBLE, 8, b + 0x300], x64);

        call(&ctx, &mut m, "glEnableClientState", &[GL_VERTEX_ARRAY], x64);
        call(&ctx, &mut m, "glEnableClientState", &[GL_SECONDARY_COLOR_ARRAY], x64);
        call(&ctx, &mut m, "glEnableClientState", &[GL_FOG_COORD_ARRAY], x64);
        assert_eq!(call(&ctx, &mut m, "glIsEnabled", &[GL_SECONDARY_COLOR_ARRAY], x64), 1);
        assert_eq!(call(&ctx, &mut m, "glIsEnabled", &[GL_FOG_COORD_ARRAY], x64), 1);

        call(&ctx, &mut m, "glGetPointerv", &[GL_SECONDARY_COLOR_ARRAY_POINTER, b + 0x400], x64);
        assert_eq!(read_ptr(&mut m, b + 0x400), b + 0x200);
        call(&ctx, &mut m, "glGetPointerv", &[GL_FOG_COORD_ARRAY_POINTER, b + 0x410], x64);
        assert_eq!(read_ptr(&mut m, b + 0x410), b + 0x300);
        call(&ctx, &mut m, "glGetIntegerv", &[GL_SECONDARY_COLOR_ARRAY_STRIDE, b + 0x420], x64);
        assert_eq!(m.read_u32_at(b + 0x420).unwrap(), 3);
        call(&ctx, &mut m, "glGetIntegerv", &[GL_FOG_COORD_ARRAY_STRIDE, b + 0x424], x64);
        assert_eq!(m.read_u32_at(b + 0x424).unwrap(), 8);

        // PushClientAttrib / PopClientAttrib preserves them.
        call(&ctx, &mut m, "glPushClientAttrib", &[0x0000_0002], x64); // GL_CLIENT_VERTEX_ARRAY_BIT
        call(&ctx, &mut m, "glDisableClientState", &[GL_SECONDARY_COLOR_ARRAY], x64);
        call(&ctx, &mut m, "glDisableClientState", &[GL_FOG_COORD_ARRAY], x64);
        assert_eq!(call(&ctx, &mut m, "glIsEnabled", &[GL_SECONDARY_COLOR_ARRAY], x64), 0);
        call(&ctx, &mut m, "glPopClientAttrib", &[], x64);
        assert_eq!(call(&ctx, &mut m, "glIsEnabled", &[GL_SECONDARY_COLOR_ARRAY], x64), 1);
        assert_eq!(call(&ctx, &mut m, "glIsEnabled", &[GL_FOG_COORD_ARRAY], x64), 1);

        // Configure Color Sum + linear fog from GL_FOG_COORD.
        call(&ctx, &mut m, "glEnable", &[GL_COLOR_SUM], x64);
        call(&ctx, &mut m, "glEnable", &[GL_FOG], x64);
        call(&ctx, &mut m, "glFogi", &[GL_FOG_MODE, GL_LINEAR], x64);
        call_floats(&ctx, &mut m, "glFogf", &[f32::from_bits(GL_FOG_END as u32), 4.0], x64);
        // Set GL_FOG_END cleanly through glFogi:
        call(&ctx, &mut m, "glFogi", &[GL_FOG_END, 4], x64);
        call(&ctx, &mut m, "glFogi", &[GL_FOG_COORD_SRC, GL_FOG_COORD], x64);
        let blue: Vec<u8> = [0.0f32, 0.0, 1.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes_at(b + 0x480, &blue).unwrap();
        call(&ctx, &mut m, "glFogfv", &[GL_FOG_COLOR, b + 0x480], x64);
        call_floats(&ctx, &mut m, "glColor4f", &[0.5, 0.0, 0.0, 1.0], x64);

        // 1. Client-memory glDrawArrays.
        call(&ctx, &mut m, "glDrawArrays", &[u64::from(GL_QUADS), 0, 4], x64);
        call(&ctx, &mut m, "glReadPixels", &[1, 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x500], x64);
        let px = m.read_bytes_at(b + 0x500, 4).unwrap();
        assert_eq!(px, [64, 64, 128, 255], "client DrawArrays (x64 {x64})");

        // 2. glArrayElement inside glBegin/glEnd.
        call(&ctx, &mut m, "glClear", &[u64::from(GL_COLOR_BUFFER_BIT)], x64);
        call(&ctx, &mut m, "glBegin", &[u64::from(GL_QUADS)], x64);
        for i in 0..4 {
            call(&ctx, &mut m, "glArrayElement", &[i], x64);
        }
        call(&ctx, &mut m, "glEnd", &[], x64);
        call(&ctx, &mut m, "glReadPixels", &[1, 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x500], x64);
        assert_eq!(m.read_bytes_at(b + 0x500, 4).unwrap(), [64, 64, 128, 255], "ArrayElement (x64 {x64})");

        // 3. VBO-backed secondary color and fog coord arrays (modern_draw path).
        call(&ctx, &mut m, "glClear", &[u64::from(GL_COLOR_BUFFER_BIT)], x64);
        call(&ctx, &mut m, "glGenBuffers", &[2, b + 0x520], x64);
        let sec_buf = u64::from(m.read_u32_at(b + 0x520).unwrap());
        let fog_buf = u64::from(m.read_u32_at(b + 0x524).unwrap());
        let sec_floats: [f32; 9] = [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0];
        let fog_floats: [f32; 3] = [0.0, 0.0, 0.0]; // no fog -> pure (0.5, 1.0, 0.0)
        m.write_bytes_at(b + 0x600, &sec_floats.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        m.write_bytes_at(b + 0x640, &fog_floats.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let tri: [f32; 6] = [0.0, 0.0, 8.0, 0.0, 0.0, 8.0];
        m.write_bytes_at(b + 0x100, &tri.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();

        call(&ctx, &mut m, "glBindBuffer", &[GL_ARRAY_BUFFER, sec_buf], x64);
        call(&ctx, &mut m, "glBufferData", &[GL_ARRAY_BUFFER, 36, b + 0x600, GL_STATIC_DRAW], x64);
        call(&ctx, &mut m, "glSecondaryColorPointer", &[3, GL_FLOAT, 0, 0], x64);

        call(&ctx, &mut m, "glBindBuffer", &[GL_ARRAY_BUFFER, fog_buf], x64);
        call(&ctx, &mut m, "glBufferData", &[GL_ARRAY_BUFFER, 12, b + 0x640, GL_STATIC_DRAW], x64);
        call(&ctx, &mut m, "glFogCoordPointer", &[GL_FLOAT, 0, 0], x64);
        call(&ctx, &mut m, "glBindBuffer", &[GL_ARRAY_BUFFER, 0], x64);

        call(&ctx, &mut m, "glGetIntegerv", &[GL_SECONDARY_COLOR_ARRAY_BUFFER_BINDING, b + 0x540], x64);
        assert_eq!(u64::from(m.read_u32_at(b + 0x540).unwrap()), sec_buf);
        call(&ctx, &mut m, "glGetIntegerv", &[GL_FOG_COORD_ARRAY_BUFFER_BINDING, b + 0x544], x64);
        assert_eq!(u64::from(m.read_u32_at(b + 0x544).unwrap()), fog_buf);

        call(&ctx, &mut m, "glDrawArrays", &[u64::from(GL_TRIANGLES), 0, 3], x64);
        call(&ctx, &mut m, "glReadPixels", &[1, 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x500], x64);
        assert_eq!(m.read_bytes_at(b + 0x500, 4).unwrap(), [128, 255, 0, 255], "VBO DrawArrays (x64 {x64})");
        let _ = ptr_len;
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0);
    }
}

#[test]
fn get_buffer_pointer_returns_null_until_mapped_and_clears_on_unmap() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 4, 4);
        let ptr_len = if x64 { 8 } else { 4 };
        let read_ptr = |m: &mut Mem, at: u64| {
            if x64 {
                m.read_u64_at(at).unwrap()
            } else {
                u64::from(m.read_u32_at(at).unwrap())
            }
        };

        // No buffer bound -> GL_INVALID_OPERATION, params untouched.
        m.write_bytes_at(b + 0x80, &[0xAB; 16]).unwrap();
        call(&ctx, &mut m, "glGetBufferPointerv", &[GL_ARRAY_BUFFER, GL_BUFFER_MAP_POINTER, b + 0x80], x64);
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0x0502);
        assert_eq!(m.read_bytes_at(b + 0x80, 16).unwrap(), [0xAB; 16]);

        // Bound, unmapped -> writes NULL of guest pointer width, leaves trailing bytes untouched.
        call(&ctx, &mut m, "glGenBuffers", &[1, b], x64);
        let buf = u64::from(m.read_u32_at(b).unwrap());
        call(&ctx, &mut m, "glBindBuffer", &[GL_ARRAY_BUFFER, buf], x64);
        call(&ctx, &mut m, "glBufferData", &[GL_ARRAY_BUFFER, 16, 0, GL_STATIC_DRAW], x64);
        call(&ctx, &mut m, "glGetBufferPointerv", &[GL_ARRAY_BUFFER, GL_BUFFER_MAP_POINTER, b + 0x80], x64);
        assert_eq!(read_ptr(&mut m, b + 0x80), 0, "unmapped (x64 {x64})");
        assert_eq!(m.read_bytes_at(b + 0x80 + ptr_len, 4).unwrap(), [0xAB; 4], "only guest pointer width written");

        // Mapped -> writes the mapped address; ARB alias works too.
        let mapped = call(&ctx, &mut m, "glMapBuffer", &[GL_ARRAY_BUFFER, GL_READ_WRITE], x64);
        assert_ne!(mapped, 0);
        call(&ctx, &mut m, "glGetBufferPointervARB", &[GL_ARRAY_BUFFER, GL_BUFFER_MAP_POINTER, b + 0x80], x64);
        assert_eq!(read_ptr(&mut m, b + 0x80), mapped, "mapped (x64 {x64})");

        // Unmapped -> back to NULL.
        assert_eq!(call(&ctx, &mut m, "glUnmapBuffer", &[GL_ARRAY_BUFFER], x64), 1);
        call(&ctx, &mut m, "glGetBufferPointerv", &[GL_ARRAY_BUFFER, GL_BUFFER_MAP_POINTER, b + 0x80], x64);
        assert_eq!(read_ptr(&mut m, b + 0x80), 0, "after unmap (x64 {x64})");

        // Bad pname or target -> GL_INVALID_ENUM.
        call(&ctx, &mut m, "glGetBufferPointerv", &[GL_ARRAY_BUFFER, 0x8764, b + 0x80], x64);
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0x0500);
        call(&ctx, &mut m, "glGetBufferPointerv", &[0x1234, GL_BUFFER_MAP_POINTER, b + 0x80], x64);
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0x0500);
    }
}

#[test]
fn draw_elements_multi_draw_elements_and_glsl_secondary_color_work() {
    for x64 in [false, true] {
        let (ctx, mut m, b) = setup(x64, 4, 4);
        let verts: [f32; 8] = [0.0, 0.0, 4.0, 0.0, 4.0, 4.0, 0.0, 4.0];
        let secs: [f32; 12] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.0];
        m.write_bytes_at(b + 0x100, &verts.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        m.write_bytes_at(b + 0x200, &secs.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let idx0: [u16; 3] = [0, 1, 2];
        let idx1: [u16; 3] = [0, 2, 3];
        m.write_bytes_at(b + 0x300, &idx0.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        m.write_bytes_at(b + 0x310, &idx1.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        m.write_bytes_at(b + 0x320, &[3u32.to_le_bytes(), 3u32.to_le_bytes()].concat()).unwrap();
        if x64 {
            m.write_bytes_at(b + 0x340, &[(b + 0x300).to_le_bytes(), (b + 0x310).to_le_bytes()].concat()).unwrap();
        } else {
            m.write_bytes_at(b + 0x340, &[((b + 0x300) as u32).to_le_bytes(), ((b + 0x310) as u32).to_le_bytes()].concat()).unwrap();
        }

        call(&ctx, &mut m, "glVertexPointer", &[2, GL_FLOAT, 0, b + 0x100], x64);
        call(&ctx, &mut m, "glSecondaryColorPointer", &[3, GL_FLOAT, 0, b + 0x200], x64);
        call(&ctx, &mut m, "glEnableClientState", &[GL_VERTEX_ARRAY], x64);
        call(&ctx, &mut m, "glEnableClientState", &[GL_SECONDARY_COLOR_ARRAY], x64);
        call(&ctx, &mut m, "glEnable", &[GL_COLOR_SUM], x64);
        call(&ctx, &mut m, "glShadeModel", &[0x1D00], x64); // GL_FLAT: provoking vertex 2 and 3 both have green = 0.5
        call_floats(&ctx, &mut m, "glColor4f", &[0.25, 0.0, 0.0, 1.0], x64);

        // glMultiDrawElements takes 5 arguments: (mode, count, type, indices, drawcount).
        let out = super::api::call(&ctx, &mut m, "glMultiDrawElements", &[u64::from(GL_TRIANGLES), b + 0x320, 0x1403, b + 0x340, 2], x64).unwrap();
        assert_eq!(out.arg_count, 5, "5 arguments popped/read (x64 {x64})");
        call(&ctx, &mut m, "glReadPixels", &[1, 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x400], x64);
        assert_eq!(m.read_bytes_at(b + 0x400, 4).unwrap(), [64, 128, 0, 255], "MultiDrawElements flat secondary (x64 {x64})");

        // GLSL gl_SecondaryColor reads from the secondary color array.
        let vs = b"void main() { gl_Position = gl_ModelViewProjectionMatrix * gl_Vertex; gl_FrontColor = gl_SecondaryColor; }\0";
        let fs = b"void main() { gl_FragColor = gl_Color; }\0";
        m.write_bytes_at(b + 0x500, vs).unwrap();
        m.write_bytes_at(b + 0x600, fs).unwrap();
        let write_ptr_slot = |m: &mut Mem, at: u64, p: u64| {
            if x64 {
                m.write_u64_at(at, p).unwrap();
            } else {
                m.write_u32_at(at, p as u32).unwrap();
            }
        };
        write_ptr_slot(&mut m, b + 0x680, b + 0x500);
        write_ptr_slot(&mut m, b + 0x690, b + 0x600);
        let vsh = call(&ctx, &mut m, "glCreateShader", &[0x8B31], x64);
        call(&ctx, &mut m, "glShaderSource", &[vsh, 1, b + 0x680, 0], x64);
        call(&ctx, &mut m, "glCompileShader", &[vsh], x64);
        let fsh = call(&ctx, &mut m, "glCreateShader", &[0x8B30], x64);
        call(&ctx, &mut m, "glShaderSource", &[fsh, 1, b + 0x690, 0], x64);
        call(&ctx, &mut m, "glCompileShader", &[fsh], x64);
        let prog = call(&ctx, &mut m, "glCreateProgram", &[], x64);
        call(&ctx, &mut m, "glAttachShader", &[prog, vsh], x64);
        call(&ctx, &mut m, "glAttachShader", &[prog, fsh], x64);
        call(&ctx, &mut m, "glLinkProgram", &[prog], x64);
        call(&ctx, &mut m, "glUseProgram", &[prog], x64);

        call(&ctx, &mut m, "glClear", &[u64::from(GL_COLOR_BUFFER_BIT)], x64);
        call(&ctx, &mut m, "glDrawElements", &[u64::from(GL_TRIANGLES), 3, 0x1403, b + 0x310], x64);
        call(&ctx, &mut m, "glReadPixels", &[1, 3, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, b + 0x400], x64);
        assert_eq!(m.read_bytes_at(b + 0x400, 4).unwrap(), [0, 128, 0, 255], "GLSL gl_SecondaryColor (x64 {x64})");
        assert_eq!(call(&ctx, &mut m, "glGetError", &[], x64), 0);
    }
}

