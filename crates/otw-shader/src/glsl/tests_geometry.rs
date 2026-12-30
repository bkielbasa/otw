//! Geometry shaders (GLSL 1.50) and buffer samplers, as PrusaSlicer 2.9.8
//! uses them (#2962): its `dashed_thick_lines` program turns each line
//! into a strip of four vertices, and its G-code preview reads its
//! vertices out of `samplerBuffer`s by `texelFetch`.

use super::*;
use crate::dxbc::{execute, Bindings, Invocation, Lod};

/// Buffer textures that hold, at element i, (i, 10 i, slot, 1).
struct Buffers;

impl Bindings for Buffers {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        // `half`: register 0.
        if index == 0 { [0.25f32.to_bits(); 4] } else { [0; 4] }
    }
    fn sample(&self, _texture: u32, _sampler: u32, _coord: [f32; 4], _lod: Lod, _compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        [0.0; 4]
    }
    fn load(&self, texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        // What must not matter for a buffer: the other coordinates.
        assert_eq!(&coord[1..], &[0, 0, 0]);
        if texture == 1 {
            // The integer one.
            return [coord[0] as u32 + 100, 0, 0, 1];
        }
        [coord[0] as f32, 10.0 * coord[0] as f32, texture as f32, 1.0].map(f32::to_bits)
    }
    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [48.0, 1.0, 1.0, 1.0]
    }
}

const VS: &str = "#version 150\nin vec4 at; out float along; void main() { along = at.w; gl_Position = vec4(at.xyz, 1.0); }";
const WIDEN: &str = "#version 150
layout(lines) in;
layout(triangle_strip, max_vertices = 4) out;
uniform float half;
in float along[];
out vec2 seg;
void main() {
    for (int i = 0; i < 2; i++) {
        vec4 p = gl_in[i].gl_Position;
        seg = vec2(-half, along[i]);
        gl_Position = vec4(p.x, p.y + half, p.zw);
        EmitVertex();
        seg = vec2(half, along[i]);
        gl_Position = vec4(p.x, p.y - half, p.zw);
        EmitVertex();
    }
    EndPrimitive();
}";
const FS: &str = "#version 150\nin vec2 seg; out vec4 colour; void main() { colour = vec4(seg, 0.0, 1.0); }";

fn linked(vs: &str, gs: &str, fs: &str) -> Result<Linked, String> {
    let units = [(StageKind::Vertex, vs), (StageKind::Geometry, gs), (StageKind::Fragment, fs)].map(|(stage, source)| compile(stage, source));
    let [vs, gs, fs] = units;
    link_stages(Some(&vs?), Some(&gs?), Some(&fs?), &HashMap::new())
}

#[test]
fn a_geometry_shader_turns_a_line_into_a_strip_of_four() {
    let program = linked(VS, WIDEN, FS).unwrap();
    let gs = program.geometry.as_ref().unwrap();
    // Lines in, a triangle strip of four at most out.
    assert_eq!((gs.shader.input_primitive(), gs.shader.input_vertices(), gs.shader.output_topology(), gs.shader.max_output_vertices()), (2, 2, 5, 4));
    // Its inputs are arrays, an element a vertex: `along[2]` is two
    // registers, `gl_in[2]` two of a position, a size and 8 distances.
    let along = gs.inputs.iter().find(|i| i.name == "along").unwrap();
    assert_eq!(along.ty, Type::Array(Box::new(types::FLOAT), 2));
    let gl_in = gs.inputs.iter().find(|i| i.name == "gl_in").unwrap();
    assert_eq!(gl_in.ty.regs(), 20);
    let mut inv = Invocation::new(&gs.shader);
    let f = |v: [f32; 4]| v.map(f32::to_bits);
    inv.inputs[gl_in.reg as usize] = f([-0.5, 0.0, 0.25, 1.0]);
    inv.inputs[gl_in.reg as usize + 10] = f([0.5, 0.5, 0.75, 1.0]);
    inv.inputs[along.reg as usize] = f([3.0, 0.0, 0.0, 0.0]);
    inv.inputs[along.reg as usize + 1] = f([7.0, 0.0, 0.0, 0.0]);
    execute(&gs.shader, &mut inv, &Buffers).unwrap();
    // Four vertices, then the strip's end.
    assert_eq!(inv.emitted.len(), 5);
    assert!(inv.emitted[4].is_none());
    let seg = gs.outputs.iter().find(|o| o.name == "seg").unwrap().reg as usize;
    let vertex = |n: usize| {
        let v = inv.emitted[n].as_ref().unwrap();
        (v[0].map(f32::from_bits), [f32::from_bits(v[seg][0]), f32::from_bits(v[seg][1])])
    };
    assert_eq!(vertex(0), ([-0.5, 0.25, 0.25, 1.0], [-0.25, 3.0]));
    assert_eq!(vertex(1), ([-0.5, -0.25, 0.25, 1.0], [0.25, 3.0]));
    assert_eq!(vertex(2), ([0.5, 0.75, 0.75, 1.0], [-0.25, 7.0]));
    assert_eq!(vertex(3), ([0.5, 0.25, 0.75, 1.0], [0.25, 7.0]));
    // The fragment shader's `seg` is the geometry shader's, not a vertex
    // shader output (it has none of that name): the program links.
    assert!(program.vertex.as_ref().unwrap().outputs.iter().all(|o| o.name != "seg"));
}

#[test]
fn a_geometry_shader_says_what_is_wrong_with_it() {
    // No primitives declared.
    let error = compile(StageKind::Geometry, "#version 150\nvoid main() { EmitVertex(); }").unwrap_err();
    assert!(error.contains("input primitive"), "{error}");
    let error = compile(StageKind::Geometry, "#version 150\nlayout(points) in;\nvoid main() { EmitVertex(); }").unwrap_err();
    assert!(error.contains("output primitive"), "{error}");
    // An input that is not an array, and one of the wrong size.
    let head = "#version 150\nlayout(triangles) in; layout(points, max_vertices = 1) out;\n";
    let error = compile(StageKind::Geometry, &format!("{head}in float x; void main() {{ }}")).unwrap_err();
    assert!(error.contains("arrays"), "{error}");
    let error = compile(StageKind::Geometry, &format!("{head}in float x[2]; void main() {{ }}")).unwrap_err();
    assert!(error.contains("3 vertices"), "{error}");
    assert!(compile(StageKind::Geometry, &format!("{head}in float x[3]; void main() {{ gl_Position = gl_in[2].gl_Position; EmitVertex(); }}")).is_ok());
    // EmitVertex belongs to the geometry stage.
    let error = compile(StageKind::Vertex, "#version 150\nvoid main() { gl_Position = vec4(0.0); EmitVertex(); }").unwrap_err();
    assert!(error.contains("geometry shader"), "{error}");
    // A varying of two types on the way in.
    let error = linked("#version 150\nout vec2 along; void main() { along = vec2(1.0); gl_Position = vec4(0.0); }", WIDEN, FS).unwrap_err();
    assert!(error.contains("'along'"), "{error}");
    // No vertex shader before it.
    let gs = compile(StageKind::Geometry, WIDEN).unwrap();
    assert!(link_stages(None, Some(&gs), None, &HashMap::new()).is_err());
}

#[test]
fn a_layout_declaration_without_a_variable_parses_in_any_stage() {
    // (`layout(early_fragment_tests) in;` and the like are let through.)
    assert!(compile(StageKind::Fragment, "#version 150\nlayout(early_fragment_tests) in;\nout vec4 c; void main() { c = vec4(1.0); }").is_ok());
}

#[test]
fn texel_fetch_reads_a_buffer_sampler_by_one_index() {
    let source = "#version 150
uniform samplerBuffer positions;
uniform usamplerBuffer indices;
in int n;
out vec3 at;
flat out int element;
flat out int length;
void main() {
    int i = int(texelFetch(indices, n).r);
    element = i;
    at = texelFetch(positions, i - 100 + 1).xyz;
    length = textureSize(positions);
    gl_Position = vec4(at, 1.0);
}";
    let unit = compile(StageKind::Vertex, source).unwrap();
    let program = link(Some(&unit), None, &HashMap::new()).unwrap();
    // Buffer samplers of their own kinds: a float one and an integer one.
    let kinds: Vec<(&str, SamplerKind, u32)> = program.layout.samplers.iter().map(|s| (s.name.as_str(), s.kind, s.index)).collect();
    assert_eq!(kinds, [("positions", SamplerKind::Buffer, 0), ("indices", SamplerKind::BufferInteger, 1)]);
    assert_eq!(Type::Sampler(SamplerKind::Buffer).gl_enum(), 0x8DC2);
    assert_eq!(Type::Sampler(SamplerKind::BufferInteger).gl_enum(), 0x8DD0);
    let vs = program.vertex.as_ref().unwrap();
    let mut inv = Invocation::new(&vs.shader);
    let n = vs.inputs.iter().find(|i| i.name == "n").unwrap().reg as usize;
    inv.inputs[n] = [5; 4];
    execute(&vs.shader, &mut inv, &Buffers).unwrap();
    let output = |name: &str| inv.outputs[vs.outputs.iter().find(|o| o.name == name).unwrap().reg as usize];
    // indices[5] is 105 (an integer, not a float's bits); positions[6].
    assert_eq!(output("element")[0], 105);
    assert_eq!(output("at").map(f32::from_bits)[..3], [6.0, 60.0, 0.0]);
    assert_eq!(output("length")[0], 48);
}
