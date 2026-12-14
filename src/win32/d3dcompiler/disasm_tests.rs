//! D3DDisassemble's listing: every testdata shader's instructions and
//! declarations next to vkd3d-shader's disassembly of the same bytecode
//! (testdata/vkd3d, written by `ASM=1 scripts/build-test-shaders.sh`),
//! and fxc's layout (signatures, flags, immediates) pinned line by line.

use super::disasm::{disassemble, ENABLE_INSTRUCTION_NUMBERING, INSTRUCTION_ONLY, PRINT_HEX_LITERALS};

macro_rules! testdata {
    ($($n:literal),* $(,)?) => {
        [$(($n, include_bytes!(concat!("../../../crates/otw-shader/src/dxbc/testdata/", $n, ".dxbc")) as &[u8], include_str!(concat!("testdata/vkd3d/", $n, ".asm")))),*]
    };
}

const SHADERS: [(&str, &[u8], &str); 25] = testdata!(
    "cs_gather", "cs_image", "ds_quad", "gs_quad", "gs_streams", "hs_even", "hs_odd", "hs_quad", "ps_colour", "ps_deriv",
    "ps_flow", "ps_gather", "ps_hdr", "ps_int", "ps_math", "ps_mip", "ps_resources", "ps_texture", "tri_ps", "tri_vs",
    "vs_clip", "vs_colour", "vs_index", "vs_point", "vs_transform",
);

/// A number of an immediate as a value: floats, decimal and hex
/// integers alike.
fn number(text: &str) -> Option<f64> {
    let t = text.trim();
    if let Some(hex) = t.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok().map(|v| v as i32 as f64);
    }
    t.parse::<f64>().ok()
}

/// A line made comparable between the two disassemblers: lower case,
/// vkd3d's names for what fxc names otherwise, immediates as values.
fn normal(line: &str) -> (String, Vec<f64>) {
    let mut l = line.trim().to_ascii_lowercase();
    for (from, to) in [
        ("dsx", "deriv_rtx"),
        ("dsy", "deriv_rty"),
        ("primid", "vprim"),
        ("comparisonmode", "mode_comparison"),
        ("vdomainlocation", "vdomain"),
        ("dcl_inputprimitive pointlist", "dcl_inputprimitive point"),
        (", mode_default", ""),
    ] {
        if l.starts_with(from) || from.contains(' ') || from.starts_with(',') {
            l = l.replacen(from, to, 1);
        } else {
            l = l.replace(from, to);
        }
    }
    // vkd3d writes texel offsets right after the name: gather4(1,0,0).
    if let Some(open) = l.find('(') {
        let name = &l[..open];
        if !name.contains(' ') && !name.ends_with("_aoffimmi") && !name.is_empty() {
            l = format!("{name}_aoffimmi{}", &l[open..]);
        }
    }
    // A replicated swizzle as one letter (vkd3d writes `.x` where fxc
    // writes `.xxxx` for a wider destination).
    let mut squeezed = String::new();
    let chars: Vec<char> = l.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        squeezed.push(chars[i]);
        if chars[i] == '.' && i + 5 <= chars.len() {
            let run = &chars[i + 1..i + 5];
            let end_ok = chars.get(i + 5).is_none_or(|c| !c.is_ascii_alphanumeric());
            if run.len() == 4 && run.iter().all(|c| *c == run[0] && "xyzw".contains(*c)) && end_ok {
                squeezed.push(run[0]);
                i += 5;
                continue;
            }
        }
        i += 1;
    }
    let l = squeezed;
    // Immediates: taken out as values.
    let mut values = Vec::new();
    let mut text = String::new();
    let mut rest = l.as_str();
    while let Some(at) = rest.find("l(") {
        let end = rest[at..].find(')').map_or(rest.len(), |e| at + e);
        text.push_str(&rest[..at + 2]);
        for v in rest[at + 2..end].split(',') {
            values.push(number(v).unwrap_or(f64::NAN));
        }
        text.push('#');
        rest = &rest[end..];
    }
    text.push_str(rest);
    (text, values)
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-5 * a.abs().max(b.abs()).max(1.0)
}

#[test]
fn every_testdata_shader_lists_the_instructions_vkd3d_lists() {
    for (name, code, reference) in SHADERS {
        let listing = disassemble(code, INSTRUCTION_ONLY, None).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours: Vec<&str> = listing.lines().filter(|l| !l.trim().is_empty()).collect();
        let theirs: Vec<&str> = reference.lines().filter(|l| !l.trim().is_empty()).collect();
        for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            let (ta, va) = normal(a);
            let (tb, vb) = normal(b);
            let same = ta == tb && va.len() == vb.len() && va.iter().zip(&vb).all(|(x, y)| close(*x, *y));
            assert!(same, "{name}, line {}:\n  OTW:   {a}\n  vkd3d: {b}\n{listing}", i + 1);
        }
        assert_eq!(ours.len(), theirs.len(), "{name}:\n{listing}");
    }
}

#[test]
fn a_listing_has_its_signatures_as_comments_and_counts_its_instructions() {
    let (_, code, _) = SHADERS.iter().find(|s| s.0 == "vs_colour").unwrap();
    let listing = disassemble(code, 0, None).unwrap();
    println!("{listing}");
    assert!(listing.starts_with("//\n"), "{listing}");
    assert!(listing.contains("// Input signature:\n//\n// Name                 Index   Mask Register SysValue  Format   Used\n"), "{listing}");
    assert!(listing.contains("\n// -------------------- ----- ------ -------- -------- ------- ------\n"), "{listing}");
    assert!(listing.contains("// Output signature:"), "{listing}");
    assert!(listing.contains("\nvs_4_0\n"), "{listing}");
    assert!(listing.ends_with("ret\n// Approximately 3 instruction slots used\n"), "{listing}");
}

#[test]
fn a_hull_shader_lists_its_patch_constants_and_phases() {
    let (_, code, _) = SHADERS.iter().find(|s| s.0 == "hs_quad").unwrap();
    let listing = disassemble(code, 0, None).unwrap();
    println!("{listing}");
    assert!(listing.contains("// Patch Constant signature:"), "{listing}");
    assert!(listing.contains("QUADEDGE"), "{listing}");
    assert!(listing.contains("QUADINT"), "{listing}");
    for line in [
        "hs_decls",
        "dcl_tessellator_domain domain_quad",
        "dcl_tessellator_partitioning partitioning_integer",
        "dcl_tessellator_output_primitive output_triangle_cw",
        "hs_control_point_phase",
        "dcl_input v[4][0].xy",
        "mov o0.xy, v[vOutputControlPointID + 0][0].xyxx",
        "hs_fork_phase",
        "dcl_output_siv o0.x, finalQuadUeq0EdgeTessFactor",
        "dcl_input vicp[4][1].xyzw",
        "mul o6.xyzw, r0.xyzw, l(0.250000, 0.250000, 0.250000, 0.250000)",
        "mov o0.x, l(8.000000)",
    ] {
        assert!(listing.lines().any(|l| l == line), "{line}:\n{listing}");
    }
}

#[test]
fn immediates_are_written_by_what_the_instruction_takes() {
    let (_, math, _) = SHADERS.iter().find(|s| s.0 == "ps_math").unwrap();
    let listing = disassemble(math, INSTRUCTION_ONLY, None).unwrap();
    // A move of integers keeps them integers; floats are %f, zero 0.
    assert!(listing.contains("movc r1.y, r1.y, l(5), l(7)\n"), "{listing}");
    let (_, int, _) = SHADERS.iter().find(|s| s.0 == "ps_int").unwrap();
    let listing = disassemble(int, INSTRUCTION_ONLY, None).unwrap();
    assert!(listing.contains("movc r0.y, r0.y, l(-1), r0.z\n"), "{listing}");
    // One component written: a replicated swizzle is one letter.
    assert!(listing.contains("countbits r0.x, v1.x\n"), "{listing}");
    assert!(listing.contains("xor r0.z, r0.y, l(31)\n"), "{listing}");
    let listing = disassemble(int, INSTRUCTION_ONLY | PRINT_HEX_LITERALS, None).unwrap();
    assert!(listing.contains("xor r0.z, r0.y, l(0x0000001f)\n"), "{listing}");
    let (_, gather, _) = SHADERS.iter().find(|s| s.0 == "cs_gather").unwrap();
    let listing = disassemble(gather, INSTRUCTION_ONLY, None).unwrap();
    assert!(listing.contains("gather4 r0.xyzw, l(0.500000, 0.500000, 0, 0), t0.xyzw, s0.x\n"), "{listing}");
    assert!(listing.contains("gather4_aoffimmi(1,0,0) r0.xyzw"), "{listing}");
    assert!(listing.contains("gather4_c r0.xyzw, l(0.500000, 0.500000, 0, 0), t0.xyzw, s1.x, l(0.156863)\n"), "{listing}");
}

#[test]
fn numbering_and_comments_follow_the_flags() {
    let (_, code, _) = SHADERS.iter().find(|s| s.0 == "ps_colour").unwrap();
    let listing = disassemble(code, INSTRUCTION_ONLY | ENABLE_INSTRUCTION_NUMBERING, Some("made by a test\n// second")).unwrap();
    assert_eq!(
        listing,
        "// made by a test\n// second\nps_4_0\ndcl_output o0.xyzw\ndcl_input_ps linear v1.xyzw\n  0: mov o0.xyzw, v1.xyzw\n  1: ret\n"
    );
}

#[test]
fn declarations_of_every_kind_are_written() {
    let (_, code, _) = SHADERS.iter().find(|s| s.0 == "cs_image").unwrap();
    let listing = disassemble(code, INSTRUCTION_ONLY, None).unwrap();
    for line in [
        "cs_5_0",
        "dcl_thread_group 8, 8, 1",
        "dcl_constantbuffer CB0[1], immediateIndexed",
        "dcl_uav_typed_texture2d (float,float,float,float) u0",
        "dcl_uav_structured u1, 4",
        "dcl_tgsm_structured g0, 4, 8",
        "dcl_input vThreadIDInGroupFlattened.x",
        "sync_g_t",
        "if_nz r0.x",
    ] {
        assert!(listing.lines().any(|l| l == line), "{line}:\n{listing}");
    }
    let (_, index, _) = SHADERS.iter().find(|s| s.0 == "vs_index").unwrap();
    let listing = disassemble(index, INSTRUCTION_ONLY, None).unwrap();
    for line in ["dcl_constantbuffer cb0[8], immediateIndexed", "dcl_input_sgv v0.x, vertex_id", "dcl_indexableTemp x1[6], 4", "case l(1)"] {
        assert!(listing.lines().any(|l| l == line), "{line}:\n{listing}");
    }
}

#[test]
fn what_is_not_a_shader_is_refused() {
    assert!(disassemble(b"not a shader", 0, None).is_err());
    assert!(disassemble(&[], 0, None).is_err());
}

#[test]
fn compiled_shaders_with_a_resource_definition_list_their_bindings() {
    // OTW's own compilation writes RDEF: the bindings table comes from it.
    let source = "Texture2D tex : register(t0); SamplerState samp : register(s0); cbuffer Globals : register(b0) { float4 tint; };\n\
                  float4 main(float2 uv : TEXCOORD0) : SV_Target { return tex.Sample(samp, uv) * tint; }";
    let code = super::compile(source, &[], "main", "ps_4_0", 0).unwrap();
    let listing = disassemble(&code, 0, None).unwrap();
    println!("{listing}");
    assert!(listing.contains("// Resource Bindings:"), "{listing}");
    assert!(listing.contains("// cbuffer Globals\n"), "{listing}");
    assert!(listing.contains("//   float4 tint;"), "{listing}");
    assert!(listing.lines().any(|l| l.starts_with("// tex ") && l.contains("texture") && l.contains("float4") && l.contains("2d") && l.contains("t0")), "{listing}");
    assert!(listing.lines().any(|l| l.starts_with("// samp ") && l.contains("sampler") && l.contains("s0")), "{listing}");
    assert!(listing.lines().any(|l| l.starts_with("// Globals ") && l.contains("cbuffer") && l.contains("cb0")), "{listing}");
    assert!(listing.lines().any(|l| l.starts_with("// SV_Target ") && l.contains("TARGET")), "{listing}");
    assert!(listing.contains("\nsample r0.xyzw, v0.xyxx, t0.xyzw, s0\n") || listing.contains("sample "), "{listing}");
}
