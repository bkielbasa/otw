//! GLU (`glu32.dll`): the matrix helpers (gluPerspective, gluLookAt,
//! gluOrtho2D, gluProject, gluPickMatrix), gluBuild2DMipmaps (the base level: OTW's
//! OpenGL samples no mipmaps), quadrics (spheres, cylinders, disks) and
//! the error strings.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::api::{read_texels, string, with_current};
use super::context::{self as gl, Cmd, GlVertex};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const GLU_NONE: u32 = 100002;
const GLU_LINE: u32 = 100011;
const GLU_INSIDE: u32 = 100021;

/// A quadric's drawing style.
#[derive(Clone, Copy, Debug)]
pub struct Quadric {
    normals: u32,
    texture: bool,
    style: u32,
    orientation: u32,
}

impl Default for Quadric {
    fn default() -> Self {
        Self { normals: 100000, texture: false, style: 100012, orientation: 100020 }
    }
}

/// gluPerspective's matrix.
pub fn perspective(fovy: f64, aspect: f64, near: f64, far: f64) -> gl::Matrix {
    let f = 1.0 / (fovy.to_radians() / 2.0).tan();
    let mut m = [0.0f32; 16];
    m[0] = (f / aspect) as f32;
    m[5] = f as f32;
    m[10] = ((far + near) / (near - far)) as f32;
    m[11] = -1.0;
    m[14] = (2.0 * far * near / (near - far)) as f32;
    m
}

/// gluPickMatrix's matrix: the region `dx` x `dy` around window (x, y)
/// of `viewport` made the whole clip volume. None when the region is
/// empty (GLU leaves the matrix as it is).
pub fn pick_matrix(x: f64, y: f64, dx: f64, dy: f64, viewport: [f64; 4]) -> Option<gl::Matrix> {
    if dx <= 0.0 || dy <= 0.0 {
        return None;
    }
    let [vx, vy, vw, vh] = viewport;
    let t = gl::translate(((vw - 2.0 * (x - vx)) / dx) as f32, ((vh - 2.0 * (y - vy)) / dy) as f32, 0.0);
    Some(gl::multiply(&t, &gl::scale((vw / dx) as f32, (vh / dy) as f32, 1.0)))
}

/// gluLookAt's matrix.
pub fn look_at(eye: [f64; 3], center: [f64; 3], up: [f64; 3]) -> gl::Matrix {
    let normalize = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { v }
    };
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let f = normalize([center[0] - eye[0], center[1] - eye[1], center[2] - eye[2]]);
    let s = normalize(cross(f, normalize(up)));
    let u = cross(s, f);
    let mut m = gl::IDENTITY;
    for i in 0..3 {
        m[i * 4] = s[i] as f32;
        m[i * 4 + 1] = u[i] as f32;
        m[i * 4 + 2] = -f[i] as f32;
    }
    gl::multiply(&m, &gl::translate(-eye[0] as f32, -eye[1] as f32, -eye[2] as f32))
}

/// A sphere's triangles: `slices` around, `stacks` from pole to pole.
pub fn sphere(q: &Quadric, base: GlVertex, radius: f32, slices: u32, stacks: u32) -> Vec<GlVertex> {
    let (slices, stacks) = (slices.max(3), stacks.max(2));
    let inside = q.orientation == GLU_INSIDE;
    let at = |i: u32, j: u32| {
        let theta = core::f32::consts::PI * 2.0 * i as f32 / slices as f32;
        let phi = core::f32::consts::PI * j as f32 / stacks as f32;
        let n = [theta.sin() * phi.sin(), theta.cos() * phi.sin(), phi.cos()];
        let mut v = base;
        v.position = [n[0] * radius, n[1] * radius, n[2] * radius, 1.0];
        if q.normals != GLU_NONE {
            v.normal = if inside { [-n[0], -n[1], -n[2]] } else { n };
        }
        if q.texture {
            v.texcoord = [1.0 - i as f32 / slices as f32, 1.0 - j as f32 / stacks as f32, 0.0, 1.0];
        }
        v
    };
    let mut out = Vec::new();
    for j in 0..stacks {
        for i in 0..slices {
            let (a, b, c, d) = (at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j));
            if inside {
                out.extend([a, c, b, a, d, c]);
            } else {
                out.extend([a, b, c, a, c, d]);
            }
        }
    }
    out
}

/// A cylinder (or cone) along +z.
pub fn cylinder(q: &Quadric, base_vertex: GlVertex, base: f32, top: f32, height: f32, slices: u32, stacks: u32) -> Vec<GlVertex> {
    let (slices, stacks) = (slices.max(3), stacks.max(1));
    let slope = (base - top) / height.max(1e-6);
    let at = |i: u32, j: u32| {
        let theta = core::f32::consts::PI * 2.0 * i as f32 / slices as f32;
        let t = j as f32 / stacks as f32;
        let r = base + (top - base) * t;
        let (s, c) = (theta.sin(), theta.cos());
        let mut v = base_vertex;
        v.position = [s * r, c * r, height * t, 1.0];
        if q.normals != GLU_NONE {
            let length = (1.0 + slope * slope).sqrt();
            v.normal = [s / length, c / length, slope / length];
        }
        if q.texture {
            v.texcoord = [i as f32 / slices as f32, t, 0.0, 1.0];
        }
        v
    };
    let mut out = Vec::new();
    for j in 0..stacks {
        for i in 0..slices {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            out.extend([a, b, c, a, c, d]);
        }
    }
    out
}

/// A disk (or ring) in the z = 0 plane, facing +z.
pub fn disk(q: &Quadric, base: GlVertex, inner: f32, outer: f32, slices: u32, loops: u32, start: f32, sweep: f32) -> Vec<GlVertex> {
    let (slices, loops) = (slices.max(3), loops.max(1));
    let at = |i: u32, j: u32| {
        let theta = (start + sweep * i as f32 / slices as f32).to_radians();
        let r = inner + (outer - inner) * j as f32 / loops as f32;
        let mut v = base;
        v.position = [theta.sin() * r, theta.cos() * r, 0.0, 1.0];
        if q.normals != GLU_NONE {
            v.normal = [0.0, 0.0, 1.0];
        }
        if q.texture {
            v.texcoord = [0.5 + theta.sin() * r / (2.0 * outer), 0.5 + theta.cos() * r / (2.0 * outer), 0.0, 1.0];
        }
        v
    };
    let mut out = Vec::new();
    for j in 0..loops {
        for i in 0..slices {
            let (a, b, c, d) = (at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j));
            out.extend([a, b, c, a, c, d]);
        }
    }
    out
}

fn error_string(error: u32) -> &'static str {
    match error {
        0 => "no error",
        0x0500 => "invalid enumerant",
        0x0501 => "invalid value",
        0x0502 => "invalid operation",
        0x0503 => "stack overflow",
        0x0504 => "stack underflow",
        0x0505 => "out of memory",
        100900 => "invalid enumerant",
        100901 => "invalid value",
        100902 => "out of memory",
        _ => "unknown error",
    }
}

/// Draw a quadric's triangles (or edges, for GLU_LINE) with the context.
fn draw(ctx: &ApiContext, thread: u32, quadric: u32, make: impl FnOnce(&Quadric, GlVertex) -> Vec<GlVertex>) {
    let q = ctx.shared.borrow().ext.get::<super::api::State>().quadric(quadric).unwrap_or_default();
    with_current(ctx, thread, |c, _| {
        let vertices = make(&q, c.current);
        if q.style == GLU_LINE {
            c.command(Cmd::PolygonMode(gl::GL_FRONT_AND_BACK, gl::GL_LINE));
            c.command(Cmd::Draw(gl::GL_TRIANGLES, vertices));
            c.command(Cmd::PolygonMode(gl::GL_FRONT_AND_BACK, gl::GL_FILL));
        } else {
            c.command(Cmd::Draw(gl::GL_TRIANGLES, vertices));
        }
    });
}

/// The GLU functions; arguments as numbers (pointers, enums and doubles
/// alike).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[f64]) -> u64 {
    let thread = memory.current_thread();
    let u = |i: usize| a.get(i).copied().unwrap_or(0.0) as u64 as u32;
    // A pointer, whole (an address is below 2^53, so the number holds it),
    // and a quadric, a small number of OTW's own: a value above 4 GiB is
    // none of them, though its low half may be one (#2226).
    let whole = |i: usize| a.get(i).copied().unwrap_or(0.0) as u64;
    let h = |i: usize| u32::try_from(whole(i)).unwrap_or(u32::MAX);
    let f = |i: usize| a.get(i).copied().unwrap_or(0.0);
    let mult = |m: gl::Matrix| {
        with_current(ctx, thread, |c, _| c.command(Cmd::MultMatrix(m)));
    };
    match name {
        "gluPerspective" => mult(perspective(f(0), f(1), f(2), f(3))),
        "gluOrtho2D" => mult(gl::ortho(f(0), f(1), f(2), f(3), -1.0, 1.0)),
        "gluPickMatrix" => {
            let vp: Vec<f64> = (0..4).map(|i| memory.read_u32_at(whole(4) + i * 4).unwrap_or(0) as i32 as f64).collect();
            if let Some(m) = pick_matrix(f(0), f(1), f(2), f(3), [vp[0], vp[1], vp[2], vp[3]]) {
                mult(m);
            }
        }
        "gluLookAt" => mult(look_at([f(0), f(1), f(2)], [f(3), f(4), f(5)], [f(6), f(7), f(8)])),
        "gluBuild2DMipmaps" | "gluBuild1DMipmaps" => {
            let two = name == "gluBuild2DMipmaps";
            let (internal, width) = (u(1), u(2));
            let (height, format, kind, data) = if two { (u(3), u(4), u(5), whole(6)) } else { (1, u(3), u(4), whole(5)) };
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return 100901; // GLU_INVALID_VALUE
            }
            // (8192 x 8192 is 64 Mi texels, made several times, #351.)
            if super::api::too_many_texels([width, height, 1]) {
                return 100902; // GLU_OUT_OF_MEMORY
            }
            // GLU reads the program's memory under the unpack modes
            // (GLU 1.3 section 3.1), as Mesa's GLU fetches them.
            let store = super::api::unpack_store(ctx, thread);
            let unpack = super::packing::Unpack { store: &store, size: [width, height, 1], format, kind, three_d: false };
            let texels = read_texels(memory, data, &unpack, internal);
            with_current(ctx, thread, |c, _| c.command(Cmd::TexImage(0, width, height, texels)));
            return 0;
        }
        "gluScaleImage" => return 100900,
        "gluErrorString" | "gluErrorUnicodeStringEXT" => return u64::from(string(ctx, memory, error_string(u(0)))),
        "gluGetString" => {
            let text = match u(0) {
                100800 => "1.3",
                100801 => "",
                _ => return 0,
            };
            return u64::from(string(ctx, memory, text));
        }
        "gluNewQuadric" => {
            let mut shared = ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<super::api::State>();
            return u64::from(state.new_quadric());
        }
        "gluDeleteQuadric" => {
            ctx.shared.borrow_mut().ext.get_mut::<super::api::State>().delete_quadric(h(0));
        }
        "gluQuadricNormals" | "gluQuadricTexture" | "gluQuadricDrawStyle" | "gluQuadricOrientation" => {
            let (handle, value) = (h(0), u(1));
            ctx.shared.borrow_mut().ext.get_mut::<super::api::State>().change_quadric(handle, |q| match name {
                "gluQuadricNormals" => q.normals = value,
                "gluQuadricTexture" => q.texture = value & 0xFF != 0,
                "gluQuadricDrawStyle" => q.style = value,
                _ => q.orientation = value,
            });
        }
        "gluSphere" => draw(ctx, thread, h(0), |q, v| sphere(q, v, f(1) as f32, u(2), u(3))),
        "gluCylinder" => draw(ctx, thread, h(0), |q, v| cylinder(q, v, f(1) as f32, f(2) as f32, f(3) as f32, u(4), u(5))),
        "gluDisk" => draw(ctx, thread, h(0), |q, v| disk(q, v, f(1) as f32, f(2) as f32, u(3), u(4), 0.0, 360.0)),
        "gluPartialDisk" => draw(ctx, thread, h(0), |q, v| disk(q, v, f(1) as f32, f(2) as f32, u(3), u(4), f(5) as f32, f(6) as f32)),
        "gluProject" | "gluUnProject" => return project(memory, name == "gluUnProject", [f(0), f(1), f(2)], whole(3), whole(4), whole(5), [whole(6), whole(7), whole(8)]),
        _ => {}
    }
    0
}

fn invert(m: &[f64; 16]) -> Option<[f64; 16]> {
    // Gauss-Jordan on the 4x4 (column-major, as OpenGL).
    let mut a = [[0.0f64; 8]; 4];
    for row in 0..4 {
        for column in 0..4 {
            a[row][column] = m[column * 4 + row];
        }
        a[row][4 + row] = 1.0;
    }
    for column in 0..4 {
        let pivot = (column..4).max_by(|&x, &y| a[x][column].abs().total_cmp(&a[y][column].abs()))?;
        if a[pivot][column].abs() < 1e-12 {
            return None;
        }
        a.swap(column, pivot);
        let p = a[column][column];
        for value in a[column].iter_mut() {
            *value /= p;
        }
        for row in 0..4 {
            if row != column {
                let factor = a[row][column];
                for k in 0..8 {
                    a[row][k] -= factor * a[column][k];
                }
            }
        }
    }
    let mut out = [0.0; 16];
    for row in 0..4 {
        for column in 0..4 {
            out[column * 4 + row] = a[row][4 + column];
        }
    }
    Some(out)
}

/// gluProject / gluUnProject: object to window coordinates or back.
fn project(memory: &mut dyn GuestMemory, un: bool, p: [f64; 3], model: u64, proj: u64, viewport: u64, out: [u64; 3]) -> u64 {
    let read = |memory: &mut dyn GuestMemory, at: u64| -> [f64; 16] {
        let mut m = [0.0; 16];
        for (i, slot) in m.iter_mut().enumerate() {
            *slot = f64::from_bits(memory.read_u64_at(at + i as u64 * 8).unwrap_or(0));
        }
        m
    };
    let (model, proj) = (read(memory, model), read(memory, proj));
    let vp: Vec<f64> = (0..4).map(|i| memory.read_u32_at(viewport + i * 4).unwrap_or(0) as i32 as f64).collect();
    let mul = |a: &[f64; 16], b: &[f64; 16]| {
        let mut o = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
            }
        }
        o
    };
    let xform = |m: &[f64; 16], v: [f64; 4]| {
        let mut o = [0.0; 4];
        for (r, slot) in o.iter_mut().enumerate() {
            *slot = m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r] * v[3];
        }
        o
    };
    let both = mul(&proj, &model);
    let result = if un {
        let Some(inverse) = invert(&both) else { return 0 };
        let n = [(p[0] - vp[0]) / vp[2] * 2.0 - 1.0, (p[1] - vp[1]) / vp[3] * 2.0 - 1.0, p[2] * 2.0 - 1.0, 1.0];
        let o = xform(&inverse, n);
        if o[3] == 0.0 {
            return 0;
        }
        [o[0] / o[3], o[1] / o[3], o[2] / o[3]]
    } else {
        let o = xform(&both, [p[0], p[1], p[2], 1.0]);
        if o[3] == 0.0 {
            return 0;
        }
        let n = [o[0] / o[3], o[1] / o[3], o[2] / o[3]];
        [vp[0] + (n[0] + 1.0) * vp[2] / 2.0, vp[1] + (n[1] + 1.0) * vp[3] / 2.0, (n[2] + 1.0) / 2.0]
    };
    for (value, at) in result.iter().zip(out) {
        let _ = memory.write_u64_at(at, value.to_bits());
    }
    1
}
