//! Copies left out of a plan (#2054): the GLSL compiler copies values
//! from temporary to temporary at every expression, argument and return
//! (`mov`), and in egui's fragment shader most of the instructions a
//! quad runs were such copies. A planned `mov` into a temporary that
//! nothing else writes, read only by planned steps after it in the same
//! run of planned steps (no flow, call, sample or other instruction in
//! between, so the same lanes run all of them), each reading only
//! components it wrote, while its source is not written in between,
//! is left out: those steps read its source through its swizzle
//! instead. They read the same bits from the same lanes, so they
//! compute what they did; a copy nothing reads at all goes too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::super::decode::{file, op, Program};
use super::{runner, Step, To};

/// Where a step reads: per source, the bank register and the components
/// read (bit per component), for the sources the opcode has.
pub(super) fn reads(program: &Program, pc: usize, s: &Step) -> Vec<(usize, usize, u8)> {
    let opcode = program.instructions[pc].opcode;
    let count = runner(opcode).map_or(0, |r| r.1);
    let dot = match opcode {
        op::DP2 => 2,
        op::DP3 => 3,
        op::DP4 => 4,
        _ => 0,
    };
    (0..count)
        .map(|k| {
            let components = if dot > 0 { 0..dot } else { 0..4 };
            let read = components.filter(|&c| dot > 0 || s.mask & (1 << c) != 0).fold(0u8, |m, c| m | 1 << s.swizzle[k][c]);
            (k, s.from[k] as usize, read)
        })
        .collect()
}

/// Leave the copies described above out of `steps` (the plan of
/// `program`, its first `temps` bank registers the temporaries): each
/// one's step becomes `skip`, its readers read its source. Returns how
/// many it left out.
pub(super) fn copies(program: &Program, steps: &mut [Option<Step>], temps: usize, skip: super::Run) -> usize {
    let n = steps.len().min(program.instructions.len());
    // Runs of planned steps (any other instruction ends one; every place
    // flow goes to is such an instruction or the one after it), and the
    // temporaries an instruction that is not planned names (as any
    // operand, or an index): those are left alone.
    let mut block = vec![0usize; n];
    let mut opaque = vec![false; temps];
    let mut current = 0;
    for pc in 0..n {
        if steps[pc].is_none() {
            current += 1;
            let ins = program.instructions[pc];
            for o in &program.operands[ins.first as usize..ins.first as usize + ins.count as usize] {
                let named = core::iter::once((o.file, o.index[0])).chain(o.relative.iter().flatten().map(|r| (r.file, r.index[0])));
                for (f, index) in named {
                    if f == file::TEMP {
                        if let Some(x) = opaque.get_mut(index as usize) {
                            *x = true;
                        }
                    }
                }
            }
            current += 1;
        }
        block[pc] = current;
    }
    let mut gone = vec![false; n];
    for m in 0..n {
        let Some(copy) = steps[m] else { continue };
        if program.instructions[m].opcode != op::MOV || copy.saturate || copy.modifier[0] != 0 {
            continue;
        }
        let To::Temp(d) = copy.to else { continue };
        let source = copy.from[0] as usize;
        if d >= temps || source == d || opaque[d] {
            continue;
        }
        // Its only writer, and its readers: all after it in its run.
        let mut ok = true;
        let mut readers = Vec::new();
        for p in 0..n {
            let Some(s) = steps[p].as_ref().filter(|_| !gone[p]) else { continue };
            if p != m && matches!(s.to, To::Temp(t) if t == d) {
                ok = false;
                break;
            }
            for (k, register, read) in reads(program, p, s) {
                if register != d {
                    continue;
                }
                if p <= m || block[p] != block[m] || read & !copy.mask != 0 {
                    ok = false;
                    break;
                }
                readers.push((p, k));
            }
            if !ok {
                break;
            }
        }
        if !ok {
            continue;
        }
        // Its source the same until the last reader has read it.
        let last = readers.iter().map(|r| r.0).max().unwrap_or(m);
        if source < temps && (m + 1..last).any(|p| steps[p].as_ref().is_some_and(|s| !gone[p] && matches!(s.to, To::Temp(t) if t == source))) {
            continue;
        }
        for (p, k) in readers {
            if let Some(s) = steps[p].as_mut() {
                s.from[k] = source as u32;
                s.swizzle[k] = s.swizzle[k].map(|c| copy.swizzle[0][c as usize]);
            }
        }
        gone[m] = true;
        if let Some(s) = steps[m].as_mut() {
            s.run = skip;
            s.gone = true;
        }
    }
    gone.iter().filter(|&&g| g).count()
}

#[cfg(test)]
mod tests;
