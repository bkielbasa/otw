//! The OpenGL 1.1 state getters (#229): glGetLight, glGetTexEnv,
//! glGetTexGen, glGetTexParameter, glGetMap and glGetPolygonStipple read
//! the context's state back, colours as integers over the whole range,
//! and a name there is not is GL_INVALID_ENUM with nothing written.

use super::context::*;
use super::fixed::{EvalMap, GL_COEFF, GL_DOMAIN, GL_ORDER};
use crate::win32::GuestMemory;

type Mem = crate::win32::nt6::testing::Sparse;

const INPUT: u32 = 0x0060_0000;
const OUT: u32 = 0x0060_1000;
const UNTOUCHED: u32 = 0xABAB_ABAB;

/// A thread with a current context, and calls into the API (64-bit
/// convention, or 32-bit for the ones that take doubles).
struct Gl {
    ctx: crate::win32::ApiContext,
    memory: Mem,
}

impl Gl {
    fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        Gl { ctx, memory }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, true).map_or(0, |o| u64::from(o.value))
    }

    /// A call by the 32-bit convention (a double two slots).
    fn call32(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map_or(0, |o| u64::from(o.value))
    }

    fn error(&mut self) -> u32 {
        self.call("glGetError", &[]) as u32
    }

    fn write_floats(&mut self, v: &[f32]) {
        let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.memory.write_bytes(INPUT, &bytes).unwrap();
    }

    fn write_ints(&mut self, v: &[i32]) {
        let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.memory.write_bytes(INPUT, &bytes).unwrap();
    }

    /// `name(a, b, OUT)` into a buffer of 0xAB bytes.
    fn get(&mut self, name: &str, a: u32, b: u32) {
        self.memory.write_bytes(OUT, &[0xAB; 256]).unwrap();
        self.call(name, &[u64::from(a), u64::from(b), u64::from(OUT)]);
    }

    fn floats(&mut self, n: u32) -> Vec<f32> {
        (0..n).map(|i| f32::from_bits(self.memory.read_u32(OUT + i * 4).unwrap())).collect()
    }

    fn ints(&mut self, n: u32) -> Vec<i32> {
        (0..n).map(|i| self.memory.read_u32(OUT + i * 4).unwrap() as i32).collect()
    }

    fn doubles(&mut self, n: u32) -> Vec<f64> {
        (0..n).map(|i| f64::from_bits(self.memory.read_u64(OUT + i * 8).unwrap())).collect()
    }

    /// A bad name: GL_INVALID_ENUM, nothing written.
    fn assert_invalid(&mut self, name: &str, a: u32, b: u32) {
        self.get(name, a, b);
        assert_eq!(self.error(), GL_INVALID_ENUM, "{name} {a:#x} {b:#x}");
        assert_eq!(self.memory.read_u32(OUT), Some(UNTOUCHED), "{name} {a:#x} {b:#x}");
    }
}

const HALF: i32 = 1_073_741_824; // 0.5 as a colour integer

// ── glGetLight ───────────────────────────────────────────────────────

#[test]
fn lights_read_back_their_defaults() {
    let mut gl = Gl::new();
    gl.get("glGetLightfv", GL_LIGHT0, GL_DIFFUSE);
    assert_eq!(gl.floats(4), [1.0; 4]);
    gl.get("glGetLightfv", GL_LIGHT0 + 1, GL_DIFFUSE);
    assert_eq!(gl.floats(4), [0.0, 0.0, 0.0, 1.0]);
    gl.get("glGetLightfv", GL_LIGHT0 + 7, GL_AMBIENT);
    assert_eq!(gl.floats(4), [0.0, 0.0, 0.0, 1.0]);
    gl.get("glGetLightfv", GL_LIGHT0 + 3, GL_POSITION);
    assert_eq!(gl.floats(4), [0.0, 0.0, 1.0, 0.0]);
    gl.get("glGetLightfv", GL_LIGHT0, GL_SPOT_DIRECTION);
    assert_eq!(gl.floats(3), [0.0, 0.0, -1.0]);
    // Three values only: the fourth left alone.
    assert_eq!(gl.memory.read_u32(OUT + 12), Some(UNTOUCHED));
    gl.get("glGetLightfv", GL_LIGHT0, GL_SPOT_EXPONENT);
    assert_eq!(gl.floats(1), [0.0]);
    gl.get("glGetLightfv", GL_LIGHT0, GL_SPOT_CUTOFF);
    assert_eq!(gl.floats(1), [180.0]);
    gl.get("glGetLightfv", GL_LIGHT0, GL_CONSTANT_ATTENUATION);
    assert_eq!(gl.floats(1), [1.0]);
    gl.get("glGetLightfv", GL_LIGHT0, GL_QUADRATIC_ATTENUATION);
    assert_eq!(gl.floats(1), [0.0]);
    assert_eq!(gl.error(), GL_NO_ERROR);
}

#[test]
fn lights_read_back_what_was_set_in_eye_coordinates() {
    let mut gl = Gl::new();
    gl.write_floats(&[1.0, 0.5, 0.0, 1.0]);
    gl.call("glLightfv", &[u64::from(GL_LIGHT0 + 2), u64::from(GL_SPECULAR), u64::from(INPUT)]);
    gl.call("glLighti", &[u64::from(GL_LIGHT0 + 2), u64::from(GL_SPOT_EXPONENT), 16]);
    gl.call("glLighti", &[u64::from(GL_LIGHT0 + 2), u64::from(GL_SPOT_CUTOFF), 45]);
    gl.call("glLighti", &[u64::from(GL_LIGHT0 + 2), u64::from(GL_LINEAR_ATTENUATION), 2]);
    // Position and direction set under a translation and a turn of
    // 90 degrees about z (x to y): kept as they are in eye space.
    super::api::with_current(&gl.ctx, gl.memory.current_thread(), |c, _| {
        c.command(Cmd::MultMatrix([0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 0.0, 0.0, 1.0]));
    });
    gl.write_floats(&[1.0, 0.0, 0.0, 1.0]);
    gl.call("glLightfv", &[u64::from(GL_LIGHT0 + 2), u64::from(GL_POSITION), u64::from(INPUT)]);
    gl.write_floats(&[1.0, 0.0, 0.0]);
    gl.call("glLightfv", &[u64::from(GL_LIGHT0 + 2), u64::from(GL_SPOT_DIRECTION), u64::from(INPUT)]);
    gl.get("glGetLightfv", GL_LIGHT0 + 2, GL_POSITION);
    assert_eq!(gl.floats(4), [5.0, 1.0, 0.0, 1.0]);
    gl.get("glGetLightfv", GL_LIGHT0 + 2, GL_SPOT_DIRECTION);
    // A direction: turned, not moved.
    assert_eq!(gl.floats(3), [0.0, 1.0, 0.0]);
    gl.get("glGetLightfv", GL_LIGHT0 + 2, GL_SPECULAR);
    assert_eq!(gl.floats(4), [1.0, 0.5, 0.0, 1.0]);
    // As integers: colours over the whole range, the rest rounded.
    gl.get("glGetLightiv", GL_LIGHT0 + 2, GL_SPECULAR);
    assert_eq!(gl.ints(4), [i32::MAX, HALF, 0, i32::MAX]);
    gl.get("glGetLightiv", GL_LIGHT0 + 2, GL_POSITION);
    assert_eq!(gl.ints(4), [5, 1, 0, 1]);
    gl.get("glGetLightiv", GL_LIGHT0 + 2, GL_SPOT_EXPONENT);
    assert_eq!(gl.ints(1), [16]);
    gl.get("glGetLightiv", GL_LIGHT0 + 2, GL_SPOT_CUTOFF);
    assert_eq!(gl.ints(1), [45]);
    gl.get("glGetLightiv", GL_LIGHT0 + 2, GL_LINEAR_ATTENUATION);
    assert_eq!(gl.ints(1), [2]);
    assert_eq!(gl.error(), GL_NO_ERROR);
}

#[test]
fn a_light_or_name_there_is_not_is_an_enum_error() {
    let mut gl = Gl::new();
    gl.assert_invalid("glGetLightfv", GL_LIGHT0 + 8, GL_DIFFUSE);
    gl.assert_invalid("glGetLightiv", GL_LIGHT0, GL_EMISSION);
    gl.assert_invalid("glGetLightfv", GL_LIGHT0, GL_SHININESS);
}

#[test]
fn spot_and_attenuation_values_out_of_range_are_value_errors() {
    let mut c = Context::new(4, 4);
    for (pname, value) in [(GL_SPOT_EXPONENT, 129.0), (GL_SPOT_CUTOFF, 91.0), (GL_SPOT_CUTOFF, -1.0), (GL_CONSTANT_ATTENUATION, -1.0)] {
        c.command(Cmd::Light(GL_LIGHT0, pname, [value, 0.0, 0.0, 0.0]));
        assert_eq!(c.take_error(), GL_INVALID_VALUE, "{pname:x} {value}");
    }
    assert_eq!(c.light_values(GL_LIGHT0, GL_SPOT_CUTOFF), Some(vec![180.0]));
    c.command(Cmd::Light(GL_LIGHT0, GL_SPOT_CUTOFF, [180.0, 0.0, 0.0, 0.0]));
    c.command(Cmd::Light(GL_LIGHT0, 0x1600, [1.0; 4])); // GL_EMISSION
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
}

#[test]
fn a_spotlight_lights_inside_its_cone_only() {
    // A light at the eye pointing down -z with a cone of 10 degrees: a
    // vertex straight ahead is lit, one off to the side is not.
    let mut c = Context::new(4, 4);
    c.command(Cmd::Enable(GL_LIGHT0, true));
    c.command(Cmd::LightModel(GL_LIGHT_MODEL_AMBIENT, [0.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Light(GL_LIGHT0, GL_POSITION, [0.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Light(GL_LIGHT0, GL_SPOT_CUTOFF, [10.0, 0.0, 0.0, 0.0]));
    let normal = [0.0, 0.0, 1.0];
    let ahead = c.light([0.0, 0.0, -5.0, 1.0], normal, [1.0; 4]);
    assert!(ahead[0] > 0.5, "{ahead:?}");
    let aside = c.light([5.0, 0.0, -5.0, 1.0], normal, [1.0; 4]);
    assert_eq!(aside[..3], [0.0, 0.0, 0.0]);
    // The exponent narrows the light within the cone.
    c.command(Cmd::Light(GL_LIGHT0, GL_SPOT_CUTOFF, [90.0, 0.0, 0.0, 0.0]));
    let wide = c.light([3.0, 0.0, -5.0, 1.0], normal, [1.0; 4]);
    c.command(Cmd::Light(GL_LIGHT0, GL_SPOT_EXPONENT, [64.0, 0.0, 0.0, 0.0]));
    let narrow = c.light([3.0, 0.0, -5.0, 1.0], normal, [1.0; 4]);
    assert!(narrow[0] < wide[0] * 0.1, "{narrow:?} {wide:?}");
}

#[test]
fn the_back_material_uniforms_are_the_back_materials() {
    let mut c = Context::new(4, 4);
    c.command(Cmd::Material(GL_BACK, GL_DIFFUSE, [0.0, 0.0, 1.0, 1.0]));
    // Five registers: emission, ambient, diffuse, specular, shininess.
    let ty = super::glsl::Type::Array(Box::new(super::glsl::Type::Vec(super::glsl::Base::Float, 4)), 5);
    assert_eq!(c.builtin_uniform("gl_BackMaterial", &ty)[2], [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(c.builtin_uniform("gl_FrontMaterial", &ty)[2], [0.8, 0.8, 0.8, 1.0]);
}

// ── glGetTexEnv ──────────────────────────────────────────────────────

const GL_TEXTURE_ENV: u32 = 0x2300;
const GL_TEXTURE_FILTER_CONTROL: u32 = 0x8500;
const GL_TEXTURE_LOD_BIAS: u32 = 0x8501;
const GL_COMBINE_RGB: u32 = 0x8571;
const GL_RGB_SCALE: u32 = 0x8573;

#[test]
fn the_texture_environment_reads_back() {
    let mut gl = Gl::new();
    gl.get("glGetTexEnviv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE);
    assert_eq!(gl.ints(1), [GL_MODULATE as i32]);
    gl.get("glGetTexEnvfv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_COLOR);
    assert_eq!(gl.floats(4), [0.0; 4]);
    gl.call("glTexEnvi", &[u64::from(GL_TEXTURE_ENV), u64::from(GL_TEXTURE_ENV_MODE), u64::from(GL_REPLACE)]);
    gl.write_floats(&[0.5, 1.0, 0.0, 1.0]);
    gl.call("glTexEnvfv", &[u64::from(GL_TEXTURE_ENV), u64::from(GL_TEXTURE_ENV_COLOR), u64::from(INPUT)]);
    gl.call("glTexEnvi", &[u64::from(GL_TEXTURE_ENV), u64::from(GL_COMBINE_RGB), 0x0104]); // GL_ADD
    gl.get("glGetTexEnviv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE);
    assert_eq!(gl.ints(1), [GL_REPLACE as i32]);
    gl.get("glGetTexEnvfv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_COLOR);
    assert_eq!(gl.floats(4), [0.5, 1.0, 0.0, 1.0]);
    gl.get("glGetTexEnviv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_COLOR);
    assert_eq!(gl.ints(4), [HALF, i32::MAX, 0, i32::MAX]);
    gl.get("glGetTexEnviv", GL_TEXTURE_ENV, GL_COMBINE_RGB);
    assert_eq!(gl.ints(1), [0x0104]);
    gl.get("glGetTexEnvfv", GL_TEXTURE_ENV, GL_RGB_SCALE);
    assert_eq!(gl.floats(1), [1.0]);
    gl.get("glGetTexEnvfv", GL_TEXTURE_FILTER_CONTROL, GL_TEXTURE_LOD_BIAS);
    assert_eq!(gl.floats(1), [0.0]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.assert_invalid("glGetTexEnviv", GL_TEXTURE_ENV, GL_TEXTURE_LOD_BIAS);
    gl.assert_invalid("glGetTexEnvfv", GL_TEXTURE_2D, GL_TEXTURE_ENV_MODE);
    gl.assert_invalid("glGetTexEnviv", GL_TEXTURE_ENV, 0x1234);
}

#[test]
fn the_texture_environment_is_the_active_units() {
    let mut gl = Gl::new();
    gl.call("glActiveTexture", &[0x84C1]); // GL_TEXTURE1
    gl.call("glTexEnvi", &[u64::from(GL_TEXTURE_ENV), u64::from(GL_TEXTURE_ENV_MODE), u64::from(GL_REPLACE)]);
    gl.get("glGetTexEnviv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE);
    assert_eq!(gl.ints(1), [GL_REPLACE as i32]);
    gl.call("glActiveTexture", &[0x84C0]);
    gl.get("glGetTexEnviv", GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE);
    assert_eq!(gl.ints(1), [GL_MODULATE as i32]);
}

// ── glGetTexGen ──────────────────────────────────────────────────────

const GL_S: u32 = 0x2000;
const GL_T: u32 = 0x2001;
const GL_Q: u32 = 0x2003;
const GL_TEXTURE_GEN_MODE: u32 = 0x2500;
const GL_OBJECT_PLANE: u32 = 0x2501;
const GL_EYE_PLANE: u32 = 0x2502;

#[test]
fn texture_coordinate_generation_reads_back() {
    let mut gl = Gl::new();
    gl.get("glGetTexGeniv", GL_S, GL_TEXTURE_GEN_MODE);
    assert_eq!(gl.ints(1), [0x2400]); // GL_EYE_LINEAR
    gl.get("glGetTexGenfv", GL_T, GL_OBJECT_PLANE);
    assert_eq!(gl.floats(4), [0.0, 1.0, 0.0, 0.0]);
    gl.get("glGetTexGendv", GL_Q, GL_EYE_PLANE);
    assert_eq!(gl.doubles(4), [0.0; 4]);
    gl.call("glTexGeni", &[u64::from(GL_S), u64::from(GL_TEXTURE_GEN_MODE), 0x2401]); // GL_OBJECT_LINEAR
    gl.write_floats(&[0.25, 0.0, 2.0, 1.0]);
    gl.call("glTexGenfv", &[u64::from(GL_S), u64::from(GL_OBJECT_PLANE), u64::from(INPUT)]);
    gl.get("glGetTexGeniv", GL_S, GL_TEXTURE_GEN_MODE);
    assert_eq!(gl.ints(1), [0x2401]);
    gl.get("glGetTexGendv", GL_S, GL_OBJECT_PLANE);
    assert_eq!(gl.doubles(4), [0.25, 0.0, 2.0, 1.0]);
    // As integers: rounded (a plane is not a colour).
    gl.get("glGetTexGeniv", GL_S, GL_OBJECT_PLANE);
    assert_eq!(gl.ints(4), [0, 0, 2, 1]);
    // The eye plane in eye coordinates: set under a scale by 2, it is
    // the plane times the inverse.
    super::api::with_current(&gl.ctx, gl.memory.current_thread(), |c, _| {
        c.command(Cmd::MultMatrix([2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0]));
    });
    gl.write_floats(&[1.0, 0.0, 0.0, 0.0]);
    gl.call("glTexGenfv", &[u64::from(GL_T), u64::from(GL_EYE_PLANE), u64::from(INPUT)]);
    gl.get("glGetTexGenfv", GL_T, GL_EYE_PLANE);
    assert_eq!(gl.floats(4), [0.5, 0.0, 0.0, 0.0]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.assert_invalid("glGetTexGenfv", 0x2004, GL_TEXTURE_GEN_MODE);
    gl.assert_invalid("glGetTexGeniv", GL_S, 0x2503);
}

// ── glGetTexParameter ────────────────────────────────────────────────

const GL_TEXTURE_PRIORITY: u32 = 0x8066;
const GL_TEXTURE_RESIDENT: u32 = 0x8067;
const GL_TEXTURE_BASE_LEVEL: u32 = 0x813C;
const GL_TEXTURE_MAX_LEVEL: u32 = 0x813D;
const GL_TEXTURE_MIN_LOD: u32 = 0x813A;

#[test]
fn texture_parameters_read_back() {
    let mut gl = Gl::new();
    // The default texture's.
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER);
    assert_eq!(gl.ints(1), [0x2702]); // GL_NEAREST_MIPMAP_LINEAR
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_WRAP_S);
    assert_eq!(gl.ints(1), [0x2901]); // GL_REPEAT
    gl.get("glGetTexParameterfv", GL_TEXTURE_2D, GL_TEXTURE_PRIORITY);
    assert_eq!(gl.floats(1), [1.0]);
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_RESIDENT);
    assert_eq!(gl.ints(1), [1]);
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL);
    assert_eq!(gl.ints(1), [1000]);
    // Set on a bound texture.
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D), 5]);
    gl.call("glTexParameteri", &[u64::from(GL_TEXTURE_2D), u64::from(GL_TEXTURE_MAG_FILTER), u64::from(GL_NEAREST)]);
    gl.call("glTexParameteri", &[u64::from(GL_TEXTURE_2D), u64::from(GL_TEXTURE_BASE_LEVEL), 2]);
    gl.call("glTexParameteri", &[u64::from(GL_TEXTURE_2D), u64::from(GL_TEXTURE_MIN_LOD), 3]);
    gl.write_floats(&[0.5]);
    gl.call("glTexParameterfv", &[u64::from(GL_TEXTURE_2D), u64::from(GL_TEXTURE_PRIORITY), u64::from(INPUT)]);
    // An integer border colour maps over the whole range both ways.
    gl.write_ints(&[i32::MAX, HALF, 0, i32::MAX]);
    gl.call("glTexParameteriv", &[u64::from(GL_TEXTURE_2D), u64::from(GL_TEXTURE_BORDER_COLOR), u64::from(INPUT)]);
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER);
    assert_eq!(gl.ints(1), [GL_NEAREST as i32]);
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_BASE_LEVEL);
    assert_eq!(gl.ints(1), [2]);
    gl.get("glGetTexParameterfv", GL_TEXTURE_2D, GL_TEXTURE_MIN_LOD);
    assert_eq!(gl.floats(1), [3.0]);
    gl.get("glGetTexParameterfv", GL_TEXTURE_2D, GL_TEXTURE_PRIORITY);
    assert_eq!(gl.floats(1), [0.5]);
    gl.get("glGetTexParameterfv", GL_TEXTURE_2D, GL_TEXTURE_BORDER_COLOR);
    assert_eq!(gl.floats(4), [1.0, 0.5, 0.0, 1.0]);
    gl.get("glGetTexParameteriv", GL_TEXTURE_2D, GL_TEXTURE_BORDER_COLOR);
    assert_eq!(gl.ints(4), [i32::MAX, HALF, 0, i32::MAX]);
    // Another target's texture keeps its own.
    gl.call("glBindTexture", &[0x0DE0, 6]); // GL_TEXTURE_1D
    gl.get("glGetTexParameteriv", 0x0DE0, GL_TEXTURE_MAG_FILTER);
    assert_eq!(gl.ints(1), [GL_LINEAR as i32]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    // A face of a cube map is no target to ask; nor a name there is not.
    gl.assert_invalid("glGetTexParameteriv", 0x8515, GL_TEXTURE_MAG_FILTER);
    gl.assert_invalid("glGetTexParameterfv", GL_TEXTURE_2D, 0x1234);
}

#[test]
fn integer_texture_parameters_are_not_mapped() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D), 3]);
    gl.write_ints(&[7, -2, 300, 1]);
    gl.call("glTexParameterIiv", &[u64::from(GL_TEXTURE_2D), u64::from(GL_TEXTURE_BORDER_COLOR), u64::from(INPUT)]);
    gl.get("glGetTexParameterIiv", GL_TEXTURE_2D, GL_TEXTURE_BORDER_COLOR);
    assert_eq!(gl.ints(4), [7, -2, 300, 1]);
    gl.get("glGetTexParameterIuiv", GL_TEXTURE_2D, GL_TEXTURE_WRAP_T);
    assert_eq!(gl.ints(1), [0x2901]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.assert_invalid("glGetTexParameterIiv", GL_TEXTURE_2D, 0x1234);
}

// ── glGetMap ─────────────────────────────────────────────────────────

const GL_MAP1_COLOR_4: u32 = 0x0D90;
const GL_MAP1_NORMAL: u32 = 0x0D92;
const GL_MAP1_VERTEX_3: u32 = 0x0D97;
const GL_MAP2_VERTEX_3: u32 = 0x0DB7;
const GL_MAP2_TEXTURE_COORD_4: u32 = 0x0DB6;

fn double_slots(v: f64) -> [u64; 2] {
    let bits = v.to_bits();
    [bits & 0xFFFF_FFFF, bits >> 32]
}

fn float_slot(v: f32) -> u64 {
    u64::from(v.to_bits())
}

#[test]
fn maps_read_back_their_initial_state() {
    let mut gl = Gl::new();
    gl.get("glGetMapiv", GL_MAP1_COLOR_4, GL_ORDER);
    assert_eq!(gl.ints(1), [1]);
    gl.get("glGetMapfv", GL_MAP1_COLOR_4, GL_COEFF);
    assert_eq!(gl.floats(4), [1.0; 4]);
    gl.get("glGetMapfv", GL_MAP1_NORMAL, GL_COEFF);
    assert_eq!(gl.floats(3), [0.0, 0.0, 1.0]);
    gl.get("glGetMapdv", GL_MAP2_TEXTURE_COORD_4, GL_COEFF);
    assert_eq!(gl.doubles(4), [0.0, 0.0, 0.0, 1.0]);
    gl.get("glGetMapdv", GL_MAP2_VERTEX_3, GL_DOMAIN);
    assert_eq!(gl.doubles(4), [0.0, 1.0, 0.0, 1.0]);
    gl.get("glGetMapiv", GL_MAP2_VERTEX_3, GL_ORDER);
    assert_eq!(gl.ints(2), [1, 1]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.assert_invalid("glGetMapiv", 0x0D99, GL_ORDER);
    gl.assert_invalid("glGetMapfv", GL_MAP1_VERTEX_3, 0x0A03);
}

#[test]
fn a_1d_map_reads_back_its_points_packed() {
    let mut gl = Gl::new();
    // Three points of three values, four floats apart.
    let points: Vec<f32> = (0..12).map(|i| i as f32).collect();
    gl.write_floats(&points);
    gl.call32("glMap1f", &[u64::from(GL_MAP1_VERTEX_3), float_slot(-1.0), float_slot(3.0), 4, 3, u64::from(INPUT)]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.get("glGetMapiv", GL_MAP1_VERTEX_3, GL_ORDER);
    assert_eq!(gl.ints(1), [3]);
    gl.get("glGetMapfv", GL_MAP1_VERTEX_3, GL_DOMAIN);
    assert_eq!(gl.floats(2), [-1.0, 3.0]);
    gl.get("glGetMapfv", GL_MAP1_VERTEX_3, GL_COEFF);
    assert_eq!(gl.floats(9), [0.0, 1.0, 2.0, 4.0, 5.0, 6.0, 8.0, 9.0, 10.0]);
    gl.get("glGetMapiv", GL_MAP1_VERTEX_3, GL_COEFF);
    assert_eq!(gl.ints(3), [0, 1, 2]);
}

#[test]
fn a_2d_map_of_doubles_reads_back_u_by_u() {
    let mut gl = Gl::new();
    // u order 2, v order 2, three values a point; v points next to
    // each other (stride 3), u ones six apart.
    let points: Vec<f64> = (0..12).map(|i| f64::from(i) + 0.5).collect();
    let bytes: Vec<u8> = points.iter().flat_map(|d| d.to_le_bytes()).collect();
    gl.memory.write_bytes(INPUT, &bytes).unwrap();
    let mut args = vec![u64::from(GL_MAP2_VERTEX_3)];
    args.extend(double_slots(0.0));
    args.extend(double_slots(2.0));
    args.extend([6, 2]);
    args.extend(double_slots(1.0));
    args.extend(double_slots(5.0));
    args.extend([3, 2, u64::from(INPUT)]);
    gl.call32("glMap2d", &args);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.get("glGetMapiv", GL_MAP2_VERTEX_3, GL_ORDER);
    assert_eq!(gl.ints(2), [2, 2]);
    gl.get("glGetMapdv", GL_MAP2_VERTEX_3, GL_DOMAIN);
    assert_eq!(gl.doubles(4), [0.0, 2.0, 1.0, 5.0]);
    gl.get("glGetMapdv", GL_MAP2_VERTEX_3, GL_COEFF);
    assert_eq!(gl.doubles(12), points);
}

#[test]
fn bad_map_arguments_are_errors_and_keep_the_map() {
    let mut gl = Gl::new();
    gl.write_floats(&[0.0; 8]);
    let map1 = |gl: &mut Gl, target: u32, u1: f32, u2: f32, stride: u64, order: u64| {
        gl.call32("glMap1f", &[u64::from(target), float_slot(u1), float_slot(u2), stride, order, u64::from(INPUT)]);
        gl.error()
    };
    assert_eq!(map1(&mut gl, GL_MAP2_VERTEX_3, 0.0, 1.0, 3, 2), GL_INVALID_ENUM);
    assert_eq!(map1(&mut gl, GL_MAP1_VERTEX_3, 1.0, 1.0, 3, 2), GL_INVALID_VALUE);
    assert_eq!(map1(&mut gl, GL_MAP1_VERTEX_3, 0.0, 1.0, 2, 2), GL_INVALID_VALUE);
    assert_eq!(map1(&mut gl, GL_MAP1_VERTEX_3, 0.0, 1.0, 3, 0), GL_INVALID_VALUE);
    assert_eq!(map1(&mut gl, GL_MAP1_VERTEX_3, 0.0, 1.0, 3, 33), GL_INVALID_VALUE);
    gl.get("glGetMapiv", GL_MAP1_VERTEX_3, GL_ORDER);
    assert_eq!(gl.ints(1), [1]);
}

#[test]
fn a_map_in_a_display_list_is_set_when_the_list_runs() {
    let mut c = Context::new(4, 4);
    let map = EvalMap { domain: vec![0.0, 2.0], order: vec![2], points: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0] };
    c.new_list(1, false);
    c.command(Cmd::Map(GL_MAP1_VERTEX_3, Ok(map.clone())));
    c.end_list();
    assert_eq!(c.map_values(GL_MAP1_VERTEX_3, GL_ORDER), Some(vec![1.0]));
    c.command(Cmd::CallList(1));
    assert_eq!(c.map_values(GL_MAP1_VERTEX_3, GL_COEFF), Some(map.points));
}

// ── glGetPolygonStipple ──────────────────────────────────────────────

#[test]
fn the_polygon_stipple_reads_back_as_it_was_given() {
    let mut gl = Gl::new();
    gl.memory.write_bytes(OUT, &[0; 128]).unwrap();
    gl.call("glGetPolygonStipple", &[u64::from(OUT)]);
    assert_eq!(gl.memory.read_bytes(OUT, 128).unwrap(), vec![0xFF; 128]);
    let pattern: Vec<u8> = (0..128u32).map(|i| (i * 37 + 11) as u8).collect();
    gl.memory.write_bytes(INPUT, &pattern).unwrap();
    gl.call("glPolygonStipple", &[u64::from(INPUT)]);
    gl.call("glGetPolygonStipple", &[u64::from(OUT)]);
    assert_eq!(gl.memory.read_bytes(OUT, 128).unwrap(), pattern);
    assert_eq!(gl.error(), GL_NO_ERROR);
}

// ── glDepthRangef, glClearDepthf (#2010) ─────────────────────────────

#[test]
fn the_float_depth_range_and_clear_depth_are_the_double_ones() {
    // wgpu's OpenGL backend calls the OpenGL 4.1 float forms whatever the
    // version; wglGetProcAddress hands them out.
    assert!(super::modern::known("glDepthRangef") && super::modern::known("glClearDepthf"));
    let mut gl = Gl::new();
    gl.call32("glDepthRangef", &[float_slot(0.25), float_slot(0.75)]);
    gl.call32("glClearDepthf", &[float_slot(0.5)]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    gl.memory.write_bytes(OUT, &[0xAB; 16]).unwrap();
    gl.call("glGetFloatv", &[0x0B70, u64::from(OUT)]); // GL_DEPTH_RANGE
    assert_eq!(gl.floats(2), [0.25, 0.75]);
    gl.call("glGetFloatv", &[0x0B73, u64::from(OUT)]); // GL_DEPTH_CLEAR_VALUE
    assert_eq!(gl.floats(1), [0.5]);
    // Clamped to [0, 1] as glDepthRange is.
    gl.call32("glDepthRangef", &[float_slot(-1.0), float_slot(2.0)]);
    gl.call("glGetFloatv", &[0x0B70, u64::from(OUT)]);
    assert_eq!(gl.floats(2), [0.0, 1.0]);
}
