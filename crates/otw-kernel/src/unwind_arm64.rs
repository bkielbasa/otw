//! Pure-Rust Windows ARM64 `.pdata` and `.xdata` stack unwinder.
//!
//! Decodes 8-byte `IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY` records (both packed
//! `Flag = 1, 2` canonical unwind descriptors and unpacked `Flag = 0` `.xdata`
//! records with extended headers, epilog scopes, all 22 unwind opcodes, and
//! `X = 1` language exception handlers) to virtually unwind [`FullRegisters`]
//! one frame at a time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::memory::{FullRegisters, GuestMemory};

/// Set in `CONTEXT.ContextFlags` on ARM64 when `Pc` came from unwinding to a
/// call site (`LR`, i.e. one instruction past `BL` / `BLR`).
pub const CONTEXT_UNWOUND_TO_CALL: u32 = 0x2000_0000;

/// One 8-byte `IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY` in `.pdata`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PdataEntry {
    pub begin_rva: u32,
    pub unwind_data: u32,
}

/// Result of virtually unwinding one ARM64 stack frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnwindResult {
    pub handler_rva: Option<u32>,
    pub handler_data_va: u64,
    pub establisher_frame: u64,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Alloc(u64),
    SaveFpLr { offset: u64 },
    SaveFpLrPre { alloc: u64 },
    SaveRegPair { r0: usize, r1: usize, offset: u64 },
    SaveRegPairPre { r0: usize, r1: usize, alloc: u64 },
    SaveReg { r: usize, offset: u64 },
    SaveRegPre { r: usize, alloc: u64 },
    SaveFRegPair { d0: usize, d1: usize, offset: u64 },
    SaveFRegPairPre { d0: usize, d1: usize, alloc: u64 },
    SaveFReg { d: usize, offset: u64 },
    SaveFRegPre { d: usize, alloc: u64 },
    SetFp,
    AddFp(u64),
    Nop,
    PacSignLr,
}

fn rd_bytes(memory: &mut dyn GuestMemory, va: u64, len: usize) -> Option<Vec<u8>> {
    memory.read_bytes_at(va, len).or_else(|| memory.read_bytes(va as u32, len))
}

fn rd32(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    rd_bytes(memory, va, 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or(0)
}

fn rd64(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    rd_bytes(memory, va, 8)
        .and_then(|b| b.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0)
}

fn apply_op(memory: &mut dyn GuestMemory, regs: &mut FullRegisters, op: Op, saved: &mut SavedArm64) {
    match op {
        Op::Alloc(bytes) => {
            regs.arm64_sp = regs.arm64_sp.wrapping_add(bytes);
        }
        Op::SaveFpLr { offset } => {
            let addr = regs.arm64_sp.wrapping_add(offset);
            regs.arm64_x[29] = rd64(memory, addr);
            regs.arm64_x[30] = rd64(memory, addr.wrapping_add(8));
            saved.x[29] = Some(addr);
            saved.x[30] = Some(addr.wrapping_add(8));
        }
        Op::SaveFpLrPre { alloc } => {
            let addr = regs.arm64_sp;
            regs.arm64_x[29] = rd64(memory, addr);
            regs.arm64_x[30] = rd64(memory, addr.wrapping_add(8));
            saved.x[29] = Some(addr);
            saved.x[30] = Some(addr.wrapping_add(8));
            regs.arm64_sp = regs.arm64_sp.wrapping_add(alloc);
        }
        Op::SaveRegPair { r0, r1, offset } => {
            let addr = regs.arm64_sp.wrapping_add(offset);
            if r0 < 31 {
                regs.arm64_x[r0] = rd64(memory, addr);
                saved.x[r0] = Some(addr);
            }
            if r1 < 31 {
                regs.arm64_x[r1] = rd64(memory, addr.wrapping_add(8));
                saved.x[r1] = Some(addr.wrapping_add(8));
            }
        }
        Op::SaveRegPairPre { r0, r1, alloc } => {
            let addr = regs.arm64_sp;
            if r0 < 31 {
                regs.arm64_x[r0] = rd64(memory, addr);
                saved.x[r0] = Some(addr);
            }
            if r1 < 31 {
                regs.arm64_x[r1] = rd64(memory, addr.wrapping_add(8));
                saved.x[r1] = Some(addr.wrapping_add(8));
            }
            regs.arm64_sp = regs.arm64_sp.wrapping_add(alloc);
        }
        Op::SaveReg { r, offset } => {
            let addr = regs.arm64_sp.wrapping_add(offset);
            if r < 31 {
                regs.arm64_x[r] = rd64(memory, addr);
                saved.x[r] = Some(addr);
            }
        }
        Op::SaveRegPre { r, alloc } => {
            let addr = regs.arm64_sp;
            if r < 31 {
                regs.arm64_x[r] = rd64(memory, addr);
                saved.x[r] = Some(addr);
            }
            regs.arm64_sp = regs.arm64_sp.wrapping_add(alloc);
        }
        Op::SaveFRegPair { d0, d1, offset } => {
            let addr = regs.arm64_sp.wrapping_add(offset);
            if d0 < 32 {
                regs.v[d0][..8].copy_from_slice(&rd64(memory, addr).to_le_bytes());
                saved.d[d0] = Some(addr);
            }
            if d1 < 32 {
                regs.v[d1][..8].copy_from_slice(&rd64(memory, addr.wrapping_add(8)).to_le_bytes());
                saved.d[d1] = Some(addr.wrapping_add(8));
            }
        }
        Op::SaveFRegPairPre { d0, d1, alloc } => {
            let addr = regs.arm64_sp;
            if d0 < 32 {
                regs.v[d0][..8].copy_from_slice(&rd64(memory, addr).to_le_bytes());
                saved.d[d0] = Some(addr);
            }
            if d1 < 32 {
                regs.v[d1][..8].copy_from_slice(&rd64(memory, addr.wrapping_add(8)).to_le_bytes());
                saved.d[d1] = Some(addr.wrapping_add(8));
            }
            regs.arm64_sp = regs.arm64_sp.wrapping_add(alloc);
        }
        Op::SaveFReg { d, offset } => {
            let addr = regs.arm64_sp.wrapping_add(offset);
            if d < 32 {
                regs.v[d][..8].copy_from_slice(&rd64(memory, addr).to_le_bytes());
                saved.d[d] = Some(addr);
            }
        }
        Op::SaveFRegPre { d, alloc } => {
            let addr = regs.arm64_sp;
            if d < 32 {
                regs.v[d][..8].copy_from_slice(&rd64(memory, addr).to_le_bytes());
                saved.d[d] = Some(addr);
            }
            regs.arm64_sp = regs.arm64_sp.wrapping_add(alloc);
        }
        Op::SetFp => {
            regs.arm64_sp = regs.arm64_x[29];
        }
        Op::AddFp(bytes) => {
            regs.arm64_sp = regs.arm64_x[29].wrapping_sub(bytes);
        }
        Op::Nop | Op::PacSignLr => {}
    }
}

/// Parse 8-byte ARM64 `.pdata` entries, dropping zero padding and sorting by
/// `begin_rva`.
pub fn parse_pdata(bytes: &[u8]) -> Vec<PdataEntry> {
    let mut entries: Vec<PdataEntry> = bytes
        .chunks_exact(8)
        .filter_map(|c| {
            let begin_rva = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let unwind_data = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            (!(begin_rva == 0 && unwind_data == 0)).then_some(PdataEntry { begin_rva, unwind_data })
        })
        .collect();
    entries.sort_by_key(|e| e.begin_rva);
    entries
}

/// Compute the exclusive end RVA of `entry`.
pub fn function_end_rva(
    memory: &mut dyn GuestMemory,
    base: u64,
    entry: PdataEntry,
    next_begin: Option<u32>,
    image_size: u32,
) -> u32 {
    let byte_len = match entry.unwind_data & 3 {
        1 | 2 => ((entry.unwind_data >> 2) & 0x7FF) * 4,
        0 => {
            let xdata_rva = entry.unwind_data & !3;
            let hdr0 = rd32(memory, base + xdata_rva as u64);
            (hdr0 & 0x3FFFF) * 4
        }
        _ => return next_begin.unwrap_or(image_size),
    };
    let mut end = entry.begin_rva.saturating_add(byte_len);
    if let Some(next) = next_begin {
        if next >= entry.begin_rva {
            end = end.min(next);
        }
    }
    if image_size > entry.begin_rva {
        end = end.min(image_size);
    }
    end
}

/// Build the canonical packed prolog steps `(in_epilog, Op)` in **execution
/// order** (`0` = first instruction of prolog, `len - 1` = last instruction of
/// prolog) per the Windows ARM64 packed unwind data specification.
fn build_packed_steps(unwind_data: u32) -> Vec<(bool, Op)> {
    let reg_f = ((unwind_data >> 13) & 0x7) as usize;
    let n_fp = if reg_f == 0 { 0 } else { reg_f + 1 };
    let reg_i = ((unwind_data >> 16) & 0xF) as usize;
    let h = ((unwind_data >> 20) & 0x1) != 0;
    let cr = (unwind_data >> 21) & 0x3;
    let frame_size = (((unwind_data >> 23) & 0x1FF) as u64) * 16;

    let intsz = (reg_i as u64) * 8 + if cr == 1 { 8 } else { 0 };
    let fpsz = (n_fp as u64) * 8;
    let savsz = if intsz + fpsz == 0 {
        0
    } else {
        (intsz + fpsz + if h { 64 } else { 0 } + 15) & !15
    };
    let locsz = frame_size.saturating_sub(savsz);

    let mut steps = Vec::with_capacity(16);

    if cr == 2 {
        steps.push((true, Op::PacSignLr));
    }

    if savsz > 0 {
        let mut offset = 0u64;
        let int_pairs = reg_i / 2;
        for p in 0..int_pairs {
            let r0 = 19 + 2 * p;
            if p == 0 {
                steps.push((true, Op::SaveRegPairPre { r0, r1: r0 + 1, alloc: savsz }));
                offset = 16;
            } else {
                steps.push((true, Op::SaveRegPair { r0, r1: r0 + 1, offset }));
                offset += 16;
            }
        }

        match (reg_i % 2 == 1, cr == 1) {
            (true, true) => {
                if reg_i == 1 {
                    steps.push((true, Op::Alloc(savsz)));
                    steps.push((true, Op::SaveRegPair { r0: 19, r1: 30, offset: 0 }));
                    offset = 16;
                } else {
                    let r0 = 19 + reg_i - 1;
                    steps.push((true, Op::SaveRegPair { r0, r1: 30, offset }));
                    offset += 16;
                }
            }
            (true, false) => {
                let r = 19 + reg_i - 1;
                if reg_i == 1 {
                    steps.push((true, Op::SaveRegPre { r, alloc: savsz }));
                    offset = 8;
                } else {
                    steps.push((true, Op::SaveReg { r, offset }));
                    offset += 8;
                }
            }
            (false, true) => {
                if reg_i == 0 {
                    steps.push((true, Op::SaveRegPre { r: 30, alloc: savsz }));
                    offset = 8;
                } else {
                    steps.push((true, Op::SaveReg { r: 30, offset }));
                    offset += 8;
                }
            }
            (false, false) => {}
        }

        let fp_pairs = n_fp / 2;
        for p in 0..fp_pairs {
            let d0 = 8 + 2 * p;
            if intsz == 0 && p == 0 {
                steps.push((true, Op::SaveFRegPairPre { d0, d1: d0 + 1, alloc: savsz }));
                offset = 16;
            } else {
                steps.push((true, Op::SaveFRegPair { d0, d1: d0 + 1, offset }));
                offset += 16;
            }
        }
        if n_fp % 2 == 1 {
            let d = 8 + n_fp - 1;
            steps.push((true, Op::SaveFReg { d, offset }));
        }

        if h {
            for _ in 0..4 {
                steps.push((false, Op::Nop));
            }
        }
    }

    match cr {
        0 | 1 => {
            if locsz > 4080 {
                steps.push((true, Op::Alloc(4080)));
                steps.push((true, Op::Alloc(locsz - 4080)));
            } else if locsz > 0 {
                steps.push((true, Op::Alloc(locsz)));
            }
        }
        2 | 3 => {
            if locsz <= 512 {
                if locsz > 0 {
                    steps.push((true, Op::SaveFpLrPre { alloc: locsz }));
                    steps.push((false, Op::SetFp));
                }
            } else {
                if locsz > 4080 {
                    steps.push((true, Op::Alloc(4080)));
                    steps.push((true, Op::Alloc(locsz - 4080)));
                } else {
                    steps.push((true, Op::Alloc(locsz)));
                }
                steps.push((true, Op::SaveFpLr { offset: 0 }));
                steps.push((false, Op::SetFp));
            }
        }
        _ => {}
    }

    steps
}

fn unwind_packed(
    memory: &mut dyn GuestMemory,
    base: u64,
    entry: PdataEntry,
    regs: &mut FullRegisters,
    saved: &mut SavedArm64,
) -> UnwindResult {
    let flag = entry.unwind_data & 3;
    let func_len = ((entry.unwind_data >> 2) & 0x7FF) as usize;
    let begin_va = base + entry.begin_rva as u64;
    let insn_offset = (regs.arm64_pc.saturating_sub(begin_va) / 4) as usize;

    let steps = build_packed_steps(entry.unwind_data);

    if flag == 1 {
        let prolog_len = steps.len();
        if insn_offset < prolog_len {
            for &(_, op) in steps[..insn_offset].iter().rev() {
                apply_op(memory, regs, op, saved);
            }
            regs.arm64_pc = regs.arm64_x[30];
            return UnwindResult {
                handler_rva: None,
                handler_data_va: 0,
                establisher_frame: regs.arm64_sp,
            };
        }

        let epilog_ops: Vec<Op> = steps
            .iter()
            .rev()
            .filter_map(|&(in_ep, op)| in_ep.then_some(op))
            .collect();
        if func_len > epilog_ops.len() {
            let epilog_start = func_len - 1 - epilog_ops.len();
            if insn_offset >= epilog_start && insn_offset <= epilog_start + epilog_ops.len() {
                let already_ran = insn_offset - epilog_start;
                for &op in &epilog_ops[already_ran..] {
                    apply_op(memory, regs, op, saved);
                }
                regs.arm64_pc = regs.arm64_x[30];
                return UnwindResult {
                    handler_rva: None,
                    handler_data_va: 0,
                    establisher_frame: regs.arm64_sp,
                };
            }
        }
    }

    for &(_, op) in steps.iter().rev() {
        apply_op(memory, regs, op, saved);
    }
    regs.arm64_pc = regs.arm64_x[30];
    UnwindResult {
        handler_rva: None,
        handler_data_va: 0,
        establisher_frame: regs.arm64_sp,
    }
}

fn decode_xdata_ops(code: &[u8], start: usize, is_epilog: bool) -> (Vec<Op>, usize) {
    let mut ops = Vec::new();
    let mut own_len: Option<usize> = None;
    let mut pending_save_next = 0usize;
    let mut i = start;

    let flush_orphan_next = |ops: &mut Vec<Op>, pending: &mut usize| {
        while *pending > 0 {
            ops.push(Op::Nop);
            *pending -= 1;
        }
    };
    let flush_int_next = |ops: &mut Vec<Op>, pending: &mut usize, base_r0: usize, base_off: u64| {
        for m in (1..=*pending).rev() {
            let r0 = base_r0 + 2 * m;
            ops.push(Op::SaveRegPair {
                r0,
                r1: r0 + 1,
                offset: base_off + 16 * (m as u64),
            });
        }
        *pending = 0;
    };
    let flush_fp_next = |ops: &mut Vec<Op>, pending: &mut usize, base_d0: usize, base_off: u64| {
        for m in (1..=*pending).rev() {
            let d0 = base_d0 + 2 * m;
            ops.push(Op::SaveFRegPair {
                d0,
                d1: d0 + 1,
                offset: base_off + 16 * (m as u64),
            });
        }
        *pending = 0;
    };

    while i < code.len() {
        let b0 = code[i];
        let b = |k: usize| code.get(i + k).copied().unwrap_or(0);
        if b0 == 0xE6 {
            pending_save_next += 1;
            i += 1;
            continue;
        }
        match b0 {
            0x00..=0x1F => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::Alloc(((b0 & 0x1F) as u64) * 16));
                i += 1;
            }
            0x20..=0x3F => {
                flush_int_next(&mut ops, &mut pending_save_next, 19, 0);
                ops.push(Op::SaveRegPairPre {
                    r0: 19,
                    r1: 20,
                    alloc: ((b0 & 0x1F) as u64) * 8,
                });
                i += 1;
            }
            0x40..=0x7F => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::SaveFpLr {
                    offset: ((b0 & 0x3F) as u64) * 8,
                });
                i += 1;
            }
            0x80..=0xBF => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::SaveFpLrPre {
                    alloc: (((b0 & 0x3F) as u64) + 1) * 8,
                });
                i += 1;
            }
            0xC0..=0xC7 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let x = (((b0 & 0x07) as u64) << 8) | (b(1) as u64);
                ops.push(Op::Alloc(x * 16));
                i += 2;
            }
            0xC8..=0xCB => {
                let b1 = b(1);
                let r = ((((b0 & 0x03) as usize) << 2) | ((b1 >> 6) as usize)) + 19;
                let offset = ((b1 & 0x3F) as u64) * 8;
                flush_int_next(&mut ops, &mut pending_save_next, r, offset);
                ops.push(Op::SaveRegPair { r0: r, r1: r + 1, offset });
                i += 2;
            }
            0xCC..=0xCF => {
                let b1 = b(1);
                let r = ((((b0 & 0x03) as usize) << 2) | ((b1 >> 6) as usize)) + 19;
                let alloc = (((b1 & 0x3F) as u64) + 1) * 8;
                flush_int_next(&mut ops, &mut pending_save_next, r, 0);
                ops.push(Op::SaveRegPairPre { r0: r, r1: r + 1, alloc });
                i += 2;
            }
            0xD0..=0xD3 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let b1 = b(1);
                let r = ((((b0 & 0x03) as usize) << 2) | ((b1 >> 6) as usize)) + 19;
                let offset = ((b1 & 0x3F) as u64) * 8;
                ops.push(Op::SaveReg { r, offset });
                i += 2;
            }
            0xD4..=0xD5 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let b1 = b(1);
                let r = ((((b0 & 0x01) as usize) << 3) | ((b1 >> 5) as usize)) + 19;
                let alloc = (((b1 & 0x1F) as u64) + 1) * 8;
                ops.push(Op::SaveRegPre { r, alloc });
                i += 2;
            }
            0xD6..=0xD7 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let b1 = b(1);
                let r = 19 + 2 * ((((b0 & 0x01) as usize) << 2) | ((b1 >> 6) as usize));
                let offset = ((b1 & 0x3F) as u64) * 8;
                ops.push(Op::SaveRegPair { r0: r, r1: 30, offset });
                i += 2;
            }
            0xD8..=0xD9 => {
                let b1 = b(1);
                let d = 8 + ((((b0 & 0x01) as usize) << 2) | ((b1 >> 6) as usize));
                let offset = ((b1 & 0x3F) as u64) * 8;
                flush_fp_next(&mut ops, &mut pending_save_next, d, offset);
                ops.push(Op::SaveFRegPair { d0: d, d1: d + 1, offset });
                i += 2;
            }
            0xDA..=0xDB => {
                let b1 = b(1);
                let d = 8 + ((((b0 & 0x01) as usize) << 2) | ((b1 >> 6) as usize));
                let alloc = (((b1 & 0x3F) as u64) + 1) * 8;
                flush_fp_next(&mut ops, &mut pending_save_next, d, 0);
                ops.push(Op::SaveFRegPairPre { d0: d, d1: d + 1, alloc });
                i += 2;
            }
            0xDC..=0xDD => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let b1 = b(1);
                let d = 8 + ((((b0 & 0x01) as usize) << 2) | ((b1 >> 6) as usize));
                let offset = ((b1 & 0x3F) as u64) * 8;
                ops.push(Op::SaveFReg { d, offset });
                i += 2;
            }
            0xDE => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let b1 = b(1);
                let d = 8 + ((b1 >> 5) as usize);
                let alloc = (((b1 & 0x1F) as u64) + 1) * 8;
                ops.push(Op::SaveFRegPre { d, alloc });
                i += 2;
            }
            0xDF => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::Nop);
                i += 2;
            }
            0xE0 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                let x = ((b(1) as u64) << 16) | ((b(2) as u64) << 8) | (b(3) as u64);
                ops.push(Op::Alloc(x * 16));
                i += 4;
            }
            0xE1 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::SetFp);
                i += 1;
            }
            0xE2 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::AddFp((b(1) as u64) * 8));
                i += 2;
            }
            0xE3 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::Nop);
                i += 1;
            }
            0xE4 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                break;
            }
            0xE5 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                if is_epilog {
                    break;
                }
                if own_len.is_none() {
                    own_len = Some(ops.len());
                }
                i += 1;
            }
            0xE7 => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::Nop);
                i += 3;
            }
            0xFC => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::PacSignLr);
                i += 1;
            }
            _ => {
                flush_orphan_next(&mut ops, &mut pending_save_next);
                ops.push(Op::Nop);
                i += 1;
            }
        }
    }

    flush_orphan_next(&mut ops, &mut pending_save_next);
    let prolog_len = own_len.unwrap_or(ops.len());
    (ops, prolog_len)
}

fn unwind_xdata(
    memory: &mut dyn GuestMemory,
    kind: u32,
    base: u64,
    entry: PdataEntry,
    regs: &mut FullRegisters,
    saved: &mut SavedArm64,
) -> UnwindResult {
    let xdata_va = base + (entry.unwind_data & !3) as u64;
    let hdr0 = rd32(memory, xdata_va);
    let func_len = (hdr0 & 0x3FFFF) as usize;
    let x_bit = ((hdr0 >> 20) & 1) != 0;
    let e_bit = ((hdr0 >> 21) & 1) != 0;
    let epilog_field = ((hdr0 >> 22) & 0x1F) as usize;
    let code_words_field = ((hdr0 >> 27) & 0x1F) as usize;

    let (epilog_val, code_words, mut cursor) = if epilog_field == 0 && code_words_field == 0 {
        let hdr1 = rd32(memory, xdata_va + 4);
        ((hdr1 & 0xFFFF) as usize, ((hdr1 >> 16) & 0xFF) as usize, 8u64)
    } else {
        (epilog_field, code_words_field, 4u64)
    };

    let mut scopes: Vec<(usize, usize)> = Vec::new();
    if !e_bit {
        for s in 0..epilog_val {
            let sw = rd32(memory, xdata_va + cursor + (s as u64) * 4);
            let start_offset = (sw & 0x3FFFF) as usize;
            let start_index = ((sw >> 22) & 0x3FF) as usize;
            scopes.push((start_offset, start_index));
        }
        cursor += (epilog_val as u64) * 4;
    }

    let code_byte_len = code_words * 4;
    let code_bytes = rd_bytes(memory, xdata_va + cursor, code_byte_len).unwrap_or_else(|| vec![0xE4; code_byte_len]);
    let after_codes_va = xdata_va + cursor + code_byte_len as u64;

    let begin_va = base + entry.begin_rva as u64;
    let insn_offset = (regs.arm64_pc.saturating_sub(begin_va) / 4) as usize;

    let (prolog_ops, own_prolog_len) = decode_xdata_ops(&code_bytes, 0, false);

    if insn_offset < own_prolog_len {
        let skip = own_prolog_len - insn_offset;
        for &op in &prolog_ops[skip..] {
            apply_op(memory, regs, op, saved);
        }
        regs.arm64_pc = regs.arm64_x[30];
        return UnwindResult {
            handler_rva: None,
            handler_data_va: 0,
            establisher_frame: regs.arm64_sp,
        };
    }

    if e_bit {
        if epilog_val < code_bytes.len() {
            let (epilog_ops, _) = decode_xdata_ops(&code_bytes, epilog_val, true);
            if func_len > epilog_ops.len() {
                let epilog_start = func_len - 1 - epilog_ops.len();
                if insn_offset >= epilog_start && insn_offset <= epilog_start + epilog_ops.len() {
                    let already_ran = insn_offset - epilog_start;
                    for &op in &epilog_ops[already_ran..] {
                        apply_op(memory, regs, op, saved);
                    }
                    regs.arm64_pc = regs.arm64_x[30];
                    return UnwindResult {
                        handler_rva: None,
                        handler_data_va: 0,
                        establisher_frame: regs.arm64_sp,
                    };
                }
            }
        }
    } else {
        for &(start_offset, start_index) in &scopes {
            if insn_offset >= start_offset && start_index < code_bytes.len() {
                let (epilog_ops, _) = decode_xdata_ops(&code_bytes, start_index, true);
                if insn_offset <= start_offset + epilog_ops.len() {
                    let already_ran = insn_offset - start_offset;
                    for &op in &epilog_ops[already_ran..] {
                        apply_op(memory, regs, op, saved);
                    }
                    regs.arm64_pc = regs.arm64_x[30];
                    return UnwindResult {
                        handler_rva: None,
                        handler_data_va: 0,
                        establisher_frame: regs.arm64_sp,
                    };
                }
            }
        }
    }

    for &op in &prolog_ops {
        apply_op(memory, regs, op, saved);
    }
    regs.arm64_pc = regs.arm64_x[30];
    let establisher_frame = regs.arm64_sp;

    if x_bit && (kind & 0x3) != 0 {
        let handler_rva = rd32(memory, after_codes_va);
        UnwindResult {
            handler_rva: (handler_rva != 0).then_some(handler_rva),
            handler_data_va: after_codes_va + 4,
            establisher_frame,
        }
    } else {
        UnwindResult {
            handler_rva: None,
            handler_data_va: 0,
            establisher_frame,
        }
    }
}

/// Where an unwind found the registers it restored (x0..x30, d0..d31):
/// the addresses RtlVirtualUnwind gives in its
/// KNONVOLATILE_CONTEXT_POINTERS_ARM64. None for a register the frame did
/// not save.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedArm64 {
    pub x: [Option<u64>; 31],
    pub d: [Option<u64>; 32],
}

impl SavedArm64 {
    /// KNONVOLATILE_CONTEXT_POINTERS_ARM64: X19..X28, Fp, Lr, D8..D15,
    /// each a pointer, as (offset, address) for the registers found.
    pub fn pointers(&self) -> Vec<(u32, u64)> {
        let mut found = Vec::new();
        for (slot, reg) in (19..=30).enumerate() {
            if let Some(at) = self.x[reg] {
                found.push((slot as u32 * 8, at));
            }
        }
        for (slot, reg) in (8..=15).enumerate() {
            if let Some(at) = self.d[reg] {
                found.push((0x60 + slot as u32 * 8, at));
            }
        }
        found
    }
}

/// Virtually unwind one ARM64 frame in `regs`.
pub fn virtual_unwind(
    memory: &mut dyn GuestMemory,
    kind: u32,
    base: u64,
    entry: PdataEntry,
    regs: &mut FullRegisters,
) -> UnwindResult {
    virtual_unwind_saved(memory, kind, base, entry, regs, &mut SavedArm64::default())
}

/// `virtual_unwind`, noting in `saved` where each register it restored was.
pub fn virtual_unwind_saved(
    memory: &mut dyn GuestMemory,
    kind: u32,
    base: u64,
    entry: PdataEntry,
    regs: &mut FullRegisters,
    saved: &mut SavedArm64,
) -> UnwindResult {
    if entry.begin_rva == 0 && entry.unwind_data == 0 {
        regs.arm64_pc = regs.arm64_x[30];
        return UnwindResult {
            handler_rva: None,
            handler_data_va: 0,
            establisher_frame: regs.arm64_sp,
        };
    }
    match entry.unwind_data & 3 {
        1 | 2 => unwind_packed(memory, base, entry, regs, saved),
        0 => unwind_xdata(memory, kind, base, entry, regs, saved),
        _ => {
            regs.arm64_pc = regs.arm64_x[30];
            UnwindResult {
                handler_rva: None,
                handler_data_va: 0,
                establisher_frame: regs.arm64_sp,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[derive(Default)]
    struct TestMem {
        bytes: std::collections::BTreeMap<u32, u8>,
    }

    impl TestMem {
        fn put_u32(&mut self, va: u64, val: u32) {
            self.write_u32(va as u32, val).unwrap();
        }
        fn put_u64(&mut self, va: u64, val: u64) {
            self.write_u64(va as u32, val).unwrap();
        }
        fn put_bytes(&mut self, va: u64, data: &[u8]) {
            self.write_bytes(va as u32, data).unwrap();
        }
    }

    impl GuestMemory for TestMem {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va.wrapping_add(i))).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
            for (i, &b) in data.iter().enumerate() {
                self.bytes.insert(va.wrapping_add(i as u32), b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn is_arm64(&self) -> bool {
            true
        }
    }

    fn pack_pdata(flag: u32, func_len_insns: u32, reg_f: u32, reg_i: u32, h: u32, cr: u32, frame_size_bytes: u32) -> u32 {
        assert_eq!(frame_size_bytes % 16, 0);
        (flag & 3)
            | ((func_len_insns & 0x7FF) << 2)
            | ((reg_f & 0x7) << 13)
            | ((reg_i & 0xF) << 16)
            | ((h & 0x1) << 20)
            | ((cr & 0x3) << 21)
            | (((frame_size_bytes / 16) & 0x1FF) << 23)
    }

    fn d_reg(regs: &FullRegisters, idx: usize) -> u64 {
        u64::from_le_bytes(regs.v[idx][..8].try_into().unwrap())
    }

    fn set_d_reg(regs: &mut FullRegisters, idx: usize, val: u64) {
        regs.v[idx][..8].copy_from_slice(&val.to_le_bytes());
    }

    const BASE: u64 = 0x0040_0000;

    #[test]
    fn parse_pdata_and_function_end_rva_cover_packed_and_xdata() {
        let mut mem = TestMem::default();
        // .xdata at RVA 0x3000 with FunctionLength = 42 insns (168 bytes)
        mem.put_u32(BASE + 0x3000, 42 | (1 << 21) | (1 << 27));

        let mut raw = Vec::new();
        // Unsorted entries + zero padding
        raw.extend_from_slice(&0x2000u32.to_le_bytes());
        raw.extend_from_slice(&0x3000u32.to_le_bytes()); // Flag=0 -> .xdata at 0x3000
        raw.extend_from_slice(&0x1000u32.to_le_bytes());
        raw.extend_from_slice(&pack_pdata(1, 20, 0, 0, 0, 3, 16).to_le_bytes()); // 80 bytes
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());

        let parsed = parse_pdata(&raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].begin_rva, 0x1000);
        assert_eq!(parsed[1].begin_rva, 0x2000);

        assert_eq!(function_end_rva(&mut mem, BASE, parsed[0], Some(0x2000), 0x10000), 0x1050);
        assert_eq!(function_end_rva(&mut mem, BASE, parsed[1], None, 0x10000), 0x20A8);
    }

    #[test]
    fn leaf_and_prolog_start_unwind_lr_without_touching_sp() {
        let mut mem = TestMem::default();
        let mut regs = FullRegisters::default();
        regs.arm64_sp = 0x0070_FE00;
        regs.arm64_x[29] = 0x0070_FF00;
        regs.arm64_x[30] = BASE + 0x1234;
        regs.arm64_pc = BASE + 0x1080;

        // 1) Pure leaf (zeroed PdataEntry)
        let res = virtual_unwind(&mut mem, 1, BASE, PdataEntry::default(), &mut regs);
        assert_eq!(regs.arm64_pc, BASE + 0x1234);
        assert_eq!(regs.arm64_sp, 0x0070_FE00);
        assert_eq!(regs.arm64_x[29], 0x0070_FF00);
        assert_eq!(res, UnwindResult { handler_rva: None, handler_data_va: 0, establisher_frame: 0x0070_FE00 });

        // 2) Packed Flag=1 with PC at exact function start (0 prolog insns executed)
        let entry = PdataEntry {
            begin_rva: 0x1000,
            unwind_data: pack_pdata(1, 20, 1, 2, 0, 3, 64),
        };
        regs.arm64_pc = BASE + 0x1000;
        regs.arm64_x[30] = BASE + 0x2348;
        let res2 = virtual_unwind(&mut mem, 1, BASE, entry, &mut regs);
        assert_eq!(regs.arm64_pc, BASE + 0x2348);
        assert_eq!(regs.arm64_sp, 0x0070_FE00);
        assert_eq!(res2.establisher_frame, 0x0070_FE00);
        assert_eq!(res2.handler_rva, None);
    }

    #[test]
    fn an_unwind_says_where_it_found_each_saved_register() {
        // RtlVirtualUnwind's KNONVOLATILE_CONTEXT_POINTERS_ARM64: CoreCLR
        // takes the registers it resumes a catch with from there (#450).
        // The frame of packed_cr3...: x19..x22 and d8, d9 at the save
        // area, fp and lr at the bottom of the frame.
        let mut mem = TestMem::default();
        let caller_sp = 0x0070_F000u64;
        let (sav_sp, body_sp) = (caller_sp - 48, caller_sp - 96);
        mem.put_u64(body_sp + 8, BASE + 0x4000);
        let entry = PdataEntry { begin_rva: 0x1000, unwind_data: pack_pdata(1, 30, 1, 4, 0, 3, 96) };
        let mut regs = FullRegisters::default();
        regs.arm64_sp = body_sp;
        regs.arm64_x[29] = body_sp;
        regs.arm64_pc = BASE + 0x1000 + 10 * 4;
        let mut saved = SavedArm64::default();
        virtual_unwind_saved(&mut mem, 1, BASE, entry, &mut regs, &mut saved);
        assert_eq!(regs.arm64_pc, BASE + 0x4000);
        assert_eq!(saved.x[19..=22], [Some(sav_sp), Some(sav_sp + 8), Some(sav_sp + 16), Some(sav_sp + 24)]);
        assert_eq!((saved.d[8], saved.d[9]), (Some(sav_sp + 32), Some(sav_sp + 40)));
        assert_eq!((saved.x[29], saved.x[30]), (Some(body_sp), Some(body_sp + 8)));
        assert_eq!(saved.x[23], None, "x23 is not this frame's");
        // In KNONVOLATILE_CONTEXT_POINTERS_ARM64's order: X19.., Fp, Lr, D8..
        let pointers = saved.pointers();
        assert!(pointers.contains(&(0, sav_sp)), "X19");
        assert!(pointers.contains(&(0x50, body_sp)), "Fp");
        assert!(pointers.contains(&(0x58, body_sp + 8)), "Lr");
        assert!(pointers.contains(&(0x60, sav_sp + 32)), "D8");
        assert!(pointers.contains(&(0x68, sav_sp + 40)), "D9");
        assert_eq!(pointers.len(), 8);
    }

    #[test]
    fn packed_cr3_flag1_and_flag2_unwind_body_prolog_and_epilog() {
        // CR=3, RegI=4 (x19..x22), RegF=1 (d8..d9), H=0, FrameSize=96 (savsz=48, locsz=48), len=30 insns
        // Prolog (5 insns):
        //   0: stp x19, x20, [sp, #-48]!
        //   1: stp x21, x22, [sp, #16]
        //   2: stp d8, d9, [sp, #32]
        //   3: stp x29, x30, [sp, #-48]!
        //   4: mov x29, sp
        // Epilog (5 insns at offsets 25..30):
        //   25: ldp x29, x30, [sp], #48
        //   26: ldp d8, d9, [sp, #32]
        //   27: ldp x21, x22, [sp, #16]
        //   28: ldp x19, x20, [sp], #48
        //   29: ret
        let mut mem = TestMem::default();
        let caller_sp = 0x0070_F000u64;
        let sav_sp = caller_sp - 48;
        let body_sp = sav_sp - 48;

        mem.put_u64(sav_sp, 0x1919);
        mem.put_u64(sav_sp + 8, 0x2020);
        mem.put_u64(sav_sp + 16, 0x2121);
        mem.put_u64(sav_sp + 24, 0x2222);
        mem.put_u64(sav_sp + 32, 0xD8D8);
        mem.put_u64(sav_sp + 40, 0xD9D9);
        mem.put_u64(body_sp, 0x0070_F100); // caller FP
        mem.put_u64(body_sp + 8, BASE + 0x4000); // caller LR

        let entry_f1 = PdataEntry { begin_rva: 0x1000, unwind_data: pack_pdata(1, 30, 1, 4, 0, 3, 96) };

        // A) Unwind from body (offset 10 insns)
        let mut regs = FullRegisters::default();
        regs.arm64_sp = body_sp - 32; // even if SP moved lower, CR=3 restores from X29!
        regs.arm64_x[29] = body_sp;
        regs.arm64_x[30] = BASE + 0x9999; // clobbered by inner call
        regs.arm64_pc = BASE + 0x1000 + 10 * 4;
        let res = virtual_unwind(&mut mem, 1, BASE, entry_f1, &mut regs);
        assert_eq!(res.establisher_frame, caller_sp);
        assert_eq!(regs.arm64_sp, caller_sp);
        assert_eq!(regs.arm64_pc, BASE + 0x4000);
        assert_eq!(regs.arm64_x[29], 0x0070_F100);
        assert_eq!(regs.arm64_x[19..=22], [0x1919, 0x2020, 0x2121, 0x2222]);
        assert_eq!(d_reg(&regs, 8), 0xD8D8);
        assert_eq!(d_reg(&regs, 9), 0xD9D9);

        // B) Unwind mid-prolog at insn 3 (insns 0,1,2 executed; stp x29,x30 and mov x29,sp NOT executed)
        let mut regs_p = FullRegisters::default();
        regs_p.arm64_sp = sav_sp;
        regs_p.arm64_x[29] = 0x0070_F100;
        regs_p.arm64_x[30] = BASE + 0x4000;
        regs_p.arm64_pc = BASE + 0x1000 + 3 * 4;
        let res_p = virtual_unwind(&mut mem, 1, BASE, entry_f1, &mut regs_p);
        assert_eq!(res_p.establisher_frame, caller_sp);
        assert_eq!(regs_p.arm64_sp, caller_sp);
        assert_eq!(regs_p.arm64_pc, BASE + 0x4000);
        assert_eq!(regs_p.arm64_x[29], 0x0070_F100);
        assert_eq!(regs_p.arm64_x[19..=22], [0x1919, 0x2020, 0x2121, 0x2222]);
        assert_eq!(d_reg(&regs_p, 8), 0xD8D8);
        assert_eq!(d_reg(&regs_p, 9), 0xD9D9);

        // C) Unwind mid-epilog at insn 27 (insns 25 ldp x29,x30 and 26 ldp d8,d9 already ran!)
        let mut regs_e = FullRegisters::default();
        regs_e.arm64_sp = sav_sp;
        regs_e.arm64_x[29] = 0x0070_F100;
        regs_e.arm64_x[30] = BASE + 0x4000;
        set_d_reg(&mut regs_e, 8, 0xAAAA_8888); // already restored in reg, verify not re-read from stack
        set_d_reg(&mut regs_e, 9, 0xBBBB_9999);
        regs_e.arm64_pc = BASE + 0x1000 + 27 * 4;
        let res_e = virtual_unwind(&mut mem, 1, BASE, entry_f1, &mut regs_e);
        assert_eq!(res_e.establisher_frame, caller_sp);
        assert_eq!(regs_e.arm64_sp, caller_sp);
        assert_eq!(regs_e.arm64_pc, BASE + 0x4000);
        assert_eq!(regs_e.arm64_x[19..=22], [0x1919, 0x2020, 0x2121, 0x2222]);
        assert_eq!(d_reg(&regs_e, 8), 0xAAAA_8888);
        assert_eq!(d_reg(&regs_e, 9), 0xBBBB_9999);

        // D) Flag=2 (packed fragment, body-only): even at begin_rva (insn 0), unwinds full body!
        let entry_f2 = PdataEntry { begin_rva: 0x1000, unwind_data: pack_pdata(2, 30, 1, 4, 0, 3, 96) };
        let mut regs_f2 = FullRegisters::default();
        regs_f2.arm64_sp = body_sp;
        regs_f2.arm64_x[29] = body_sp;
        regs_f2.arm64_pc = BASE + 0x1000; // offset 0!
        let res_f2 = virtual_unwind(&mut mem, 1, BASE, entry_f2, &mut regs_f2);
        assert_eq!(res_f2.establisher_frame, caller_sp);
        assert_eq!(regs_f2.arm64_sp, caller_sp);
        assert_eq!(regs_f2.arm64_pc, BASE + 0x4000);
        assert_eq!(regs_f2.arm64_x[19..=22], [0x1919, 0x2020, 0x2121, 0x2222]);
    }

    #[test]
    fn packed_cr0_cr1_and_cr2_unwind_all_canonical_shapes() {
        let mut mem = TestMem::default();
        let caller_sp = 0x0070_E000u64;

        // 1) CR=0: unchained leaf-with-stack (RegI=2, RegF=0, FrameSize=48 -> savsz=16, locsz=32)
        //    0: stp x19, x20, [sp, #-16]!
        //    1: sub sp, sp, #32
        mem.put_u64(caller_sp - 16, 0x1119);
        mem.put_u64(caller_sp - 8, 0x1120);
        let cr0 = PdataEntry { begin_rva: 0x2000, unwind_data: pack_pdata(1, 16, 0, 2, 0, 0, 48) };
        let mut regs = FullRegisters::default();
        regs.arm64_sp = caller_sp - 48;
        regs.arm64_x[30] = BASE + 0x5000;
        regs.arm64_pc = BASE + 0x2000 + 8 * 4;
        let res0 = virtual_unwind(&mut mem, 1, BASE, cr0, &mut regs);
        assert_eq!(res0.establisher_frame, caller_sp);
        assert_eq!(regs.arm64_sp, caller_sp);
        assert_eq!(regs.arm64_pc, BASE + 0x5000);
        assert_eq!(regs.arm64_x[19..=20], [0x1119, 0x1120]);

        // 2) CR=1, RegI=1, RegF=0, FrameSize=48 (savsz=16, locsz=32):
        //    0: sub sp, sp, #16
        //    1: stp x19, lr, [sp, #0]
        //    2: sub sp, sp, #32
        mem.put_u64(caller_sp - 16, 0x2219);
        mem.put_u64(caller_sp - 8, BASE + 0x6000);
        let cr1_pair = PdataEntry { begin_rva: 0x2100, unwind_data: pack_pdata(1, 16, 0, 1, 0, 1, 48) };
        let mut regs1 = FullRegisters::default();
        regs1.arm64_sp = caller_sp - 48;
        regs1.arm64_x[30] = BASE + 0xDEAD; // overwritten in body
        regs1.arm64_pc = BASE + 0x2100 + 6 * 4;
        let res1 = virtual_unwind(&mut mem, 1, BASE, cr1_pair, &mut regs1);
        assert_eq!(res1.establisher_frame, caller_sp);
        assert_eq!(regs1.arm64_sp, caller_sp);
        assert_eq!(regs1.arm64_pc, BASE + 0x6000);
        assert_eq!(regs1.arm64_x[19], 0x2219);

        // 3) CR=2 (pacibsp + stp x29,lr + mov x29,sp) with H=1 and RegI=1 (FrameSize=96 -> savsz=80, locsz=16)
        mem.put_u64(caller_sp - 80, 0x3319);
        mem.put_u64(caller_sp - 96, 0x0070_E200);
        mem.put_u64(caller_sp - 88, BASE + 0x7000);
        let cr2 = PdataEntry { begin_rva: 0x2200, unwind_data: pack_pdata(1, 24, 0, 1, 1, 2, 96) };
        let mut regs2 = FullRegisters::default();
        regs2.arm64_sp = caller_sp - 96;
        regs2.arm64_x[29] = caller_sp - 96;
        regs2.arm64_pc = BASE + 0x2200 + 12 * 4;
        let res2 = virtual_unwind(&mut mem, 1, BASE, cr2, &mut regs2);
        assert_eq!(res2.establisher_frame, caller_sp);
        assert_eq!(regs2.arm64_sp, caller_sp);
        assert_eq!(regs2.arm64_pc, BASE + 0x7000);
        assert_eq!(regs2.arm64_x[29], 0x0070_E200);
        assert_eq!(regs2.arm64_x[19], 0x3319);
    }

    #[test]
    fn unpacked_xdata_all_22_opcodes_extended_header_epilog_scopes_and_handler() {
        let mut mem = TestMem::default();
        // Test 1: Extended header (EpilogCount=0, CodeWords=0 -> word 1), E=0 (1 epilog scope),
        // X=1 (ExceptionHandlerRva + HandlerData), and opcodes:
        //   add_fp, save_fplr, save_freg, save_freg_x, save_fregp (+ save_next),
        //   save_fregp_x, save_lrpair, save_reg, save_reg_x, save_regp, save_regp_x,
        //   save_r19r20_x (+ save_next), alloc_s, alloc_m, alloc_l, set_fp, nop, pac_sign_lr, end_c, end.
        //
        // Let's split into two focused .xdata records so every single opcode's exact stack offset
        // and register effect is verified cleanly against memory!

        // Record A (at RVA 0x4000) for function at RVA 0x1000 (len = 40 insns):
        // Uses extended header word (epilog_count=1, code_words=7), X=1!
        // Prolog execution order (12 insns before end):
        //   0: pacibsp                           -> 0xFC
        //   1: stp x19, x20, [sp, #-96]!         -> 0x2C (save_r19r20_x: z=12 -> 96)
        //   2: stp x21, x22, [sp, #16]           -> 0xE6 (save_next)
        //   3: stp x23, lr, [sp, #32]            -> 0xD6, 0x84 (save_lrpair: r=2 -> x23, z=4 -> 32)
        //   4: str x25, [sp, #48]                -> 0xD1, 0x86 (save_reg: r=6 -> x25, z=6 -> 48)
        //   5: stp d8, d9, [sp, #64]             -> 0xD8, 0x08 (save_fregp: r=0 -> d8,d9, z=8 -> 64)
        //   6: stp d10, d11, [sp, #80]           -> 0xE6 (save_next)
        //   7: str d12, [sp, #-16]!              -> 0xDE, 0x81 (save_freg_x: r=4 -> d12, z=1 -> 16)
        //   8: str d13, [sp, #8]                 -> 0xDC, 0x41 (save_freg: r=5 -> 0xDD, 0x41! Wait: r=5 = 0b101 -> b0=0xDD, b1=(1<<6)|1=0x41)
        //   9: sub sp, sp, #256                  -> 0xC0, 0x10 (alloc_m: x=16 -> 256)
        //  10: stp x29, x30, [sp, #16]           -> 0x42 (save_fplr: z=2 -> 16)
        //  11: nop                               -> 0xE3 (nop)
        //  12: add x29, sp, #16                  -> 0xE2, 0x02 (add_fp: x=2 -> 16)
        //
        // In .xdata (reverse order of 0..=12):
        //   [0xE2, 0x02] (add_fp 16)
        //   [0xE3]       (nop)
        //   [0x42]       (save_fplr 16)
        //   [0xC0, 0x10] (alloc_m 256)
        //   [0xDD, 0x41] (save_freg d13, 8)
        //   [0xDE, 0x81] (save_freg_x d12, 16)
        //   [0xE6]       (save_next -> d10,d11 at 80)
        //   [0xD8, 0x08] (save_fregp d8,d9 at 64)
        //   [0xD1, 0x86] (save_reg x25, 48)
        //   [0xD6, 0x84] (save_lrpair x23, lr, 32)
        //   [0xE6]       (save_next -> x21,x22 at 16)
        //   [0x2C]       (save_r19r20_x 96)
        //   [0xFC]       (pac_sign_lr)
        //   [0xE4]       (end) -> 19 bytes total!
        // Plus at byte index 20..28, a dedicated epilog stream:
        //   [0x42, 0xC0, 0x10, 0xDD, 0x41, 0xDE, 0x81, 0xE4] (restoring fplr, +256, d13, d12+16, then end? Let's put full epilog!)
        let mut codes_a: Vec<u8> = vec![
            0xE2, 0x02, // 0..2: add_fp 16
            0xE3,       // 2: nop
            0x42,       // 3: save_fplr 16   <-- epilog starts here (byte index 3)!
            0xC0, 0x10, // 4..6: alloc_m 256
            0xDD, 0x41, // 6..8: save_freg d13, 8
            0xDE, 0x81, // 8..10: save_freg_x d12, 16
            0xE6,       // 10: save_next (d10, d11)
            0xD8, 0x08, // 11..13: save_fregp d8, d9, 64
            0xD1, 0x86, // 13..15: save_reg x25, 48
            0xD6, 0x84, // 15..17: save_lrpair x23, lr, 32
            0xE6,       // 17: save_next (x21, x22)
            0x2C,       // 18: save_r19r20_x 96
            0xFC,       // 19: pac_sign_lr
            0xE4,       // 20: end
        ];
        while codes_a.len() % 4 != 0 {
            codes_a.push(0xE3);
        }
        let code_words_a = (codes_a.len() / 4) as u32;
        let xdata_a = BASE + 0x4000;
        // hdr0: FunctionLength=40, Vers=0, X=1 (bit 20), E=0 (bit 21), EpilogCount=0, CodeWords=0 (extended!)
        mem.put_u32(xdata_a, 40 | (1 << 20));
        // hdr1: ext_epilog_count=1, ext_code_words=code_words_a
        mem.put_u32(xdata_a + 4, 1 | (code_words_a << 16));
        // epilog scope 0: start_offset = 28 (covers 28..=39: 11 epilog insns + ret at 39? Let's check: from byte 3 to 0xE4 there are 11 ops -> 28..=39!), start_index = 3
        mem.put_u32(xdata_a + 8, 28 | (3 << 22));
        mem.put_bytes(xdata_a + 12, &codes_a);
        let handler_at_a = xdata_a + 12 + codes_a.len() as u64;
        mem.put_u32(handler_at_a, 0x8800); // ExceptionHandlerRva
        mem.put_u32(handler_at_a + 4, 0xCAFE_1234); // HandlerData

        let caller_sp = 0x0070_C000u64;
        let sp_after_96 = caller_sp - 96;
        let sp_after_d12 = sp_after_96 - 16;
        let sp_body = sp_after_d12 - 256;

        mem.put_u64(sp_after_96, 0xA019);
        mem.put_u64(sp_after_96 + 8, 0xA020);
        mem.put_u64(sp_after_96 + 16, 0xA021);
        mem.put_u64(sp_after_96 + 24, 0xA022);
        mem.put_u64(sp_after_96 + 32, 0xA023);
        mem.put_u64(sp_after_96 + 40, BASE + 0x7770); // lr saved by save_lrpair (overridden by earlier save_fplr? Wait: in unwind order save_fplr runs first, then save_lrpair runs later and restores caller's true LR!)
        mem.put_u64(sp_after_96 + 48, 0xA025);
        mem.put_u64(sp_after_96 + 64, 0xF008);
        mem.put_u64(sp_after_96 + 72, 0xF009);
        mem.put_u64(sp_after_96 + 80, 0xF010);
        mem.put_u64(sp_after_96 + 88, 0xF011);
        mem.put_u64(sp_after_d12, 0xF012);
        mem.put_u64(sp_after_d12 + 8, 0xF013);
        mem.put_u64(sp_body + 16, 0x0070_C800); // caller FP
        mem.put_u64(sp_body + 24, BASE + 0x6660);

        let entry_a = PdataEntry { begin_rva: 0x1000, unwind_data: 0x4000 };
        let mut regs = FullRegisters::default();
        regs.arm64_sp = sp_body - 64; // dynamic alloca below sp_body, undone by add_fp 16!
        regs.arm64_x[29] = sp_body + 16;
        regs.arm64_pc = BASE + 0x1000 + 20 * 4; // in body!
        let res_a = virtual_unwind(&mut mem, 1, BASE, entry_a, &mut regs);
        assert_eq!(res_a.handler_rva, Some(0x8800));
        assert_eq!(res_a.handler_data_va, handler_at_a + 4);
        assert_eq!(res_a.establisher_frame, caller_sp);
        assert_eq!(regs.arm64_sp, caller_sp);
        assert_eq!(regs.arm64_pc, BASE + 0x7770);
        assert_eq!(regs.arm64_x[29], 0x0070_C800);
        assert_eq!(regs.arm64_x[19..=23], [0xA019, 0xA020, 0xA021, 0xA022, 0xA023]);
        assert_eq!(regs.arm64_x[25], 0xA025);
        assert_eq!(d_reg(&regs, 8), 0xF008);
        assert_eq!(d_reg(&regs, 9), 0xF009);
        assert_eq!(d_reg(&regs, 10), 0xF010);
        assert_eq!(d_reg(&regs, 11), 0xF011);
        assert_eq!(d_reg(&regs, 12), 0xF012);
        assert_eq!(d_reg(&regs, 13), 0xF013);

        // Unwinding inside epilog scope (insn 29: save_fplr at index 3 already ran in guest; remaining 10 ops run, handler suppressed!)
        let mut regs_ep = FullRegisters::default();
        regs_ep.arm64_sp = sp_body;
        regs_ep.arm64_x[29] = 0x0070_C800;
        regs_ep.arm64_pc = BASE + 0x1000 + 29 * 4;
        let res_ep = virtual_unwind(&mut mem, 1, BASE, entry_a, &mut regs_ep);
        assert_eq!(res_ep.handler_rva, None, "handler must not run in epilog");
        assert_eq!(res_ep.establisher_frame, caller_sp);
        assert_eq!(regs_ep.arm64_sp, caller_sp);
        assert_eq!(regs_ep.arm64_pc, BASE + 0x7770);

        // Record B (at RVA 0x4200) for remaining opcodes:
        //   set_fp (0xE1), save_fplr_x (0x81 -> 16), alloc_s (0x02 -> 32),
        //   alloc_l (0xE0, 0x00, 0x01, 0x00 -> 4096), save_regp (0xC8, 0x82 -> x21,x22 at 16),
        //   save_regp_x (0xCC, 0x03 -> x19,x20 at #-32!), save_reg_x (0xD4, 0xC1 -> x25 at #-16!),
        //   save_fregp_x (0xDA, 0x81 -> d10,d11 at #-16!), end_c (0xE5) chaining into parent op!
        // Fragment at 0x3000 has 1 own prolog insn before 0xE5 (alloc_s 32 -> 0x02),
        // then 0xE5 (end_c), then parent already-executed ops:
        //   set_fp (0xE1)
        //   save_fplr_x 16 (0x81)
        //   alloc_l 4096 (0xE0, 0x00, 0x01, 0x00)
        //   save_fregp_x d10,d11, 16 (0xDA, 0x81: r=2 -> b0=0xDA, b1=(2<<6)|1=0x81)
        //   save_reg_x x25, 16 (0xD4, 0xC1: r=6 -> b0=0xD4, b1=(6<<5)|1=0xC1)
        //   save_regp x21,x22, 16 (0xC8, 0x82)
        //   save_regp_x x19,x20, 32 (0xCC, 0x03)
        //   end (0xE4)
        let mut codes_b: Vec<u8> = vec![
            0x02,                   // alloc_s 32 (own fragment prolog insn 0)
            0xE5,                   // end_c!
            0xE1,                   // set_fp
            0x81,                   // save_fplr_x 16
            0xE0, 0x00, 0x01, 0x00, // alloc_l 4096
            0xDA, 0x81,             // save_fregp_x d10,d11, 16
            0xD4, 0xC1,             // save_reg_x x25, 16
            0xC8, 0x82,             // save_regp x21,x22, 16
            0xCC, 0x03,             // save_regp_x x19,x20, 32
            0xE4,                   // end
        ];
        while codes_b.len() % 4 != 0 {
            codes_b.push(0xE3);
        }
        let cw_b = (codes_b.len() / 4) as u32;
        let xdata_b = BASE + 0x4200;
        mem.put_u32(xdata_b, 20 | (1 << 21) | (cw_b << 27));
        mem.put_bytes(xdata_b + 4, &codes_b);

        let sp0 = 0x0070_A000u64;
        let sp1 = sp0 - 32;   // after save_regp_x x19,x20, 32 (+ x21,x22 at +16)
        let sp2 = sp1 - 16;   // after save_reg_x x25, 16
        let sp3 = sp2 - 16;   // after save_fregp_x d10,d11, 16
        let sp4 = sp3 - 4096; // after alloc_l 4096
        let sp5 = sp4 - 16;   // after save_fplr_x 16 & set_fp (fp = sp5)

        mem.put_u64(sp1, 0xB019);
        mem.put_u64(sp1 + 8, 0xB020);
        mem.put_u64(sp1 + 16, 0xB021);
        mem.put_u64(sp1 + 24, 0xB022);
        mem.put_u64(sp2, 0xB025);
        mem.put_u64(sp3, 0xD010);
        mem.put_u64(sp3 + 8, 0xD011);
        mem.put_u64(sp5, 0x0070_A900);
        mem.put_u64(sp5 + 8, BASE + 0x8888);

        // Even at insn_offset == 0 (start of fragment, BEFORE alloc_s 32 ran),
        // own prolog (0x02) is skipped while everything AFTER end_c (0xE5) still unwinds!
        let entry_b = PdataEntry { begin_rva: 0x3000, unwind_data: 0x4200 };
        let mut regs_b = FullRegisters::default();
        regs_b.arm64_sp = sp5;
        regs_b.arm64_x[29] = sp5;
        regs_b.arm64_pc = BASE + 0x3000; // offset 0!
        let res_b = virtual_unwind(&mut mem, 1, BASE, entry_b, &mut regs_b);
        assert_eq!(res_b.establisher_frame, sp0);
        assert_eq!(regs_b.arm64_sp, sp0);
        assert_eq!(regs_b.arm64_pc, BASE + 0x8888);
        assert_eq!(regs_b.arm64_x[29], 0x0070_A900);
        assert_eq!(regs_b.arm64_x[19..=22], [0xB019, 0xB020, 0xB021, 0xB022]);
        assert_eq!(regs_b.arm64_x[25], 0xB025);
        assert_eq!(d_reg(&regs_b, 10), 0xD010);
        assert_eq!(d_reg(&regs_b, 11), 0xD011);
    }
}
