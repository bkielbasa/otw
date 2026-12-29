//! The instructions of a quad's run that compute values or read and
//! write memory (everything but flow): what `execute_quad` runs of an
//! instruction its plan does not take, and what a straight run
//! (`straight`) runs of one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{
    decode::{file, op, Instruction, Operand},
    exec::{access, atomic_op, b, bfi, bit_extract, byte_address, dot, f, f16_to_f32, f32_to_f16, float1, float2, int1, int2},
    Lod,
};
use super::{gradient, map1, map2, map3, Lanes, Machine};

impl Machine<'_> {
    /// Run `ins` (its operands `ops`) for the lanes of the mask, when it
    /// is an instruction of this kind: false for flow (and opcodes a quad
    /// does not run), which `execute_quad` does itself.
    pub(super) fn data(&mut self, ins: Instruction, ops: &[Operand]) -> bool {
        let m = self;
        let program = m.program;
        let sat = ins.saturate;
        let opcode = ins.opcode;
        match opcode {
            op::MOV | op::EVAL_SNAPPED | op::EVAL_SAMPLE_INDEX | op::EVAL_CENTROID => {
                let v = m.src(&ops[1], false);
                m.write(&ops[0], v, sat);
            }
            op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE => {
                let (x, y) = (m.src(&ops[1], false), m.src(&ops[2], false));
                let v = map2(x, y, |x, y| float2(opcode, x, y));
                m.write(&ops[0], v, sat);
            }
            op::MAD => {
                let (x, y, z) = (m.src(&ops[1], false), m.src(&ops[2], false), m.src(&ops[3], false));
                m.write(&ops[0], map3(x, y, z, |x, y, z| b(f(x) * f(y) + f(z))), sat);
            }
            op::DP2 | op::DP3 | op::DP4 => {
                let n = (opcode - op::DP2 + 2) as usize;
                let (x, y) = (m.srcf(&ops[1]), m.srcf(&ops[2]));
                let v: Lanes = core::array::from_fn(|l| [dot(x[l], y[l], n); 4]);
                m.write(&ops[0], v, sat);
            }
            op::FRC | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z => {
                let v = map1(m.src(&ops[1], false), |x| float1(opcode, x));
                m.write(&ops[0], v, sat);
            }
            op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE => {
                let value = m.srcf(&ops[1]);
                let along_x = matches!(opcode, op::DERIV_RTX | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE);
                let coarse = matches!(opcode, op::DERIV_RTX_COARSE | op::DERIV_RTY_COARSE);
                m.note_derivative();
                let v: Lanes = core::array::from_fn(|l| {
                    if !m.derivatives {
                        return [0; 4];
                    }
                    let (dx, dy) = gradient(&value, l, coarse, m.q.y_up);
                    if along_x { dx } else { dy }.map(b)
                });
                m.write(&ops[0], v, sat);
            }
            op::SINCOS => {
                let x = m.srcf(&ops[2]);
                m.write(&ops[0], x.map(|r| r.map(|x| b(x.sin()))), sat);
                m.write(&ops[1], x.map(|r| r.map(|x| b(x.cos()))), sat);
            }
            op::MOVC => {
                let (c, x, y) = (m.src(&ops[1], true), m.src(&ops[2], false), m.src(&ops[3], false));
                m.write(&ops[0], map3(c, x, y, |c, x, y| if c != 0 { x } else { y }), sat);
            }
            op::SWAPC => {
                let (c, x, y) = (m.src(&ops[2], true), m.src(&ops[3], false), m.src(&ops[4], false));
                let first = map3(c, x, y, |c, x, y| if c != 0 { y } else { x });
                let second = map3(c, x, y, |c, x, y| if c != 0 { x } else { y });
                m.write(&ops[0], first, sat);
                m.write(&ops[1], second, sat);
            }
            op::IADD | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN | op::UMAX | op::IEQ
            | op::INE | op::ILT | op::IGE | op::ULT | op::UGE => {
                let (x, y) = (m.src(&ops[1], true), m.src(&ops[2], true));
                let v = map2(x, y, |x, y| int2(opcode, x, y));
                m.write(&ops[0], v, false);
            }
            op::IMAD | op::UMAD => {
                let (x, y, z) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true));
                m.write(&ops[0], map3(x, y, z, |x, y, z| x.wrapping_mul(y).wrapping_add(z)), false);
            }
            op::IMUL | op::UMUL => {
                let (x, y) = (m.src(&ops[2], true), m.src(&ops[3], true));
                let product = |x: u32, y: u32| {
                    if opcode == op::IMUL {
                        (i64::from(x as i32) * i64::from(y as i32)) as u64
                    } else {
                        u64::from(x) * u64::from(y)
                    }
                };
                let high = map2(x, y, |x, y| (product(x, y) >> 32) as u32);
                let low = map2(x, y, |x, y| product(x, y) as u32);
                m.write(&ops[0], high, false);
                m.write(&ops[1], low, false);
            }
            op::UDIV => {
                let (x, y) = (m.src(&ops[2], true), m.src(&ops[3], true));
                let quotient = map2(x, y, |x, y| x.checked_div(y).unwrap_or(u32::MAX));
                let remainder = map2(x, y, |x, y| x.checked_rem(y).unwrap_or(u32::MAX));
                m.write(&ops[0], quotient, false);
                m.write(&ops[1], remainder, false);
            }
            op::UADDC | op::USUBB => {
                let (x, y) = (m.src(&ops[2], true), m.src(&ops[3], true));
                let (result, carry) = if opcode == op::UADDC {
                    (map2(x, y, u32::wrapping_add), map2(x, y, |x, y| u32::from(x.checked_add(y).is_none())))
                } else {
                    (map2(x, y, u32::wrapping_sub), map2(x, y, |x, y| u32::from(x < y)))
                };
                m.write(&ops[0], result, false);
                m.write(&ops[1], carry, false);
            }
            op::INEG | op::NOT | op::COUNTBITS | op::FIRSTBIT_HI | op::FIRSTBIT_LO | op::FIRSTBIT_SHI | op::BFREV => {
                let v = map1(m.src(&ops[1], true), |x| int1(opcode, x));
                m.write(&ops[0], v, false);
            }
            op::UBFE | op::IBFE => {
                let (w, o, x) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true));
                m.write(&ops[0], map3(w, o, x, |w, o, x| bit_extract(w, o, x, opcode == op::IBFE)), false);
            }
            op::BFI => {
                let (w, o, x, base) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true), m.src(&ops[4], true));
                let v: Lanes = core::array::from_fn(|l| core::array::from_fn(|c| bfi(w[l][c], o[l][c], x[l][c], base[l][c])));
                m.write(&ops[0], v, false);
            }
            op::FTOI => {
                let v = m.srcf(&ops[1]).map(|r| r.map(|x| (x as i32) as u32));
                m.write(&ops[0], v, false);
            }
            op::FTOU => {
                let v = m.srcf(&ops[1]).map(|r| r.map(|x| x as u32));
                m.write(&ops[0], v, false);
            }
            op::ITOF => {
                let v = map1(m.src(&ops[1], true), |x| b(x as i32 as f32));
                m.write(&ops[0], v, sat);
            }
            op::UTOF => {
                let v = map1(m.src(&ops[1], true), |x| b(x as f32));
                m.write(&ops[0], v, sat);
            }
            op::F32TOF16 => {
                let v = m.srcf(&ops[1]).map(|r| r.map(f32_to_f16));
                m.write(&ops[0], v, false);
            }
            op::F16TOF32 => {
                let v = map1(m.src(&ops[1], true), |x| b(f16_to_f32(x & 0xFFFF)));
                m.write(&ops[0], v, sat);
            }
            // ── Resources ─────────────────────────────────────────────
            op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ => {
                let coord = m.srcf(&ops[1]);
                let (resource, sampler) = (&ops[2], &ops[3]);
                let extra = ops.get(4).map(|o| m.srcf(o).map(|r| r[0])).unwrap_or([0.0; 4]);
                let (ddx_in, ddy_in) = match opcode {
                    op::SAMPLE_D => (ops.get(4).map(|o| m.srcf(o)).unwrap_or_default(), ops.get(5).map(|o| m.srcf(o)).unwrap_or_default()),
                    _ => ([[0.0; 4]; 4], [[0.0; 4]; 4]),
                };
                let compare_extra = ops.get(if opcode == op::SAMPLE_D { 6 } else { 5 }).map(|o| m.srcf(o).map(|r| r[0]));
                let offset = ins.offset.map(i32::from);
                if matches!(opcode, op::SAMPLE | op::SAMPLE_B | op::SAMPLE_C) {
                    m.note_derivative();
                }
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) == 0 {
                        continue;
                    }
                    let implicit = |bias: f32| {
                        let (ddx, ddy) = if m.derivatives { gradient(&coord, l, false, m.q.y_up) } else { ([0.0; 4], [0.0; 4]) };
                        Lod::Gradient { ddx, ddy, bias }
                    };
                    let cmp = compare_extra.map(|c| c[l]);
                    let (lod, compare) = match opcode {
                        op::SAMPLE_L => (Lod::Level(extra[l]), cmp),
                        op::SAMPLE_B => (implicit(extra[l]), cmp),
                        op::SAMPLE_C => (implicit(0.0), Some(extra[l])),
                        op::SAMPLE_C_LZ => (Lod::Level(0.0), Some(extra[l])),
                        op::SAMPLE_D => (Lod::Gradient { ddx: ddx_in[l], ddy: ddy_in[l], bias: 0.0 }, cmp),
                        _ => (implicit(0.0), None),
                    };
                    let texel = m.bindings.sample(m.relative_index(resource, 0, l), m.relative_index(sampler, 0, l), coord[l], lod, compare, offset);
                    out[l] = Machine::texel(resource, texel.map(b));
                }
                m.write(&ops[0], out, sat);
            }
            op::GATHER4 | op::GATHER4_C | op::GATHER4_PO | op::GATHER4_PO_C => {
                let coord = m.srcf(&ops[1]);
                let programmable = matches!(opcode, op::GATHER4_PO | op::GATHER4_PO_C);
                let (offsets, rest) = if programmable {
                    let o = m.src(&ops[2], true);
                    (o.map(|o| core::array::from_fn(|i| if i < 2 { ((o[i] << 26) as i32) >> 26 } else { 0 })), &ops[3..])
                } else {
                    ([ins.offset.map(i32::from); 4], &ops[2..])
                };
                let (resource, sampler) = (&rest[0], &rest[1]);
                let compare = rest.get(2).map(|o| m.srcf(o).map(|r| r[0]));
                let channel = if compare.is_some() { 0 } else { u32::from(sampler.swizzle[0] & 3) };
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let texels = m.bindings.gather(
                            m.relative_index(resource, 0, l),
                            m.relative_index(sampler, 0, l),
                            coord[l],
                            channel,
                            compare.map(|c| c[l]),
                            offsets[l],
                        );
                        out[l] = Machine::texel(resource, texels.map(b));
                    }
                }
                m.write(&ops[0], out, sat);
            }
            op::LD | op::LD_MS => {
                let coord = m.src(&ops[1], true);
                let resource = &ops[2];
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let texel = m.bindings.load(m.relative_index(resource, 0, l), coord[l].map(|x| x as i32), ins.offset.map(i32::from));
                        out[l] = Machine::texel(resource, texel);
                    }
                }
                m.write(&ops[0], out, sat);
            }
            op::RESINFO => {
                let mip = m.src(&ops[1], true);
                let resource = &ops[2];
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let info = if resource.file == file::UNORDERED_ACCESS_VIEW {
                            m.bindings.uav_info(resource.index[0], mip[l][0])
                        } else {
                            m.bindings.resinfo(resource.index[0], mip[l][0])
                        };
                        let v = match ins.return_type {
                            1 => [b(1.0 / info[0]), b(1.0 / info[1]), b(1.0 / info[2]), b(info[3])],
                            2 => info.map(|x| x as u32),
                            _ => info.map(b),
                        };
                        out[l] = Machine::texel(resource, v);
                    }
                }
                m.write(&ops[0], out, sat);
            }
            op::BUFINFO => {
                let info = if ops[1].file == file::UNORDERED_ACCESS_VIEW {
                    m.bindings.uav_info(ops[1].index[0], 0)
                } else {
                    m.bindings.resinfo(ops[1].index[0], 0)
                };
                m.write(&ops[0], [[info[0] as u32; 4]; 4], false);
            }
            op::SAMPLE_INFO | op::LOD => m.write(&ops[0], [[0; 4]; 4], false),
            // ── UAVs (#322) ───────────────────────────────────────────
            op::LD_UAV_TYPED => {
                let address = m.src(&ops[1], true);
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        out[l] = Machine::texel(&ops[2], m.bindings.uav_load(ops[2].index[0], address[l]));
                    }
                }
                m.write(&ops[0], out, false);
            }
            op::STORE_UAV_TYPED => {
                let (address, value) = (m.src(&ops[1], true), m.src(&ops[2], false));
                let writers = m.writers();
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        m.bindings.uav_store(ops[0].index[0], address[l], value[l]);
                    }
                }
            }
            op::LD_RAW | op::LD_STRUCTURED => {
                let (index, member, source) = if opcode == op::LD_RAW {
                    (m.src(&ops[1], true), [[0; 4]; 4], &ops[2])
                } else {
                    (m.src(&ops[1], true), m.src(&ops[2], true), &ops[3])
                };
                let kind = access(program, source);
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let byte = byte_address(kind, [index[l][0], member[l][0], 0, 0]);
                        let words: [u32; 4] = core::array::from_fn(|i| m.read_word(source, byte.wrapping_add(4 * i as u32)));
                        out[l] = Machine::texel(source, words);
                    }
                }
                m.write(&ops[0], out, false);
            }
            op::STORE_RAW | op::STORE_STRUCTURED => {
                let (index, member, value) = if opcode == op::STORE_RAW {
                    (m.src(&ops[1], true), [[0; 4]; 4], m.src(&ops[2], false))
                } else {
                    (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], false))
                };
                let target = &ops[0];
                let kind = access(program, target);
                let writers = m.writers();
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        let byte = byte_address(kind, [index[l][0], member[l][0], 0, 0]);
                        for (c, v) in value[l].iter().enumerate() {
                            if target.mask & (1 << c) != 0 {
                                m.bindings.set_word(target.index[0], byte.wrapping_add(4 * c as u32), *v);
                            }
                        }
                    }
                }
            }
            op::ATOMIC_AND..=op::ATOMIC_UMIN => {
                let target = &ops[0];
                let address = m.src(&ops[1], true);
                let x = m.src(&ops[2], true);
                let y = ops.get(3).map(|o| m.src(o, true)).unwrap_or_default();
                let writers = m.writers();
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        m.atomic(target, address[l], |old| atomic_op(opcode, old, x[l][0], y[l][0]));
                    }
                }
            }
            op::IMM_ATOMIC_ALLOC | op::IMM_ATOMIC_CONSUME => {
                let writers = m.writers();
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        out[l] = [m.bindings.counter(ops[1].index[0], opcode == op::IMM_ATOMIC_ALLOC); 4];
                    }
                }
                m.write(&ops[0], out, false);
            }
            op::IMM_ATOMIC_IADD..=op::IMM_ATOMIC_UMIN => {
                let target = &ops[1];
                let address = m.src(&ops[2], true);
                let x = m.src(&ops[3], true);
                let y = ops.get(4).map(|o| m.src(o, true)).unwrap_or_default();
                let writers = m.writers();
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        out[l] = [m.atomic(target, address[l], |old| atomic_op(opcode, old, x[l][0], y[l][0])); 4];
                    }
                }
                m.write(&ops[0], out, false);
            }
            _ => return false,
        }
        true
    }
}
