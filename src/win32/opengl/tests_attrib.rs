//! glPushAttrib/glPopAttrib and glPushClientAttrib/glPopClientAttrib
//! (#243): a pop restores only the groups its push's mask named.

use super::attrib::*;
use super::context::*;
use super::fixed::UNIT_CAPS;
use crate::win32::GuestMemory;

const OUT: u32 = 0x0060_1000;
const GL_LINE_STIPPLE: u32 = 0x0B24;
const GL_TEXTURE0: u32 = 0x84C0;
const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
const GL_VERTEX_ARRAY_POINTER: u32 = 0x808E;

struct Gl {
    ctx: crate::win32::ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
}

impl Gl {
    fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        Gl { ctx, memory }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map_or(0, |o| u64::from(o.value))
    }

    fn ints(&mut self, pname: u32, n: u32) -> Vec<i32> {
        self.call("glGetIntegerv", &[u64::from(pname), u64::from(OUT)]);
        (0..n).map(|i| self.memory.read_u32(OUT + i * 4).unwrap() as i32).collect()
    }

    fn float(&mut self, pname: u32) -> f32 {
        self.call("glGetFloatv", &[u64::from(pname), u64::from(OUT)]);
        f32::from_bits(self.memory.read_u32(OUT).unwrap())
    }

    fn enabled(&mut self, cap: u32) -> bool {
        self.call("glIsEnabled", &[u64::from(cap)]) & 0xFF != 0
    }

    fn error(&mut self) -> u32 {
        self.call("glGetError", &[]) as u32
    }
}

fn f(v: f32) -> u64 {
    u64::from(v.to_bits())
}

#[test]
fn gl_line_bit_brings_back_the_line_and_nothing_else() {
    let mut gl = Gl::new();
    gl.call("glViewport", &[0, 0, 8, 8]);
    gl.call("glLineWidth", &[f(2.0)]);
    gl.call("glEnable", &[u64::from(GL_LINE_STIPPLE)]);
    gl.call("glPushAttrib", &[u64::from(GL_LINE_BIT)]);
    gl.call("glViewport", &[1, 2, 3, 4]);
    gl.call("glLineWidth", &[f(5.0)]);
    gl.call("glDisable", &[u64::from(GL_LINE_STIPPLE)]);
    gl.call("glEnable", &[u64::from(GL_DEPTH_TEST)]);
    gl.call("glColor4f", &[f(0.25), f(0.5), f(0.75), f(1.0)]);
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.error(), GL_NO_ERROR);
    // The line state is back ...
    assert_eq!(gl.float(0x0B21), 2.0);
    assert!(gl.enabled(GL_LINE_STIPPLE));
    // ... the viewport, an enable of another group and the current
    // colour stay as they were changed.
    assert_eq!(gl.ints(0x0BA2, 4), [1, 2, 3, 4]);
    assert!(gl.enabled(GL_DEPTH_TEST));
    assert_eq!(gl.float(0x0B00), 0.25); // GL_CURRENT_COLOR's red
}

#[test]
fn gl_all_attrib_bits_brings_back_every_group() {
    let mut gl = Gl::new();
    gl.call("glViewport", &[0, 0, 8, 8]);
    gl.call("glPushAttrib", &[u64::from(GL_ALL_ATTRIB_BITS)]);
    gl.call("glViewport", &[1, 2, 3, 4]);
    gl.call("glLineWidth", &[f(5.0)]);
    gl.call("glEnable", &[u64::from(GL_BLEND)]);
    gl.call("glColor4f", &[f(0.25), f(0.5), f(0.75), f(1.0)]);
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.ints(0x0BA2, 4), [0, 0, 8, 8]);
    assert_eq!(gl.float(0x0B21), 1.0);
    assert!(!gl.enabled(GL_BLEND));
    assert_eq!(gl.float(0x0B00), 1.0);
}

#[test]
fn each_group_comes_back_alone() {
    // (mask, change the state, whether the change was undone).
    #[allow(clippy::type_complexity)]
    let cases: [(u32, fn(&mut Context), fn(&Context) -> bool); 8] = [
        (GL_VIEWPORT_BIT, |c| c.command(Cmd::Viewport([1, 2, 3, 4])), |c| c.viewport != [1, 2, 3, 4]),
        (GL_CURRENT_BIT, |c| c.command(Cmd::Color([0.0, 1.0, 0.0, 1.0])), |c| c.current.color == [1.0; 4]),
        (GL_POINT_BIT, |c| c.point_size = 7.0, |c| c.point_size == 1.0),
        (GL_POLYGON_BIT, |c| c.cull_mode = GL_FRONT, |c| c.cull_mode == GL_BACK),
        (GL_DEPTH_BUFFER_BIT, |c| c.depth_mask = false, |c| c.depth_mask),
        (GL_COLOR_BUFFER_BIT, |c| c.clear_color = [1.0; 4], |c| c.clear_color == [0.0; 4]),
        (GL_SCISSOR_BIT, |c| c.scissor = [1, 1, 1, 1], |c| c.scissor != [1, 1, 1, 1]),
        (GL_TRANSFORM_BIT, |c| c.command(Cmd::MatrixMode(GL_PROJECTION)), |c| c.matrix_mode == GL_MODELVIEW),
    ];
    for (i, (bit, change, undone)) in cases.iter().enumerate() {
        // With its own bit the change is undone.
        let mut c = Context::new(8, 8);
        let saved = c.attrib_copy();
        change(&mut c);
        c.pop_attrib(*bit, saved);
        assert!(undone(&c), "case {i}: its own bit");
        // With every other bit it stays.
        let mut c = Context::new(8, 8);
        let saved = c.attrib_copy();
        change(&mut c);
        c.pop_attrib(GL_ALL_ATTRIB_BITS & !bit, saved);
        assert!(!undone(&c), "case {i}: the other bits");
    }
}

#[test]
fn gl_enable_bit_brings_back_enables_and_their_copies_but_not_values() {
    let mut c = Context::new(8, 8);
    let saved = c.attrib_copy();
    c.command(Cmd::Enable(GL_BLEND, true));
    c.command(Cmd::Enable(GL_LIGHT0 + 2, true));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::LineWidth(3.0));
    c.pop_attrib(GL_ENABLE_BIT, saved);
    assert!(!c.is_enabled(GL_BLEND));
    assert!(!c.blend.enabled);
    assert!(!c.is_enabled(GL_LIGHT0 + 2));
    assert!(!c.lights[2].enabled);
    assert!(!c.is_enabled(GL_DEPTH_TEST));
    assert_eq!(c.line_width, 3.0);
}

#[test]
fn a_group_brings_back_its_own_enables_only() {
    let mut c = Context::new(8, 8);
    c.command(Cmd::Enable(GL_LIGHT0, true));
    let saved = c.attrib_copy();
    c.command(Cmd::Enable(GL_LIGHT0, false));
    c.command(Cmd::Enable(GL_LIGHTING, true));
    c.command(Cmd::Enable(GL_BLEND, true));
    c.pop_attrib(GL_LIGHTING_BIT, saved);
    assert!(c.is_enabled(GL_LIGHT0));
    assert!(c.lights[0].enabled);
    assert!(!c.is_enabled(GL_LIGHTING));
    // GL_BLEND is GL_COLOR_BUFFER_BIT's.
    assert!(c.is_enabled(GL_BLEND));
    assert!(c.blend.enabled);
}

/// Unit 1 with GL_TEXTURE_2D on and texture 3 bound, unit 0 active.
fn two_units() -> Context {
    let mut c = Context::new(8, 8);
    c.command(Cmd::ActiveTexture(GL_TEXTURE0 + 1));
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::BindTexture(3));
    c.command(Cmd::ActiveTexture(GL_TEXTURE0));
    c
}

/// On unit 1: GL_TEXTURE_2D off, texture 5 bound, the texture matrix
/// scaled, GL_REPLACE; unit 1 left active.
fn change_unit_one(c: &mut Context) {
    c.command(Cmd::ActiveTexture(GL_TEXTURE0 + 1));
    c.command(Cmd::Enable(GL_TEXTURE_2D, false));
    c.command(Cmd::BindTexture(5));
    c.command(Cmd::MatrixMode(GL_TEXTURE));
    c.command(Cmd::MultMatrix(scale(2.0, 2.0, 2.0)));
    c.tex_env_mode = GL_REPLACE;
}

#[test]
fn gl_texture_bit_brings_back_every_unit_but_not_its_matrix() {
    let mut c = two_units();
    let saved = c.attrib_copy();
    change_unit_one(&mut c);
    c.pop_attrib(GL_TEXTURE_BIT, saved);
    assert_eq!(c.active_texture, 0);
    let one = c.unit_state(1);
    assert!(one.caps[UNIT_CAPS.iter().position(|&cap| cap == GL_TEXTURE_2D).unwrap()]);
    assert_eq!(c.units[1], 3);
    assert_eq!(one.env_mode, GL_MODULATE);
    // The texture matrix stack is no attribute.
    assert_eq!(one.matrix.last().unwrap()[0], 2.0);
    // Back on unit 1 its state is what was restored.
    c.command(Cmd::ActiveTexture(GL_TEXTURE0 + 1));
    assert!(c.is_enabled(GL_TEXTURE_2D));
    assert_eq!(c.bound_texture, 3);
    assert_eq!(c.texture_matrix.last().unwrap()[0], 2.0);
}

#[test]
fn gl_enable_bit_brings_back_each_units_enables_only() {
    let mut c = two_units();
    let saved = c.attrib_copy();
    change_unit_one(&mut c);
    c.pop_attrib(GL_ENABLE_BIT, saved);
    // Unit 1 stays active with texture 5, its GL_TEXTURE_2D on again.
    assert_eq!(c.active_texture, 1);
    assert_eq!(c.bound_texture, 5);
    assert!(c.is_enabled(GL_TEXTURE_2D));
    assert_eq!(c.tex_env_mode, GL_REPLACE);
    // Unit 0's GL_TEXTURE_2D stays off.
    assert!(!c.unit_state(0).caps[UNIT_CAPS.iter().position(|&cap| cap == GL_TEXTURE_2D).unwrap()]);
}

#[test]
fn gl_list_bit_brings_back_the_list_base() {
    let mut gl = Gl::new();
    gl.call("glListBase", &[10]);
    gl.call("glPushAttrib", &[u64::from(GL_VIEWPORT_BIT)]);
    gl.call("glListBase", &[20]);
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.ints(0x0B32, 1), [20]);
    gl.call("glPushAttrib", &[u64::from(GL_LIST_BIT)]);
    gl.call("glListBase", &[30]);
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.ints(0x0B32, 1), [20]);
}

#[test]
fn the_stack_has_a_depth_and_errors_at_its_ends() {
    let mut gl = Gl::new();
    gl.call("glPopAttrib", &[]);
    assert_eq!(gl.error(), GL_STACK_UNDERFLOW);
    for _ in 0..MAX_ATTRIB_DEPTH {
        gl.call("glPushAttrib", &[u64::from(GL_LINE_BIT)]);
    }
    assert_eq!(gl.error(), GL_NO_ERROR);
    assert_eq!(gl.ints(0x0BB0, 1), [MAX_ATTRIB_DEPTH as i32]); // GL_ATTRIB_STACK_DEPTH
    gl.call("glPushAttrib", &[u64::from(GL_LINE_BIT)]);
    assert_eq!(gl.error(), GL_STACK_OVERFLOW);
    assert_eq!(gl.ints(0x0BB0, 1), [MAX_ATTRIB_DEPTH as i32]);

    gl.call("glPopClientAttrib", &[]);
    assert_eq!(gl.error(), GL_STACK_UNDERFLOW);
    assert_eq!(gl.ints(0x0D3B, 1), [MAX_ATTRIB_DEPTH as i32]); // GL_MAX_CLIENT_ATTRIB_STACK_DEPTH
}

#[test]
fn client_attrib_groups_come_back_alone() {
    let mut gl = Gl::new();
    let pointer = |gl: &mut Gl| {
        gl.call("glGetPointerv", &[u64::from(GL_VERTEX_ARRAY_POINTER), u64::from(OUT)]);
        gl.memory.read_u32(OUT).unwrap()
    };
    gl.call("glPixelStorei", &[u64::from(GL_UNPACK_ALIGNMENT), 1]);
    gl.call("glVertexPointer", &[3, 0x1406, 0, 0x1000]);
    // The pixel store only.
    gl.call("glPushClientAttrib", &[u64::from(GL_CLIENT_PIXEL_STORE_BIT)]);
    assert_eq!(gl.ints(0x0BB1, 1), [1]); // GL_CLIENT_ATTRIB_STACK_DEPTH
    gl.call("glPixelStorei", &[u64::from(GL_UNPACK_ALIGNMENT), 8]);
    gl.call("glVertexPointer", &[3, 0x1406, 0, 0x2000]);
    gl.call("glPopClientAttrib", &[]);
    assert_eq!(gl.ints(GL_UNPACK_ALIGNMENT, 1), [1]);
    assert_eq!(pointer(&mut gl), 0x2000);
    // The vertex arrays only.
    gl.call("glPushClientAttrib", &[u64::from(GL_CLIENT_VERTEX_ARRAY_BIT)]);
    gl.call("glPixelStorei", &[u64::from(GL_UNPACK_ALIGNMENT), 8]);
    gl.call("glVertexPointer", &[3, 0x1406, 0, 0x3000]);
    gl.call("glPopClientAttrib", &[]);
    assert_eq!(gl.ints(GL_UNPACK_ALIGNMENT, 1), [8]);
    assert_eq!(pointer(&mut gl), 0x2000);
    assert_eq!(gl.error(), GL_NO_ERROR);
}
