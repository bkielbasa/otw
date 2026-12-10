//! The helper program of a pixel shader that takes derivatives: only the
//! instructions its derivative points depend on (#260).
//!
//! A pixel's screen-space derivatives come from runs of the same program
//! for its neighbours in the quad (see `Invocation::record_derivatives`).
//! Those runs only record the value at each derivative point (`deriv_rt*`,
//! and the coordinate of a sample with an implicit level of detail); their
//! outputs are thrown away. WebRender's pixel shaders take a derivative or
//! sample a texture near their start and then do most of their work on
//! values no derivative point reads, so each pixel ran the whole program
//! three times for one result.
//!
//! The helper program keeps the derivative points, ret, retc and discard,
//! every block of flow with something kept inside (so the same points are
//! reached in the same order, and a run ends early where it did), and
//! every instruction that writes a register a kept
//! instruction may read later on some path (liveness over the program's
//! flow, to a fixed point). Everything else is dropped, and a sample whose
//! result nothing kept reads only records its coordinate. The kept
//! instructions read the same values as in the whole program, so a
//! neighbour's run records the same values.
//!
//! Registers keep their values between runs, and a program may read a
//! register before writing it (as far as the analysis can tell: ANGLE
//! fills its arrays in loops that write x#[r#.x]). Such leftovers count as
//! live where a run ends, so the helper also keeps what writes them and
//! leaves them as a whole run would. A program with subroutines,
//! interfaces, UAVs or anything else whose effects reach beyond its
//! registers has no helper.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::decode::{file, op, Instruction, Operand, Program};

/// What an instruction does to the registers, for the liveness analysis.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Each written component c of the destinations reads component
    /// swizzle[c] of every source: destinations `ops[..dests]`.
    Componentwise { dests: usize },
    /// Writes ops[0] from all components of the other operands.
    Whole,
    /// dp2/dp3/dp4: the first n components of both sources.
    Dot(usize),
    /// Flow: reads the swizzled .x of its operands (if any), writes
    /// nothing.
    Flow,
}

fn kind(opcode: u16) -> Option<Kind> {
    use Kind::*;
    Some(match opcode {
        op::MOV | op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE | op::MAD | op::FRC | op::EXP
        | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z | op::MOVC | op::IADD
        | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN | op::UMAX | op::IEQ
        | op::INE | op::ILT | op::IGE | op::ULT | op::UGE | op::IMAD | op::UMAD | op::INEG | op::NOT | op::COUNTBITS
        | op::FIRSTBIT_HI | op::FIRSTBIT_LO | op::FIRSTBIT_SHI | op::BFREV | op::UBFE | op::IBFE | op::BFI | op::FTOI | op::FTOU
        | op::ITOF | op::UTOF | op::F32TOF16 | op::F16TOF32 | op::MSAD | op::EVAL_SNAPPED | op::EVAL_SAMPLE_INDEX | op::EVAL_CENTROID
        | op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE => {
            Componentwise { dests: 1 }
        }
        op::SINCOS | op::SWAPC | op::IMUL | op::UMUL | op::UDIV | op::UADDC | op::USUBB => Componentwise { dests: 2 },
        op::DP2 => Dot(2),
        op::DP3 => Dot(3),
        op::DP4 => Dot(4),
        op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ | op::GATHER4 | op::GATHER4_C
        | op::GATHER4_PO | op::GATHER4_PO_C | op::LD | op::LD_MS | op::RESINFO | op::BUFINFO | op::SAMPLE_INFO | op::LOD
        | op::DADD | op::DMAX | op::DMIN | op::DMUL | op::DDIV | op::DFMA | op::DMOV | op::DRCP | op::DMOVC | op::DEQ | op::DGE
        | op::DLT | op::DNE | op::DTOF | op::DTOI | op::DTOU | op::FTOD | op::ITOD | op::UTOD => Whole,
        op::IF | op::ELSE | op::ENDIF | op::LOOP | op::ENDLOOP | op::BREAK | op::BREAKC | op::CONTINUE | op::CONTINUEC | op::SWITCH
        | op::CASE | op::DEFAULT | op::ENDSWITCH | op::RET | op::RETC | op::DISCARD | op::NOP => Flow,
        _ => return None,
    })
}

/// A derivative point: what a neighbour's run records.
fn is_derivative_point(opcode: u16) -> bool {
    matches!(
        opcode,
        op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE | op::SAMPLE | op::SAMPLE_B | op::SAMPLE_C
    )
}

/// Sets of register components: four bits per temporary (r#), output
/// (o#) and element of an indexable temporary (x#[n]).
#[derive(Clone, PartialEq, Eq)]
struct Set(Vec<u64>);

struct Layout {
    temps: usize,
    outputs: usize,
    /// Each x#'s first bit and its size in elements.
    indexable: Vec<(usize, usize)>,
}

impl Layout {
    fn new(program: &Program) -> Layout {
        let (temps, outputs) = (program.temp_count as usize, program.output_count.max(1) as usize + 8);
        let mut at = 4 * (temps + outputs);
        let indexable = program
            .indexable
            .iter()
            .map(|&size| {
                let first = at;
                at += 4 * size as usize;
                (first, size as usize)
            })
            .collect();
        Layout { temps, outputs, indexable }
    }

    fn bits(&self) -> usize {
        self.indexable.last().map_or(4 * (self.temps + self.outputs), |(first, size)| first + 4 * size)
    }

    /// The bits of element `element` of x`array`, component `c`.
    fn element(&self, array: u32, element: u32, c: usize) -> Option<usize> {
        let &(first, size) = self.indexable.get(array as usize)?;
        ((element as usize) < size).then_some(first + 4 * element as usize + c)
    }

    /// Every bit of x`array`.
    fn array(&self, array: u32) -> impl Iterator<Item = usize> {
        let (first, size) = self.indexable.get(array as usize).copied().unwrap_or((0, 0));
        first..first + 4 * size
    }

    fn empty(&self) -> Set {
        Set(vec![0; self.bits().div_ceil(64).max(1)])
    }
}

impl Set {
    fn add(&mut self, bit: usize) {
        if let Some(word) = self.0.get_mut(bit / 64) {
            *word |= 1 << (bit % 64);
        }
    }

    fn remove(&mut self, bit: usize) {
        if let Some(word) = self.0.get_mut(bit / 64) {
            *word &= !(1 << (bit % 64));
        }
    }

    fn has(&self, bit: usize) -> bool {
        self.0.get(bit / 64).is_some_and(|w| w & (1 << (bit % 64)) != 0)
    }

    fn union(&mut self, other: &Set) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a |= b;
        }
    }
}

/// An instruction's register reads and writes: `reads` and `writes` (may
/// be written), and `kills` (always overwritten).
struct Effects {
    reads: Vec<usize>,
    writes: Vec<usize>,
    kills: Vec<usize>,
}

/// The bits of register file `f` index `r` component `c` (None: not a
/// register the analysis follows, like inputs and constants, which a run
/// does not change).
fn bit(layout: &Layout, f: u8, r: u32, c: usize) -> Option<usize> {
    let r = r as usize;
    match f {
        file::TEMP if r < layout.temps => Some(4 * r + c),
        file::OUTPUT if r < layout.outputs => Some(4 * layout.temps + 4 * r + c),
        _ => None,
    }
}

/// The registers an operand's relative indices read.
fn relative_reads(layout: &Layout, o: &Operand, reads: &mut Vec<usize>) {
    for rel in o.relative.iter().flatten() {
        match rel.file {
            file::INDEXABLE_TEMP => reads.extend(layout.element(rel.index[0], rel.index[1], rel.component as usize & 3)),
            f => reads.extend(bit(layout, f, rel.index[0], rel.component as usize & 3)),
        }
    }
}

/// A source operand's components `components` (after swizzle).
fn source_reads(layout: &Layout, o: &Operand, components: impl Iterator<Item = usize>, reads: &mut Vec<usize>) {
    relative_reads(layout, o, reads);
    match o.file {
        // x#[n], or any element through a relative index.
        file::INDEXABLE_TEMP if o.relative[1].is_some() => reads.extend(layout.array(o.index[0])),
        file::INDEXABLE_TEMP => reads.extend(components.filter_map(|c| layout.element(o.index[0], o.index[1], o.swizzle[c] as usize & 3))),
        file::TEMP | file::OUTPUT => {
            if o.relative[0].is_some() {
                // Any register of the file.
                let count = if o.file == file::TEMP { layout.temps } else { layout.outputs };
                for r in 0..count as u32 {
                    reads.extend((0..4).filter_map(|c| bit(layout, o.file, r, c)));
                }
            } else {
                reads.extend(components.filter_map(|c| bit(layout, o.file, o.index[0], o.swizzle[c] as usize & 3)));
            }
        }
        _ => {}
    }
}

/// A destination: what it may write and what it surely overwrites.
fn destination(layout: &Layout, o: &Operand, e: &mut Effects) {
    relative_reads(layout, o, &mut e.reads);
    match o.file {
        file::INDEXABLE_TEMP if o.relative[1].is_some() => e.writes.extend(layout.array(o.index[0])),
        file::INDEXABLE_TEMP => {
            for c in (0..4).filter(|c| o.mask & (1 << c) != 0) {
                if let Some(b) = layout.element(o.index[0], o.index[1], c) {
                    e.writes.push(b);
                    e.kills.push(b);
                }
            }
        }
        file::OUTPUT if o.relative[0].is_some() => {
            for r in 0..layout.outputs as u32 {
                e.writes.extend((0..4).filter_map(|c| bit(layout, o.file, r, c)));
            }
        }
        file::TEMP | file::OUTPUT => {
            for c in (0..4).filter(|c| o.mask & (1 << c) != 0) {
                if let Some(b) = bit(layout, o.file, o.index[0], c) {
                    e.writes.push(b);
                    e.kills.push(b);
                }
            }
        }
        _ => {}
    }
}

fn effects(layout: &Layout, kind: Kind, ops: &[Operand]) -> Effects {
    let mut e = Effects { reads: Vec::new(), writes: Vec::new(), kills: Vec::new() };
    match kind {
        Kind::Componentwise { dests } => {
            let dests = dests.min(ops.len());
            let mask = ops[..dests].iter().fold(0u8, |m, o| m | o.mask);
            for o in &ops[..dests] {
                destination(layout, o, &mut e);
            }
            for o in &ops[dests..] {
                source_reads(layout, o, (0..4).filter(|c| mask & (1 << c) != 0), &mut e.reads);
            }
        }
        Kind::Dot(n) => {
            if let Some(o) = ops.first() {
                destination(layout, o, &mut e);
            }
            for o in ops.iter().skip(1) {
                source_reads(layout, o, 0..n, &mut e.reads);
            }
        }
        Kind::Whole => {
            if let Some(o) = ops.first() {
                destination(layout, o, &mut e);
            }
            for o in ops.iter().skip(1) {
                source_reads(layout, o, 0..4, &mut e.reads);
            }
        }
        Kind::Flow => {
            for o in ops {
                source_reads(layout, o, 0..1, &mut e.reads);
            }
        }
    }
    e
}

/// Where flow goes after instruction `at` (`None`: the run ends).
fn successors(program: &Program, at: usize) -> Vec<Option<usize>> {
    let ins = &program.instructions[at];
    let next = |i: usize| if i < program.instructions.len() { Some(i) } else { None };
    let target = ins.target as usize;
    match ins.opcode {
        op::IF | op::BREAKC | op::CONTINUEC => vec![next(at + 1), next(target)],
        op::ELSE | op::ENDLOOP | op::BREAK | op::CONTINUE => vec![next(target)],
        op::SWITCH => {
            let Some(table) = program.switches.get(target) else { return vec![None] };
            let mut out: Vec<Option<usize>> = table.cases.iter().map(|&(_, i)| next(i as usize)).collect();
            out.push(next(table.default.unwrap_or(table.end) as usize));
            out
        }
        op::RET => vec![None],
        op::RETC | op::DISCARD => vec![next(at + 1), None],
        _ => vec![next(at + 1)],
    }
}

/// Liveness before each instruction of `program`, where only the `kept`
/// instructions read and overwrite registers, and `exit` is live where a
/// run ends.
fn liveness(program: &Program, layout: &Layout, effects: &[Effects], kept: &[bool], succ: &[Vec<Option<usize>>], exit: &Set) -> Vec<Set> {
    let n = program.instructions.len();
    let mut live_in: Vec<Set> = (0..n).map(|_| layout.empty()).collect();
    loop {
        let mut changed = false;
        for at in (0..n).rev() {
            let mut live = live_out(layout, &live_in, &succ[at], exit);
            if kept[at] {
                for &b in &effects[at].kills {
                    live.remove(b);
                }
                for &b in &effects[at].reads {
                    live.add(b);
                }
            }
            if live != live_in[at] {
                live_in[at] = live;
                changed = true;
            }
        }
        if !changed {
            return live_in;
        }
    }
}

/// The live registers after an instruction with successors `succ`.
fn live_out(layout: &Layout, live_in: &[Set], succ: &[Option<usize>], exit: &Set) -> Set {
    let mut live = layout.empty();
    for s in succ {
        live.union(match s {
            Some(s) => &live_in[*s],
            None => exit,
        });
    }
    live
}

/// What a run may read before writing it: the temporaries live at its
/// entry (outputs are zeroed when a run starts).
fn leftovers(layout: &Layout, entry: &Set) -> Set {
    let mut left = layout.empty();
    for b in (0..4 * layout.temps).chain(4 * (layout.temps + layout.outputs)..layout.bits()).filter(|&b| entry.has(b)) {
        left.add(b);
    }
    left
}

/// A block of flow: its instructions (if, else, endif; loop, its breaks
/// and continues, endloop; switch, its cases, default and breaks,
/// endswitch), the opening one first and the closing one last.
struct Region {
    members: Vec<usize>,
}

/// The blocks of flow of `program` (None: unbalanced).
fn regions(program: &Program) -> Option<Vec<Region>> {
    let mut open: Vec<(u16, Vec<usize>)> = Vec::new();
    let mut done = Vec::new();
    for (at, ins) in program.instructions.iter().enumerate() {
        match ins.opcode {
            op::IF | op::LOOP | op::SWITCH => open.push((ins.opcode, vec![at])),
            op::ELSE => open.last_mut().filter(|o| o.0 == op::IF)?.1.push(at),
            op::CASE | op::DEFAULT => open.last_mut().filter(|o| o.0 == op::SWITCH)?.1.push(at),
            op::BREAK | op::BREAKC => open.iter_mut().rev().find(|o| o.0 != op::IF)?.1.push(at),
            op::CONTINUE | op::CONTINUEC => open.iter_mut().rev().find(|o| o.0 == op::LOOP)?.1.push(at),
            op::ENDIF | op::ENDLOOP | op::ENDSWITCH => {
                let (opcode, mut members) = open.pop()?;
                let expected = match opcode {
                    op::IF => op::ENDIF,
                    op::LOOP => op::ENDLOOP,
                    _ => op::ENDSWITCH,
                };
                if ins.opcode != expected {
                    return None;
                }
                members.push(at);
                done.push(Region { members });
            }
            _ => {}
        }
    }
    open.is_empty().then_some(done)
}

/// The helper program of `program` (a pixel shader taking derivatives),
/// or None when it has none (see the module's comment).
pub(crate) fn helper(program: &Program) -> Option<Program> {
    if !program.uses_derivatives || program.instructions.is_empty() {
        return None;
    }
    let layout = Layout::new(program);
    let ops = |ins: &Instruction| &program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
    let mut kinds = Vec::with_capacity(program.instructions.len());
    for ins in &program.instructions {
        let k = kind(ins.opcode)?;
        // Registers past the declared counts: not followed, so no helper.
        for o in ops(ins) {
            let declared = match o.file {
                file::TEMP => o.index[0] < program.temp_count,
                file::OUTPUT => (o.index[0] as usize) < layout.outputs,
                file::INDEXABLE_TEMP => (o.index[0] as usize) < layout.indexable.len(),
                _ => true,
            };
            let relative_declared = o.relative.iter().flatten().all(|r| match r.file {
                file::TEMP => r.index[0] < program.temp_count,
                file::INDEXABLE_TEMP => (r.index[0] as usize) < layout.indexable.len(),
                file::OUTPUT => false,
                _ => true,
            });
            if !declared || !relative_declared {
                return None;
            }
        }
        kinds.push(k);
    }
    let effects: Vec<Effects> = program.instructions.iter().zip(&kinds).map(|(ins, &k)| effects(&layout, k, ops(ins))).collect();
    let succ: Vec<Vec<Option<usize>>> = (0..program.instructions.len()).map(|at| successors(program, at)).collect();

    // Registers keep their values from one run to the next, so a run may
    // read what the last one left (ANGLE's arrays, filled in a loop the
    // analysis cannot see through, look like that). Those leftovers are
    // live where a run ends: the helper keeps what writes them, and
    // leaves them as a whole run would.
    let all = vec![true; program.instructions.len()];
    let exit = leftovers(&layout, &liveness(program, &layout, &effects, &all, &succ, &layout.empty())[0]);

    // Kept from the start: the derivative points, and what ends a run
    // early. A block of flow (if, loop, switch, with its else, case,
    // break and continue) is kept when something inside it is.
    let regions = regions(program)?;
    let mut kept: Vec<bool> = program.instructions.iter().map(|ins| is_derivative_point(ins.opcode) || matches!(ins.opcode, op::RET | op::RETC | op::DISCARD)).collect();
    let live_in = loop {
        let live_in = liveness(program, &layout, &effects, &kept, &succ, &exit);
        let mut changed = false;
        for at in 0..program.instructions.len() {
            if kept[at] || kinds[at] == Kind::Flow {
                continue;
            }
            let live = live_out(&layout, &live_in, &succ[at], &exit);
            if effects[at].writes.iter().any(|&b| live.has(b)) {
                kept[at] = true;
                changed = true;
            }
        }
        for region in &regions {
            if kept[region.members[0]] {
                continue;
            }
            if (region.members[0] + 1..*region.members.last().unwrap_or(&0)).any(|at| kept[at] && !region.members.contains(&at)) {
                for &m in &region.members {
                    kept[m] = true;
                }
                changed = true;
            }
        }
        if !changed {
            break live_in;
        }
    };
    // The helper reads no other leftovers than the whole program.
    let mut extra = leftovers(&layout, &live_in[0]);
    extra.0.iter_mut().zip(&exit.0).for_each(|(a, b)| *a &= !b);
    if extra.0.iter().any(|&w| w != 0) {
        return None;
    }

    let mut helper = program.clone();
    helper.instructions.clear();
    helper.switches.clear();
    for (at, ins) in program.instructions.iter().enumerate() {
        if !kept[at] {
            continue;
        }
        let mut ins = *ins;
        let dead = !effects[at].writes.iter().any(|&b| live_out(&layout, &live_in, &succ[at], &exit).has(b));
        if matches!(ins.opcode, op::SAMPLE | op::SAMPLE_B | op::SAMPLE_C) && dead {
            // deriv_rtx null, coord: records the coordinate, as the
            // sample would, and writes nothing.
            let first = helper.operands.len() as u32;
            helper.operands.push(Operand { file: file::NULL, mask: 0, swizzle: [0, 1, 2, 3], modifier: 0, dims: 0, index: [0; 3], relative: [None; 3], value: [0; 4] });
            helper.operands.push(program.operands[ins.first as usize + 1]);
            ins = Instruction { opcode: op::DERIV_RTX, saturate: false, first, count: 2, ..ins };
        }
        helper.instructions.push(ins);
    }
    helper.link().ok()?;
    Some(helper)
}
