//! Compute and geometry shaders: the testdata shaders of those stages
//! compiled and run next to vkd3d-shader's compilation of them (the
//! memory a dispatch leaves, the vertices a primitive emits), and small
//! programs for buffers, group-shared memory, atomics and streams.

use std::cell::RefCell;
use std::collections::HashMap;

use super::compile;
use crate::win32::d3d11::dxbc::{execute, resume, Access, Bindings, Invocation, Lod, Run, Shader, Stage};

/// Memory a compute shader works on: typed UAV elements, dwords of raw
/// and structured buffers (UAVs and resources), counters, constants;
/// textures answer with what they were asked.
#[derive(Default)]
struct Memory {
    constants: Vec<Vec<[u32; 4]>>,
    typed: RefCell<HashMap<(u32, [u32; 4]), [u32; 4]>>,
    words: RefCell<HashMap<(bool, u32, u32), u32>>,
    counters: RefCell<HashMap<u32, u32>>,
}

impl Bindings for Memory {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(slot as usize).and_then(|c| c.get(index as usize)).copied().unwrap_or_default()
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], _lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        [coord[0] + texture as f32, coord[1] + sampler as f32, compare.unwrap_or(0.0), offset[0] as f32]
    }

    fn load(&self, texture: u32, coord: [i32; 4], offset: [i32; 3]) -> [u32; 4] {
        [coord[0] + offset[0], coord[1] * 3, coord[3] + texture as i32, 7].map(|v| v as u32)
    }

    fn resinfo(&self, _texture: u32, mip: u32) -> [f32; 4] {
        [64.0 / (1 << mip) as f32, 32.0, 1.0, 7.0]
    }

    // (Two-dimensional UAVs: the components past y are whatever the
    // compiler's swizzle repeats.)
    fn uav_load(&self, uav: u32, coord: [u32; 4]) -> [u32; 4] {
        self.typed.borrow().get(&(uav, [coord[0], coord[1], 0, 0])).copied().unwrap_or_default()
    }

    fn uav_store(&self, uav: u32, coord: [u32; 4], value: [u32; 4]) {
        self.typed.borrow_mut().insert((uav, [coord[0], coord[1], 0, 0]), value);
    }

    fn word(&self, uav: bool, slot: u32, byte: u32) -> u32 {
        self.words.borrow().get(&(uav, slot, byte)).copied().unwrap_or(byte.wrapping_mul(3).wrapping_add(slot))
    }

    fn set_word(&self, uav: u32, byte: u32, value: u32) {
        self.words.borrow_mut().insert((true, uav, byte), value);
    }

    fn counter(&self, uav: u32, up: bool) -> u32 {
        let mut c = self.counters.borrow_mut();
        let n = c.entry(uav).or_insert(5);
        if up {
            *n += 1;
            *n - 1
        } else {
            *n -= 1;
            *n
        }
    }

    fn uav_info(&self, uav: u32, _mip: u32) -> [f32; 4] {
        [40.0 + uav as f32, 20.0, 1.0, 1.0]
    }

    fn gather(&self, texture: u32, sampler: u32, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let base = texture as f32 * 16.0 + sampler as f32 * 4.0 + channel as f32;
        [base, coord[0] * 8.0, compare.map_or(offset[0] as f32, |c| c * 255.0), offset[1] as f32]
    }
}

/// Run a compute shader over `groups`, as Dispatch does: a group's
/// threads in turn, each up to a barrier, until all are done.
fn dispatch(shader: &Shader, memory: &Memory, groups: [u32; 3]) {
    let p = shader.program();
    let size = p.thread_group.map(|n| n.max(1));
    let threads = (size[0] * size[1] * size[2]) as usize;
    let mut invocations: Vec<Invocation> = (0..threads).map(|_| Invocation::new(shader)).collect();
    for gz in 0..groups[2] {
        for gy in 0..groups[1] {
            for gx in 0..groups[0] {
                let mut shared: Vec<Vec<u32>> = p.shared.iter().map(|s| vec![0; s.2 as usize]).collect();
                let mut at: Vec<Option<usize>> = vec![Some(0); threads];
                for (t, inv) in invocations.iter_mut().enumerate() {
                    let t32 = t as u32;
                    let local = [t32 % size[0], (t32 / size[0]) % size[1], t32 / (size[0] * size[1])];
                    let group = [gx, gy, gz];
                    inv.group = group;
                    inv.group_thread = local;
                    inv.thread = core::array::from_fn(|i| group[i] * size[i] + local[i]);
                    inv.group_index = t32;
                }
                let mut fresh = true;
                loop {
                    let mut waiting = false;
                    for (t, inv) in invocations.iter_mut().enumerate() {
                        let Some(pc) = at[t] else { continue };
                        match resume(shader, inv, memory, pc, fresh, &mut shared).unwrap() {
                            Run::Done => at[t] = None,
                            Run::Barrier(next) => {
                                at[t] = Some(next);
                                waiting = true;
                            }
                        }
                    }
                    fresh = false;
                    if !waiting {
                        break;
                    }
                }
            }
        }
    }
}

fn cs(source: &str) -> Shader {
    let code = compile(source, &[], "main", "cs_5_0", 0).unwrap_or_else(|e| panic!("{e}\n{source}"));
    Shader::parse(&code).unwrap()
}

/// What a dispatch of `source` leaves in memory (constants `cb0`).
fn run_cs(source: &str, cb0: &[[u32; 4]], groups: [u32; 3]) -> Memory {
    let shader = cs(source);
    let memory = Memory { constants: vec![cb0.to_vec()], ..Memory::default() };
    dispatch(&shader, &memory, groups);
    memory
}

fn word(m: &Memory, uav: u32, byte: u32) -> u32 {
    m.words.borrow().get(&(true, uav, byte)).copied().unwrap_or(0)
}

#[test]
fn the_compute_testdata_shaders_leave_what_vkd3ds_compilation_leaves() {
    for (name, source, reference, groups) in [
        ("cs_image", include_str!("../../../crates/otw-shader/src/dxbc/testdata/cs_image.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/cs_image.dxbc")[..], [3, 2, 1]),
        ("cs_gather", include_str!("../../../crates/otw-shader/src/dxbc/testdata/cs_gather.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/cs_gather.dxbc")[..], [1, 1, 1]),
    ] {
        let ours = cs(source);
        let theirs = Shader::parse(reference).unwrap();
        assert_eq!(ours.stage, Stage::Compute);
        assert_eq!(ours.program().thread_group, theirs.program().thread_group, "{name}");
        assert_eq!(ours.program().uavs, theirs.program().uavs, "{name}");
        // The image is 20 x 12: the groups past it write nothing there.
        let cb0 = [[20, 12, 0, 0]];
        let a = Memory { constants: vec![cb0.to_vec()], ..Memory::default() };
        let b = Memory { constants: vec![cb0.to_vec()], ..Memory::default() };
        dispatch(&ours, &a, groups);
        dispatch(&theirs, &b, groups);
        assert!(!b.typed.borrow().is_empty() || !b.words.borrow().is_empty(), "{name}: nothing written");
        assert_eq!(*a.typed.borrow(), *b.typed.borrow(), "{name}: typed UAV");
        assert_eq!(*a.words.borrow(), *b.words.borrow(), "{name}: buffers");
    }
}

#[test]
fn a_compute_shader_declares_its_group_memory_and_buffers() {
    let shader = cs(include_str!("../../../crates/otw-shader/src/dxbc/testdata/cs_image.hlsl"));
    let p = shader.program();
    assert_eq!(p.thread_group, [8, 8, 1]);
    assert_eq!(p.uavs, [(0, Access::Typed), (1, Access::Structured(4))]);
    assert_eq!(p.shared, [(0, Access::Structured(4), 8)]);
    // No signatures: the thread IDs are registers of their own.
    assert!(shader.inputs.is_empty() && shader.outputs.is_empty());
}

#[test]
fn thread_ids_reach_a_structured_buffer_of_structures() {
    let m = run_cs(
        "struct S { uint id; float2 f; uint3 g; };
         RWStructuredBuffer<S> o : register(u2);
         [numthreads(4, 2, 1)]
         void main(uint3 id : SV_DispatchThreadID, uint3 g : SV_GroupID, uint i : SV_GroupIndex, uint3 l : SV_GroupThreadID) {
             uint k = id.y * 8 + id.x;
             o[k].id = i;
             o[k].f = float2(l.xy);
             o[k].g = g;
         }",
        &[],
        [2, 1, 1],
    );
    // Structures of 24 bytes; thread (5, 1) is index 5 in group 1.
    let at = (8 + 5) * 24;
    assert_eq!(word(&m, 2, at), 5);
    assert_eq!([word(&m, 2, at + 4), word(&m, 2, at + 8)], [1f32.to_bits(), 1f32.to_bits()]);
    assert_eq!([word(&m, 2, at + 12), word(&m, 2, at + 16), word(&m, 2, at + 20)], [1, 0, 0]);
}

#[test]
fn group_shared_memory_is_seen_by_the_whole_group_after_a_barrier() {
    let m = run_cs(
        "struct P { uint a; uint b[3]; };
         groupshared P shared[16];
         groupshared uint total;
         RWStructuredBuffer<uint> o : register(u0);
         [numthreads(16, 1, 1)]
         void main(uint i : SV_GroupIndex) {
             if (i == 0) total = 0;
             shared[i].a = i * 10;
             shared[i].b[i % 3] = i;
             GroupMemoryBarrierWithGroupSync();
             InterlockedAdd(total, shared[15 - i].a);
             uint j = (i + 1) % 3;
             o[i] = shared[(i + 5) % 16].a + shared[i].b[i % 3];
             AllMemoryBarrierWithGroupSync();
             if (i == 0) o[16] = total;
         }",
        &[],
        [1, 1, 1],
    );
    for i in 0..16 {
        assert_eq!(word(&m, 0, 4 * i), ((i + 5) % 16) * 10 + i, "o[{i}]");
    }
    assert_eq!(word(&m, 0, 64), (0..16).map(|i| i * 10).sum::<u32>());
}

#[test]
fn atomics_return_the_value_before_and_compare() {
    let m = run_cs(
        "RWByteAddressBuffer raw : register(u0);
         RWStructuredBuffer<int> s : register(u1);
         RWTexture2D<uint> t : register(u2);
         [numthreads(1, 1, 1)]
         void main() {
             uint before;
             raw.Store(0, 7);
             raw.InterlockedAdd(0, 5, before);
             raw.Store(4, before);
             s[0] = -3;
             InterlockedMin(s[0], -8);
             InterlockedMax(s[0], -20);
             int old;
             InterlockedExchange(s[0], 40, old);
             s[1] = old;
             InterlockedCompareStore(s[0], 40, 41);
             InterlockedCompareStore(s[0], 40, 99);
             int seen;
             InterlockedCompareExchange(s[0], 41, 42, seen);
             s[2] = seen;
             t[uint2(3, 4)] = 9;
             InterlockedOr(t[uint2(3, 4)], 6);
             raw.Store2(8, uint2(raw.Load(0), t[uint2(3, 4)]));
         }",
        &[],
        [1, 1, 1],
    );
    assert_eq!([word(&m, 0, 0), word(&m, 0, 4)], [12, 7]);
    assert_eq!(word(&m, 1, 0) as i32, 42);
    assert_eq!([word(&m, 1, 4) as i32, word(&m, 1, 8) as i32], [-8, 41]);
    assert_eq!([word(&m, 0, 8), word(&m, 0, 12)], [12, 15]);
}

#[test]
fn buffers_are_read_counted_and_measured() {
    let m = run_cs(
        "StructuredBuffer<float4> sin : register(t1);
         ByteAddressBuffer rin : register(t2);
         AppendStructuredBuffer<uint2> app : register(u3);
         ConsumeStructuredBuffer<uint> con : register(u4);
         RWStructuredBuffer<uint> o : register(u0);
         RWTexture2D<float4> img : register(u5);
         [numthreads(1, 1, 1)]
         void main() {
             app.Append(uint2(11, 12));
             app.Append(uint2(13, 14));
             o[0] = con.Consume();
             o[1] = asuint(sin[2].y);
             o[2] = rin.Load3(8).z;
             uint n, stride, w, h;
             o.GetDimensions(n, stride);
             img.GetDimensions(w, h);
             o[3] = n * 1000 + stride;
             o[4] = w * 100 + h;
         }",
        &[],
        [1, 1, 1],
    );
    // The counters start at 5: Append writes at 5 and 6, Consume reads 4.
    assert_eq!([word(&m, 3, 40), word(&m, 3, 44), word(&m, 3, 48), word(&m, 3, 52)], [11, 12, 13, 14]);
    assert_eq!(word(&m, 0, 0), 4 * 4 * 3 + 4);
    // Unwritten words read as byte * 3 + slot.
    assert_eq!(word(&m, 0, 4), (2 * 16 + 4) * 3 + 1);
    assert_eq!(word(&m, 0, 8), 16 * 3 + 2);
    assert_eq!(word(&m, 0, 12), 40 * 1000 + 4);
    assert_eq!(word(&m, 0, 16), 45 * 100 + 20);
}

#[test]
fn compute_shaders_are_refused_without_what_they_need() {
    let e = compile("[numthreads(1,1,1)] void main(float x : TEXCOORD) {}", &[], "main", "cs_5_0", 0).unwrap_err();
    assert!(e.contains("semantic"), "{e}");
    let e = compile("void main() {}", &[], "main", "cs_5_0", 0).unwrap_err();
    assert!(e.contains("numthreads"), "{e}");
    let e = compile("[numthreads(64, 32, 1)] void main() {}", &[], "main", "cs_5_0", 0).unwrap_err();
    assert!(e.contains("numthreads"), "{e}");
    let e = compile("groupshared float4 big[4096]; [numthreads(1,1,1)] void main() { big[0] = 1; }", &[], "main", "cs_5_0", 0).unwrap_err();
    assert!(e.contains("32 KB"), "{e}");
    let e = compile("StructuredBuffer<uint> b; [numthreads(1,1,1)] void main() { b[0] = 1; }", &[], "main", "cs_5_0", 0).unwrap_err();
    assert!(e.contains("read-only"), "{e}");
    let e = compile("[numthreads(1,1,1)] void main() {}", &[], "main", "cs_4_0", 0).unwrap_err();
    assert!(e.contains("cs_5_0"), "{e}");
    let e = compile("void main() {}", &[], "main", "hs_5_0", 0).unwrap_err();
    assert!(e.contains("domain"), "{e}");
}

// ── Geometry shaders ──────────────────────────────────────────────────

/// Fill a geometry shader's inputs (each vertex's elements by semantic)
/// from `seed`, run it, and list what it emitted: per vertex its stream
/// and outputs by semantic name and index; a cut as an empty list.
fn emitted(shader: &Shader, seed: u32, primitive_id: u32) -> Vec<(u32, Vec<(String, u32, [u32; 4])>)> {
    let mut inv = Invocation::new(shader);
    let vertices = shader.input_vertices() as usize;
    for v in 0..vertices.max(1) {
        // (vkd3d lists SV_PrimitiveID with no register: it is vPrim.)
        for e in shader.inputs.iter().filter(|e| e.register != u32::MAX) {
            let mut c = 0;
            for k in 0..4 {
                if e.mask & (1 << k) != 0 {
                    let x = (seed * 7 + v as u32 * 13 + e.semantic_index * 5 + c * 3 + e.name.len() as u32) % 17;
                    inv.inputs[v * inv.vertex_stride + e.register as usize][k] = (x as f32 / 4.0 - 2.0).to_bits();
                    c += 1;
                }
            }
        }
    }
    inv.primitive_id = primitive_id;
    execute(shader, &mut inv, &Memory::default()).unwrap();
    inv.emitted
        .iter()
        .zip(&inv.streams)
        .map(|(v, &stream)| {
            let Some(regs) = v else { return (stream, Vec::new()) };
            let mut outs: Vec<(String, u32, [u32; 4])> = shader
                .outputs
                .iter()
                .filter(|e| e.stream == stream && e.register != u32::MAX)
                .map(|e| {
                    let mut value = [0u32; 4];
                    let mut c = 0;
                    for k in 0..4 {
                        if e.mask & (1 << k) != 0 {
                            value[c] = regs[e.register as usize][k];
                            c += 1;
                        }
                    }
                    (e.name.to_ascii_uppercase(), e.semantic_index, value)
                })
                .collect();
            outs.sort();
            (stream, outs)
        })
        .collect()
}

#[test]
fn the_geometry_testdata_shaders_emit_what_vkd3ds_compilation_emits() {
    for (name, source, reference, target) in [
        ("gs_quad", include_str!("../../../crates/otw-shader/src/dxbc/testdata/gs_quad.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/gs_quad.dxbc")[..], "gs_4_0"),
        ("gs_streams", include_str!("../../../crates/otw-shader/src/dxbc/testdata/gs_streams.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/gs_streams.dxbc")[..], "gs_5_0"),
    ] {
        let code = compile(source, &[], "main", target, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = Shader::parse(&code).unwrap();
        let theirs = Shader::parse(reference).unwrap();
        assert_eq!(ours.stage, Stage::Geometry);
        assert_eq!(
            (ours.input_primitive(), ours.output_topology(), ours.max_output_vertices(), ours.input_vertices()),
            (theirs.input_primitive(), theirs.output_topology(), theirs.max_output_vertices(), theirs.input_vertices()),
            "{name}"
        );
        let streams = |s: &Shader| {
            let mut v: Vec<(String, u32, u32)> = s.outputs.iter().map(|e| (e.name.to_ascii_uppercase(), e.semantic_index, e.stream)).collect();
            v.sort();
            v
        };
        assert_eq!(streams(&ours), streams(&theirs), "{name}");
        for seed in 1..=6 {
            assert_eq!(emitted(&ours, seed, seed + 2), emitted(&theirs, seed, seed + 2), "{name} seed {seed}");
        }
    }
}

#[test]
fn a_triangle_becomes_its_edges_on_a_line_stream() {
    let source = "
        struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
        struct L { float4 pos : SV_Position; uint edge : EDGE; uint inst : INSTANCE; };
        [maxvertexcount(8)] [instance(2)]
        void main(triangle V t[3], uint inst : SV_GSInstanceID, inout LineStream<L> lines) {
            for (uint i = 0; i < 3; i++) {
                L a;
                a.pos = t[i].pos + float4(t[i].uv, 0, 0);
                a.edge = i;
                a.inst = inst;
                lines.Append(a);
                a.pos = t[(i + 1) % 3].pos;
                lines.Append(a);
                lines.RestartStrip();
            }
        }";
    let code = compile(source, &[], "main", "gs_5_0", 0).unwrap();
    let shader = Shader::parse(&code).unwrap();
    // Triangles in (3), line strips out (3).
    assert_eq!((shader.input_primitive(), shader.output_topology(), shader.max_output_vertices(), shader.input_vertices()), (3, 3, 8, 3));
    assert_eq!(shader.program().gs_instances, 2);
    let mut inv = Invocation::new(&shader);
    let pos = shader.inputs.iter().find(|e| e.system_value == 1 || e.name.eq_ignore_ascii_case("SV_Position")).unwrap().register as usize;
    let uv = shader.inputs.iter().find(|e| e.name == "TEXCOORD").unwrap().register as usize;
    for v in 0..3 {
        inv.inputs[v * inv.vertex_stride + pos] = [v as f32, 10.0, 0.0, 1.0].map(f32::to_bits);
        inv.inputs[v * inv.vertex_stride + uv] = [0.5, 0.25, 0.0, 0.0].map(f32::to_bits);
    }
    inv.instance = 1;
    execute(&shader, &mut inv, &Memory::default()).unwrap();
    assert_eq!(inv.emitted.len(), 9, "three lines of two vertices, each cut");
    let out = |n: usize, name: &str| {
        let e = shader.outputs.iter().find(|e| e.name == name).unwrap();
        inv.emitted[n].as_ref().unwrap()[e.register as usize]
    };
    assert_eq!(out(3, "SV_Position").map(f32::from_bits), [1.5, 10.25, 0.0, 1.0]);
    assert_eq!(out(4, "SV_Position").map(f32::from_bits), [2.0, 10.0, 0.0, 1.0]);
    assert_eq!((out(7, "EDGE")[0], out(7, "INSTANCE")[0]), (2, 1));
    assert!(inv.emitted[8].is_none());
}

#[test]
fn geometry_shaders_are_refused_without_what_they_need() {
    let e = compile("struct V { float4 p : SV_Position; }; void main(point V p[1], inout PointStream<V> s) { s.Append(p[0]); }", &[], "main", "gs_4_0", 0)
        .unwrap_err();
    assert!(e.contains("maxvertexcount"), "{e}");
    let e = compile(
        "struct V { float4 p : SV_Position; }; [maxvertexcount(1)] void main(triangle V p[2], inout PointStream<V> s) { s.Append(p[0]); }",
        &[],
        "main",
        "gs_4_0",
        0,
    )
    .unwrap_err();
    assert!(e.contains("3 vertices"), "{e}");
    let e = compile(
        "struct V { float4 p : SV_Position; }; [maxvertexcount(2)] void main(point V p[1], inout PointStream<V> a, inout PointStream<V> b) { a.Append(p[0]); }",
        &[],
        "main",
        "gs_4_0",
        0,
    )
    .unwrap_err();
    assert!(e.contains("gs_5_0"), "{e}");
}

// ── Smaller things the stages brought ─────────────────────────────────

#[test]
fn a_texture_indexed_like_an_array_loads_its_first_level() {
    let m = run_cs(
        "Texture2D<float4> t : register(t3);
         RWStructuredBuffer<uint4> o : register(u0);
         [numthreads(1, 1, 1)]
         void main() { o[0] = asuint(t[int2(5, 6)]); }",
        &[],
        [1, 1, 1],
    );
    // load(): [x + offset, y * 3, mip + texture, 7].
    assert_eq!([word(&m, 0, 0), word(&m, 0, 4), word(&m, 0, 8), word(&m, 0, 12)], [5, 18, 3, 7]);
}

#[test]
fn a_matrix_row_picked_at_run_time_is_read() {
    let m = run_cs(
        "RWStructuredBuffer<float4> o : register(u0);
         cbuffer C : register(b0) { uint k; };
         [numthreads(1, 1, 1)]
         void main() {
             float4x4 a = float4x4(1,2,3,4, 5,6,7,8, 9,10,11,12, 13,14,15,16);
             o[0] = a[k];
         }",
        &[[2, 0, 0, 0]],
        [1, 1, 1],
    );
    let row: Vec<f32> = (0..4).map(|c| f32::from_bits(word(&m, 0, 4 * c))).collect();
    assert_eq!(row, [9.0, 10.0, 11.0, 12.0]);
}

// ── Hull and domain shaders ───────────────────────────────────────────

/// Values by semantic (upper case name, index) of the registers a
/// signature places, the components its mask names packed first.
fn by_semantic(elements: &[crate::win32::d3d11::dxbc::SignatureElement], registers: &[[u32; 4]]) -> Vec<(String, u32, [f32; 4])> {
    let mut out: Vec<(String, u32, [f32; 4])> = elements
        .iter()
        .filter(|e| e.register != u32::MAX)
        .map(|e| {
            let mut value = [0f32; 4];
            let mut c = 0;
            for k in 0..4 {
                if e.mask & (1 << k) != 0 {
                    value[c] = f32::from_bits(registers.get(e.register as usize).map_or(0, |r| r[k]));
                    c += 1;
                }
            }
            (e.name.to_ascii_uppercase(), e.semantic_index, value)
        })
        .collect();
    out.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    out
}

/// Seeded values for each control point's inputs (by semantic, so two
/// compilations with different registers get the same ones).
fn fill_points(shader: &Shader, inv: &mut Invocation, points: usize, seed: u32) {
    for p in 0..points {
        for e in shader.inputs.iter().filter(|e| e.register != u32::MAX) {
            let mut c = 0;
            for k in 0..4 {
                if e.mask & (1 << k) != 0 {
                    let x = (seed * 7 + p as u32 * 13 + e.semantic_index * 5 + c * 3 + e.name.len() as u32) % 17;
                    inv.inputs[p * inv.vertex_stride + e.register as usize][k] = (x as f32 / 4.0 - 2.0).to_bits();
                    c += 1;
                }
            }
        }
    }
}

/// A hull shader run over one patch as the pipeline runs it: the control
/// point phase per output point, then the fork and join phases; each
/// output point's values and the patch constants, by semantic.
type Values = Vec<(String, u32, [f32; 4])>;
fn hull(shader: &Shader, seed: u32) -> (Vec<Values>, Values) {
    let p = shader.program();
    let mut inv = Invocation::new(shader);
    fill_points(shader, &mut inv, p.input_control_points as usize, seed);
    inv.primitive_id = seed;
    let registers = shader.outputs.iter().map(|o| o.register as usize + 1).max().unwrap_or(0);
    let control = p.phases.iter().find(|ph| ph.kind == crate::win32::d3d11::dxbc::op::HS_CONTROL_POINT_PHASE).copied().unwrap();
    let mut points = Vec::new();
    let mut all = Vec::new();
    for i in 0..p.output_control_points {
        inv.control_point = i;
        resume(shader, &mut inv, &Memory::default(), control.start as usize, true, &mut []).unwrap();
        let regs: Vec<[u32; 4]> = (0..registers).map(|r| inv.outputs[r]).collect();
        points.push(by_semantic(&shader.outputs, &regs));
        all.extend(regs);
    }
    inv.control_points = all;
    inv.control_point_stride = registers;
    for o in inv.outputs.iter_mut() {
        *o = [0; 4];
    }
    inv.keep_outputs = true;
    for phase in p.phases.iter().filter(|ph| ph.kind != crate::win32::d3d11::dxbc::op::HS_CONTROL_POINT_PHASE) {
        for instance in 0..phase.instances.max(1) {
            inv.instance = instance;
            resume(shader, &mut inv, &Memory::default(), phase.start as usize, true, &mut []).unwrap();
        }
    }
    (points, by_semantic(&shader.patch, &inv.outputs))
}

fn same_values(a: &Values, b: &Values) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && x.1 == y.1 && x.2.iter().zip(&y.2).all(|(p, q)| (p - q).abs() <= 1e-5 * p.abs().max(1.0)))
}

#[test]
fn the_hull_testdata_shaders_leave_what_vkd3ds_compilation_leaves() {
    for (name, source, reference) in [
        ("hs_quad", include_str!("../../../crates/otw-shader/src/dxbc/testdata/hs_quad.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/hs_quad.dxbc")[..]),
        ("hs_odd", include_str!("../../../crates/otw-shader/src/dxbc/testdata/hs_odd.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/hs_odd.dxbc")[..]),
        ("hs_even", include_str!("../../../crates/otw-shader/src/dxbc/testdata/hs_even.hlsl"), &include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/hs_even.dxbc")[..]),
    ] {
        let code = compile(source, &[], "main", "hs_5_0", 0).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = Shader::parse(&code).unwrap_or_else(|e| panic!("{name}: {e}"));
        let theirs = Shader::parse(reference).unwrap();
        assert_eq!(ours.stage, Stage::Hull);
        let (a, b) = (ours.program(), theirs.program());
        assert_eq!(
            (a.input_control_points, a.output_control_points, a.domain, a.partitioning, a.output_primitive),
            (b.input_control_points, b.output_control_points, b.domain, b.partitioning, b.output_primitive),
            "{name}"
        );
        let phases = |p: &crate::win32::d3d11::dxbc::Program| p.phases.iter().map(|ph| ph.kind).collect::<Vec<u16>>();
        assert_eq!(phases(a)[0], crate::win32::d3d11::dxbc::op::HS_CONTROL_POINT_PHASE, "{name}");
        // The patch constant signature: the same factors (and colour).
        let patch = |s: &Shader| {
            let mut v: Vec<(String, u32, u32)> = s.patch.iter().map(|e| (e.name.to_ascii_uppercase(), e.semantic_index, e.system_value)).collect();
            v.sort();
            v
        };
        assert_eq!(patch(&ours), patch(&theirs), "{name}");
        for seed in 1..=4 {
            let (our_points, our_patch) = hull(&ours, seed);
            let (their_points, their_patch) = hull(&theirs, seed);
            assert_eq!(our_points.len(), their_points.len(), "{name}");
            for (x, y) in our_points.iter().zip(&their_points) {
                assert!(same_values(x, y), "{name} seed {seed}: points {x:?} / {y:?}");
            }
            assert!(same_values(&our_patch, &their_patch), "{name} seed {seed}: patch {our_patch:?} / {their_patch:?}");
        }
    }
}

/// A domain shader run at a point of the domain with seeded control
/// points and patch constants: its outputs by semantic.
fn domain(shader: &Shader, seed: u32, at: [f32; 3]) -> Values {
    let mut inv = Invocation::new(shader);
    fill_points(shader, &mut inv, shader.program().input_control_points as usize, seed);
    for e in &shader.patch {
        for k in 0..4 {
            if e.mask & (1 << k) != 0 {
                inv.patch[e.register as usize][k] = ((seed + e.semantic_index * 3 + k as u32) as f32 * 0.375).to_bits();
            }
        }
    }
    inv.domain = at;
    execute(shader, &mut inv, &Memory::default()).unwrap();
    by_semantic(&shader.outputs, &inv.outputs)
}

#[test]
fn the_domain_testdata_shader_places_points_where_vkd3ds_compilation_does() {
    let code = compile(include_str!("../../../crates/otw-shader/src/dxbc/testdata/ds_quad.hlsl"), &[], "main", "ds_5_0", 0).unwrap();
    let ours = Shader::parse(&code).unwrap();
    let theirs = Shader::parse(include_bytes!("../../../crates/otw-shader/src/dxbc/testdata/ds_quad.dxbc")).unwrap();
    assert_eq!(ours.stage, Stage::Domain);
    assert_eq!((ours.program().domain, ours.program().input_control_points), (3, 4));
    for seed in 1..=3 {
        for at in [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.25, 0.75, 0.0], [1.0, 1.0, 0.0]] {
            let (a, b) = (domain(&ours, seed, at), domain(&theirs, seed, at));
            assert!(same_values(&a, &b), "seed {seed} at {at:?}: {a:?} / {b:?}");
        }
    }
}

#[test]
fn a_patch_constant_function_reads_the_output_control_points_and_the_primitive() {
    // A triangle patch: the control point phase scales its points, the
    // patch constant function reads them back (vocp) with the
    // primitive ID and splits the edges by them.
    let source = r#"
        struct P { float3 pos : POSITION; };
        struct C { float e[3] : SV_TessFactor; float i : SV_InsideTessFactor; uint id : PRIM; };
        C patchfn(InputPatch<P, 3> ip, OutputPatch<P, 3> op, uint id : SV_PrimitiveID) {
            C c;
            c.e[0] = op[0].pos.x; c.e[1] = op[1].pos.x; c.e[2] = op[2].pos.x;
            c.i = ip[0].pos.y;
            c.id = id;
            return c;
        }
        [domain("tri")] [partitioning("fractional_odd")] [outputtopology("triangle_ccw")]
        [outputcontrolpoints(3)] [patchconstantfunc("patchfn")] [maxtessfactor(15.5)]
        P main(InputPatch<P, 3> ip, uint i : SV_OutputControlPointID) { P o; o.pos = ip[i].pos * 2; return o; }
    "#;
    let shader = Shader::parse(&compile(source, &[], "main", "hs_5_0", 0).unwrap()).unwrap();
    let p = shader.program();
    assert_eq!((p.domain, p.partitioning, p.output_primitive, p.max_tess_factor), (2, 3, 4, 15.5));
    let names: Vec<(u32, u32)> = shader.patch.iter().map(|e| (e.system_value, e.semantic_index)).collect();
    assert_eq!(names, [(13, 0), (13, 1), (13, 2), (14, 0), (0, 0)]);
    let mut inv = Invocation::new(&shader);
    for k in 0..3 {
        inv.inputs[k * inv.vertex_stride] = [(k as f32 + 1.0).to_bits(), 0.75f32.to_bits(), 0, 0];
    }
    inv.primitive_id = 9;
    let mut points = Vec::new();
    for i in 0..3 {
        inv.control_point = i;
        resume(&shader, &mut inv, &Memory::default(), p.phases[0].start as usize, true, &mut []).unwrap();
        points.push(inv.outputs[0]);
    }
    assert_eq!(f32::from_bits(points[2][0]), 6.0);
    inv.control_points = points;
    inv.control_point_stride = 1;
    inv.keep_outputs = true;
    resume(&shader, &mut inv, &Memory::default(), p.phases[1].start as usize, true, &mut []).unwrap();
    let f = |r: usize| f32::from_bits(inv.outputs[r][0]);
    assert_eq!([f(0), f(1), f(2), f(3)], [2.0, 4.0, 6.0, 0.75]);
    assert_eq!(inv.outputs[4][0], 9);
}

#[test]
fn hull_and_domain_shaders_are_refused_without_what_they_need() {
    let ds = "struct P { float2 pos : POSITION; }; struct C { float e[4] : SV_TessFactor; float i[2] : SV_InsideTessFactor; };";
    let e = compile(&format!("{ds} float4 main(C c, float2 uv : SV_DomainLocation, const OutputPatch<P, 4> p) : SV_Position {{ return 0; }}"), &[], "main", "ds_5_0", 0).unwrap_err();
    assert!(e.contains("domain"), "{e}");
    let e = compile(&format!("{ds} [domain(\"quad\")] float4 main(C c, float2 uv : SV_DomainLocation, const OutputPatch<P, 4> p) : SV_Position {{ return 0; }}"), &[], "main", "ds_4_0", 0).unwrap_err();
    assert!(e.contains("model 5"), "{e}");
    // Too many factors for a triangle.
    let e = compile(&format!("{ds} [domain(\"tri\")] float4 main(C c, float3 uv : SV_DomainLocation, const OutputPatch<P, 4> p) : SV_Position {{ return 0; }}"), &[], "main", "ds_5_0", 0).unwrap_err();
    assert!(e.contains("SV_TESSFACTOR") || e.contains("SV_TessFactor"), "{e}");
    let hs = "struct P { float2 pos : POSITION; }; struct C { float e[4] : SV_TessFactor; float i[2] : SV_InsideTessFactor; }; C pc(InputPatch<P, 4> p) { C c = (C)0; return c; }";
    let e = compile(&format!("{hs} [domain(\"quad\")] [partitioning(\"integer\")] [outputtopology(\"triangle_cw\")] [outputcontrolpoints(4)] P main(InputPatch<P, 4> p, uint i : SV_OutputControlPointID) {{ return p[i]; }}"), &[], "main", "hs_5_0", 0).unwrap_err();
    assert!(e.contains("patchconstantfunc"), "{e}");
    let e = compile(&format!("{hs} [domain(\"quad\")] [partitioning(\"wobbly\")] [outputtopology(\"triangle_cw\")] [outputcontrolpoints(4)] [patchconstantfunc(\"pc\")] P main(InputPatch<P, 4> p, uint i : SV_OutputControlPointID) {{ return p[i]; }}"), &[], "main", "hs_5_0", 0).unwrap_err();
    assert!(e.contains("partitioning"), "{e}");
}

#[test]
fn a_control_point_picked_at_run_time_is_read_through_a_relative_index() {
    // patch[i] with i the output control point's ID: v[r#.x + 0][0],
    // not a test of every point in turn.
    let code = compile(include_str!("../../../crates/otw-shader/src/dxbc/testdata/hs_quad.hlsl"), &[], "main", "hs_5_0", 0).unwrap();
    let listing = super::disasm::disassemble(&code, super::disasm::INSTRUCTION_ONLY, None).unwrap();
    println!("{listing}");
    let control = &listing[listing.find("hs_control_point_phase").unwrap()..listing.find("hs_fork_phase").unwrap()];
    assert!(control.contains("dcl_input vOutputControlPointID"), "{listing}");
    assert!(control.contains("dcl_input v[4][0].xy"), "{listing}");
    assert!(control.contains("][0].x"), "{listing}");
    assert!(control.contains("v[r"), "{listing}");
    assert!(!control.contains("ieq"), "{listing}");
    // Each phase declares its own temporaries.
    let temps = |phase: &str| phase.lines().find_map(|l| l.strip_prefix("dcl_temps ")).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    let fork = &listing[listing.find("hs_fork_phase").unwrap()..];
    assert!(temps(control) < temps(fork) && temps(control) <= 4, "{listing}");
    assert!(fork.contains("dcl_output_siv o0.x, finalQuadUeq0EdgeTessFactor"), "{listing}");
    assert!(fork.contains("dcl_output_siv o5.x, finalQuadVInsideTessFactor"), "{listing}");
    assert!(fork.contains("dcl_input vicp[4][1].xyzw"), "{listing}");
    let ds = compile(include_str!("../../../crates/otw-shader/src/dxbc/testdata/ds_quad.hlsl"), &[], "main", "ds_5_0", 0).unwrap();
    let listing = super::disasm::disassemble(&ds, super::disasm::INSTRUCTION_ONLY, None).unwrap();
    println!("{listing}");
    for line in ["dcl_input_control_point_count 4", "dcl_tessellator_domain domain_quad", "dcl_input vDomain.xy", "dcl_input vicp[4][0].xy", "dcl_input_siv vpc0.x, finalQuadUeq0EdgeTessFactor", "dcl_input vpc6.xyzw"] {
        assert!(listing.lines().any(|l| l == line), "{line}:\n{listing}");
    }
}
