//! A straight run's copies and dead steps taken out (#2202). A straight
//! run is code without flow, the same for every quad of a draw, so what
//! `forward` can only do within a run of planned steps holds for all of
//! it: a planned step that reads a copy's destination (only components
//! the copy wrote, while neither the copy's source nor its destination
//! has been written since) reads the copy's source instead, the same
//! bits. Then a planned step whose result nothing reads afterwards goes:
//! not an output, not read by a later step, and not a temporary that the
//! run reads before writing (a run's next quad would read it: kept as the
//! interpreter leaves it). Instructions that are not planned are left as
//! they are, and taken to read (and not to write) every temporary they
//! name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::super::decode::{file, op, Program};
use super::{forward::reads, Step, To};

/// The temporaries an instruction that is not planned names (as an
/// operand, or in an index).
fn names(program: &Program, s: &Step) -> Vec<usize> {
    let ins = program.instructions[s.pc()];
    let mut out = Vec::new();
    for o in &program.operands[ins.first as usize..ins.first as usize + ins.count as usize] {
        let named = core::iter::once((o.file, o.index[0])).chain(o.relative.iter().flatten().map(|r| (r.file, r.index[0])));
        for (f, index) in named {
            if f == file::TEMP {
                out.push(index as usize);
            }
        }
    }
    out
}

/// What a step reads of the temporaries (the first `temps` bank
/// registers): (source, register, components).
fn temp_reads(program: &Program, s: &Step, temps: usize) -> Vec<(usize, usize, u8)> {
    if !s.planned {
        return names(program, s).into_iter().filter(|&t| t < temps).map(|t| (usize::MAX, t, 0xF)).collect();
    }
    reads(program, s.pc(), s).into_iter().filter(|r| r.1 < temps).collect()
}

/// Copies forwarded to their readers, then dead steps dropped, in the
/// straight run `steps` of `program` (its first `temps` bank registers
/// the temporaries). Returns how many steps went.
pub(in super::super) fn trim(program: &Program, steps: &mut Vec<Step>, temps: usize) -> usize {
    let n = steps.len();
    for i in 0..n {
        let copy = steps[i];
        if !copy.planned || program.instructions[copy.pc()].opcode != op::MOV || copy.saturate || copy.modifier[0] != 0 {
            continue;
        }
        let To::Temp(d) = copy.to else { continue };
        let source = copy.from[0] as usize;
        if source == d {
            continue;
        }
        // The source's components the copy took.
        let taken = (0..4).filter(|&c| copy.mask & (1 << c) != 0).fold(0u8, |m, c| m | 1 << copy.swizzle[0][c]);
        for j in i + 1..n {
            if !steps[j].planned {
                let named = names(program, &steps[j]);
                if named.contains(&d) || named.contains(&source) {
                    break;
                }
                continue;
            }
            for (k, register, read) in reads(program, steps[j].pc(), &steps[j]) {
                if register == d && read & !copy.mask == 0 {
                    let s = &mut steps[j];
                    s.from[k] = source as u32;
                    s.swizzle[k] = s.swizzle[k].map(|c| copy.swizzle[0][c as usize]);
                }
            }
            // (A step reads its sources before it writes.)
            if let To::Temp(t) = steps[j].to {
                if (t == d && steps[j].mask & copy.mask != 0) || (t == source && steps[j].mask & taken != 0) {
                    break;
                }
            }
        }
    }
    // The temporaries' components a run reads before it writes them.
    let mut written = vec![0u8; temps];
    let mut exposed = vec![0u8; temps];
    for s in steps.iter() {
        for (_, register, read) in temp_reads(program, s, temps) {
            exposed[register] |= read & !written[register];
        }
        if let (true, To::Temp(t)) = (s.planned, s.to) {
            if t < temps {
                written[t] |= s.mask;
            }
        }
    }
    // Live after the run: those (the next quad's run reads them).
    let mut live = exposed;
    let mut keep = vec![true; n];
    for i in (0..n).rev() {
        let s = steps[i];
        if s.planned {
            // (A plan writes only temporaries of the program.)
            if let To::Temp(t) = s.to {
                if live.get(t).is_none_or(|&l| l & s.mask == 0) {
                    keep[i] = false;
                    continue;
                }
                live[t] &= !s.mask;
            }
        }
        for (_, register, read) in temp_reads(program, &s, temps) {
            live[register] |= read;
        }
    }
    let mut at = 0;
    steps.retain(|_| {
        at += 1;
        keep[at - 1]
    });
    n - steps.len()
}
