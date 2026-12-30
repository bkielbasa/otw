//! Vertices that are the same one are shaded once (#2979, `order`) and
//! many are shaded on the processors (`shading::many`): the picture and
//! the depth stay the ones each vertex shaded for itself gives, whatever
//! the mode, the provoking vertex, clip planes, edge flags and the rest
//! make of the draw.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{Buffer, ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_GEOMETRY_SHADER, GL_VERTEX_SHADER};
use super::order::Order;
use super::shading::{many, ShadedVertex};
use super::texbuffer::{self, GL_TEXTURE_BUFFER};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory};

fn use_program(c: &mut Context, stages: &[(u32, &str)]) {
    let mut units = Vec::new();
    for &(kind, source) in stages {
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
}

fn uniform(c: &mut Context, name: &str, kind: char, values: &[u32]) {
    let p = c.objects.programs.get_mut(&c.program).unwrap();
    let location = p.uniform_location(name);
    assert!(location >= 0, "{name}");
    assert!(p.set_uniform(location, values.len() as u32, kind, 1, values));
}

#[test]
fn an_order_names_each_distinct_vertex_once() {
    let order = Order::by_index(&[4, 5, 6, 4, 6, 7], 4, 7).unwrap();
    assert_eq!((order.distinct.as_slice(), order.of.as_slice()), (&[0, 1, 2, 5][..], &[0, 1, 2, 0, 2, 3][..]));
    // Indices far apart (no table), the same answer.
    let far = [0u32, 5_000_000, 0, u32::MAX - 1];
    let order = Order::by_index(&far, 0, u32::MAX - 1).unwrap();
    assert_eq!((order.distinct.as_slice(), order.of.as_slice()), (&[0, 1, 3][..], &[0, 1, 0, 2][..]));
    // All different: no order.
    assert_eq!(Order::by_index(&[3, 2, 1], 1, 3), None);
    assert_eq!(Order::by([1, 2, 3].iter()), None);
    // Instances have vertices of their own, one instance's after
    // another's.
    let order = Order::by(["a", "b", "a"].iter()).unwrap();
    assert_eq!(order.repeated(3), [0, 1, 0, 2, 3, 2, 4, 5, 4]);
}

const VS: &str = "#version 150
in vec4 at; in vec4 tint; out vec4 smooth_tint; flat out vec4 flat_tint;
void main() { smooth_tint = tint; flat_tint = tint.zxyw; gl_Position = at; }";
const FS: &str = "#version 150
in vec4 smooth_tint; flat in vec4 flat_tint; out vec4 colour;
void main() { colour = vec4(0.5 * smooth_tint.rgb + 0.5 * flat_tint.rgb, 1.0); }";

/// Vertex `n` of the scene: somewhere on a ring, in a colour of its own.
fn vertex(c: &Context, n: u32) -> ShadedVertex {
    let mut generic = c.generic;
    let a = n as f32 * 1.9;
    let r = 0.35 + 0.15 * (n % 5) as f32;
    generic[0] = [r * a.cos(), r * a.sin(), (n % 7) as f32 / 7.0 - 0.4, 1.0].map(f32::to_bits);
    generic[1] = [(n % 3) as f32 / 2.0, (n % 4) as f32 / 3.0, (n % 5) as f32 / 4.0, 1.0].map(f32::to_bits);
    ShadedVertex { fixed: GlVertex { edge: true, ..c.current }, generic, id: n, instance: 0 }
}

/// A list of elements of nine vertices, each named several times.
const NAMED: [u32; 24] = [0, 1, 2, 2, 1, 3, 4, 0, 5, 5, 0, 6, 7, 8, 1, 1, 8, 2, 3, 3, 4, 6, 7, 5];

/// The colour and depth buffers after the draw of [`NAMED`] as `mode` in
/// the state `state` leaves, each vertex for itself or by the order.
fn draw(mode: u32, ordered: bool, state: &dyn Fn(&mut Context), change: &dyn Fn(usize, &mut ShadedVertex)) -> (Vec<u32>, Vec<f32>) {
    let mut c = Context::new(48, 40);
    use_program(&mut c, &[(GL_VERTEX_SHADER, VS), (GL_FRAGMENT_SHADER, FS)]);
    let p = c.objects.programs.get(&c.program).unwrap();
    assert_eq!(p.attributes.iter().map(|(n, _, at)| (n.as_str(), *at)).collect::<Vec<_>>(), [("at", 0), ("tint", 1)]);
    c.command(Cmd::ClearDepth(1.0));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    state(&mut c);
    let order = Order::by(NAMED.iter()).unwrap();
    let made = |c: &Context, at: usize| {
        let mut v = vertex(c, NAMED[at]);
        change(order.distinct[order.of[at] as usize], &mut v);
        v
    };
    let pass = if ordered {
        let vertices: Vec<ShadedVertex> = order.distinct.iter().map(|&at| made(&c, at)).collect();
        c.begin_ordered(mode, &vertices, order.of.clone())
    } else {
        let vertices: Vec<ShadedVertex> = (0..NAMED.len()).map(|at| made(&c, at)).collect();
        c.begin_program(mode, &vertices)
    };
    let mut pass = pass.expect("drawn");
    pass.run();
    pass.finish(&mut c);
    assert_eq!(c.take_error(), 0);
    (c.color, c.depth)
}

const MODES: [u32; 10] = [GL_POINTS, GL_LINES, GL_LINE_STRIP, GL_LINE_LOOP, GL_TRIANGLES, GL_TRIANGLE_STRIP, GL_TRIANGLE_FAN, GL_QUADS, GL_QUAD_STRIP, GL_POLYGON];

#[test]
fn a_draw_by_order_is_the_draw_of_every_vertex() {
    let nothing: &dyn Fn(usize, &mut ShadedVertex) = &|_, _| {};
    let provoking = |first: bool| move |c: &mut Context| c.provoking_first = first;
    let states: [(&str, &dyn Fn(&mut Context)); 6] = [
        ("last provoking", &provoking(false)),
        ("first provoking", &provoking(true)),
        ("back faces culled", &|c| c.command(Cmd::Enable(0x0B44, true))),
        ("a clip plane", &|c| {
            c.command(Cmd::ClipPlane(0x3000, [0.6, 0.8, 0.0, 0.1]));
            c.command(Cmd::Enable(0x3000, true));
        }),
        ("polygons as lines", &|c| c.polygon_mode = [0x1B01, 0x1B01]),
        ("two-sided", &|c| c.command(Cmd::Enable(0x8643, true))),
    ];
    for (name, state) in states {
        for mode in MODES {
            let (each, order) = (draw(mode, false, state, nothing), draw(mode, true, state, nothing));
            assert!(each.0.iter().any(|&p| p & 0xFF_FFFF != 0), "{name}, mode {mode}: something is drawn");
            assert!(each == order, "{name}, mode {mode}");
        }
    }
    // An edge flag off: a polygon's outline leaves that edge out.
    let lines: &dyn Fn(&mut Context) = &|c| c.polygon_mode = [0x1B01, 0x1B01];
    let edges: &dyn Fn(usize, &mut ShadedVertex) = &|at, v| v.fixed.edge = at % 2 == 0;
    let (each, order) = (draw(GL_TRIANGLES, false, lines, edges), draw(GL_TRIANGLES, true, lines, edges));
    assert!(each == order && each != draw(GL_TRIANGLES, false, lines, nothing));
}

#[test]
fn a_geometry_shader_gets_every_vertex_of_the_draw() {
    let run = |ordered: bool| {
        let mut c = Context::new(40, 40);
        let wider = "#version 150
            layout(triangles) in; layout(triangle_strip, max_vertices = 3) out;
            in vec4 smooth_tint[]; flat in vec4 flat_tint[]; out vec4 mixed;
            void main() { for (int i = 0; i < 3; i++) { mixed = smooth_tint[i] * 0.5 + flat_tint[0] * 0.5; gl_Position = gl_in[i].gl_Position * vec4(1.2, 1.2, 1.0, 1.0); EmitVertex(); } EndPrimitive(); }";
        use_program(&mut c, &[(GL_VERTEX_SHADER, VS), (GL_GEOMETRY_SHADER, wider), (GL_FRAGMENT_SHADER, "#version 150\nin vec4 mixed; out vec4 colour; void main() { colour = vec4(mixed.rgb, 1.0); }")]);
        let order = Order::by(NAMED.iter()).unwrap();
        let mut pass = if ordered {
            let vertices: Vec<ShadedVertex> = order.distinct.iter().map(|&at| vertex(&c, NAMED[at])).collect();
            c.begin_ordered(GL_TRIANGLES, &vertices, order.of)
        } else {
            let vertices: Vec<ShadedVertex> = NAMED.iter().map(|&n| vertex(&c, n)).collect();
            c.begin_program(GL_TRIANGLES, &vertices)
        }
        .expect("drawn");
        pass.run();
        pass.finish(&mut c);
        c.color
    };
    let each = run(false);
    assert!(each.iter().any(|&p| p & 0xFF_FFFF != 0));
    assert!(each == run(true));
}

/// A vertex shader with flow that differs from vertex to vertex.
const BRANCHES: &str = "#version 150
in vec4 at; in vec4 tint; out vec4 smooth_tint; flat out vec4 flat_tint;
void main() {
    vec4 p = at;
    for (int i = 0; i < int(tint.y * 3.0); i++) p.x += 0.05;
    if (tint.x > 0.4) p.y = -p.y;
    smooth_tint = tint; flat_tint = vec4(p.x, sin(p.y), 0.5, 1.0); gl_Position = p;
}";

#[test]
fn vertices_shaded_in_parts_are_the_ones_one_thread_shades() {
    for source in [VS, BRANCHES] {
        let run = |split: bool| {
            many::SPLIT.with(|s| s.set(Some(split)));
            many::DRAWS.with(|n| n.set(0));
            let mut c = Context::new(48, 40);
            use_program(&mut c, &[(GL_VERTEX_SHADER, source), (GL_FRAGMENT_SHADER, FS)]);
            // (Not a whole number of parts, nor of fours.)
            let vertices: Vec<ShadedVertex> = (0..30).map(|n| vertex(&c, n)).collect();
            let shaded = c.begin_program(GL_POINTS, &vertices).expect("drawn").vertices().to_vec();
            many::SPLIT.with(|s| s.set(None));
            (shaded, many::DRAWS.with(core::cell::Cell::get))
        };
        let ((parts, split), (whole, none)) = (run(true), run(false));
        assert_eq!((split, none), (1, 0));
        assert_eq!(parts.len(), 30);
        assert!(parts.iter().any(|v| v.values != parts[0].values));
        assert_eq!(parts, whole);
    }
}

/// libvgcode's way (#2962): an instance a segment, its vertices numbered
/// by a byte array that names eight corners 24 times, all else read from
/// a buffer texture by the instance.
const SEGMENT: &str = "#version 150
uniform samplerBuffer places;
in int corner;
out vec3 shade;
void main() {
    vec4 p = texelFetch(places, gl_InstanceID);
    vec2 to = vec2(corner % 3, corner / 3) * 0.22;
    shade = vec3(p.z, float(corner) / 8.0, 1.0 - p.z);
    gl_Position = vec4(p.xy + to, p.z, 1.0);
}";
const CORNERS: [u8; 24] = [0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 5, 0, 5, 6, 0, 6, 1, 5, 4, 7, 5, 7, 6];

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) {
    super::api::call(ctx, m, name, args, true).unwrap_or_else(|| panic!("{name} not handled"));
}

/// The API's draw of `instances` segments with vertex shader `vs`: how
/// many vertices it shaded (the sum of its passes) and the picture; and
/// the picture of every vertex shaded for itself.
fn segments(vs: &str, elements: bool) -> ((Vec<u32>, Vec<f32>), (Vec<u32>, Vec<f32>)) {
    const INSTANCES: u32 = 40;
    let made = || {
        let mut c = Context::new(64, 64);
        use_program(&mut c, &[(GL_VERTEX_SHADER, vs), (GL_FRAGMENT_SHADER, "#version 150\nin vec3 shade; out vec4 colour; void main() { colour = vec4(shade, 1.0); }")]);
        uniform(&mut c, "places", 'i', &[0]);
        let places: Vec<u8> = (0..INSTANCES)
            .flat_map(|n| [(n % 8) as f32 / 4.0 - 1.0, (n / 8) as f32 / 3.0 - 0.9, (n % 11) as f32 / 11.0, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        c.objects.buffers.insert(5, Buffer { data: places, ..Buffer::default() });
        c.command(Cmd::BindTextureTo(GL_TEXTURE_BUFFER, 11));
        texbuffer::tex_buffer(&mut c, GL_TEXTURE_BUFFER, 0x8814, 5);
        c.command(Cmd::ClearDepth(1.0));
        c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
        c.command(Cmd::Enable(GL_DEPTH_TEST, true));
        c
    };
    // Every vertex for itself.
    let mut c = made();
    let numbered = vs.contains("gl_VertexID");
    let vertices: Vec<ShadedVertex> = (0..INSTANCES)
        .flat_map(|instance| (0..24u32).map(move |at| (instance, at)))
        .map(|(instance, at)| {
            let mut generic = c.generic;
            let corner = u32::from(CORNERS[at as usize]);
            generic[0] = [corner, 0, 0, 1];
            ShadedVertex { fixed: c.current, generic, id: if elements { corner } else { at }, instance }
        })
        .collect();
    c.draw_program(GL_TRIANGLES, &vertices);
    let each = (c.color, c.depth);
    // Through the API, from arrays in the program's memory.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let thread = m.current_thread();
    super::api::make_current(&ctx, thread, made());
    let base = 0x40_0000u64;
    let array: Vec<u8> = if elements { (0..9).collect() } else { CORNERS.to_vec() };
    m.write_bytes_at(base, &array).unwrap();
    m.write_bytes_at(base + 0x100, &CORNERS).unwrap();
    if !numbered {
        call(&ctx, &mut m, "glVertexAttribIPointer", &[0, 1, 0x1400, 0, base]); // GL_BYTE
        call(&ctx, &mut m, "glEnableVertexAttribArray", &[0]);
    }
    if elements {
        call(&ctx, &mut m, "glDrawElementsInstanced", &[u64::from(GL_TRIANGLES), 24, 0x1401, base + 0x100, u64::from(INSTANCES)]);
    } else {
        call(&ctx, &mut m, "glDrawArraysInstanced", &[u64::from(GL_TRIANGLES), 0, 24, u64::from(INSTANCES)]);
    }
    let drawn = super::api::with_current(&ctx, thread, |c, _| (c.color.clone(), c.depth.clone())).unwrap();
    (drawn, each)
}

#[test]
fn an_instance_a_segment_draws_as_every_vertex_shaded() {
    for elements in [false, true] {
        let (drawn, each) = segments(SEGMENT, elements);
        assert!(each.0.iter().filter(|&&p| p & 0xFF_FFFF != 0).count() > 1000);
        assert!(drawn == each, "elements: {elements}");
        // By gl_VertexID: vertices with the same arrays are told apart
        // by their number (an element named twice is one vertex).
        let (drawn, each) = segments(&SEGMENT.replace("in int corner;", "").replace("corner", "(gl_VertexID % 8)"), elements);
        assert!(drawn == each, "gl_VertexID, elements: {elements}");
    }
}
