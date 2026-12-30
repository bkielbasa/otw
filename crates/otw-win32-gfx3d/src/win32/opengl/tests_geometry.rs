//! Geometry shaders and texture buffer objects on the context (#2962),
//! as PrusaSlicer 2.9.8 draws with them: a program whose geometry shader
//! makes a strip of four vertices of each line (`dashed_thick_lines`), and
//! a vertex shader that reads its vertices from buffers by `texelFetch`
//! on `samplerBuffer`s, an instance a segment (libvgcode's preview).

use super::context::*;
use super::objects::{Buffer, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_GEOMETRY_SHADER, GL_VERTEX_SHADER};
use super::shading::{geometry, ShadedVertex};
use super::texbuffer::{self, Component, Element, View, GL_TEXTURE_BUFFER};

/// A program of the stages given (an empty source: none), in use on `c`.
fn use_program(c: &mut Context, vs: &str, gs: &str, fs: &str) -> u32 {
    let mut units = Vec::new();
    for (kind, source) in [(GL_VERTEX_SHADER, vs), (GL_GEOMETRY_SHADER, gs), (GL_FRAGMENT_SHADER, fs)] {
        if source.is_empty() {
            continue;
        }
        let mut s = ShaderObject { kind, source: source.to_string(), ..ShaderObject::default() };
        s.compile();
        assert!(s.status, "{}", s.log);
        units.push((s.stage(), s.compiled.clone()));
    }
    let mut p = ProgramObject::default();
    p.link(&units);
    assert!(p.status, "{}", p.log);
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
    name
}

fn uniform(c: &mut Context, name: &str, kind: char, values: &[u32]) {
    let p = c.objects.programs.get_mut(&c.program).unwrap();
    let location = p.uniform_location(name);
    assert!(location >= 0, "{name}");
    assert!(p.set_uniform(location, values.len() as u32, kind, 1, values));
}

fn rgb(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

/// A vertex with generic attribute 0 at (x, y, 0) and `w` in its fourth
/// component.
fn vertex(c: &Context, x: f32, y: f32, w: f32, id: u32, instance: u32) -> ShadedVertex {
    let mut generic = c.generic;
    generic[0] = [x, y, 0.0, w].map(f32::to_bits);
    ShadedVertex { fixed: c.current, generic, id, instance }
}

const VS: &str = "#version 150\nin vec4 at; out float along; void main() { along = at.w; gl_Position = vec4(at.xyz, 1.0); }";
/// Each line as a strip of four vertices, `half` to each side of it in y.
const WIDEN: &str = "#version 150
layout(lines) in;
layout(triangle_strip, max_vertices = 4) out;
uniform float half;
in float along[];
out vec2 seg;
flat out vec3 tint;
void main() {
    for (int i = 0; i < 2; i++) {
        vec4 p = gl_in[i].gl_Position;
        tint = vec3(along[1] == 2.0 ? 1.0 : 0.0, 0.0, 1.0);
        seg = vec2(1.0, along[i]);
        gl_Position = vec4(p.x, p.y + half, p.zw);
        EmitVertex();
        seg = vec2(1.0, along[i]);
        gl_Position = vec4(p.x, p.y - half, p.zw);
        EmitVertex();
    }
    EndPrimitive();
}";
const FS: &str = "#version 150\nin vec2 seg; flat in vec3 tint; out vec4 colour; void main() { colour = vec4(tint.x, seg.x, tint.z, 1.0); }";

#[test]
fn a_geometry_shader_widens_each_line_into_a_quad() {
    let mut c = Context::new(32, 32);
    use_program(&mut c, VS, WIDEN, FS);
    uniform(&mut c, "half", 'f', &[0.25f32.to_bits()]);
    // A strip of two lines along y = 0: x from -0.5 to 0 (pixels 8 to
    // 16), then to 0.5 (16 to 24); widened by a quarter to each side:
    // rows 12 to 20.
    let line = [vertex(&c, -0.5, 0.0, 0.0, 0, 0), vertex(&c, 0.0, 0.0, 1.0, 1, 0), vertex(&c, 0.5, 0.0, 2.0, 2, 0)];
    c.draw_program(GL_LINE_STRIP, &line);
    // The first line's quad: green (seg.x) and blue; the second also red
    // (its `along[1]` is 2: the geometry shader read both ends' varying,
    // and its flat output reached the fragments).
    assert_eq!(rgb(&c, 12, 16), [0, 255, 255]);
    assert_eq!(rgb(&c, 20, 16), [255, 255, 255]);
    for (x, y) in [(12, 13), (12, 18), (20, 13), (20, 18), (9, 16), (22, 16)] {
        assert_ne!(rgb(&c, x, y), [0, 0, 0], "inside at {x}, {y}");
    }
    // A line one pixel wide would have left these rows black.
    for (x, y) in [(12, 10), (12, 22), (4, 16), (28, 16), (20, 10), (20, 22)] {
        assert_eq!(rgb(&c, x, y), [0, 0, 0], "outside at {x}, {y}");
    }
    // A mode that is not of its input primitive draws nothing.
    let mut c = Context::new(32, 32);
    use_program(&mut c, VS, WIDEN, FS);
    uniform(&mut c, "half", 'f', &[0.25f32.to_bits()]);
    c.draw_program(GL_TRIANGLES, &line);
    assert!((0..32).all(|y| (0..32).all(|x| rgb(&c, x, y) == [0, 0, 0])));
}

#[test]
fn input_primitives_are_assembled_by_mode() {
    assert_eq!(geometry::primitives(GL_LINES, 2, 5), [[0, 1], [2, 3]]);
    assert_eq!(geometry::primitives(GL_LINE_STRIP, 2, 3), [[0, 1], [1, 2]]);
    assert_eq!(geometry::primitives(GL_LINE_LOOP, 2, 3), [[0, 1], [1, 2], [2, 0]]);
    assert_eq!(geometry::primitives(GL_POINTS, 1, 2), [[0], [1]]);
    assert_eq!(geometry::primitives(GL_TRIANGLES, 3, 7), [[0, 1, 2], [3, 4, 5]]);
    // A strip's odd triangles are turned, a fan's share its first vertex.
    assert_eq!(geometry::primitives(GL_TRIANGLE_STRIP, 3, 5), [[0, 1, 2], [2, 1, 3], [2, 3, 4]]);
    assert_eq!(geometry::primitives(GL_TRIANGLE_FAN, 3, 4), [[0, 1, 2], [0, 2, 3]]);
    assert_eq!(geometry::primitives(geometry::GL_LINES_ADJACENCY, 4, 8), [[0, 1, 2, 3], [4, 5, 6, 7]]);
    assert_eq!(geometry::primitives(geometry::GL_LINE_STRIP_ADJACENCY, 4, 5), [[0, 1, 2, 3], [1, 2, 3, 4]]);
    assert_eq!(geometry::primitives(geometry::GL_TRIANGLES_ADJACENCY, 6, 6), [[0, 1, 2, 3, 4, 5]]);
    // Not of the shader's primitive.
    assert!(geometry::primitives(GL_TRIANGLES, 2, 6).is_empty());
    assert!(geometry::primitives(GL_LINES, 3, 6).is_empty());
}

#[test]
fn an_emitted_strip_becomes_a_list() {
    let list = |topology, first, n, provoking_first| {
        let mut out = Vec::new();
        geometry::strip_list(topology, first, n, provoking_first, &mut out);
        out
    };
    assert_eq!((geometry::list_mode(1), geometry::list_mode(3), geometry::list_mode(5)), (GL_POINTS, GL_LINES, GL_TRIANGLES));
    assert_eq!(list(1, 4, 2, false), [4, 5]);
    assert_eq!(list(3, 0, 3, false), [0, 1, 1, 2]);
    // The odd triangle turned, the provoking vertex (the last, or the
    // first) the strip's.
    assert_eq!(list(5, 0, 4, false), [0, 1, 2, 2, 1, 3]);
    assert_eq!(list(5, 0, 4, true), [0, 1, 2, 1, 3, 2]);
    // Too short for a primitive.
    assert!(list(5, 0, 2, false).is_empty());
    assert!(list(3, 0, 1, false).is_empty());
}

#[test]
fn instances_of_a_list_are_drawn_many_to_a_pass() {
    use super::modern::instances_together;
    // libvgcode's segment: 24 vertices of triangles an instance.
    assert_eq!(instances_together(GL_TRIANGLES, 24), 2730);
    assert_eq!(instances_together(GL_LINES, 2), 32768);
    assert_eq!(instances_together(GL_POINTS, 1), 65536);
    // A list longer than a pass's share still goes, one a pass.
    assert_eq!(instances_together(GL_TRIANGLES, 300_000), 1);
    // Vertices left over would join the next instance's; strips, fans
    // and loops join theirs anyway.
    assert_eq!(instances_together(GL_TRIANGLES, 25), 1);
    assert_eq!(instances_together(GL_LINES, 3), 1);
    assert_eq!(instances_together(GL_TRIANGLE_FAN, 24), 1);
    assert_eq!(instances_together(GL_TRIANGLE_STRIP, 24), 1);
    assert_eq!(instances_together(GL_LINE_STRIP, 24), 1);
    assert_eq!(instances_together(GL_TRIANGLES, 0), 1);
}

/// Two instances' triangles in one list are the two instances drawn one
/// after the other: each vertex carries its own instance.
#[test]
fn a_list_of_two_instances_draws_as_the_two_draws() {
    let draw = |together: bool| {
        let mut c = Context::new(32, 32);
        use_program(
            &mut c,
            "#version 150\nin vec4 at; flat out float which; void main() { which = float(gl_InstanceID); gl_Position = vec4(at.x + float(gl_InstanceID), at.y, 0.0, 1.0); }",
            "",
            "#version 150\nflat in float which; out vec4 colour; void main() { colour = vec4(which, 1.0 - which, 0.0, 1.0); }",
        );
        let triangle = |c: &Context, instance: u32| [(-1.0, -1.0), (0.0, -1.0), (-1.0, 1.0)].map(|(x, y)| vertex(c, x, y, 1.0, 0, instance));
        let (a, b) = (triangle(&c, 0), triangle(&c, 1));
        if together {
            c.draw_program(GL_TRIANGLES, &[a, b].concat());
        } else {
            c.draw_program(GL_TRIANGLES, &a);
            c.draw_program(GL_TRIANGLES, &b);
        }
        (0..32).flat_map(|y| (0..32).map(move |x| (x, y))).map(|(x, y)| rgb(&c, x, y)).collect::<Vec<_>>()
    };
    let (one, two) = (draw(true), draw(false));
    assert_eq!(one, two);
    // Instance 0 green on the left, instance 1 red on the right.
    assert_eq!((one[16 * 32 + 4], one[16 * 32 + 20]), ([0, 255, 0], [255, 0, 0]));
}

#[test]
fn a_buffer_textures_elements_are_read_by_format() {
    let floats: Vec<u8> = [1.5f32, -2.0, 0.25, 8.0, 3.0, 4.0, 5.0, 6.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let f = |bits: [u32; 4]| bits.map(f32::from_bits);
    let view = |internal: u32| View { data: &floats, element: Element::of(internal).unwrap() };
    // GL_RGBA32F: four floats an element.
    assert_eq!(view(0x8814).len(), 2);
    assert_eq!(f(view(0x8814).fetch(1)), [3.0, 4.0, 5.0, 6.0]);
    // GL_R32F: one, the others 0, 0 and 1.
    assert_eq!(view(0x822E).len(), 8);
    assert_eq!(f(view(0x822E).fetch(2)), [0.25, 0.0, 0.0, 1.0]);
    assert_eq!(f(view(0x8230).fetch(1)), [0.25, 8.0, 0.0, 1.0]);
    // Outside the buffer, and a negative index: zeros.
    assert_eq!(view(0x8814).fetch(2), [0; 4]);
    assert_eq!(view(0x8814).fetch(-1), [0; 4]);
    // GL_R32UI: an integer, alpha the integer 1.
    let words: Vec<u8> = [7u32, 0xFFFF_FFF0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let ints = View { data: &words, element: Element::of(0x8236).unwrap() };
    assert_eq!((ints.fetch(0), ints.fetch(1)), ([7, 0, 0, 1], [0xFFFF_FFF0, 0, 0, 1]));
    // Bytes: normalized (GL_RGBA8), unsigned (GL_R8UI) and signed (GL_R8I).
    let bytes = [255u8, 0, 51, 255, 200, 1, 2, 3];
    let of = |internal: u32| View { data: &bytes, element: Element::of(internal).unwrap() };
    assert_eq!(f(of(0x8058).fetch(0)), [1.0, 0.0, 0.2, 1.0]);
    assert_eq!(of(0x8232).fetch(4), [200, 0, 0, 1]);
    assert_eq!(of(0x8231).fetch(4), [-56i32 as u32, 0, 0, 1]);
    // 16-bit words (GL_RG16UI, GL_R16I).
    assert_eq!(of(0x823A).fetch(1), [0x01C8, 0x0302, 0, 1]);
    assert_eq!(of(0x8233).fetch(0), [255, 0, 0, 1]);
    assert_eq!(Element::of(0x8815), Some(Element { components: 3, component: Component::Float }));
    // Unsized and depth formats are not buffer formats.
    assert_eq!((Element::of(0x1908), Element::of(0x81A5)), (None, None));
}

#[test]
fn gl_tex_buffer_attaches_a_buffer_to_the_bound_buffer_texture() {
    let mut c = Context::new(4, 4);
    c.objects.buffers.insert(7, Buffer::default());
    c.command(Cmd::BindTextureTo(GL_TEXTURE_BUFFER, 3));
    assert_eq!(c.take_error(), 0);
    assert_eq!(super::modern::get_values(&c, texbuffer::GL_TEXTURE_BINDING_BUFFER), Some(vec![3.0]));
    assert_eq!(super::modern::get_values(&c, texbuffer::GL_MAX_TEXTURE_BUFFER_SIZE), Some(vec![f64::from(1u32 << 27)]));
    // Another target, a format that is not a buffer's, a buffer that is
    // not one.
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_2D, 0x8814, 7);
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x1908, 7);
    assert_eq!(c.take_error(), GL_INVALID_ENUM);
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x8814, 9);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
    assert!(texbuffer::view(&c.objects, 3).is_none());
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x8814, 7);
    assert_eq!(c.take_error(), 0);
    assert_eq!(super::modern::get_values(&c, texbuffer::GL_TEXTURE_BUFFER_DATA_STORE_BINDING), Some(vec![7.0]));
    assert!(texbuffer::view(&c.objects, 3).is_some_and(|v| v.is_empty()));
    // Buffer 0 takes it off again.
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x8814, 0);
    assert!(texbuffer::view(&c.objects, 3).is_none());
}

/// Two triangles' corners in a buffer of positions, and which of them an
/// instance draws in a buffer of indices: as libvgcode has a segment an
/// instance.
const FROM_BUFFERS: &str = "#version 150
uniform samplerBuffer positions;
uniform usamplerBuffer which;
out vec3 shade;
void main() {
    int triangle = int(texelFetch(which, gl_InstanceID).r);
    vec4 p = texelFetch(positions, triangle * 3 + gl_VertexID);
    shade = vec3(p.z, float(textureSize(positions)) / 8.0, p.w);
    gl_Position = vec4(p.xy, 0.0, 1.0);
}";

#[test]
fn a_vertex_shader_reads_its_vertices_from_buffer_textures() {
    let mut c = Context::new(32, 32);
    use_program(&mut c, FROM_BUFFERS, "", "#version 150\nin vec3 shade; out vec4 colour; void main() { colour = vec4(shade, 1.0); }");
    uniform(&mut c, "positions", 'i', &[0]);
    uniform(&mut c, "which", 'i', &[2]);
    // Triangle 0 over the left half, triangle 1 over the right half; z
    // is the red they are drawn in, w their blue.
    let corners = |x0: f32, x1: f32, red: f32| [[x0, -1.0, red, 0.0], [x1, -1.0, red, 0.0], [x0, 1.0, red, 0.0]];
    let positions = |left_red: f32| -> Vec<u8> {
        corners(-1.0, 0.0, left_red).iter().chain(&corners(0.0, 1.0, 1.0)).flatten().flat_map(|v| v.to_le_bytes()).collect()
    };
    c.objects.buffers.insert(5, Buffer { data: positions(0.0), ..Buffer::default() });
    // (The instances are drawn in the order 1, 0.)
    c.objects.buffers.insert(6, Buffer { data: [1u32, 0].iter().flat_map(|v| v.to_le_bytes()).collect(), ..Buffer::default() });
    c.command(Cmd::BindTextureTo(GL_TEXTURE_BUFFER, 11));
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x8814, 5); // GL_RGBA32F
    c.command(Cmd::ActiveTexture(0x84C0 + 2));
    c.command(Cmd::BindTextureTo(GL_TEXTURE_BUFFER, 12));
    texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x8236, 6); // GL_R32UI
    assert_eq!(c.take_error(), 0);
    let triangle = |c: &Context, instance: u32| -> Vec<ShadedVertex> { (0..3).map(|id| vertex(c, 0.0, 0.0, 0.0, id, instance)).collect() };
    // Instance 0 draws triangle 1 (the right one, red); 6 elements: green
    // 6 / 8.
    let first = triangle(&c, 0);
    c.draw_program(GL_TRIANGLES, &first);
    assert_eq!(rgb(&c, 18, 16), [255, 191, 0]);
    assert_eq!(rgb(&c, 4, 16), [0, 0, 0]);
    // Instance 1 draws triangle 0 (the left one, no red).
    let second = triangle(&c, 1);
    c.draw_program(GL_TRIANGLES, &second);
    assert_eq!(rgb(&c, 4, 16), [0, 191, 0]);
    // The buffer's data put anew (glBufferData), with no glTexBuffer
    // after it: the next draw reads the new data.
    c.objects.buffers.get_mut(&5).unwrap().data = positions(0.5);
    c.draw_program(GL_TRIANGLES, &second);
    assert_eq!(rgb(&c, 4, 16), [128, 191, 0]);
    // The buffer deleted: nothing to read, nothing drawn, no fault.
    c.objects.buffers.remove(&5);
    c.draw_program(GL_TRIANGLES, &second);
    assert_eq!(rgb(&c, 4, 16), [128, 191, 0]);
}

/// glShaderSource takes a NUL-ended string of any length: libvgcode's
/// segment shader is 6 kB in one string and was cut at 4096 bytes, which
/// left "expected ')', found 'the end'" in its log.
#[test]
fn a_shader_source_longer_than_a_page_is_read_whole() {
    use crate::win32::nt6::testing::High;
    use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let thread = m.current_thread();
    crate::win32::opengl::api::make_current(&ctx, thread, Context::new(4, 4));
    let call = |m: &mut High, name: &str, args: &[u64]| {
        let outcome = crate::win32::opengl::api::call(&ctx, m, name, args, true).unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let mut text = String::from("#version 150\nin vec4 at;\n");
    while text.len() < 6000 {
        text.push_str("// a line of a long shader, as long as a line of code is\n");
    }
    text.push_str("void main() { gl_Position = at; }\n");
    let length = text.len() as u64;
    text.push('\0');
    for source in [0x30_0000u64, 0x8_0000_0000] {
        let (table, answer) = (source + 0x4000, source + 0x4100);
        m.write_bytes_at(source, text.as_bytes()).unwrap();
        m.write_bytes_at(table, &source.to_le_bytes()).unwrap();
        let shader = call(&mut m, "glCreateShader", &[u64::from(GL_VERTEX_SHADER)]);
        call(&mut m, "glShaderSource", &[shader, 1, table, 0]);
        call(&mut m, "glCompileShader", &[shader]);
        // GL_COMPILE_STATUS, and GL_SHADER_SOURCE_LENGTH with its NUL.
        call(&mut m, "glGetShaderiv", &[shader, 0x8B81, answer]);
        assert_eq!(m.read_u32_at(answer), Some(1), "{source:#x}");
        call(&mut m, "glGetShaderiv", &[shader, 0x8B88, answer]);
        assert_eq!(m.read_u32_at(answer).map(u64::from), Some(length + 1), "{source:#x}");
    }
}
