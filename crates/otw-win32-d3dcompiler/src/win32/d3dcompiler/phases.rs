//! A hull shader's patch constant function split into phases as fxc
//! splits it (#393): each patch constant (or group of them that share
//! work) computed by a fork phase of its own, the elements of an array
//! that are all computed the same way (`SV_TessFactor[4]` set in a loop)
//! by one fork phase run once per element (`dcl_hs_fork_phase_instance_count`,
//! the element picked by `vForkInstanceID`), and a constant computed from
//! others (an inside factor from the edges) by a join phase that reads
//! what the fork phases wrote (`vpc#`) instead of computing it again.
//!
//! The patch constant function is generated as one stream of
//! instructions that ends by copying its result to the outputs. The
//! split works on that stream: it is cut into units (an instruction, or
//! a whole `if`/`loop`/`switch` at the top level), and for each output
//! the units its value depends on are found by walking back from the
//! copy (a backward slice over registers, component by component; a
//! write inside a branch or loop, or through a run-time index, may not
//! happen and so hides nothing before it). Units no output depends on
//! are left out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dxbc::destinations;
use otw_shader::dxbc::{file, op, Instruction, Operand, Relative};

/// An instruction with its operands.
pub(super) type Code = (Instruction, Vec<Operand>);

/// A patch constant as placed: its register and components, and its
/// semantic (an array's elements share the name, by index).
#[derive(Clone, Debug)]
pub(super) struct Output {
    pub register: u32,
    pub mask: u8,
    pub semantic: String,
    pub index: u32,
}

/// A fork or join phase: how many instances, its instructions (without
/// the closing `ret`), the outputs it writes (indices into the outputs
/// given), and for an instanced phase the output range it indexes
/// (first register, count, components).
#[derive(Clone, Debug)]
pub(super) struct Phase {
    pub join: bool,
    pub instances: u32,
    pub code: Vec<Code>,
    pub outputs: Vec<usize>,
    pub index_range: Option<(u32, u32, u8)>,
}

/// A place a value is kept: a temporary's component, an indexable
/// temporary's (or all of one, through a run-time index), an output's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Temp(u32, u8),
    X(u32, u32, u8),
    XAll(u32),
    Out(u32, u8),
    OutAll,
}

impl Key {
    /// Whether a write to `self` may change what `read` holds.
    fn reaches(self, read: Key) -> bool {
        match (self, read) {
            (Key::XAll(a), Key::X(b, ..)) | (Key::X(a, ..), Key::XAll(b)) | (Key::XAll(a), Key::XAll(b)) => a == b,
            (Key::OutAll, Key::Out(..)) | (Key::Out(..), Key::OutAll) | (Key::OutAll, Key::OutAll) => true,
            (w, r) => w == r,
        }
    }
}

/// Instructions whose result component i reads component i of each
/// source (through its swizzle): the ones whose sources may be replaced
/// component by component.
fn componentwise(opcode: u16) -> bool {
    matches!(
        opcode,
        op::ADD
            | op::MUL
            | op::MAD
            | op::MIN
            | op::MAX
            | op::DIV
            | op::MOV
            | op::MOVC
            | op::EQ
            | op::NE
            | op::LT
            | op::GE
            | op::SQRT
            | op::RSQ
            | op::EXP
            | op::LOG
            | op::FRC
            | op::ROUND_NE
            | op::ROUND_NI
            | op::ROUND_PI
            | op::ROUND_Z
            | op::RCP
            | op::IADD
            | op::AND
            | op::OR
            | op::XOR
            | op::NOT
            | op::ITOF
            | op::FTOI
            | op::FTOU
            | op::UTOF
            | op::IMAX
            | op::IMIN
            | op::UMAX
            | op::UMIN
            | op::ISHL
            | op::ISHR
            | op::USHR
            | op::IEQ
            | op::INE
            | op::ILT
            | op::IGE
            | op::ULT
            | op::UGE
            | op::INEG
    )
}

/// The components of source operand `o` an instruction reads: by its
/// destination's mask for a component-wise instruction, else every
/// component its swizzle names.
fn read_components(inst: &Instruction, ops: &[Operand], o: &Operand) -> Vec<u8> {
    let dsts = destinations(inst.opcode);
    let mut out: Vec<u8> = Vec::new();
    if componentwise(inst.opcode) && dsts == 1 {
        let m = ops[0].mask;
        for i in 0..4 {
            if m & (1 << i) != 0 {
                out.push(o.swizzle[i] & 3);
            }
        }
    } else {
        out.extend(o.swizzle.iter().map(|s| s & 3));
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn relative_keys(o: &Operand, keys: &mut Vec<Key>) {
    for r in o.relative.iter().flatten() {
        match r.file {
            file::TEMP => keys.push(Key::Temp(r.index[0], r.component & 3)),
            file::INDEXABLE_TEMP => keys.push(Key::X(r.index[0], r.index[1], r.component & 3)),
            _ => {}
        }
    }
}

/// What an operand names, for `components`.
fn keys_of(o: &Operand, components: &[u8], keys: &mut Vec<Key>) {
    match o.file {
        file::TEMP => keys.extend(components.iter().map(|&c| Key::Temp(o.index[0], c))),
        file::INDEXABLE_TEMP if o.relative[1].is_some() => keys.push(Key::XAll(o.index[0])),
        file::INDEXABLE_TEMP => keys.extend(components.iter().map(|&c| Key::X(o.index[0], o.index[1], c))),
        file::OUTPUT if o.relative[0].is_some() => keys.push(Key::OutAll),
        file::OUTPUT => keys.extend(components.iter().map(|&c| Key::Out(o.index[0], c))),
        _ => {}
    }
}

/// A unit: instructions `start..end` (a single instruction, or a flow
/// construct whole), what they read and write, and what they surely
/// overwrite.
#[derive(Clone, Debug, Default)]
struct Unit {
    start: usize,
    end: usize,
    reads: Vec<Key>,
    writes: Vec<Key>,
    kills: Vec<Key>,
}

fn instruction_keys(inst: &Instruction, ops: &[Operand], reads: &mut Vec<Key>, writes: &mut Vec<Key>) {
    let dsts = destinations(inst.opcode).min(ops.len());
    for (n, o) in ops.iter().enumerate() {
        relative_keys(o, reads);
        if n < dsts {
            let comps: Vec<u8> = (0..4).filter(|c| o.mask & (1 << c) != 0).collect();
            keys_of(o, &comps, writes);
        } else {
            keys_of(o, &read_components(inst, ops, o), reads);
        }
    }
}

fn units(code: &[Code]) -> Vec<Unit> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < code.len() {
        let mut depth = 0i32;
        let mut end = at;
        loop {
            match code[end].0.opcode {
                op::IF | op::LOOP | op::SWITCH => depth += 1,
                op::ENDIF | op::ENDLOOP | op::ENDSWITCH => depth -= 1,
                _ => {}
            }
            end += 1;
            if depth <= 0 || end >= code.len() {
                break;
            }
        }
        let mut u = Unit { start: at, end, ..Unit::default() };
        for (inst, ops) in &code[at..end] {
            instruction_keys(inst, ops, &mut u.reads, &mut u.writes);
        }
        // One instruction surely writes what it names (not through a
        // run-time index); a construct may not.
        if end == at + 1 {
            u.kills = u.writes.iter().copied().filter(|k| matches!(k, Key::Temp(..) | Key::X(..) | Key::Out(..))).collect();
        }
        u.reads.sort_unstable();
        u.reads.dedup();
        u.writes.sort_unstable();
        u.writes.dedup();
        out.push(u);
        at = end;
    }
    out
}

/// The units (by index, in order) the values in `want` depend on.
fn slice(units: &[Unit], want: &[Key]) -> Vec<usize> {
    let mut need: Vec<Key> = want.to_vec();
    let mut taken = Vec::new();
    for (i, u) in units.iter().enumerate().rev() {
        if !u.writes.iter().any(|w| need.iter().any(|r| w.reaches(*r))) {
            continue;
        }
        taken.push(i);
        need.retain(|r| !u.kills.contains(r));
        for r in &u.reads {
            if !need.contains(r) {
                need.push(*r);
            }
        }
    }
    taken.reverse();
    taken
}

/// Whether the program can be split: nothing but registers changes (no
/// memory written, no calls).
fn splittable(code: &[Code]) -> bool {
    code.iter().all(|(i, _)| {
        !matches!(
            i.opcode,
            op::STORE_UAV_TYPED | op::STORE_RAW | op::STORE_STRUCTURED | op::ATOMIC_AND..=op::IMM_ATOMIC_UMIN | op::SYNC | op::CALL | op::CALLC
                | op::INTERFACE_CALL | op::LABEL | op::RET | op::RETC
        )
    })
}

/// The patch constant function `code` (without its `ret`) as phases.
pub(super) fn split(code: &[Code], outputs: &[Output]) -> Vec<Phase> {
    let phases = split_with(code, outputs, true);
    // A join phase reads only what fork phases wrote: when work shared
    // with a value read that way put both in one phase, no joins.
    let written_by_joins: Vec<(u32, u8)> =
        phases.iter().filter(|p| p.join).flat_map(|p| p.outputs.iter().map(|&j| (outputs[j].register, outputs[j].mask))).collect();
    let read = |p: &Phase| {
        p.code.iter().flat_map(|(_, ops)| ops.iter()).any(|o| {
            o.file == file::INPUT_PATCH_CONSTANT
                && written_by_joins.iter().any(|&(r, m)| r == o.index[0] && o.swizzle.iter().any(|&c| m & (1 << (c & 3)) != 0))
        })
    };
    if phases.iter().any(read) {
        return split_with(code, outputs, false);
    }
    phases
}

fn split_with(code: &[Code], outputs: &[Output], joins: bool) -> Vec<Phase> {
    let whole = || {
        let mut code = code.to_vec();
        compact_temps(&mut code);
        vec![Phase { join: false, instances: 1, code, outputs: (0..outputs.len()).collect(), index_range: None }]
    };
    if outputs.is_empty() || !splittable(code) {
        return whole();
    }
    let want = |o: &Output| -> Vec<Key> { (0..4).filter(|c| o.mask & (1 << c) != 0).map(|c| Key::Out(o.register, c)).collect() };
    let code = if joins { join_reads(code, outputs) } else { code.to_vec() };
    let units = units(&code);
    let slices: Vec<Vec<usize>> = outputs.iter().map(|o| slice(&units, &want(o))).collect();

    // Nodes: an array computed the same way for each element, or one
    // output.
    let mut node_of: Vec<usize> = (0..outputs.len()).collect();
    let mut instanced: Vec<Option<(Vec<usize>, Vec<Code>)>> = vec![None; outputs.len()];
    let mut k = 0;
    while k < outputs.len() {
        let run: Vec<usize> = (k..outputs.len())
            .take_while(|&j| {
                let (a, b) = (&outputs[k], &outputs[j]);
                b.semantic.eq_ignore_ascii_case(&a.semantic)
                    && b.index == a.index + (j - k) as u32
                    && b.register == a.register + (j - k) as u32
                    && b.mask == a.mask
            })
            .collect();
        if run.len() > 1 {
            if let Some(code) = instance(&code, &units, &slices, &run) {
                for &j in &run {
                    node_of[j] = k;
                }
                instanced[k] = Some((run.clone(), code));
            }
        }
        k += run.len().max(1);
    }

    // Nodes that share work become one phase (union by shared units).
    let mut group: Vec<usize> = (0..outputs.len()).map(|j| node_of[j]).collect();
    let find = |g: &[usize], mut x: usize| {
        while g[x] != x {
            x = g[x];
        }
        x
    };
    for a in 0..outputs.len() {
        for b in a + 1..outputs.len() {
            if slices[a].iter().any(|u| slices[b].contains(u)) {
                let (ra, rb) = (find(&group, a), find(&group, b));
                if ra != rb {
                    group[ra.max(rb)] = ra.min(rb);
                }
            }
        }
    }
    let roots: Vec<usize> = (0..outputs.len()).map(|j| find(&group, j)).collect();
    let mut order: Vec<usize> = roots.clone();
    order.sort_unstable();
    order.dedup();
    let mut phases = Vec::new();
    for root in order {
        let members: Vec<usize> = (0..outputs.len()).filter(|&j| roots[j] == root).collect();
        // An instanced array alone in its group keeps its instances.
        if let Some((run, code)) = instanced[root].clone().filter(|(run, _)| *run == members) {
            let first = &outputs[run[0]];
            phases.push(Phase {
                join: false,
                instances: run.len() as u32,
                code,
                outputs: run.clone(),
                index_range: Some((first.register, run.len() as u32, first.mask)),
            });
            continue;
        }
        let mut taken: Vec<usize> = members.iter().flat_map(|&j| slices[j].iter().copied()).collect();
        taken.sort_unstable();
        taken.dedup();
        let body: Vec<Code> = taken.iter().flat_map(|&u| code[units[u].start..units[u].end].iter().cloned()).collect();
        let join = body.iter().any(|(_, ops)| ops.iter().any(|o| o.file == file::INPUT_PATCH_CONSTANT));
        phases.push(Phase { join, instances: 1, code: body, outputs: members, index_range: None });
    }
    for p in &mut phases {
        compact_temps(&mut p.code);
    }
    // Fork phases first (by their first output's register), then joins.
    let key = |p: &Phase| (p.join, p.outputs.iter().map(|&j| (outputs[j].register, outputs[j].mask.trailing_zeros())).min());
    phases.sort_by_key(key);
    phases
}

/// The elements `run` of an array as one instanced phase: when each
/// element's instructions are the first element's with some registers
/// one further on per element (an output, a control point, an indexable
/// temporary's or constant buffer's register) and temporaries renamed,
/// the first element's instructions with those registers indexed by the
/// instance (`vForkInstanceID`, in a new temporary).
fn instance(code: &[Code], units: &[Unit], slices: &[Vec<usize>], run: &[usize]) -> Option<Vec<Code>> {
    let flat = |j: usize| -> Vec<Code> { slices[j].iter().flat_map(|&u| code[units[u].start..units[u].end].iter().cloned()).collect() };
    let first = flat(run[0]);
    // (instruction, operand, dimension) that move with the element.
    let mut moving: Vec<(usize, usize, usize)> = Vec::new();
    for (k, &j) in run.iter().enumerate().skip(1) {
        let other = flat(j);
        if other.len() != first.len() {
            return None;
        }
        let mut temps: Vec<(u32, u32)> = Vec::new();
        let mut rename = |a: u32, b: u32| -> bool {
            match temps.iter().find(|t| t.0 == a || t.1 == b) {
                Some(t) => *t == (a, b),
                None => {
                    temps.push((a, b));
                    true
                }
            }
        };
        for (n, ((ia, oa), (ib, ob))) in first.iter().zip(&other).enumerate() {
            if ia.opcode != ib.opcode
                || ia.saturate != ib.saturate
                || ia.nonzero != ib.nonzero
                || ia.return_type != ib.return_type
                || ia.offset != ib.offset
                || oa.len() != ob.len()
            {
                return None;
            }
            for (m, (a, b)) in oa.iter().zip(ob).enumerate() {
                if a.file != b.file || a.mask != b.mask || a.swizzle != b.swizzle || a.modifier != b.modifier || a.dims != b.dims || a.value != b.value {
                    return None;
                }
                for d in 0..3 {
                    match (a.relative[d], b.relative[d]) {
                        (None, None) => {}
                        (Some(ra), Some(rb)) if ra.file == rb.file && ra.component == rb.component => {
                            if ra.file == file::TEMP {
                                if !rename(ra.index[0], rb.index[0]) {
                                    return None;
                                }
                            } else if ra.index != rb.index {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                }
                for d in 0..a.dims as usize {
                    // Temporaries: renamed, consistently.
                    if a.file == file::TEMP && d == 0 {
                        if !rename(a.index[0], b.index[0]) {
                            return None;
                        }
                        continue;
                    }
                    if a.index[d] == b.index[d] {
                        if moving.contains(&(n, m, d)) {
                            return None;
                        }
                        continue;
                    }
                    let movable = a.relative[d].is_none()
                        && match a.file {
                            file::OUTPUT | file::INPUT_PATCH_CONSTANT => d == 0,
                            file::INPUT_CONTROL_POINT | file::OUTPUT_CONTROL_POINT => d == 0,
                            file::INDEXABLE_TEMP | file::CONSTANT_BUFFER => d == 1,
                            _ => false,
                        };
                    if !movable || b.index[d] != a.index[d] + k as u32 {
                        return None;
                    }
                    if k == 1 {
                        moving.push((n, m, d));
                    } else if !moving.contains(&(n, m, d)) {
                        return None;
                    }
                }
            }
        }
    }
    // The register the instance is read into: past every temporary the
    // instructions use.
    let mut top = 0;
    for (_, ops) in &first {
        for o in ops {
            if o.file == file::TEMP {
                top = top.max(o.index[0] + 1);
            }
            for r in o.relative.iter().flatten() {
                if r.file == file::TEMP {
                    top = top.max(r.index[0] + 1);
                }
            }
        }
    }
    let at = Relative { file: file::TEMP, index: [top, 0], component: 0 };
    let mut out = Vec::with_capacity(first.len() + 1);
    let load = Instruction { opcode: op::MOV, saturate: false, nonzero: false, return_type: 0, offset: [0; 3], first: 0, count: 2, target: 0 };
    let dst = Operand { file: file::TEMP, mask: 1, swizzle: [0, 1, 2, 3], modifier: 0, dims: 1, index: [top, 0, 0], relative: [None; 3], value: [0; 4] };
    let src = Operand { file: file::INPUT_FORK_INSTANCE_ID, mask: 0xF, swizzle: [0; 4], modifier: 0, dims: 0, index: [0; 3], relative: [None; 3], value: [0; 4] };
    out.push((load, vec![dst, src]));
    for (n, (inst, ops)) in first.into_iter().enumerate() {
        let mut ops = ops;
        for &(_, m, d) in moving.iter().filter(|t| t.0 == n) {
            ops[m].relative[d] = Some(at);
        }
        out.push((inst, ops));
    }
    Some(out)
}

/// The patch constant function with reads of a value that is also an
/// output's (and changes no more before the function ends) turned into
/// reads of that output as a join phase sees it (`vpc#`), when the
/// output is itself computed without such reads (a fork phase's).
fn join_reads(code: &[Code], outputs: &[Output]) -> Vec<Code> {
    let units = units(code);
    // Each output component copied plainly from a register at the end:
    // that register component.
    let mut copies: Vec<(Key, u32, u8)> = Vec::new();
    for o in outputs {
        let want: Vec<Key> = (0..4).filter(|c| o.mask & (1 << c) != 0).map(|c| Key::Out(o.register, c)).collect();
        let writers: Vec<&Unit> = units.iter().filter(|u| u.writes.iter().any(|w| want.iter().any(|r| w.reaches(*r)))).collect();
        let [u] = writers[..] else { continue };
        if u.end != u.start + 1 {
            continue;
        }
        let (inst, ops) = &code[u.start];
        if inst.opcode != op::MOV || inst.saturate || ops.len() != 2 || ops[0].file != file::OUTPUT || ops[0].relative[0].is_some() {
            continue;
        }
        let src = &ops[1];
        if src.modifier != 0 || src.relative.iter().any(Option::is_some) || !matches!(src.file, file::TEMP | file::INDEXABLE_TEMP) {
            continue;
        }
        for c in 0..4u8 {
            if ops[0].mask & (1 << c) != 0 && o.mask & (1 << c) != 0 {
                let from = src.swizzle[c as usize] & 3;
                let key = if src.file == file::TEMP { Key::Temp(src.index[0], from) } else { Key::X(src.index[0], src.index[1], from) };
                copies.push((key, o.register, c));
            }
        }
    }
    // The copies themselves are not reads to replace.
    let mut chain: Vec<usize> = Vec::new();
    // A register copied plainly into one that holds an output's final
    // value, and not changed after: that output's value too (the
    // function's result is a copy of the struct it returns).
    for (ui, u) in units.iter().enumerate().rev() {
        if u.end != u.start + 1 {
            continue;
        }
        let (inst, ops) = &code[u.start];
        if inst.opcode != op::MOV || inst.saturate || ops.len() != 2 {
            continue;
        }
        let (dst, src) = (&ops[0], &ops[1]);
        let plain = |o: &Operand| matches!(o.file, file::TEMP | file::INDEXABLE_TEMP) && o.relative.iter().all(Option::is_none) && o.modifier == 0;
        if !plain(dst) || !plain(src) {
            continue;
        }
        let key = |o: &Operand, c: u8| if o.file == file::TEMP { Key::Temp(o.index[0], c) } else { Key::X(o.index[0], o.index[1], c) };
        for c in 0..4u8 {
            if dst.mask & (1 << c) == 0 {
                continue;
            }
            let (to, from) = (key(dst, c), key(src, src.swizzle[c as usize] & 3));
            let Some(&(_, r, oc)) = copies.iter().find(|x| x.0 == to) else { continue };
            chain.push(ui);
            let later = units[ui + 1..].iter().any(|v| v.writes.iter().any(|w| w.reaches(from)));
            if !later && !copies.iter().any(|x| x.0 == from) {
                copies.push((from, r, oc));
            }
        }
    }
    if copies.is_empty() {
        return code.to_vec();
    }
    // Reads that may become vpc reads: a top-level component-wise
    // instruction's source whose components are all final copies of one
    // output register.
    let mut candidates: Vec<(usize, usize, u32, [u8; 4])> = Vec::new();
    for (ui, u) in units.iter().enumerate() {
        if u.end != u.start + 1 || chain.contains(&ui) {
            continue;
        }
        let (inst, ops) = &code[u.start];
        // Not an output's own copy.
        if !componentwise(inst.opcode) || destinations(inst.opcode) != 1 || ops[0].file == file::OUTPUT {
            continue;
        }
        for (m, o) in ops.iter().enumerate().skip(1) {
            if !matches!(o.file, file::TEMP | file::INDEXABLE_TEMP) || o.relative.iter().any(Option::is_some) {
                continue;
            }
            let mut register = None;
            let mut swizzle = o.swizzle;
            let mut ok = true;
            for i in 0..4 {
                if ops[0].mask & (1 << i) == 0 {
                    continue;
                }
                let c = o.swizzle[i] & 3;
                let key = if o.file == file::TEMP { Key::Temp(o.index[0], c) } else { Key::X(o.index[0], o.index[1], c) };
                // Final: nothing after this unit writes it.
                let later = units[ui + 1..].iter().any(|v| v.writes.iter().any(|w| w.reaches(key)));
                match copies.iter().find(|x| x.0 == key) {
                    Some(&(_, r, oc)) if !later && register.is_none_or(|x| x == r) => {
                        register = Some(r);
                        swizzle[i] = oc;
                    }
                    _ => ok = false,
                }
            }
            if let (true, Some(r)) = (ok, register) {
                candidates.push((u.start, m, r, swizzle));
            }
        }
    }
    // An output read this way must be a fork phase's: drop the reads of
    // an output that itself depends on such reads, until none does.
    loop {
        let rewritten = rewrite(code, &candidates);
        let now = self::units(&rewritten);
        let mut dropped = false;
        for o in outputs {
            let want: Vec<Key> = (0..4).filter(|c| o.mask & (1 << c) != 0).map(|c| Key::Out(o.register, c)).collect();
            let s = slice(&now, &want);
            let reads_vpc = s.iter().any(|&u| rewritten[now[u].start..now[u].end].iter().any(|(_, ops)| ops.iter().any(|x| x.file == file::INPUT_PATCH_CONSTANT)));
            // Packed outputs share a register: only the reads of this
            // output's own components.
            let of_o = |c: &(usize, usize, u32, [u8; 4])| {
                let (at, _, r, sw) = *c;
                let lanes = code[at].1[0].mask;
                r == o.register && (0..4).any(|i| lanes & (1 << i) != 0 && o.mask & (1 << (sw[i] & 3)) != 0)
            };
            if reads_vpc && candidates.iter().any(of_o) {
                candidates.retain(|c| !of_o(c));
                dropped = true;
            }
        }
        if !dropped {
            return rewritten;
        }
    }
}

fn rewrite(code: &[Code], candidates: &[(usize, usize, u32, [u8; 4])]) -> Vec<Code> {
    let mut out = code.to_vec();
    for &(at, m, register, swizzle) in candidates {
        let o = &mut out[at].1[m];
        *o = Operand { file: file::INPUT_PATCH_CONSTANT, dims: 1, index: [register, 0, 0], relative: [None; 3], swizzle, ..*o };
    }
    out
}

/// A phase's temporaries numbered from r0 in the order they first appear
/// (each phase declares its own).
fn compact_temps(code: &mut [Code]) {
    let mut seen: Vec<u32> = Vec::new();
    let mut number = |r: u32| -> u32 {
        match seen.iter().position(|&x| x == r) {
            Some(i) => i as u32,
            None => {
                seen.push(r);
                seen.len() as u32 - 1
            }
        }
    };
    for (_, ops) in code.iter_mut() {
        for o in ops.iter_mut() {
            for r in o.relative.iter_mut().flatten() {
                if r.file == file::TEMP {
                    r.index[0] = number(r.index[0]);
                }
            }
            if o.file == file::TEMP {
                o.index[0] = number(o.index[0]);
            }
        }
    }
}
