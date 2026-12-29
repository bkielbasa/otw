//! The GLSL front end: preprocessing, parsing, translation, and the
//! translated programs run through the shader interpreter.


use super::*;
use crate::dxbc::{execute, Bindings, Invocation, Lod};

/// What a test shader reads: uniforms by register, and textures that
/// return their coordinates (and the texture slot in .z).
struct Fake {
    constants: Vec<[u32; 4]>,
}

impl Bindings for Fake {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(index as usize).copied().unwrap_or([0; 4])
    }
    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        let lod = match lod {
            Lod::Level(l) => l,
            Lod::Gradient { bias, .. } => bias,
        };
        match compare {
            Some(reference) => [if reference <= coord[0] { 1.0 } else { 0.0 }; 4],
            None => [coord[0], coord[1], texture as f32, lod],
        }
    }
    fn load(&self, texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        [(coord[0] as f32).to_bits(), (coord[1] as f32).to_bits(), (texture as f32).to_bits(), (coord[3] as f32).to_bits()]
    }
    fn resinfo(&self, _texture: u32, mip: u32) -> [f32; 4] {
        [64.0 / (1 << mip) as f32, 32.0 / (1 << mip) as f32, 1.0, 7.0]
    }
}

/// Compile one stage, set inputs (by name, as floats) and uniforms (by
/// name, one vec4 per register), run it once: outputs by name, as floats
/// per register (o0 as "gl_Position" for vertex shaders, "gl_FragColor"
/// or the fragment outputs' names, and "gl_FragDepth").
fn run(stage: StageKind, source: &str, inputs: &[(&str, &[[f32; 4]])], uniforms: &[(&str, &[[f32; 4]])]) -> HashMap<String, Vec<[f32; 4]>> {
    let unit = compile(stage, source).unwrap_or_else(|e| panic!("compile: {e}\n{source}"));
    let (vs, fs) = if stage == StageKind::Vertex { (Some(&unit), None) } else { (None, Some(&unit)) };
    let linked = link(vs, fs, &HashMap::new()).unwrap();
    let code = linked.vertex.as_ref().or(linked.fragment.as_ref()).unwrap();
    let mut constants = vec![[0u32; 4]; linked.layout.registers as usize];
    for (name, regs) in uniforms {
        let entry = linked.layout.uniforms.iter().find(|u| u.name == *name).unwrap_or_else(|| panic!("uniform {name}"));
        for (i, r) in regs.iter().enumerate() {
            constants[entry.reg as usize + i] = r.map(f32::to_bits);
        }
    }
    let mut inv = Invocation::new(&code.shader);
    for (name, regs) in inputs {
        let input = code.inputs.iter().find(|i| i.name == *name).unwrap_or_else(|| panic!("input {name}"));
        for (i, r) in regs.iter().enumerate() {
            inv.inputs[input.reg as usize + i] = match input.ty.base() {
                Some(Base::Float) | None => r.map(f32::to_bits),
                Some(Base::Bool) => r.map(|v| if v != 0.0 { u32::MAX } else { 0 }),
                _ => r.map(|v| v as i32 as u32),
            };
        }
    }
    execute(&code.shader, &mut inv, &Fake { constants }).unwrap();
    let mut out = HashMap::new();
    let floats = |r: &[u32; 4]| r.map(f32::from_bits);
    if stage == StageKind::Vertex {
        out.insert("gl_Position".to_string(), vec![floats(&inv.outputs[0])]);
    } else if code.broadcast || inv.outputs.len() >= 8 {
        out.insert("gl_FragColor".to_string(), vec![floats(&inv.outputs[0])]);
        out.insert("gl_FragData".to_string(), inv.outputs.iter().map(floats).collect());
    }
    for o in &code.outputs {
        out.insert(o.name.clone(), inv.outputs[o.reg as usize..(o.reg + o.ty.regs()) as usize].iter().map(floats).collect());
    }
    if let Some(d) = inv.depth {
        out.insert("gl_FragDepth".to_string(), vec![[d; 4]]);
    }
    if inv.discarded {
        out.insert("discarded".to_string(), vec![]);
    }
    out
}

/// A fragment shader's colour, given its varyings.
fn frag(source: &str, inputs: &[(&str, &[[f32; 4]])], uniforms: &[(&str, &[[f32; 4]])]) -> [f32; 4] {
    let out = run(StageKind::Fragment, source, inputs, uniforms);
    out.get("gl_FragColor").or_else(|| out.get("color")).map(|v| v[0]).unwrap_or_else(|| panic!("no colour: {out:?}"))
}

/// `float r = <expr>;` evaluated in a fragment shader (in .x of the colour).
fn eval(expr: &str) -> f32 {
    frag(&format!("void main() {{ float r = {expr}; gl_FragColor = vec4(r); }}"), &[], &[])[0]
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-4)
}

#[track_caller]
fn assert_close(a: [f32; 4], b: [f32; 4]) {
    assert!(close(a, b), "{a:?} != {b:?}");
}

#[test]
fn the_preprocessor_defines_tests_and_expands() {
    let src = "#version 120\n#define N 3\n#define SQ(x) ((x) * (x))\n#if N > 2 && defined(N)\nint a = SQ(N);\n#else\nint b;\n#endif\n#ifdef GL_ES\nprecision mediump float;\n#endif\n#ifndef MISSING\nfloat c = 1.5e1;\n#endif\n";
    let pre = lex::preprocess(src, &[]).unwrap();
    assert_eq!(pre.version, 120);
    let text: Vec<String> = pre
        .tokens
        .iter()
        .map(|t| match &t.tok {
            lex::Tok::Ident(s) => s.clone(),
            lex::Tok::Int(v, _) => v.to_string(),
            lex::Tok::Float(v) => format!("{v}f"),
            lex::Tok::Punct(p) => p.to_string(),
        })
        .collect();
    assert_eq!(text.join(" "), "int a = ( ( 3 ) * ( 3 ) ) ; float c = 15f ;");
    // Lines are kept for errors, through comments and continuations.
    let pre = lex::preprocess("/* a\n b */ int\\\n x; // c\nfloat y;", &[]).unwrap();
    assert_eq!(pre.tokens.last().unwrap().line, 4);
    assert!(lex::preprocess("#if 1\nint a;", &[]).is_err());
    assert!(lex::preprocess("#error stop here", &[]).unwrap_err().contains("stop here"));
    // Hexadecimal, octal and unsigned literals.
    let pre = lex::preprocess("0x1F 017 3u .5", &[]).unwrap();
    let toks: Vec<lex::Tok> = pre.tokens.into_iter().map(|t| t.tok).collect();
    assert_eq!(toks, vec![lex::Tok::Int(31, false), lex::Tok::Int(15, false), lex::Tok::Int(3, true), lex::Tok::Float(0.5)]);
}

#[test]
fn errors_name_the_line_and_the_problem() {
    let e = compile(StageKind::Fragment, "void main() {\n  gl_FragColor = vec4(1.0)\n}").unwrap_err();
    assert!(e.starts_with("3:") && e.contains("';'"), "{e}");
    let e = compile(StageKind::Fragment, "void main() { gl_FragColor = vec4(missing); }").unwrap_err();
    assert!(e.contains("missing"), "{e}");
    let e = compile(StageKind::Fragment, "uniform float u; void main() { u = 1.0; gl_FragColor = vec4(u); }").unwrap_err();
    assert!(e.contains("cannot be written"), "{e}");
    let e = compile(StageKind::Fragment, "void main() { vec2 v = vec2(1.0); gl_FragColor = v.xyzw; }").unwrap_err();
    assert!(e.contains("swizzle"), "{e}");
    let e = compile(StageKind::Fragment, "void main() { vec3 v = vec2(1.0); gl_FragColor = vec4(v, 1.0); }").unwrap_err();
    assert!(e.contains("convert"), "{e}");
    assert!(compile(StageKind::Fragment, "void f() {}").unwrap_err().contains("main"));
    assert!(compile(StageKind::Vertex, "void main() { discard; }").is_err());
}

#[test]
fn a_vertex_shader_transforms_by_its_uniform_matrix() {
    let src = "#version 120\nattribute vec3 position;\nattribute vec4 color;\nuniform mat4 mvp;\nvarying vec4 v_color;\n\
               void main() { v_color = color.bgra; gl_Position = mvp * vec4(position, 1.0); }";
    // Column-major: a translation by (10, 20, 30) and x scaled by 2.
    let mvp = [[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 20.0, 30.0, 1.0]];
    let out = run(StageKind::Vertex, src, &[("position", &[[1.0, 2.0, 3.0, 0.0]]), ("color", &[[0.1, 0.2, 0.3, 0.4]])], &[("mvp", &mvp)]);
    assert_close(out["gl_Position"][0], [12.0, 22.0, 33.0, 1.0]);
    assert_close(out["v_color"][0], [0.3, 0.2, 0.1, 0.4]);
}

#[test]
fn glsl_330_core_shaders_use_in_out_and_locations() {
    let vs = "#version 330 core\nlayout(location = 0) in vec2 pos;\nlayout (location=1) in vec3 col;\nout vec3 vcol;\nuniform vec2 offset;\n\
              void main() { vcol = col; gl_Position = vec4(pos + offset, 0.0, 1.0); }";
    let unit = compile(StageKind::Vertex, vs).unwrap();
    let linked = link(Some(&unit), None, &HashMap::new()).unwrap();
    let code = linked.vertex.unwrap();
    assert_eq!(code.inputs.iter().map(|i| (i.name.as_str(), i.location)).collect::<Vec<_>>(), [("pos", Some(0)), ("col", Some(1))]);
    let out = run(StageKind::Vertex, vs, &[("pos", &[[0.5, -0.5, 0.0, 0.0]]), ("col", &[[1.0, 0.0, 0.0, 0.0]])], &[("offset", &[[0.25, 0.25, 0.0, 0.0]])]);
    assert_close(out["gl_Position"][0], [0.75, -0.25, 0.0, 1.0]);
    let fs = "#version 330 core\nin vec3 vcol;\nlayout(location = 0) out vec4 color;\nvoid main() { color = vec4(vcol * 0.5, 1.0); }";
    assert_close(frag(fs, &[("vcol", &[[1.0, 0.5, 0.0, 0.0]])], &[]), [0.5, 0.25, 0.0, 1.0]);
}

#[test]
fn compatibility_built_ins_read_the_fixed_function_state() {
    let vs = "void main() { gl_FrontColor = gl_Color; gl_TexCoord[0] = gl_MultiTexCoord0; gl_Position = ftransform(); }";
    let unit = compile(StageKind::Vertex, vs).unwrap();
    let linked = link(Some(&unit), None, &HashMap::new()).unwrap();
    let names: Vec<&str> = linked.layout.uniforms.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["gl_ModelViewProjectionMatrix"]);
    assert!(linked.layout.uniforms[0].builtin);
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let out = run(
        StageKind::Vertex,
        vs,
        &[("gl_Vertex", &[[1.0, 2.0, 3.0, 1.0]]), ("gl_Color", &[[1.0, 0.0, 0.0, 1.0]]), ("gl_MultiTexCoord0", &[[0.5, 0.25, 0.0, 1.0]])],
        &[("gl_ModelViewProjectionMatrix", &identity)],
    );
    assert_close(out["gl_Position"][0], [1.0, 2.0, 3.0, 1.0]);
    assert_close(out["gl_FrontColor"][0], [1.0, 0.0, 0.0, 1.0]);
    assert_close(out["gl_TexCoord"][0], [0.5, 0.25, 0.0, 1.0]);
    // Light and material structs.
    let fs = "void main() { gl_FragColor = gl_LightSource[1].diffuse * gl_FrontMaterial.diffuse + vec4(gl_FrontMaterial.shininess); }";
    let unit = compile(StageKind::Fragment, fs).unwrap();
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    let light = linked.layout.uniforms.iter().find(|u| u.name == "gl_LightSource").unwrap();
    // Eight lights of 5 vec4s, a vec3 and 6 floats: 12 registers each.
    assert_eq!(light.ty.regs(), 96);
    let mut lights = vec![[0.0; 4]; 96];
    lights[12 + 1] = [0.5, 0.5, 1.0, 1.0];
    let material = [[0.0; 4], [0.0; 4], [1.0, 0.5, 0.5, 1.0], [0.0; 4], [0.25; 4]];
    let c = frag(fs, &[], &[("gl_LightSource", &lights), ("gl_FrontMaterial", &material)]);
    assert_close(c, [0.75, 0.5, 0.75, 1.25]);
}

#[test]
fn arithmetic_follows_glsl_types() {
    assert_eq!(eval("1.0 + 2.0 * 3.0"), 7.0);
    assert_eq!(eval("float(7 / 2)"), 3.0);
    assert_eq!(eval("float(-7 / 2)"), -3.0);
    assert_eq!(eval("float(-7 % 3)"), -1.0);
    assert_eq!(eval("float(7u / 2u)"), 3.0);
    assert_eq!(eval("float(1 << 4 | 3)"), 19.0);
    assert_eq!(eval("float(0xF0 >> 4 & 6)"), 6.0);
    assert_eq!(eval("float(~0 ^ -2)"), 1.0);
    assert_eq!(eval("float(true) + float(2.5 > 1.0)"), 2.0);
    assert_eq!(eval("float(int(-2.7))"), -2.0);
    assert_eq!(eval("-(2.0 - 5.0)"), 3.0);
    // Integers become floats where a float is expected (1.20).
    assert_eq!(eval("2 * 1.5"), 3.0);
    let c = frag("void main() { vec3 a = vec3(1.0, 2.0, 3.0); vec3 b = 2.0 * a - 1.0; gl_FragColor = vec4(b / vec3(1.0, 3.0, 5.0), 1.0); }", &[], &[]);
    assert_close(c, [1.0, 1.0, 1.0, 1.0]);
    let c = frag("void main() { ivec2 i = ivec2(5, -3); i += 2; i *= ivec2(2, 3); gl_FragColor = vec4(vec2(i), 0.0, 1.0); }", &[], &[]);
    assert_close(c, [14.0, -3.0, 0.0, 1.0]);
}

#[test]
fn swizzles_read_and_write_components() {
    let c = frag("void main() { vec4 v = vec4(1.0, 2.0, 3.0, 4.0); v.zx = v.yw; v.y += 10.0; gl_FragColor = v.wzyx; }", &[], &[]);
    assert_close(c, [4.0, 2.0, 12.0, 4.0]);
    let c = frag("void main() { vec4 c = vec4(0.0); c.rgb = vec3(0.5).stp; c.a = c.r + c.g; gl_FragColor = c; }", &[], &[]);
    assert_close(c, [0.5, 0.5, 0.5, 1.0]);
    assert!(compile(StageKind::Fragment, "void main() { vec4 v; v.xx = vec2(1.0); gl_FragColor = v; }").is_err());
}

#[test]
fn constructors_take_components_in_order() {
    let c = frag("void main() { vec2 a = vec2(1.0, 2.0); gl_FragColor = vec4(a, vec2(3.0)).yxwz; }", &[], &[]);
    assert_close(c, [2.0, 1.0, 3.0, 3.0]);
    let c = frag("void main() { mat2 m = mat2(1.0, 2.0, 3.0, 4.0); gl_FragColor = vec4(m[0], m[1]); }", &[], &[]);
    assert_close(c, [1.0, 2.0, 3.0, 4.0]);
    let c = frag("void main() { mat3 m = mat3(2.0); gl_FragColor = vec4(m[0], m[1][1]); }", &[], &[]);
    assert_close(c, [2.0, 0.0, 0.0, 2.0]);
    let c = frag("void main() { mat4 m = mat4(2.0); mat3 n = mat3(m); mat4 k = mat4(n); gl_FragColor = vec4(k[3].w, k[2].z, n[1].y, k[0].w); }", &[], &[]);
    assert_close(c, [1.0, 2.0, 2.0, 0.0]);
    let c = frag("struct S { vec2 a; float b; }; void main() { S s = S(vec2(1.0, 2.0), 3.0); s.a.y = 5.0; gl_FragColor = vec4(s.a, s.b, 1.0); }", &[], &[]);
    assert_close(c, [1.0, 5.0, 3.0, 1.0]);
    let c = frag("void main() { float a[3] = float[3](1.0, 2.0, 4.0); float b[] = float[](a[2], a[0]); gl_FragColor = vec4(a[0] + a[1] + a[2], b[0], b.length(), a.length()); }", &[], &[]);
    assert_close(c, [7.0, 4.0, 2.0, 3.0]);
    assert_close(frag("void main() { gl_FragColor = vec4(ivec2(3, 4), bvec2(true, false)); }", &[], &[]), [3.0, 4.0, 1.0, 0.0]);
}

#[test]
fn matrices_multiply_as_glsl_says() {
    let src = "uniform mat3 m; uniform mat3 n; void main() { vec3 v = vec3(1.0, 2.0, 3.0); vec3 a = m * v; vec3 b = v * m; mat3 p = m * n; gl_FragColor = vec4(a.x, b.x, p[1][0], a.z); }";
    // m columns: (1,2,3), (4,5,6), (7,8,9); n = identity scaled by 2.
    let m = [[1.0, 2.0, 3.0, 0.0], [4.0, 5.0, 6.0, 0.0], [7.0, 8.0, 9.0, 0.0]];
    let n = [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]];
    let c = frag(src, &[], &[("m", &m), ("n", &n)]);
    // m*v: x = 1*1 + 4*2 + 7*3 = 30, z = 3 + 12 + 27 = 42; v*m: x = dot(v, col0) = 14; (m*n)[1][0] = 8.
    assert_close(c, [30.0, 14.0, 8.0, 42.0]);
    let c = frag(
        "uniform mat3 m; void main() { mat3 i = inverse(m); mat3 t = transpose(m); vec3 v = i * (m * vec3(1.0, -2.0, 0.5)); gl_FragColor = vec4(v, determinant(m) + t[0][1]); }",
        &[],
        &[("m", &[[2.0, 0.0, 1.0, 0.0], [1.0, 3.0, 0.0, 0.0], [0.0, 1.0, 4.0, 0.0]])],
    );
    // det = 2*(12-0) - 1*(0-1) ... computed: 25; t[0][1] = m[1][0] = 1.
    assert_close(c, [1.0, -2.0, 0.5, 26.0]);
    let c = frag(
        "uniform mat4 m; void main() { mat4 i = inverse(m); vec4 v = i * (m * vec4(1.0, 2.0, 3.0, 1.0)); gl_FragColor = v; }",
        &[],
        &[("m", &[[2.0, 0.0, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0], [0.0, 1.0, 0.0, 0.0], [5.0, 6.0, 7.0, 1.0]])],
    );
    assert_close(c, [1.0, 2.0, 3.0, 1.0]);
}

#[test]
fn built_in_functions_match_the_maths() {
    let cases: &[(&str, f32)] = &[
        ("sin(0.5)", 0.5f32.sin()),
        ("cos(2.0)", 2.0f32.cos()),
        ("tan(0.7)", 0.7f32.tan()),
        ("asin(0.3)", 0.3f32.asin()),
        ("acos(-0.6)", (-0.6f32).acos()),
        ("atan(2.0)", 2.0f32.atan()),
        ("atan(-1.0, -2.0)", (-1.0f32).atan2(-2.0)),
        ("atan(3.0, -0.5)", 3.0f32.atan2(-0.5)),
        ("pow(2.0, 10.0)", 1024.0),
        ("exp(1.0)", core::f32::consts::E),
        ("log(10.0)", 10.0f32.ln()),
        ("exp2(3.0)", 8.0),
        ("log2(8.0)", 3.0),
        ("sqrt(2.0)", 2.0f32.sqrt()),
        ("inversesqrt(4.0)", 0.5),
        ("abs(-3.5)", 3.5),
        ("float(abs(-3))", 3.0),
        ("sign(-2.0)", -1.0),
        ("floor(-1.5)", -2.0),
        ("ceil(1.2)", 2.0),
        ("fract(1.75)", 0.75),
        ("mod(-1.0, 3.0)", 2.0),
        ("min(2.0, 1.0)", 1.0),
        ("max(2, 7)", 7.0),
        ("clamp(5.0, 0.0, 1.0)", 1.0),
        ("mix(2.0, 4.0, 0.25)", 2.5),
        ("step(0.5, 0.4)", 0.0),
        ("smoothstep(0.0, 1.0, 0.5)", 0.5),
        ("smoothstep(0.0, 2.0, 0.5)", 0.15625),
        ("length(vec3(2.0, 3.0, 6.0))", 7.0),
        ("distance(vec2(1.0, 1.0), vec2(4.0, 5.0))", 5.0),
        ("dot(vec4(1.0, 2.0, 3.0, 4.0), vec4(1.0))", 10.0),
        ("cross(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0)).z", 1.0),
        ("normalize(vec2(3.0, 4.0)).y", 0.8),
        ("reflect(vec3(1.0, -1.0, 0.0), vec3(0.0, 1.0, 0.0)).y", 1.0),
        ("refract(vec3(0.0, -1.0, 0.0), vec3(0.0, 1.0, 0.0), 0.5).y", -1.0),
        ("radians(180.0)", core::f32::consts::PI),
        ("degrees(1.0)", 57.29578),
        ("float(all(lessThan(vec2(1.0), vec2(2.0, 3.0))))", 1.0),
        ("float(any(equal(ivec3(1, 2, 3), ivec3(0, 2, 0))))", 1.0),
        ("float(all(not(bvec2(false, true))))", 0.0),
        ("intBitsToFloat(floatBitsToInt(1.5))", 1.5),
        ("trunc(-2.5)", -2.0),
        ("round(2.5)", 2.0),
        ("faceforward(vec3(1.0), vec3(1.0), vec3(1.0)).x", -1.0),
    ];
    for (expr, expected) in cases {
        let got = eval(expr);
        assert!((got - expected).abs() < 2e-4 * expected.abs().max(1.0), "{expr} = {got}, not {expected}");
    }
}

#[test]
fn flow_control_runs_loops_branches_and_switches() {
    let c = frag(
        "void main() { float s = 0.0; for (int i = 0; i < 10; i++) { if (i == 2) continue; if (i == 6) break; s += float(i); } gl_FragColor = vec4(s); }",
        &[],
        &[],
    );
    // 0 + 1 + 3 + 4 + 5
    assert_eq!(c[0], 13.0);
    let c = frag("void main() { int i = 0; float s = 0.0; while (i < 4) { s += 2.0; i++; } do { s -= 1.0; i--; } while (i > 1); gl_FragColor = vec4(s, float(i), 0.0, 0.0); }", &[], &[]);
    assert_close(c, [5.0, 1.0, 0.0, 0.0]);
    let c = frag("void main() { int n = 0; int i = 0; do { i++; if (i < 3) continue; n += i; } while (i < 5); gl_FragColor = vec4(float(n)); }", &[], &[]);
    // 3 + 4 + 5
    assert_eq!(c[0], 12.0);
    let c = frag(
        "void main() { float r = 0.0; for (int i = 0; i < 4; i++) { switch (i) { case 0: r += 1.0; break; case 1: case 2: r += 10.0; break; default: r += 100.0; } } gl_FragColor = vec4(r); }",
        &[],
        &[],
    );
    assert_eq!(c[0], 121.0);
    let c = frag("uniform float u; void main() { float x = u > 0.5 ? 1.0 : 2.0; vec2 v = u < 0.5 ? vec2(3.0) : vec2(4.0, 5.0); gl_FragColor = vec4(x, v, 0.0); }", &[], &[("u", &[[0.75; 4]])]);
    assert_close(c, [1.0, 4.0, 5.0, 0.0]);
    // && and || do not evaluate their right side when the left decides.
    let c = frag("void main() { int n = 0; bool a = false && (n++ > 0); bool b = true || (n++ > 0); bool c = true && (n++ >= 0); gl_FragColor = vec4(float(n), float(a), float(b), float(c)); }", &[], &[]);
    assert_close(c, [1.0, 0.0, 1.0, 1.0]);
    // Nested loops: break leaves the inner one only.
    let c = frag("void main() { float s = 0.0; for (int i = 0; i < 3; i++) for (int j = 0; j < 3; j++) { if (j > i) break; s += 1.0; } gl_FragColor = vec4(s); }", &[], &[]);
    assert_eq!(c[0], 6.0);
}

#[test]
fn functions_take_in_out_and_inout_parameters() {
    let src = "\
        float square(float x) { return x * x; }\n\
        vec2 square(vec2 x) { return x * x; }\n\
        void split(in vec4 v, out vec2 a, inout float b) { a = v.xy; b += v.z; }\n\
        float first_over(float limit) { for (int i = 0; i < 10; i++) { if (float(i) * float(i) > limit) return float(i); } return -1.0; }\n\
        float twice(float x);\n\
        void main() { vec2 a; float b = 1.0; split(vec4(2.0, 3.0, 4.0, 5.0), a, b);\n\
            gl_FragColor = vec4(square(3.0) + square(a).y, b, first_over(10.0), twice(first_over(30.0))); }\n\
        float twice(float x) { return square(x) / x * 2.0; }";
    let c = frag(src, &[], &[]);
    assert_close(c, [18.0, 5.0, 4.0, 12.0]);
    // An early return from main leaves the outputs as they were.
    let c = frag("uniform float u; void main() { gl_FragColor = vec4(1.0); if (u > 0.0) return; gl_FragColor = vec4(2.0); }", &[], &[("u", &[[1.0; 4]])]);
    assert_eq!(c[0], 1.0);
}

#[test]
fn textures_are_sampled_through_their_sampler_slots() {
    let src = "uniform sampler2D a; uniform sampler2D b; varying vec2 uv;\n\
               vec4 look(sampler2D s, vec2 at) { return texture2D(s, at); }\n\
               void main() { gl_FragColor = vec4(texture2D(a, uv).xy, look(b, uv * 2.0).zx); }";
    let c = frag(src, &[("uv", &[[0.25, 0.5, 0.0, 0.0]])], &[]);
    // Sampler a is slot 0, b slot 1 (the fake returns coordinates, slot).
    assert_close(c, [0.25, 0.5, 1.0, 0.5]);
    let unit = compile(StageKind::Fragment, src).unwrap();
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    assert_eq!(linked.layout.samplers.iter().map(|s| (s.name.as_str(), s.index)).collect::<Vec<_>>(), [("a", 0), ("b", 1)]);
    // Projection, explicit level of detail, bias, texel fetch and size.
    let c = frag("uniform sampler2D t; void main() { gl_FragColor = vec4(texture2DProj(t, vec3(1.0, 2.0, 4.0)).xy, texture2DLod(t, vec2(0.0), 3.0).w, texture2D(t, vec2(0.0), 1.5).w); }", &[], &[]);
    assert_close(c, [0.25, 0.5, 3.0, 1.5]);
    let out = run(StageKind::Fragment, "#version 330\nuniform sampler2D t; out vec4 o; void main() { o = vec4(texelFetch(t, ivec2(3, 4), 1).xyw, float(textureSize(t, 1).y)); }", &[], &[]);
    assert_close(out["o"][0], [3.0, 4.0, 1.0, 16.0]);
    // Shadow samplers compare with the coordinate's last component.
    let c = frag("uniform sampler2DShadow s; void main() { gl_FragColor = vec4(shadow2D(s, vec3(0.5, 0.0, 0.25)).x, texture(s, vec3(0.5, 0.0, 0.75)), 0.0, 0.0); }", &[], &[]);
    assert_close(c, [1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn arrays_index_dynamically() {
    // A uniform array, read with relative addressing.
    let src = "uniform vec4 colors[4]; uniform int which; void main() { gl_FragColor = colors[which] + colors[which - 1].xxxx; }";
    let colors = [[1.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0], [0.0, 0.0, 0.0, 4.0]];
    let mut which = [[0.0f32; 4]];
    which[0][0] = f32::from_bits(2);
    let c = frag(src, &[], &[("colors", &colors), ("which", &which)]);
    assert_close(c, [0.0, 0.0, 3.0, 0.0]);
    // Uniform arrays of structs and matrices.
    let src = "struct L { vec3 dir; float power; }; uniform L lights[3]; uniform mat2 ms[2];\n\
               void main() { float s = 0.0; for (int i = 0; i < 3; i++) s += lights[i].power * lights[i].dir.y; gl_FragColor = vec4(s, ms[1][1][0], 0.0, 0.0); }";
    let lights = [[0.0, 1.0, 0.0, 0.0], [2.0; 4], [0.0, 3.0, 0.0, 0.0], [3.0; 4], [0.0, 5.0, 0.0, 0.0], [1.0; 4]];
    let ms = [[0.0; 4], [0.0; 4], [0.0; 4], [7.0, 0.0, 0.0, 0.0]];
    let c = frag(src, &[], &[("lights", &lights), ("ms", &ms)]);
    assert_close(c, [16.0, 7.0, 0.0, 0.0]);
    // A local array, read and written with a variable index.
    let src = "const float w[5] = float[5](0.1, 0.2, 0.4, 0.2, 0.1); void main() { float acc[3]; for (int i = 0; i < 3; i++) acc[i] = w[i + 2]; vec3 v = vec3(0.0); int k = 1; v[k] = 9.0; gl_FragColor = vec4(acc[0] + acc[1] + acc[2], v); }";
    let c = frag(src, &[], &[]);
    assert_close(c, [0.7, 0.0, 9.0, 0.0]);
    // gl_FragData and gl_TexCoord.
    let out = run(StageKind::Fragment, "void main() { for (int i = 0; i < 2; i++) gl_FragData[i] = gl_TexCoord[i] * 2.0; }", &[("gl_TexCoord", &[[1.0; 4], [2.0; 4]])], &[]);
    assert_close(out["gl_FragData"][1], [4.0; 4]);
}

#[test]
fn discard_and_depth_come_out_of_fragment_shaders() {
    let src = "varying float a; void main() { if (a < 0.5) discard; gl_FragColor = vec4(a); gl_FragDepth = 0.25; }";
    let out = run(StageKind::Fragment, src, &[("a", &[[0.25; 4]])], &[]);
    assert!(out.contains_key("discarded"));
    let out = run(StageKind::Fragment, src, &[("a", &[[0.75; 4]])], &[]);
    assert!(!out.contains_key("discarded"));
    assert_eq!(out["gl_FragDepth"][0][0], 0.25);
}

#[test]
fn programs_share_one_uniform_layout_and_check_varyings() {
    let vs = compile(StageKind::Vertex, "uniform mat4 m; uniform float t; varying vec3 v; void main() { v = vec3(t); gl_Position = m * gl_Vertex; }").unwrap();
    let fs = compile(StageKind::Fragment, "uniform float t; uniform vec4 tint; varying vec3 v; void main() { gl_FragColor = vec4(v * t, 1.0) * tint; }").unwrap();
    let linked = link(Some(&vs), Some(&fs), &HashMap::new()).unwrap();
    let names: Vec<(&str, u32)> = linked.layout.uniforms.iter().map(|u| (u.name.as_str(), u.reg)).collect();
    assert_eq!(names, [("m", 0), ("t", 4), ("tint", 5)]);
    let bad = compile(StageKind::Fragment, "varying vec2 v; void main() { gl_FragColor = vec4(v, 0.0, 1.0); }").unwrap();
    assert!(link(Some(&vs), Some(&bad), &HashMap::new()).unwrap_err().contains("varying 'v'"));
    let clash = compile(StageKind::Fragment, "uniform vec2 t; void main() { gl_FragColor = vec4(t, 0.0, 1.0); }").unwrap();
    assert!(link(Some(&vs), Some(&clash), &HashMap::new()).is_err());
    // glBindFragDataLocation places an output.
    let fs = compile(StageKind::Fragment, "#version 130\nout vec4 a; out vec4 b; void main() { a = vec4(1.0); b = vec4(2.0); }").unwrap();
    let mut places = HashMap::new();
    places.insert("b".to_string(), 0);
    places.insert("a".to_string(), 1);
    let linked = link(None, Some(&fs), &places).unwrap();
    let outs: Vec<(&str, u32)> = linked.fragment.as_ref().unwrap().outputs.iter().map(|o| (o.name.as_str(), o.reg)).collect();
    assert_eq!(outs, [("a", 1), ("b", 0)]);
}

/// Dual-source blending's two colours (#2892): both at location 0, the
/// one of index 1 the second output, however they are declared.
#[test]
fn an_output_of_index_1_is_the_second_output() {
    let fs = compile(StageKind::Fragment, "#version 330\nlayout(location = 0, index = 1) out vec4 mask; layout(location = 0, index = 0) out vec4 color; void main() { color = vec4(1.0); mask = vec4(0.5); }").unwrap();
    let linked = link(None, Some(&fs), &HashMap::new()).unwrap();
    let outs: Vec<(&str, u32)> = linked.fragment.as_ref().unwrap().outputs.iter().map(|o| (o.name.as_str(), o.reg)).collect();
    assert_eq!(outs, [("mask", 1), ("color", 0)]);
}

#[test]
fn uniform_blocks_map_std140_offsets_to_registers() {
    let src = "#version 330\nlayout(std140) uniform Scene { mat4 proj; vec3 light; float power; vec2 pad[2]; } scene;\n\
               uniform Plain { float a; vec3 b; };\nout vec4 o; void main() { o = vec4(scene.light * scene.power, a) + scene.proj[3] + vec4(b, 0.0) + vec4(scene.pad[1], 0.0, 0.0); }";
    let unit = compile(StageKind::Fragment, src).unwrap();
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    let blocks = &linked.layout.blocks;
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].name, "Scene");
    // proj: 0..64, light: 64, power: 76, pad[0]: 80, pad[1]: 96.
    assert_eq!(blocks[0].size, 112);
    let offsets: Vec<u32> = blocks[0].map.iter().map(|m| m.0).collect();
    assert_eq!(offsets, [0, 16, 32, 48, 64, 76, 80, 96]);
    // a: 0, b: 16 (a vec3 is aligned to 16).
    assert_eq!(blocks[1].map.iter().map(|m| (m.0, m.2)).collect::<Vec<_>>(), [(0, 1), (16, 3)]);
    assert_eq!(blocks[1].size, 32);
    assert!(linked.layout.uniforms.iter().any(|u| u.name == "Scene.light" && u.block == Some(0)));
    assert!(linked.layout.uniforms.iter().any(|u| u.name == "b" && u.block == Some(1)));
    // Values placed by the map are read through the instance name.
    let mut regs = vec![[0.0f32; 4]; linked.layout.registers as usize];
    for (bytes, reg, n) in &blocks[0].map {
        let v: [f32; 4] = core::array::from_fn(|i| if (i as u8) < *n { (*bytes + 4 * i as u32) as f32 } else { 0.0 });
        regs[*reg as usize] = v;
    }
    let scene_reg = linked.layout.uniforms.iter().find(|u| u.name == "Scene.proj").unwrap().reg as usize;
    let out = run(StageKind::Fragment, src, &[], &[("Scene.proj", &regs[scene_reg..scene_reg + 8])]);
    // light (64, 68, 72) * power (76) + proj[3] (48, 52, 56, 60) + pad[1] (96, 100).
    assert_close(out["o"][0], [64.0 * 76.0 + 48.0 + 96.0, 68.0 * 76.0 + 52.0 + 100.0, 72.0 * 76.0 + 56.0, 60.0]);
}

#[test]
fn uniform_initializers_are_default_values() {
    let unit = compile(StageKind::Fragment, "#version 120\nuniform float k = 2.5; uniform vec2 v = vec2(1.0, -1.0); void main() { gl_FragColor = vec4(k, v, 0.0); }").unwrap();
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    assert_eq!(linked.layout.uniforms[0].default, Some(vec![[2.5f32.to_bits(); 4]]));
    assert_eq!(linked.layout.uniforms[1].default.as_ref().unwrap()[0][1], (-1.0f32).to_bits());
}

#[test]
fn constant_expressions_size_arrays() {
    let c = frag("const int N = 2 * 2; #define M (N + 1)\nvoid main() { float a[M]; for (int i = 0; i < M; i++) a[i] = float(i); gl_FragColor = vec4(a[4], float(a.length()), float(gl_MaxLights), 0.0); }".replace("; #define", ";\n#define").as_str(), &[], &[]);
    assert_close(c, [4.0, 5.0, 8.0, 0.0]);
}

#[test]
fn nested_arrays_of_more_registers_than_may_be_made_are_an_error() {
    // #351: 65536 x 65536 vec4s overflowed their register count in u32.
    assert!(compile(StageKind::Fragment, "uniform vec4 u[4]; void main() { gl_FragColor = u[1]; }").is_ok());
    let e = compile(StageKind::Fragment, "uniform vec4 u[65536][65536]; void main() { gl_FragColor = u[1][1]; }").unwrap_err();
    assert!(e.contains("too large"), "{e}");
}

/// Mipmapped textures by slot for #2158: slot 0 is 8x8 2D (4 levels),
/// slot 1 is 8x8x4 3D, slot 2 is 8x8 cube, slot 3 is 8x8x4 2D array,
/// slot 4 is 8x8 integer 2D. Every (level, slice, x, y, channel) holds
/// its own exact dyadic float in [0, 1) (or signed integer in slot 4).
struct MipBindings {
    constants: Vec<[u32; 4]>,
}

impl MipBindings {
    fn dimension(slot: u32) -> u32 {
        match slot {
            1 => 8, // 3D
            2 => 9, // Cube
            3 => 5, // 2DArray
            _ => 4, // 2D
        }
    }

    fn texel(slot: u32, mip: u32, z: u32, x: i32, y: i32) -> [f32; 4] {
        let base = 256 * mip as i32 + 64 * z as i32 + 8 * y + x;
        if slot == 4 {
            return core::array::from_fn(|c| f32::from_bits((base * 4 + c as i32 - 50) as u32));
        }
        core::array::from_fn(|c| (base * 4 + c as i32) as f32 / 8192.0)
    }

    fn plane(slot: u32, mip: u32, coord: [f32; 4], offset: [i32; 3]) -> (u32, u32, u32, f32, f32) {
        let mip = mip.min(3);
        let w = (8 >> mip).max(1);
        let h = w;
        let d = if slot == 1 { (4 >> mip).max(1) } else if slot == 2 { 6 } else if slot == 3 { 4 } else { 1 };
        let (u, v, z) = match slot {
            1 => {
                let z = ((coord[2] * d as f32 + offset[2] as f32).floor() as i32).rem_euclid(d as i32) as u32;
                (coord[0], coord[1], z)
            }
            2 => {
                let (face, u, v) = crate::raster::texture::cube_face(coord[0], coord[1], coord[2]);
                (u, v, face.min(d - 1))
            }
            3 => (coord[0], coord[1], (coord[2].round().max(0.0) as u32).min(d - 1)),
            _ => (coord[0], coord[1], 0),
        };
        (w, h, z, u + offset[0] as f32 / w as f32, v + offset[1] as f32 / h as f32)
    }
}

impl Bindings for MipBindings {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(index as usize).copied().unwrap_or([0; 4])
    }

    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let d = if texture == 1 || texture == 3 { 4 } else { 1 };
        let lod = match lod {
            Lod::Level(l) => l,
            Lod::Gradient { ddx, ddy, bias } => {
                if ddx == [0.0; 4] && ddy == [0.0; 4] {
                    bias
                } else {
                    crate::raster::texture::implicit_lod(Self::dimension(texture), ddx, ddy, (8, 8, d), coord) + bias
                }
            }
        };
        let mip = lod.max(0.0).round() as u32;
        let (w, h, z, u, v) = Self::plane(texture, mip, coord, offset);
        let s = crate::raster::texture::Sampler { linear: false, address_u: crate::raster::texture::Address::Wrap, address_v: crate::raster::texture::Address::Wrap, border: [0.0; 4] };
        let t = crate::raster::texture::sample_2d(&s, w as i32, h as i32, u, v, &|x, y| Self::texel(texture, mip.min(3), z, x, y));
        match compare {
            Some(r) => [if r <= t[0] { 1.0 } else { 0.0 }; 4],
            None => t,
        }
    }

    fn gather(&self, texture: u32, _sampler: u32, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let (w, h, z, u, v) = Self::plane(texture, 0, coord, offset);
        let s = crate::raster::texture::Sampler { linear: true, address_u: crate::raster::texture::Address::Wrap, address_v: crate::raster::texture::Address::Wrap, border: [0.0; 4] };
        let four = crate::raster::texture::gather_2d(&s, w as i32, h as i32, u, v, &|x, y| Self::texel(texture, 0, z, x, y));
        four.map(|t| match compare {
            Some(r) => if r <= t[0] { 1.0 } else { 0.0 },
            None => t[channel as usize & 3],
        })
    }

    fn load(&self, _texture: u32, _coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        [0; 4]
    }

    fn resinfo(&self, _texture: u32, mip: u32) -> [f32; 4] {
        let w = (8 >> mip.min(3)).max(1) as f32;
        [w, w, 1.0, 4.0]
    }
}

/// Run a fragment or vertex shader against `MipBindings`, both one
/// invocation at a time and four lanes at a time (`execute_quad`).
fn run_mip(stage: StageKind, source: &str, uniforms: &[(&str, &[[f32; 4]])]) -> [f32; 4] {
    let unit = compile(stage, source).unwrap_or_else(|e| panic!("compile: {e}\n{source}"));
    let (vs, fs) = if stage == StageKind::Vertex { (Some(&unit), None) } else { (None, Some(&unit)) };
    let linked = link(vs, fs, &HashMap::new()).unwrap();
    let code = linked.vertex.as_ref().or(linked.fragment.as_ref()).unwrap();
    let mut constants = vec![[0u32; 4]; linked.layout.registers as usize];
    for (name, regs) in uniforms {
        let entry = linked.layout.uniforms.iter().find(|u| u.name == *name).unwrap_or_else(|| panic!("uniform {name}"));
        for (i, r) in regs.iter().enumerate() {
            constants[entry.reg as usize + i] = r.map(f32::to_bits);
        }
    }
    let bindings = MipBindings { constants };
    let mut inv = Invocation::new(&code.shader);
    execute(&code.shader, &mut inv, &bindings).unwrap();
    let single = inv.outputs[0].map(f32::from_bits);
    let mut quad = crate::dxbc::Quad::new(&code.shader);
    crate::dxbc::execute_quad(&code.shader, &mut quad, &bindings, crate::dxbc::Lanes4 { pixels: 0xF, derivatives: false }).unwrap();
    for l in 0..4 {
        assert_eq!(quad.outputs[l][0], inv.outputs[0], "lane {l}:\n{source}");
    }
    single
}

#[test]
fn explicit_gradients_pick_the_mip_level_without_screen_derivatives() {
    // 8x8 base: dPdx = (0.25, 0) spans 2 texels -> lod 1; (0, 0.5) spans 4 -> lod 2.
    let fs_grad = "#version 330\nuniform sampler2D s; out vec4 o;\n\
                   void main() { o = vec4(textureGrad(s, vec2(0.3125, 0.5625), vec2(0.25, 0.0), vec2(0.0, 0.125)).r,\n\
                                          textureGrad(s, vec2(0.3125, 0.5625), vec2(0.0, 0.5), vec2(0.125, 0.0)).g,\n\
                                          textureProjGrad(s, vec3(0.625, 1.125, 2.0), vec2(0.25, 0.0), vec2(0.0, 0.25)).b,\n\
                                          textureGrad(s, vec2(0.3125, 0.5625), vec2(0.0), vec2(0.0)).a); }";
    let fs_lod = "#version 330\nuniform sampler2D s; out vec4 o;\n\
                  void main() { o = vec4(textureLod(s, vec2(0.3125, 0.5625), 1.0).r,\n\
                                         textureLod(s, vec2(0.3125, 0.5625), 2.0).g,\n\
                                         textureLod(s, vec2(0.3125, 0.5625), 1.0).b,\n\
                                         textureLod(s, vec2(0.3125, 0.5625), 0.0).a); }";
    let unit = compile(StageKind::Fragment, fs_grad).unwrap();
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    assert!(!linked.fragment.unwrap().shader.uses_derivatives(), "textureGrad needs no screen derivatives");
    assert_eq!(run_mip(StageKind::Fragment, fs_grad, &[]), run_mip(StageKind::Fragment, fs_lod, &[]));

    // ARB names, 3D, cube, 2D array, shadow, and in a vertex shader.
    let arb = "uniform sampler2D s2; uniform sampler3D s3; uniform samplerCube sc;\n\
               void main() { gl_FragColor = vec4(texture2DGradARB(s2, vec2(0.3125, 0.5625), vec2(0.5, 0.0), vec2(0.0)).r,\n\
                                                 texture3DGradARB(s3, vec3(0.3125, 0.5625, 0.625), vec3(0.0, 0.0, 0.5), vec3(0.0)).r,\n\
                                                 textureCubeGradARB(sc, vec3(1.0, 0.0, 0.0), vec3(0.0, 0.5, 0.0), vec3(0.0)).r,\n\
                                                 texture2DProjGradARB(s2, vec4(0.625, 1.125, 0.0, 2.0), vec2(0.0), vec2(0.25, 0.0)).r); }";
    let arb_lod = "uniform sampler2D s2; uniform sampler3D s3; uniform samplerCube sc;\n\
                   void main() { gl_FragColor = vec4(texture2DLod(s2, vec2(0.3125, 0.5625), 2.0).r,\n\
                                                     texture3DLod(s3, vec3(0.3125, 0.5625, 0.625), 1.0).r,\n\
                                                     textureCubeLod(sc, vec3(1.0, 0.0, 0.0), 1.0).r,\n\
                                                     texture2DLod(s2, vec2(0.3125, 0.5625), 1.0).r); }";
    assert_eq!(run_mip(StageKind::Fragment, arb, &[]), run_mip(StageKind::Fragment, arb_lod, &[]));

    let vs = "#version 330\nuniform sampler2D s0; uniform sampler3D s1; uniform samplerCube s2; uniform sampler2DArray s3;\n\
              void main() { float unused = textureLod(s1, vec3(0.0), 0.0).r + textureLod(s2, vec3(1.0, 0.0, 0.0), 0.0).r;\n\
                            gl_Position = vec4(textureGrad(s0, vec2(0.1, 0.1), vec2(0.5, 0.0), vec2(0.0)).r,\n\
                                               textureGrad(s3, vec3(0.3125, 0.5625, 2.0), vec2(0.25, 0.0), vec2(0.0)).r,\n\
                                               unused * 0.0, 1.0); }";
    let vs_lod = vs
        .replace("textureGrad(s0, vec2(0.1, 0.1), vec2(0.5, 0.0), vec2(0.0))", "textureLod(s0, vec2(0.1, 0.1), 2.0)")
        .replace("textureGrad(s3, vec3(0.3125, 0.5625, 2.0), vec2(0.25, 0.0), vec2(0.0))", "textureLod(s3, vec3(0.3125, 0.5625, 2.0), 1.0)");
    assert_eq!(run_mip(StageKind::Vertex, vs, &[]), run_mip(StageKind::Vertex, &vs_lod, &[]));

    // Shadow sampler: level 0 texel (0, 0) is 0.0 (< 0.05 -> fails r <= t), level 1 texel (0, 0) is 256*4/8192 = 0.125 (>= 0.05 -> passes).
    let shadow = "#version 330\nuniform sampler2DShadow s; out vec4 o;\n\
                  void main() { o = vec4(textureGrad(s, vec3(0.0625, 0.0625, 0.05), vec2(0.0), vec2(0.0)),\n\
                                         textureGrad(s, vec3(0.0625, 0.0625, 0.05), vec2(0.25, 0.0), vec2(0.0)),\n\
                                         textureLod(s, vec3(0.0625, 0.0625, 0.05), 1.0), 1.0); }";
    assert_eq!(run_mip(StageKind::Fragment, shadow, &[]), [0.0, 1.0, 1.0, 1.0]);
}

/// The fast path mixes texels alone: a shadow sampler's explicit level
/// compares the depth it reads, so it is not one of its programs.
#[test]
fn an_explicit_level_of_a_shadow_sampler_is_not_drawn_as_a_plain_texel() {
    let affine = |fs: &str| {
        let unit = compile(StageKind::Fragment, fs).unwrap();
        let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
        let bindings = MipBindings { constants: vec![[0; 4]; linked.layout.registers as usize] };
        crate::dxbc::affine::Affine::analyse(&linked.fragment.unwrap().shader.program, &bindings).map(|a| a.samples())
    };
    let plain = "#version 330\nuniform sampler2D s; in vec4 a; out vec4 o; void main() { o = textureLod(s, a.xy, 0.0); }";
    assert_eq!(affine(plain), Some(1));
    let shadow = "#version 330\nuniform sampler2DShadow s; in vec4 a; out vec4 o; void main() { o = vec4(textureLod(s, a.xyz, 0.0)); }";
    assert_eq!(affine(shadow), None);
}

#[test]
fn lod_grad_and_proj_offsets_move_by_whole_texels_of_the_sampled_level() {
    // At level 1 the 8x8 texture is 4x4: an offset of (1, -2) moves by (1/4, -2/4).
    let with_offsets = "#version 330\nuniform sampler2D s; out vec4 o;\n\
        void main() {\n\
            o = vec4(\n\
                textureLodOffset(s, vec2(0.375, 0.625), 1.0, ivec2(1, -2)).r,\n\
                textureGradOffset(s, vec2(0.375, 0.625), vec2(0.25, 0.0), vec2(0.0, 0.25), ivec2(-1, 2)).g,\n\
                textureProjOffset(s, vec3(0.375, 0.625, 2.0), ivec2(3, -1)).b,\n\
                textureProjOffset(s, vec3(0.375, 0.625, 2.0), ivec2(1, 1), 2.0).a\n\
            );\n\
        }";
    let by_hand = "#version 330\nuniform sampler2D s; out vec4 o;\n\
        void main() {\n\
            o = vec4(\n\
                textureLod(s, vec2(0.375, 0.625) + vec2(1.0 / 4.0, -2.0 / 4.0), 1.0).r,\n\
                textureLod(s, vec2(0.375, 0.625) + vec2(-1.0 / 4.0, 2.0 / 4.0), 1.0).g,\n\
                textureLod(s, vec2(0.1875, 0.3125) + vec2(3.0 / 8.0, -1.0 / 8.0), 0.0).b,\n\
                textureLod(s, vec2(0.1875, 0.3125) + vec2(1.0 / 2.0, 1.0 / 2.0), 2.0).a\n\
            );\n\
        }";
    assert_eq!(run_mip(StageKind::Fragment, with_offsets, &[]), run_mip(StageKind::Fragment, by_hand, &[]));

    // Projective LodOffset and GradOffset too.
    let proj_more = "#version 330\nuniform sampler2D s; out vec4 o;\n\
        void main() {\n\
            o = vec4(\n\
                textureProjLodOffset(s, vec4(0.75, 1.25, 0.0, 2.0), 1.0, ivec2(1, -2)).r,\n\
                textureProjGradOffset(s, vec3(0.75, 1.25, 2.0), vec2(0.25, 0.0), vec2(0.0, 0.25), ivec2(-1, 2)).g,\n\
                0.0, 1.0\n\
            );\n\
        }";
    let got = run_mip(StageKind::Fragment, proj_more, &[]);
    let want = run_mip(StageKind::Fragment, by_hand, &[]);
    assert_eq!([got[0], got[1]], [want[0], want[1]]);
}

#[test]
fn texture_gather_reads_the_bilinear_footprint_by_channel_offset_and_shadow() {
    // At (0.25, 0.375) on 8x8: u*8 - 0.5 = 1.5 -> x0=1, x1=2; v*8 - 0.5 = 2.5 -> y0=2, y1=3.
    // Order: (x0, y1)=(1,3), (x1, y1)=(2,3), (x1, y0)=(2,2), (x0, y0)=(1,2).
    let expected = |z: u32, x0: i32, y0: i32, c: usize| -> [f32; 4] {
        [(x0, y0 + 1), (x0 + 1, y0 + 1), (x0 + 1, y0), (x0, y0)].map(|(x, y)| {
            MipBindings::texel(0, 0, z, x.rem_euclid(8), y.rem_euclid(8))[c]
        })
    };
    assert_eq!(
        run_mip(StageKind::Fragment, "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGather(s, vec2(0.25, 0.375)); }", &[]),
        expected(0, 1, 2, 0),
    );
    assert_eq!(
        run_mip(StageKind::Fragment, "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGather(s, vec2(0.25, 0.375), 2); }", &[]),
        expected(0, 1, 2, 2),
    );
    assert_eq!(
        run_mip(StageKind::Fragment, "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGatherOffset(s, vec2(0.25, 0.375), ivec2(2, -1), 3); }", &[]),
        expected(0, 3, 1, 3),
    );
    // Programmable (uniform) offset -> gather4_po.
    let mut off = [[0.0f32; 4]];
    off[0][0] = f32::from_bits((-2i32) as u32);
    off[0][1] = f32::from_bits(3u32);
    assert_eq!(
        run_mip(StageKind::Fragment, "#version 400\nuniform sampler2D s; uniform ivec2 off; out vec4 o; void main() { o = textureGatherOffset(s, vec2(0.25, 0.375), off, 1); }", &[("off", &off)]),
        expected(0, -1, 5, 1),
    );
    // Shadow gather: texels (1,3)=25*4/8192, (2,3)=26*4/8192, (2,2)=18*4/8192, (1,2)=17*4/8192; ref = 20*4/8192 -> [1, 1, 0, 0].
    let shadow = "#version 400\nuniform sampler2DShadow s; out vec4 o;\n\
                  void main() { o = textureGather(s, vec2(0.25, 0.375), 80.0 / 8192.0); }";
    assert_eq!(run_mip(StageKind::Fragment, shadow, &[]), [1.0, 1.0, 0.0, 0.0]);
    let shadow_off = "#version 400\nuniform sampler2DShadow s; out vec4 o;\n\
                      void main() { o = textureGatherOffset(s, vec2(0.25, 0.375), 80.0 / 8192.0, ivec2(0, -1)); }";
    // Shifted by (0, -1): y0=1, y1=2 -> texels (1,2)=68, (2,2)=72, (2,1)=40, (1,1)=36 < 80 -> all 0.
    assert_eq!(run_mip(StageKind::Fragment, shadow_off, &[]), [0.0, 0.0, 0.0, 0.0]);

    // Integer sampler (slot 4): gathers exact signed integers.
    let int_gather = "#version 400\nuniform sampler2D s0; uniform sampler3D s1; uniform samplerCube s2; uniform sampler2DArray s3; uniform isampler2D si;\n\
                      out vec4 o; void main() {\n\
                          float unused = texture(s0, vec2(0.0)).r + texture(s1, vec3(0.0)).r + texture(s2, vec3(1.0, 0.0, 0.0)).r + texture(s3, vec3(0.0)).r;\n\
                          ivec4 g = textureGather(si, vec2(0.25, 0.375), 1);\n\
                          o = vec4(g) + unused * 0.0;\n\
                      }";
    let want_ints = [(1, 3), (2, 3), (2, 2), (1, 2)].map(|(x, y)| ((8 * y + x) * 4 + 1 - 50) as f32);
    assert_eq!(run_mip(StageKind::Fragment, int_gather, &[]), want_ints);

    // Invalid component indices or missing arguments are compile errors.
    assert!(compile(StageKind::Fragment, "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGather(s, vec2(0.5), 4); }").is_err());
    assert!(compile(StageKind::Fragment, "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGather(s, vec2(0.5), -1); }").is_err());
    assert!(compile(StageKind::Fragment, "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGather(s, vec2(0.5), 1.0); }").is_err());
    assert!(compile(StageKind::Fragment, "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureGrad(s, vec2(0.5), vec2(0.1)); }").is_err());
    assert!(compile(StageKind::Fragment, "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureLodOffset(s, vec2(0.5), 1.0); }").is_err());
}
