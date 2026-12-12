//! D3DDisassemble: a DXBC container written out as fxc writes it. The
//! signatures and resource bindings as comments, then the program token
//! by token: declarations (`dcl_*`, with their register, interpolation,
//! system value, resource dimension and return type), the hull shader's
//! phases, and the instructions with their modifiers (`_sat`, `_nz`,
//! `_aoffimmi(u,v,w)`, `_indexable(...)`) and operands (register file and
//! indices, relative addressing, write masks, swizzles, `-` and `|x|`,
//! immediates as floats or integers by what the instruction takes).
//!
//! It reads the raw tokens, not `d3d11::dxbc`'s decoded program: that
//! keeps what the interpreter needs and drops the rest (declarations'
//! details, a swizzle's form, an index's representation).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::Cell;

use super::reflect::{parse_rdef, BoundResource, CBuffer, Rdef, VarType};
use crate::win32::d3d11::dxbc::{container, Shader, SignatureElement};

/// D3D_DISASM_* flags the listing follows.
pub const ENABLE_INSTRUCTION_NUMBERING: u32 = 0x4;
pub const ENABLE_INSTRUCTION_OFFSET: u32 = 0x20;
pub const INSTRUCTION_ONLY: u32 = 0x40;
pub const PRINT_HEX_LITERALS: u32 = 0x80;

/// Instruction names by opcode (D3D10_SB_OPCODE_TYPE, D3D11_SB_...).
const NAMES: [&str; 218] = [
    "add", "and", "break", "breakc", "call", "callc", "case", "continue", "continuec", "cut", // 0
    "default", "deriv_rtx", "deriv_rty", "discard", "div", "dp2", "dp3", "dp4", "else", "emit", // 10
    "emit_then_cut", "endif", "endloop", "endswitch", "eq", "exp", "frc", "ftoi", "ftou", "ge", // 20
    "iadd", "if", "ieq", "ige", "ilt", "imad", "imax", "imin", "imul", "ine", // 30
    "ineg", "ishl", "ishr", "itof", "label", "ld", "ld_ms", "log", "loop", "lt", // 40
    "mad", "min", "max", "customdata", "mov", "movc", "mul", "ne", "nop", "not", // 50
    "or", "resinfo", "ret", "retc", "round_ne", "round_ni", "round_pi", "round_z", "rsq", "sample", // 60
    "sample_c", "sample_c_lz", "sample_l", "sample_d", "sample_b", "sqrt", "switch", "sincos", "udiv", "ult", // 70
    "uge", "umul", "umad", "umax", "umin", "ushr", "utof", "xor", "dcl_resource", "dcl_constantbuffer", // 80
    "dcl_sampler", "dcl_indexrange", "dcl_outputtopology", "dcl_inputprimitive", "dcl_maxout", "dcl_input", "dcl_input_sgv", "dcl_input_siv", "dcl_input_ps", "dcl_input_ps_sgv", // 90
    "dcl_input_ps_siv", "dcl_output", "dcl_output_sgv", "dcl_output_siv", "dcl_temps", "dcl_indexableTemp", "dcl_globalFlags", "reserved_107", "lod", "gather4", // 100
    "sample_pos", "sample_info", "reserved_112", "hs_decls", "hs_control_point_phase", "hs_fork_phase", "hs_join_phase", "emit_stream", "cut_stream", "emit_then_cut_stream", // 110
    "fcall", "bufinfo", "deriv_rtx_coarse", "deriv_rtx_fine", "deriv_rty_coarse", "deriv_rty_fine", "gather4_c", "gather4_po", "gather4_po_c", "rcp", // 120
    "f32tof16", "f16tof32", "uaddc", "usubb", "countbits", "firstbit_hi", "firstbit_lo", "firstbit_shi", "ubfe", "ibfe", // 130
    "bfi", "bfrev", "swapc", "dcl_stream", "dcl_function_body", "dcl_function_table", "dcl_interface", "dcl_input_control_point_count", "dcl_output_control_point_count", "dcl_tessellator_domain", // 140
    "dcl_tessellator_partitioning", "dcl_tessellator_output_primitive", "dcl_hs_max_tessfactor", "dcl_hs_fork_phase_instance_count", "dcl_hs_join_phase_instance_count", "dcl_thread_group", "dcl_uav_typed", "dcl_uav_raw", "dcl_uav_structured", "dcl_tgsm_raw", // 150
    "dcl_tgsm_structured", "dcl_resource_raw", "dcl_resource_structured", "ld_uav_typed", "store_uav_typed", "ld_raw", "store_raw", "ld_structured", "store_structured", "atomic_and", // 160
    "atomic_or", "atomic_xor", "atomic_cmp_store", "atomic_iadd", "atomic_imax", "atomic_imin", "atomic_umax", "atomic_umin", "imm_atomic_alloc", "imm_atomic_consume", // 170
    "imm_atomic_iadd", "imm_atomic_and", "imm_atomic_or", "imm_atomic_xor", "imm_atomic_exch", "imm_atomic_cmp_exch", "imm_atomic_imax", "imm_atomic_imin", "imm_atomic_umax", "imm_atomic_umin", // 180
    "sync", "dadd", "dmax", "dmin", "dmul", "deq", "dge", "dlt", "dne", "dmov", // 190
    "dmovc", "dtof", "ftod", "eval_snapped", "eval_sample_index", "eval_centroid", "dcl_gsinstances", "abort", "debug_break", "reserved_209", // 200
    "ddiv", "dfma", "drcp", "msad", "dtoi", "dtou", "itod", "utod", // 210
];

/// What an instruction's immediates are: floats, integers, doubles, or
/// either (a move: told by its bits).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Num {
    Float,
    Int,
    Double,
    Any,
}

/// The kind of immediates an opcode takes.
fn numbers(opcode: u16) -> Num {
    match opcode {
        0 | 11..=17 | 24..=29 | 47 | 49..=52 | 56 | 57 | 64..=75 | 77 | 108..=111 | 122..=129 | 130 | 203..=205 => Num::Float,
        191..=202 | 210..=214 => Num::Double,
        54 | 55 | 142 => Num::Any,
        _ => Num::Int,
    }
}

/// A listing of compiled code, as `D3DDisassemble` returns it: `flags`
/// are D3D_DISASM_*, `comments` go first.
pub fn disassemble(code: &[u8], flags: u32, comments: Option<&str>) -> Result<String, String> {
    let shader = Shader::parse(code)?;
    let mut rdef = None;
    let mut tokens = Vec::new();
    for (tag, data) in container(code)? {
        match &tag {
            b"RDEF" => rdef = parse_rdef(data).ok(),
            b"SHDR" | b"SHEX" => tokens = data.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
            _ => {}
        }
    }
    let mut out = String::new();
    if let Some(text) = comments {
        for line in text.lines() {
            if line.starts_with("//") {
                out.push_str(line);
            } else {
                out.push_str("// ");
                out.push_str(line);
            }
            out.push('\n');
        }
    }
    if flags & INSTRUCTION_ONLY == 0 {
        out.push_str("//\n");
        if let Some(rdef) = &rdef {
            buffers(&mut out, rdef);
            bindings(&mut out, rdef);
        }
        signature_table(&mut out, "Input signature", &shader.inputs, false);
        if !shader.patch.is_empty() {
            // A hull shader writes them, a domain shader reads them.
            let hull = (tokens.first().copied().unwrap_or(0) >> 16) == 3;
            signature_table(&mut out, "Patch Constant signature", &shader.patch, hull);
        }
        signature_table(&mut out, "Output signature", &shader.outputs, true);
    }
    let mut listing = Listing { out, flags, sm5: false, ops: 0, offset: 0, written: Cell::new(0) };
    listing.program(&tokens)?;
    if flags & INSTRUCTION_ONLY == 0 {
        listing.out.push_str(&format!("// Approximately {} instruction slots used\n", listing.ops));
    }
    Ok(listing.out)
}

/// `// cbuffer Name { type name; // Offset: Size: }` for each buffer.
fn buffers(out: &mut String, rdef: &Rdef) {
    let shown: Vec<&CBuffer> = rdef.cbuffers.iter().filter(|c| c.kind != 2).collect();
    if shown.is_empty() {
        return;
    }
    out.push_str("//\n// Buffer Definitions: \n//\n");
    for c in shown {
        let keyword = match c.kind {
            1 => "tbuffer",
            3 => "Resource bind info for",
            _ => "cbuffer",
        };
        out.push_str(&format!("// {keyword} {}\n// {{\n//\n", c.name));
        for v in &c.variables {
            let declaration = format!("{} {}{};", type_name(&v.ty), v.name, if v.ty.elements > 0 { format!("[{}]", v.ty.elements) } else { String::new() });
            let unused = if v.flags & 2 == 0 && c.kind != 3 { " [unused]" } else { "" };
            if c.kind == 3 {
                out.push_str(&format!("//   {declaration:<36}// Offset: {:>4}\n", v.offset));
            } else {
                out.push_str(&format!("//   {declaration:<36}// Offset: {:>4} Size: {:>5}{unused}\n", v.offset, v.size));
            }
        }
        out.push_str("//\n// }\n//\n");
    }
}

/// A variable's type in HLSL: `float4x4`, `uint2`, a struct's name.
fn type_name(ty: &VarType) -> String {
    if let Some(name) = &ty.name {
        return name.clone();
    }
    let base = match ty.kind {
        0 => "void",
        1 => "bool",
        2 => "int",
        3 => "float",
        19 => "uint",
        20 => "uint8",
        39 => "double",
        _ => "struct",
    };
    match ty.class {
        0 => base.to_string(),
        1 => format!("{base}{}", ty.columns),
        2 | 3 => format!("{base}{}x{}", ty.rows, ty.columns),
        _ => base.to_string(),
    }
}

/// The resource bindings table.
fn bindings(out: &mut String, rdef: &Rdef) {
    if rdef.bindings.is_empty() {
        return;
    }
    out.push_str("//\n// Resource Bindings:\n//\n");
    out.push_str("// Name                                 Type  Format         Dim      HLSL Bind  Count\n");
    out.push_str("// ------------------------------ ---------- ------- ----------- -------------- ------\n");
    for b in &rdef.bindings {
        out.push_str(&format!(
            "// {:<30} {:>10} {:>7} {:>11} {:>14} {:>6} \n",
            b.name,
            binding_type(b),
            binding_format(b),
            binding_dimension(b),
            format!("{}{}", binding_register(b), b.bind_point),
            b.bind_count
        ));
    }
    out.push_str("//\n");
}

fn binding_type(b: &BoundResource) -> &'static str {
    match b.input_type {
        0 => "cbuffer",
        1 => "tbuffer",
        2 | 5 | 7 => "texture",
        3 => "sampler",
        9 => "append",
        10 => "consume",
        4 | 6 | 8 | 11 => "UAV",
        12 => "UAV",
        _ => "unknown",
    }
}

fn binding_format(b: &BoundResource) -> String {
    match b.input_type {
        5 | 6 | 9 | 10 | 11 => "struct".into(),
        7 | 8 => "byte".into(),
        2 | 4 => {
            let base = match b.return_type {
                1 => "unorm",
                2 => "snorm",
                3 => "sint",
                4 => "uint",
                5 => "float",
                7 => "double",
                _ => "mixed",
            };
            let count = ((b.flags >> 2) & 3) + 1;
            if count > 1 {
                format!("{base}{count}")
            } else {
                base.into()
            }
        }
        _ => "NA".into(),
    }
}

fn binding_dimension(b: &BoundResource) -> &'static str {
    if matches!(b.input_type, 0 | 3) {
        return "NA";
    }
    match b.dimension {
        1 | 11 => "buf",
        2 => "1d",
        3 => "1darray",
        4 => "2d",
        5 => "2darray",
        6 => "2dMS",
        7 => "2dMSarray",
        8 => "3d",
        9 => "cube",
        10 => "cubearray",
        _ => "NA",
    }
}

fn binding_register(b: &BoundResource) -> &'static str {
    match b.input_type {
        0 => "cb",
        3 => "s",
        4 | 6 | 8 | 9 | 10 | 11 | 12 => "u",
        _ => "t",
    }
}

/// A signature as fxc's table. `written`: an output's used mask holds
/// the components not always written.
fn signature_table(out: &mut String, title: &str, elements: &[SignatureElement], written: bool) {
    out.push_str(&format!("//\n// {title}:\n//\n"));
    out.push_str("// Name                 Index   Mask Register SysValue  Format   Used\n");
    out.push_str("// -------------------- ----- ------ -------- -------- ------- ------\n");
    for e in elements {
        let used = if written { e.mask & !e.used_mask } else { e.used_mask };
        let register = if e.register == u32::MAX { "N/A".to_string() } else { e.register.to_string() };
        let line = format!(
            "// {:<20} {:>5}   {} {:>8} {:>8} {:>7}   {}",
            e.name,
            e.semantic_index,
            positional(e.mask),
            register,
            system_value(e),
            match e.component_type {
                1 => "uint",
                2 => "int",
                3 => "float",
                _ => "unknown",
            },
            positional(used)
        );
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.push_str("//\n");
}

/// A mask by position: `xy  `, `  zw`.
fn positional(mask: u8) -> String {
    (0..4).map(|i| if mask & (1 << i) != 0 { b"xyzw"[i] as char } else { ' ' }).collect()
}

/// A signature element's system value as fxc's table names it.
fn system_value(e: &SignatureElement) -> &'static str {
    match e.system_value {
        1 => "POS",
        2 => "CLIPDST",
        3 => "CULLDST",
        4 => "RTINDEX",
        5 => "VPINDEX",
        6 => "VERTID",
        7 => "PRIMID",
        8 => "INSTID",
        9 => "FFACE",
        10 => "SAMPLE",
        11 => "QUADEDGE",
        12 => "QUADINT",
        13 => "TRIEDGE",
        14 => "TRIINT",
        15 => "LINEDET",
        16 => "LINEDEN",
        64 => "TARGET",
        65 => "DEPTH",
        66 => "COVERAGE",
        67 => "DEPTHGE",
        68 => "DEPTHLE",
        _ => {
            let name = e.name.to_ascii_uppercase();
            if name == "SV_TARGET" {
                "TARGET"
            } else if name == "SV_DEPTH" {
                "DEPTH"
            } else if name == "SV_COVERAGE" {
                "COVERAGE"
            } else {
                "NONE"
            }
        }
    }
}

/// A system value in a declaration (D3D10_SB_NAME).
fn sb_name(value: u32) -> String {
    let name = match value {
        0 => "undefined",
        1 => "position",
        2 => "clip_distance",
        3 => "cull_distance",
        4 => "rendertarget_array_index",
        5 => "viewport_array_index",
        6 => "vertex_id",
        7 => "primitive_id",
        8 => "instance_id",
        9 => "is_front_face",
        10 => "sampleIndex",
        11 => "finalQuadUeq0EdgeTessFactor",
        12 => "finalQuadVeq0EdgeTessFactor",
        13 => "finalQuadUeq1EdgeTessFactor",
        14 => "finalQuadVeq1EdgeTessFactor",
        15 => "finalQuadUInsideTessFactor",
        16 => "finalQuadVInsideTessFactor",
        17 => "finalTriUeq0EdgeTessFactor",
        18 => "finalTriVeq0EdgeTessFactor",
        19 => "finalTriWeq0EdgeTessFactor",
        20 => "finalTriInsideTessFactor",
        21 => "finalLineDetailTessFactor",
        22 => "finalLineDensityTessFactor",
        other => return format!("unknown_{other}"),
    };
    name.into()
}

/// A resource's dimension (D3D10_SB_RESOURCE_DIMENSION).
fn resource_dimension(value: u32) -> String {
    let name = match value {
        1 => "buffer",
        2 => "texture1d",
        3 => "texture2d",
        4 => "texture2dms",
        5 => "texture3d",
        6 => "texturecube",
        7 => "texture1darray",
        8 => "texture2darray",
        9 => "texture2dmsarray",
        10 => "texturecubearray",
        11 => "raw_buffer",
        12 => "structured_buffer",
        other => return format!("unknown_{other}"),
    };
    name.into()
}

/// Four return types, four bits each: `(float,float,float,float)`.
fn return_types(token: u32) -> String {
    let names: Vec<&str> = (0..4)
        .map(|i| match (token >> (4 * i)) & 0xF {
            1 => "unorm",
            2 => "snorm",
            3 => "sint",
            4 => "uint",
            5 => "float",
            6 => "mixed",
            7 => "double",
            8 => "continued",
            9 => "unused",
            _ => "unknown",
        })
        .collect();
    format!("({})", names.join(","))
}

/// The letters of a mask: `xyz`.
fn mask_letters(mask: u32) -> String {
    (0..4).filter(|i| mask & (1 << i) != 0).map(|i| b"xyzw"[i] as char).collect()
}

/// A float as fxc writes one: `%f`, and a plain `0`.
fn float(bits: u32) -> String {
    let value = f32::from_bits(bits);
    if bits == 0 {
        "0".into()
    } else if value.is_nan() {
        format!("0x{bits:08x}")
    } else if value.is_infinite() {
        if value > 0.0 { "inf".into() } else { "-inf".into() }
    } else {
        format!("{value:.6}")
    }
}

/// An integer: signed while small, hex past that.
fn integer(bits: u32) -> String {
    let value = bits as i32;
    if (-0x10000..0x10000).contains(&value) {
        value.to_string()
    } else {
        format!("0x{bits:08x}")
    }
}

/// Whether bits a move copies are more likely a float than an integer:
/// a normal float's exponent, not one of all ones (-1 and other small
/// negative integers).
fn looks_float(bits: u32) -> bool {
    let exponent = (bits >> 23) & 0xFF;
    exponent != 0 && exponent != 0xFF
}

struct Cursor<'a> {
    tokens: &'a [u32],
    at: usize,
}

impl Cursor<'_> {
    fn next(&mut self) -> Result<u32, String> {
        let token = *self.tokens.get(self.at).ok_or("DXBC: operand runs past its instruction")?;
        self.at += 1;
        Ok(token)
    }

    fn done(&self) -> bool {
        self.at >= self.tokens.len()
    }
}

struct Listing {
    out: String,
    flags: u32,
    sm5: bool,
    /// Instructions written (not declarations).
    ops: u32,
    /// The instruction's offset in the program, in tokens.
    offset: usize,
    /// Components the instruction's destinations write: a replicated
    /// swizzle of an instruction writing one is written as one letter
    /// (`mul r0.x, r0.y, ...`), of one writing more in full (`v0.yyyy`).
    written: Cell<u32>,
}

impl Listing {
    fn program(&mut self, tokens: &[u32]) -> Result<(), String> {
        let version = *tokens.first().ok_or("DXBC: empty program")?;
        let stage = match version >> 16 {
            0 => "ps",
            1 => "vs",
            2 => "gs",
            3 => "hs",
            4 => "ds",
            5 => "cs",
            other => return Err(format!("DXBC: unknown program type {other}")),
        };
        let (major, minor) = ((version >> 4) & 0xF, version & 0xF);
        self.sm5 = major >= 5;
        self.out.push_str(&format!("{stage}_{major}_{minor}\n"));
        let length = (*tokens.get(1).ok_or("DXBC: no program length")? as usize).min(tokens.len());
        let mut at = 2.min(length);
        while at < length {
            let token = tokens[at];
            let opcode = (token & 0x7FF) as u16;
            let size = if opcode == 53 {
                *tokens.get(at + 1).ok_or("DXBC: truncated custom data")? as usize
            } else {
                ((token >> 24) & 0x7F) as usize
            };
            if size == 0 || at + size > length {
                return Err(format!("DXBC: bad length {size} of opcode {opcode}"));
            }
            self.offset = at;
            self.instruction(&tokens[at..at + size])?;
            at += size;
        }
        Ok(())
    }

    /// A line of the listing: an instruction is numbered (and its offset
    /// shown) when the flags ask, a declaration not.
    fn line(&mut self, text: &str, counted: bool) {
        if counted {
            if self.flags & ENABLE_INSTRUCTION_NUMBERING != 0 {
                self.out.push_str(&format!("{:>3}: ", self.ops));
            }
            if self.flags & ENABLE_INSTRUCTION_OFFSET != 0 {
                self.out.push_str(&format!("0x{:08x}: ", self.offset * 4));
            }
            self.ops += 1;
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn instruction(&mut self, body: &[u32]) -> Result<(), String> {
        let token = body[0];
        let opcode = (token & 0x7FF) as u16;
        if opcode == 53 {
            self.custom_data(token, &body[2..]);
            return Ok(());
        }
        let name = *NAMES.get(opcode as usize).ok_or_else(|| format!("DXBC: unknown opcode {opcode}"))?;
        let mut cursor = Cursor { tokens: body, at: 1 };
        // Extended opcode tokens: texel offsets, a resource's dimension
        // and stride, its return type.
        let mut offsets = None;
        let mut dimension = None;
        let mut returns = None;
        let mut extended = token & 0x8000_0000 != 0;
        while extended {
            let ext = cursor.next()?;
            match ext & 0x3F {
                1 => {
                    let signed = |shift: u32| (((ext >> shift) & 0xF) as i8) << 4 >> 4;
                    offsets = Some([signed(9), signed(13), signed(17)]);
                }
                2 => dimension = Some(((ext >> 6) & 0x1F, (ext >> 11) & 0xFFF)),
                3 => returns = Some(ext >> 6),
                _ => {}
            }
            extended = ext & 0x8000_0000 != 0;
        }
        if let Some(text) = self.declaration(opcode, name, token, &mut cursor)? {
            self.line(&text, false);
            return Ok(());
        }
        let mut text = name.to_string();
        match opcode {
            // Conditionals: _nz or _z.
            3 | 5 | 8 | 13 | 31 | 63 => text.push_str(if token & (1 << 18) != 0 { "_nz" } else { "_z" }),
            // sync's kind.
            190 => {
                if token & (1 << 14) != 0 {
                    text.push_str("_uglobal");
                }
                if token & (1 << 13) != 0 {
                    text.push_str("_ugroup");
                }
                if token & (1 << 12) != 0 {
                    text.push_str("_g");
                }
                if token & (1 << 11) != 0 {
                    text.push_str("_t");
                }
            }
            _ => {}
        }
        if let Some([u, v, w]) = offsets {
            text.push_str(&format!("_aoffimmi({u},{v},{w})"));
        }
        if let Some((dim, stride)) = dimension {
            if stride != 0 {
                text.push_str(&format!("_indexable({}, stride={stride})", resource_dimension(dim)));
            } else {
                text.push_str(&format!("_indexable({})", resource_dimension(dim)));
            }
        }
        if let Some(r) = returns {
            text.push_str(&return_types(r));
        }
        match opcode {
            61 => text.push_str(match (token >> 11) & 3 {
                1 => "_rcpFloat",
                2 => "_uint",
                _ => "",
            }),
            111 if token & (1 << 11) != 0 => text.push_str("_uint"),
            _ => {}
        }
        if token & (1 << 13) != 0 && !matches!(opcode, 190 | 61 | 111) {
            text.push_str("_sat");
        }
        let precise = (token >> 19) & 0xF;
        if self.sm5 && precise != 0 && !matches!(opcode, 3 | 5 | 8 | 13 | 31 | 63 | 190) {
            text.push_str(&format!(" [precise({})]", mask_letters(precise)));
        }
        let mut operands = Vec::new();
        if opcode == 120 {
            // fcall: its call site, then the interface.
            let _site = cursor.next()?;
        }
        let kind = numbers(opcode);
        self.written.set(0);
        while !cursor.done() {
            operands.push(self.operand(&mut cursor, kind)?);
        }
        if !operands.is_empty() {
            text.push(' ');
            text.push_str(&operands.join(", "));
        }
        let counted = !matches!(opcode, 113..=116);
        self.line(&text, counted);
        Ok(())
    }

    /// Custom data: the immediate constant buffer, as fxc writes it.
    fn custom_data(&mut self, token: u32, data: &[u32]) {
        if token >> 11 != 3 {
            self.line(&format!("// custom data, class {}, {} dwords", token >> 11, data.len()), false);
            return;
        }
        let rows: Vec<String> = data
            .chunks(4)
            .map(|c| {
                let values: Vec<String> = c.iter().map(|&v| self.immediate(v, Num::Any)).collect();
                format!("{{ {}}}", values.join(", "))
            })
            .collect();
        let indent = " ".repeat("dcl_immediateConstantBuffer { ".len());
        self.line(&format!("dcl_immediateConstantBuffer {{ {} }}", rows.join(&format!(",\n{indent}"))), false);
    }

    /// A declaration's text, or None for an instruction.
    fn declaration(&mut self, opcode: u16, name: &str, token: u32, c: &mut Cursor) -> Result<Option<String>, String> {
        let text = match opcode {
            // dcl_resource: dimension (and samples), register, return types.
            88 => {
                let dim = (token >> 11) & 0x1F;
                let mut text = format!("dcl_resource_{}", resource_dimension(dim));
                if matches!(dim, 4 | 9) {
                    text.push_str(&format!("({})", (token >> 16) & 0x7F));
                }
                let register = self.operand(c, Num::Int)?;
                let returns = return_types(c.next()?);
                format!("{text} {returns} {register}")
            }
            89 => {
                let register = self.operand(c, Num::Int)?;
                // CB0[size]: no swizzle.
                let register = register.rfind(']').map_or(register.clone(), |end| register[..=end].to_string());
                let register = if self.sm5 { register.replacen("cb", "CB", 1) } else { register };
                let access = if token & (1 << 11) != 0 { "dynamicIndexed" } else { "immediateIndexed" };
                format!("{name} {register}, {access}")
            }
            90 => {
                let register = self.operand(c, Num::Int)?;
                let mode = match (token >> 11) & 0xF {
                    1 => "mode_comparison",
                    2 => "mode_mono",
                    _ => "mode_default",
                };
                format!("{name} {register}, {mode}")
            }
            91 => {
                let register = self.operand(c, Num::Int)?;
                format!("{name} {register} {}", c.next()?)
            }
            92 => {
                let topology = match (token >> 11) & 0x7F {
                    1 => "pointlist",
                    2 => "linelist",
                    3 => "linestrip",
                    4 => "trianglelist",
                    5 => "trianglestrip",
                    10 => "linelist_adj",
                    11 => "linestrip_adj",
                    12 => "trianglelist_adj",
                    13 => "trianglestrip_adj",
                    _ => "undefined",
                };
                format!("{name} {topology}")
            }
            93 => {
                let primitive = match (token >> 11) & 0x3F {
                    1 => "point".to_string(),
                    2 => "line".into(),
                    3 => "triangle".into(),
                    6 => "lineadj".into(),
                    7 => "triangleadj".into(),
                    n @ 8..=39 => format!("patch{}", n - 7),
                    _ => "undefined".into(),
                };
                format!("{name} {primitive}")
            }
            94 | 104 => format!("{name} {}", c.next()?),
            147 | 148 => format!("{name} {}", (token >> 11) & 0x3F),
            95 | 101 | 143 | 157 | 161 => {
                let register = self.operand(c, Num::Int)?;
                let glc = if opcode == 157 && token & (1 << 16) != 0 { "_glc" } else { "" };
                format!("{name}{glc} {register}")
            }
            96 | 97 | 102 | 103 => {
                let register = self.operand(c, Num::Int)?;
                format!("{name} {register}, {}", sb_name(c.next()?))
            }
            98..=100 => {
                let mode = match (token >> 11) & 0xF {
                    1 => "constant",
                    2 => "linear",
                    3 => "linear centroid",
                    4 => "linear noperspective",
                    5 => "linear noperspective centroid",
                    6 => "linear sample",
                    7 => "linear noperspective sample",
                    _ => "",
                };
                let register = self.operand(c, Num::Int)?;
                let mode = if mode.is_empty() { String::new() } else { format!("{mode} ") };
                if opcode == 98 {
                    format!("{name} {mode}{register}")
                } else {
                    format!("{name} {mode}{register}, {}", sb_name(c.next()?))
                }
            }
            105 => {
                let (register, size, components) = (c.next()?, c.next()?, c.next()?);
                format!("{name} x{register}[{size}], {components}")
            }
            106 => {
                let names = [
                    "refactoringAllowed",
                    "enableDoublePrecisionFloatOps",
                    "forceEarlyDepthStencil",
                    "enableRawAndStructuredBuffers",
                    "skipOptimization",
                    "enableMinimumPrecision",
                    "enable11_1DoubleExtensions",
                    "enable11_1ShaderExtensions",
                ];
                let set: Vec<&str> = names.iter().enumerate().filter(|(i, _)| token & (1 << (11 + i)) != 0).map(|(_, n)| *n).collect();
                format!("{name} {}", set.join(" | "))
            }
            107 | 112 => return Ok(Some(name.to_string())),
            144 => format!("{name} fb{}", c.next()?),
            145 => {
                let (table, count) = (c.next()?, c.next()?);
                let bodies = (0..count).map(|_| c.next().map(|b| format!("fb{b}"))).collect::<Result<Vec<_>, String>>()?;
                format!("{name} ft{table} = {{{}}}", bodies.join(", "))
            }
            146 => {
                let (slot, sites, counts) = (c.next()?, c.next()?, c.next()?);
                let tables = (0..counts & 0xFFFF).map(|_| c.next().map(|t| format!("ft{t}"))).collect::<Result<Vec<_>, String>>()?;
                let dynamic = if token & (1 << 11) != 0 { "_dynamicindexed" } else { "" };
                format!("{name}{dynamic} fp{slot}[{}][{sites}] = {{{}}}", (counts >> 16).max(1), tables.join(", "))
            }
            149 => {
                let domain = match (token >> 11) & 3 {
                    1 => "domain_isoline",
                    2 => "domain_tri",
                    3 => "domain_quad",
                    _ => "domain_undefined",
                };
                format!("{name} {domain}")
            }
            150 => {
                let partitioning = match (token >> 11) & 7 {
                    1 => "partitioning_integer",
                    2 => "partitioning_pow2",
                    3 => "partitioning_fractional_odd",
                    4 => "partitioning_fractional_even",
                    _ => "partitioning_undefined",
                };
                format!("{name} {partitioning}")
            }
            151 => {
                let primitive = match (token >> 11) & 7 {
                    1 => "output_point",
                    2 => "output_line",
                    3 => "output_triangle_cw",
                    4 => "output_triangle_ccw",
                    _ => "output_undefined",
                };
                format!("{name} {primitive}")
            }
            152 => format!("{name} l({})", float(c.next()?)),
            153 | 154 | 206 => format!("{name} {}", c.next()?),
            155 => format!("{name} {}, {}, {}", c.next()?, c.next()?, c.next()?),
            156 => {
                let dim = resource_dimension((token >> 11) & 0x1F);
                let glc = if token & (1 << 16) != 0 { "_glc" } else { "" };
                let register = self.operand(c, Num::Int)?;
                let returns = return_types(c.next()?);
                format!("{name}_{dim}{glc} {returns} {register}")
            }
            158 => {
                let glc = if token & (1 << 16) != 0 { "_glc" } else { "" };
                let opc = if token & (1 << 23) != 0 { "_opc" } else { "" };
                let register = self.operand(c, Num::Int)?;
                format!("{name}{glc}{opc} {register}, {}", c.next()?)
            }
            159 | 162 => {
                let register = self.operand(c, Num::Int)?;
                format!("{name} {register}, {}", c.next()?)
            }
            160 => {
                let register = self.operand(c, Num::Int)?;
                format!("{name} {register}, {}, {}", c.next()?, c.next()?)
            }
            _ => return Ok(None),
        };
        Ok(Some(text))
    }

    /// An immediate value as the instruction takes it.
    fn immediate(&self, bits: u32, kind: Num) -> String {
        if self.flags & PRINT_HEX_LITERALS != 0 {
            return format!("0x{bits:08x}");
        }
        match kind {
            Num::Float => float(bits),
            Num::Int | Num::Double => integer(bits),
            Num::Any => {
                if looks_float(bits) {
                    float(bits)
                } else {
                    integer(bits)
                }
            }
        }
    }

    /// One operand: register (or immediate), its indices, its mask or
    /// swizzle and its modifiers.
    fn operand(&self, c: &mut Cursor, kind: Num) -> Result<String, String> {
        let token = c.next()?;
        let components = token & 3;
        let file = (token >> 12) & 0xFF;
        let dims = ((token >> 20) & 3) as usize;
        let mut modifier = 0;
        let mut precision = 0;
        let mut extended = token & 0x8000_0000 != 0;
        while extended {
            let ext = c.next()?;
            if ext & 0x3F == 1 {
                modifier = (ext >> 6) & 0xFF;
                precision = (ext >> 14) & 7;
            }
            extended = ext & 0x8000_0000 != 0;
        }
        let selection = match components {
            2 => match (token >> 2) & 3 {
                0 => {
                    let mask = (token >> 4) & 0xF;
                    self.written.set(self.written.get() | mask);
                    if mask == 0 { String::new() } else { format!(".{}", mask_letters(mask)) }
                }
                1 => {
                    let letters: String = (0..4).map(|i| b"xyzw"[((token >> (4 + 2 * i)) & 3) as usize] as char).collect();
                    let replicated = letters.chars().all(|c| Some(c) == letters.chars().next());
                    if replicated && self.written.get().count_ones() <= 1 {
                        format!(".{}", &letters[..1])
                    } else {
                        format!(".{letters}")
                    }
                }
                _ => format!(".{}", b"xyzw"[((token >> 4) & 3) as usize] as char),
            },
            3 => return Err("DXBC: operands of N components are not supported".into()),
            _ => String::new(),
        };
        let mut text = match file {
            4 => {
                let count = if components == 2 { 4 } else { 1 };
                let values = (0..count).map(|_| c.next().map(|v| self.immediate(v, kind))).collect::<Result<Vec<_>, String>>()?;
                format!("l({})", values.join(", "))
            }
            5 => {
                let count = if components == 2 { 2 } else { 1 };
                let mut values = Vec::new();
                for _ in 0..count {
                    let (low, high) = (c.next()? as u64, c.next()? as u64);
                    let bits = high << 32 | low;
                    values.push(if self.flags & PRINT_HEX_LITERALS != 0 { format!("0x{bits:016x}") } else { format!("{:.6}", f64::from_bits(bits)) });
                }
                format!("d({})", values.join(", "))
            }
            _ => {
                let mut indices = Vec::new();
                for dim in 0..dims {
                    indices.push(self.index(c, (token >> (22 + 3 * dim)) & 7)?);
                }
                register_name(file, &indices)
            }
        };
        if !matches!(file, 4 | 5) {
            text.push_str(&selection);
        }
        if precision != 0 {
            let name = match precision {
                1 => "min16f",
                2 => "min2_8f",
                4 => "min16i",
                5 => "min16u",
                _ => "min",
            };
            text = format!("{text} {{{name}}}");
        }
        Ok(match modifier {
            1 => format!("-{text}"),
            2 => format!("|{text}|"),
            3 => format!("-|{text}|"),
            _ => text,
        })
    }

    /// An index: immediate, relative to a register, or both.
    fn index(&self, c: &mut Cursor, representation: u32) -> Result<String, String> {
        Ok(match representation {
            0 => c.next()?.to_string(),
            1 => {
                let high = c.next()? as u64;
                (high << 32 | c.next()? as u64).to_string()
            }
            2..=4 => {
                let base = match representation {
                    3 => c.next()? as u64,
                    4 => {
                        let high = c.next()? as u64;
                        high << 32 | c.next()? as u64
                    }
                    _ => 0,
                };
                let register = self.operand(c, Num::Int)?;
                format!("{register} + {base}")
            }
            other => return Err(format!("DXBC: index representation {other}")),
        })
    }
}

/// A register's name with its indices: `r0`, `cb0[4]`, `v[2][1]`,
/// `vicp[0][1]`, `x1[r0.x + 2]`, `vPrim`.
fn register_name(file: u32, indices: &[String]) -> String {
    let named = |name: &str| format!("{name}{}", indices.iter().map(|i| format!("[{i}]")).collect::<String>());
    let numbered = |prefix: &str| match indices.split_first() {
        Some((first, rest)) if !first.contains(' ') => format!("{prefix}{first}{}", rest.iter().map(|i| format!("[{i}]")).collect::<String>()),
        _ => named(prefix),
    };
    match file {
        0 => numbered("r"),
        1 if indices.len() == 2 => named("v"),
        1 => numbered("v"),
        2 if indices.len() == 2 => named("o"),
        2 => numbered("o"),
        3 => numbered("x"),
        6 => numbered("s"),
        7 => numbered("t"),
        8 => numbered("cb"),
        9 => named("icb"),
        10 => numbered("l"),
        11 => "vPrim".into(),
        12 => "oDepth".into(),
        13 => "null".into(),
        14 => "rasterizer".into(),
        15 => "oMask".into(),
        16 => numbered("m"),
        17 => numbered("fb"),
        18 => numbered("ft"),
        19 => numbered("fp"),
        20 => numbered("fi"),
        21 => numbered("fo"),
        22 => "vOutputControlPointID".into(),
        23 => "vForkInstanceID".into(),
        24 => "vJoinInstanceID".into(),
        25 => named("vicp"),
        26 => named("vocp"),
        27 => numbered("vpc"),
        28 => "vDomain".into(),
        29 => named("this"),
        30 => numbered("u"),
        31 => numbered("g"),
        32 => "vThreadID".into(),
        33 => "vThreadGroupID".into(),
        34 => "vThreadIDInGroup".into(),
        35 => "vCoverage".into(),
        36 => "vThreadIDInGroupFlattened".into(),
        37 => "vGSInstanceID".into(),
        38 => "oDepthGE".into(),
        39 => "oDepthLE".into(),
        40 => "vCycleCounter".into(),
        other => named(&format!("file{other}")),
    }
}
