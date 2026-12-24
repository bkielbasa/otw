//! The program generated, made smaller before it is written (#1945).
//!
//! The generator puts every value in a temporary of its own and moves it
//! where it is wanted: WebRender's box shadow came out as 166 `mov`s of
//! 269 instructions, its gradient 268 of 464, and a software rasterizer
//! runs each of them for every pixel. The passes here take them out
//! without changing what any instruction computes:
//!
//! - copy propagation: a read of a temporary that holds a copy of another
//!   register, a constant, an input or an immediate reads that instead;
//! - coalescing: a value computed into a temporary only to be moved
//!   somewhere else is computed there (an output, a variable's register);
//! - dead code: an instruction whose results nothing reads goes;
//! - temporaries renumbered densely, so the program declares as few as it
//!   uses.
//!
//! Each lane of a quad runs the program as a thread of its own (flow only
//! turns lanes off), so a fact about registers holds in a lane when it
//! held on every path the lane took; the passes follow the structured
//! flow (`if`, `loop`, `switch`) to know which facts survive a join. A
//! derivative (and a sample taking its level of detail from them) also
//! reads the other lanes' registers, which may have been off: inside flow
//! (or after a `ret`) only facts that hold in every lane (established
//! outside any flow, before any `ret`) are used there, and what such an
//! instruction reads is not moved or taken out. Hull shaders (their phases are cut from the
//! instruction list by position) and programs with subroutines are left
//! as they are; so is everything when the caller asked for no
//! optimization (D3DCOMPILE_SKIP_OPTIMIZATION).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::dxbc::destinations;
use otw_shader::dxbc::{file, op, Instruction, Operand, Program};

#[cfg(test)]
mod tests;

/// D3DCOMPILE_SKIP_OPTIMIZATION.
pub const SKIP_OPTIMIZATION: u32 = 1 << 2;

/// An instruction with its operands, as the passes change them.
#[derive(Clone, Debug)]
struct Ins {
    i: Instruction,
    ops: Vec<Operand>,
}

/// What an instruction does, as far as the passes need to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// One result, each component of it from the same component of each
    /// source (by its swizzle): arithmetic, comparisons, conversions.
    Each,
    /// A dot product of the first n components, in every component.
    Dot(usize),
    /// A screen-space derivative: per component, of the other lanes too.
    Derivative,
    /// Without side effects: results from all the sources' components.
    Pure,
    /// Structured flow.
    Flow,
    /// Anything else (memory writes, discard, emit, ...): its temporaries
    /// taken as all read, and never moved across.
    Other,
}

fn class(opcode: u16) -> Class {
    match opcode {
        op::MOV | op::MOVC | op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE | op::MAD | op::FRC
        | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z | op::IADD
        | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN | op::UMAX | op::IEQ | op::INE
        | op::ILT | op::IGE | op::ULT | op::UGE | op::IMAD | op::UMAD | op::INEG | op::NOT | op::COUNTBITS | op::FIRSTBIT_HI
        | op::FIRSTBIT_LO | op::FIRSTBIT_SHI | op::BFREV | op::FTOI | op::FTOU | op::ITOF | op::UTOF | op::F32TOF16 | op::F16TOF32
        | op::UBFE | op::IBFE | op::BFI => Class::Each,
        op::DP2 => Class::Dot(2),
        op::DP3 => Class::Dot(3),
        op::DP4 => Class::Dot(4),
        op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE => {
            Class::Derivative
        }
        op::SINCOS | op::UDIV | op::IMUL | op::UMUL | op::UADDC | op::USUBB | op::SWAPC | op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B
        | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ | op::GATHER4 | op::GATHER4_C | op::GATHER4_PO | op::GATHER4_PO_C | op::LD
        | op::LD_MS | op::RESINFO | op::BUFINFO | op::SAMPLE_INFO | op::LOD => Class::Pure,
        op::IF | op::ELSE | op::ENDIF | op::LOOP | op::ENDLOOP | op::BREAK | op::BREAKC | op::CONTINUE | op::CONTINUEC | op::SWITCH
        | op::CASE | op::DEFAULT | op::ENDSWITCH | op::RET | op::RETC => Class::Flow,
        _ => Class::Other,
    }
}

/// Whether an instruction reads the other lanes' registers.
fn reads_neighbours(opcode: u16) -> bool {
    class(opcode) == Class::Derivative || matches!(opcode, op::SAMPLE | op::SAMPLE_B | op::SAMPLE_C | op::LOD)
}

impl Ins {
    fn dsts(&self) -> usize {
        destinations(self.i.opcode).min(self.ops.len())
    }

    fn class(&self) -> Class {
        class(self.i.opcode)
    }

    /// The components of a source that the instruction reads (by the
    /// source's own position: lane k of the operand reads component
    /// `swizzle[k]`).
    fn lanes(&self) -> u8 {
        match self.class() {
            Class::Each | Class::Derivative => self.ops.first().map_or(0xF, |d| d.mask & 0xF),
            Class::Dot(n) => ((1u16 << n) - 1) as u8,
            _ => 0xF,
        }
    }

    /// Every temporary component read: `f(register, component)`, once per
    /// operand and component.
    fn reads(&self, mut f: impl FnMut(u32, u8)) {
        let dsts = if self.class() == Class::Other { 0 } else { self.dsts() };
        let lanes = self.lanes();
        for (n, o) in self.ops.iter().enumerate() {
            for r in o.relative.iter().flatten() {
                if r.file == file::TEMP {
                    f(r.index[0], r.component & 3);
                }
            }
            if n < dsts || o.file != file::TEMP {
                continue;
            }
            let mut seen = 0u8;
            for k in 0..4 {
                if lanes & (1 << k) != 0 {
                    seen |= 1 << (o.swizzle[k] & 3);
                }
            }
            // An instruction of no known kind may read what it writes.
            if n < self.dsts() {
                seen = 0xF;
            }
            for c in 0..4 {
                if seen & (1 << c) != 0 {
                    f(o.index[0], c);
                }
            }
        }
    }

    /// Every temporary component written: `f(register, mask)`.
    fn writes(&self, mut f: impl FnMut(u32, u8)) {
        for o in &self.ops[..self.dsts()] {
            if o.file == file::TEMP {
                f(o.index[0], o.mask & 0xF);
            }
        }
    }

    /// A mov of a register as it is (no modifier, no saturation) into a
    /// temporary or an output, without relative addressing.
    fn plain_mov(&self) -> bool {
        self.i.opcode == op::MOV
            && !self.i.saturate
            && self.ops.len() == 2
            && matches!(self.ops[0].file, file::TEMP | file::OUTPUT)
            && self.ops[0].dims == 1
            && self.ops.iter().all(|o| o.relative.iter().all(Option::is_none))
            && self.ops[1].modifier == 0
    }
}

/// Where a temporary component's value is a copy of: a register's
/// component (or an immediate's value), and whether it holds in every
/// lane.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    from: Operand,
    component: u8,
    uniform: bool,
}

impl Held {
    /// The same register (any immediate) through the same modifier.
    fn same_place(&self, other: &Held) -> bool {
        let (a, b) = (&self.from, &other.from);
        a.file == b.file && a.modifier == b.modifier && (a.file == file::IMMEDIATE32 || (a.dims == b.dims && a.index == b.index))
    }
}

/// A source modifier (1 negate, 2 absolute value, 3 both: the absolute
/// value first) applied after `inner`, as one modifier. Float modifiers
/// only: negation flips the sign bit, the absolute value clears it.
fn compose(inner: u8, outer: u8) -> u8 {
    if outer & 2 != 0 {
        outer
    } else {
        inner ^ (outer & 1)
    }
}

/// Whether operand `n` of `opcode` is read as a float (its modifiers are
/// the float ones), as the interpreter reads it.
fn reads_as_float(opcode: u16, n: usize) -> bool {
    match opcode {
        op::MOV | op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE | op::MAD | op::DP2 | op::DP3 | op::DP4
        | op::FRC | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z
        | op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE
        | op::FTOI | op::FTOU | op::F32TOF16 => n >= 1,
        op::MOVC => n >= 2,
        _ => false,
    }
}

type Copies = Vec<[Option<Held>; 4]>;

/// Forget what `register.component` held and what held it.
fn kill(state: &mut Copies, register: u32, mask: u8) {
    let Some(slot) = state.get_mut(register as usize) else { return };
    for c in 0..4 {
        if mask & (1 << c) != 0 {
            slot[c] = None;
        }
    }
    for slot in state.iter_mut() {
        for entry in slot.iter_mut() {
            if entry.is_some_and(|e| e.from.file == file::TEMP && e.from.index[0] == register && mask & (1 << e.component) != 0) {
                *entry = None;
            }
        }
    }
}

/// The source `o` (read in `lanes`) through the copies: Some(new operand)
/// when every component read is a copy of the same register (a copy
/// through a modifier only where the source is read as a float).
fn through(o: &Operand, lanes: u8, state: &Copies, uniform_only: bool, float: bool) -> Option<Operand> {
    if o.file != file::TEMP || o.relative.iter().any(Option::is_some) || lanes == 0 {
        return None;
    }
    let slot = state.get(o.index[0] as usize)?;
    let mut first: Option<Held> = None;
    let mut out = *o;
    let mut value = [0u32; 4];
    for k in 0..4 {
        if lanes & (1 << k) == 0 {
            continue;
        }
        let e = slot[(o.swizzle[k] & 3) as usize]?;
        if uniform_only && !e.uniform {
            return None;
        }
        match first {
            None => first = Some(e),
            Some(f) if f.same_place(&e) => {}
            Some(_) => return None,
        }
        out.swizzle[k] = e.component;
        value[k] = e.from.value[e.component as usize];
    }
    let first = first?;
    if first.from.modifier != 0 && !float {
        return None;
    }
    let lead = (0..4).find(|k| lanes & (1 << k) != 0)?;
    out.modifier = compose(first.from.modifier, o.modifier);
    out.file = first.from.file;
    out.dims = first.from.dims;
    out.index = first.from.index;
    out.relative = [None; 3];
    for k in 0..4 {
        if lanes & (1 << k) == 0 {
            out.swizzle[k] = out.swizzle[lead];
            value[k] = value[lead];
        }
    }
    if out.file == file::IMMEDIATE32 {
        out.value = value;
        out.swizzle = [0, 1, 2, 3];
    } else {
        out.value = [0; 4];
    }
    Some(out)
}

/// The temporary components each flow construct's body writes, by the
/// position of its opening instruction (if, loop, switch).
fn body_writes(code: &[Ins], temps: usize) -> Vec<Option<Vec<u8>>> {
    let mut out: Vec<Option<Vec<u8>>> = vec![None; code.len()];
    let mut open: Vec<usize> = Vec::new();
    for (at, ins) in code.iter().enumerate() {
        match ins.i.opcode {
            op::IF | op::LOOP | op::SWITCH => {
                out[at] = Some(vec![0; temps]);
                open.push(at);
            }
            op::ENDIF | op::ENDLOOP | op::ENDSWITCH => {
                open.pop();
            }
            _ => {}
        }
        ins.writes(|r, m| {
            for &o in &open {
                if let Some(w) = out[o].as_mut().and_then(|w| w.get_mut(r as usize)) {
                    *w |= m;
                }
            }
        });
    }
    out
}

fn without(state: &Copies, writes: &[u8]) -> Copies {
    let mut s = state.clone();
    for (r, &m) in writes.iter().enumerate() {
        if m != 0 {
            kill(&mut s, r as u32, m);
        }
    }
    s
}

/// Copy propagation: reads of copies read the original.
fn propagate(code: &mut [Ins], temps: usize) -> bool {
    let bodies = body_writes(code, temps);
    let mut state: Copies = vec![[None; 4]; temps];
    // Each open construct's facts at its start (if: at the if; loop and
    // switch: what no iteration or case changes).
    let mut frames: Vec<(usize, Copies)> = Vec::new();
    let mut returned = false;
    let mut changed = false;
    for at in 0..code.len() {
        let uniform = frames.is_empty() && !returned;
        let ins = &mut code[at];
        let class = ins.class();
        if class != Class::Other {
            let lanes = ins.lanes();
            // Outside flow every lane is here: what holds in one holds in
            // all (see `everyone`).
            let uniform_only = reads_neighbours(ins.i.opcode) && !uniform;
            let dsts = ins.dsts();
            let opcode = ins.i.opcode;
            for (n, o) in ins.ops.iter_mut().enumerate().skip(dsts) {
                if let Some(new) = through(o, lanes, &state, uniform_only, reads_as_float(opcode, n)) {
                    if new != *o {
                        *o = new;
                        changed = true;
                    }
                }
            }
        }
        let ins = &code[at];
        let opcode = ins.i.opcode;
        if class == Class::Flow {
            let writes = || bodies[at].as_deref().unwrap_or(&[]);
            match opcode {
                op::IF => frames.push((at, state.clone())),
                op::ELSE => state = frames.last().map(|f| f.1.clone()).unwrap_or_default(),
                op::LOOP | op::SWITCH => {
                    state = without(&state, writes());
                    frames.push((at, state.clone()));
                }
                op::CASE | op::DEFAULT => state = frames.last().map(|f| f.1.clone()).unwrap_or_default(),
                op::ENDIF => {
                    // The if's facts less what either branch wrote.
                    let (start, entry) = frames.pop().unwrap_or_default();
                    state = without(&entry, bodies[start].as_deref().unwrap_or(&[]));
                }
                op::ENDLOOP | op::ENDSWITCH => state = frames.pop().unwrap_or_default().1,
                op::RET | op::RETC => returned = true,
                _ => {}
            }
            if state.len() < temps {
                state.resize(temps, [None; 4]);
            }
            continue;
        }
        ins.writes(|r, m| kill(&mut state, r, m));
        // A mov, through a modifier or not (a float one: mov reads floats).
        let copy = Ins { ops: ins.ops.iter().map(|o| Operand { modifier: 0, ..*o }).collect(), ..ins.clone() };
        if copy.plain_mov() && ins.ops[0].file == file::TEMP {
            let (d, s) = (ins.ops[0], ins.ops[1]);
            if !matches!(s.file, file::TEMP | file::INPUT | file::CONSTANT_BUFFER | file::IMMEDIATE32) || s.relative.iter().any(Option::is_some) {
                continue;
            }
            for c in 0..4u8 {
                if d.mask & (1 << c) == 0 {
                    continue;
                }
                let comp = s.swizzle[c as usize] & 3;
                let mut e = Held { from: s, component: comp, uniform };
                if s.file == file::TEMP {
                    if s.index[0] == d.index[0] && comp == c {
                        continue;
                    }
                    if s.index[0] == d.index[0] && d.mask & (1 << comp) != 0 {
                        // Its source is written by the same mov.
                        continue;
                    }
                    if let Some(Some(root)) = state.get(s.index[0] as usize).map(|slot| slot[comp as usize]) {
                        e = Held { uniform: root.uniform && uniform, ..root };
                        e.from.modifier = compose(root.from.modifier, s.modifier);
                    }
                }
                e.from.swizzle = [0, 1, 2, 3];
                e.from.mask = 0xF;
                if let Some(slot) = state.get_mut(d.index[0] as usize) {
                    slot[c as usize] = Some(e);
                }
            }
        }
    }
    changed
}

/// Temporary components as bits (register * 4 + component).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Set(Vec<u64>);

impl Set {
    fn new(temps: usize) -> Set {
        Set(vec![0; (temps * 4).div_ceil(64).max(1)])
    }

    fn has(&self, r: u32, c: u8) -> bool {
        let bit = r as usize * 4 + c as usize;
        self.0.get(bit / 64).is_some_and(|w| w & (1 << (bit % 64)) != 0)
    }

    fn put(&mut self, r: u32, c: u8, on: bool) {
        let bit = r as usize * 4 + c as usize;
        if let Some(w) = self.0.get_mut(bit / 64) {
            if on {
                *w |= 1 << (bit % 64);
            } else {
                *w &= !(1 << (bit % 64));
            }
        }
    }

    /// The components of `r` in the set, as a mask.
    fn mask(&self, r: u32) -> u8 {
        (0..4).fold(0, |m, c| if self.has(r, c) { m | 1 << c } else { m })
    }
}

/// Each flow instruction's partner: an if's, else's or loop's end, an
/// end's opening, a break's or continue's loop or switch (its end, its
/// loop instruction), a case's switch; None when the flow does not nest
/// as it should (the program is then left alone).
fn structure(code: &[Ins]) -> Option<Vec<usize>> {
    let mut partner = vec![usize::MAX; code.len()];
    let mut open: Vec<usize> = Vec::new();
    for (at, ins) in code.iter().enumerate() {
        match ins.i.opcode {
            op::IF | op::LOOP | op::SWITCH => open.push(at),
            op::ELSE => {
                let &start = open.last()?;
                if code[start].i.opcode != op::IF {
                    return None;
                }
                partner[at] = start;
            }
            op::ENDIF | op::ENDLOOP | op::ENDSWITCH => {
                let start = open.pop()?;
                let want = match ins.i.opcode {
                    op::ENDIF => op::IF,
                    op::ENDLOOP => op::LOOP,
                    _ => op::SWITCH,
                };
                if code[start].i.opcode != want {
                    return None;
                }
                partner[start] = at;
                partner[at] = start;
            }
            op::BREAK | op::BREAKC => partner[at] = *open.iter().rev().find(|&&s| matches!(code[s].i.opcode, op::LOOP | op::SWITCH))?,
            op::CONTINUE | op::CONTINUEC => partner[at] = *open.iter().rev().find(|&&s| code[s].i.opcode == op::LOOP)?,
            op::CASE | op::DEFAULT => {
                let &start = open.last()?;
                if code[start].i.opcode != op::SWITCH {
                    return None;
                }
                partner[at] = start;
            }
            _ => {}
        }
    }
    // An else points at its if until here: now at the end.
    for at in 0..code.len() {
        if code[at].i.opcode == op::ELSE {
            partner[at] = partner[partner[at]];
        }
    }
    open.is_empty().then_some(partner)
}

/// Where flow goes after each instruction.
fn successors(code: &[Ins], partner: &[usize]) -> Vec<Vec<usize>> {
    let n = code.len();
    let next = |at: usize| if at + 1 < n { vec![at + 1] } else { Vec::new() };
    (0..n)
        .map(|at| {
            let p = partner[at];
            match code[at].i.opcode {
                op::IF => {
                    // The else's next, or the end.
                    let end = p;
                    let otherwise = (at + 1..end).find(|&k| code[k].i.opcode == op::ELSE && partner[k] == end).map_or(end, |e| e + 1);
                    let mut s = next(at);
                    s.push(otherwise);
                    s
                }
                op::ELSE => vec![p],
                op::ENDLOOP => vec![p],
                op::BREAK => next(partner[p]),
                op::BREAKC => {
                    let mut s = next(at);
                    s.extend(next(partner[p]));
                    s
                }
                op::CONTINUE => vec![p],
                op::CONTINUEC => {
                    let mut s = next(at);
                    s.push(p);
                    s
                }
                op::SWITCH => {
                    let mut s: Vec<usize> = (at + 1..p).filter(|&k| matches!(code[k].i.opcode, op::CASE | op::DEFAULT) && partner[k] == at).collect();
                    if !s.iter().any(|&k| code[k].i.opcode == op::DEFAULT) {
                        s.push(p);
                    }
                    s
                }
                op::RET => Vec::new(),
                _ => next(at),
            }
        })
        .collect()
}

/// The temporary components live after each instruction (read on some
/// path before they are written).
fn liveness(code: &[Ins], succ: &[Vec<usize>], temps: usize) -> Vec<Set> {
    let n = code.len();
    let mut uses = Vec::with_capacity(n);
    let mut defs = Vec::with_capacity(n);
    for ins in code {
        let mut u = Set::new(temps);
        ins.reads(|r, c| u.put(r, c, true));
        let mut d = Set::new(temps);
        // What an instruction of no known kind writes is not taken as
        // overwritten.
        if ins.class() != Class::Other {
            ins.writes(|r, m| (0..4).filter(|c| m & (1 << c) != 0).for_each(|c| d.put(r, c, true)));
        }
        uses.push(u);
        defs.push(d);
    }
    let mut live_in: Vec<Set> = vec![Set::new(temps); n];
    let mut live_out: Vec<Set> = vec![Set::new(temps); n];
    loop {
        let mut changed = false;
        for at in (0..n).rev() {
            let mut out = Set::new(temps);
            for &s in &succ[at] {
                for (o, i) in out.0.iter_mut().zip(&live_in[s].0) {
                    *o |= i;
                }
            }
            let mut inn = out.clone();
            for ((x, u), d) in inn.0.iter_mut().zip(&uses[at].0).zip(&defs[at].0) {
                *x = (*x & !d) | u;
            }
            if inn != live_in[at] {
                live_in[at] = inn;
                changed = true;
            }
            live_out[at] = out;
        }
        if !changed {
            return live_out;
        }
    }
}

/// The temporaries an instruction reading the other lanes reads: their
/// values in lanes that are off matter, which per-lane liveness does not
/// see, so they are left as they are.
fn neighbour_read(code: &[Ins], temps: usize) -> Vec<bool> {
    let mut out = vec![false; temps];
    for (at, ins) in code.iter().enumerate() {
        if reads_neighbours(ins.i.opcode) && !everyone(code, at) {
            ins.reads(|r, _| {
                if let Some(x) = out.get_mut(r as usize) {
                    *x = true;
                }
            });
        }
    }
    out
}

/// Whether every lane that started runs instruction `at`: it is outside
/// any flow construct and after no `ret` (a discarded lane goes on as a
/// helper while derivatives are taken). There, what holds in each lane
/// that reaches it holds in all of them.
fn everyone(code: &[Ins], at: usize) -> bool {
    let mut depth = 0i32;
    for ins in &code[..at] {
        match ins.i.opcode {
            op::IF | op::LOOP | op::SWITCH => depth += 1,
            op::ENDIF | op::ENDLOOP | op::ENDSWITCH => depth -= 1,
            op::RET | op::RETC => return false,
            _ => {}
        }
    }
    depth == 0
}

fn components(ins: &Ins, register: u32) -> u8 {
    let mut m = 0;
    ins.reads(|r, c| {
        if r == register {
            m |= 1 << c;
        }
    });
    m
}

/// Coalescing: `op r1, ...; mov D, r1` with r1 dead after the mov and
/// untouched between becomes `op D, ...` (sources swizzled to D's
/// components). Each register takes part once a pass (the liveness is
/// the pass's).
fn coalesce(code: &mut [Option<Ins>], live: &[Set], neighbours: &[bool]) -> bool {
    let mut changed = false;
    let mut touched = vec![false; neighbours.len()];
    let taken = |r: u32, touched: &[bool]| neighbours.get(r as usize).copied().unwrap_or(true) || touched.get(r as usize).copied().unwrap_or(true);
    for j in 0..code.len() {
        let Some(m) = code[j].as_ref() else { continue };
        if !m.plain_mov() || m.ops[1].file != file::TEMP || m.ops[1].relative.iter().any(Option::is_some) {
            continue;
        }
        let (d, s) = (m.ops[0], m.ops[1]);
        let r1 = s.index[0];
        if (d.file == file::TEMP && (d.index[0] == r1 || taken(d.index[0], &touched))) || taken(r1, &touched) {
            continue;
        }
        let wanted = components(m, r1);
        // The instruction that wrote r1 last, with nothing between that
        // touches D or r1 or is not plain arithmetic.
        let mut found = None;
        for t in (0..j).rev() {
            let Some(ins) = code[t].as_ref() else { continue };
            let mut writes_r1 = false;
            ins.writes(|r, _| writes_r1 |= r == r1);
            if writes_r1 {
                found = Some(t);
                break;
            }
            if components(ins, r1) != 0 {
                break;
            }
            if !matches!(ins.class(), Class::Each | Class::Dot(_) | Class::Derivative | Class::Pure) {
                break;
            }
            let mut touches = false;
            for o in &ins.ops[..ins.dsts()] {
                touches |= o.file == d.file && o.index[0] == d.index[0] && o.mask & d.mask != 0;
            }
            if d.file == file::TEMP {
                touches |= components(ins, d.index[0]) & d.mask != 0;
            }
            if touches {
                break;
            }
        }
        let Some(t) = found else { continue };
        let i = code[t].as_ref().unwrap();
        let class = i.class();
        if !matches!(class, Class::Each | Class::Dot(_) | Class::Derivative) || i.ops.is_empty() {
            continue;
        }
        let dst = i.ops[0];
        if dst.file != file::TEMP || dst.index[0] != r1 || dst.relative.iter().any(Option::is_some) || wanted & !dst.mask != 0 {
            continue;
        }
        // Nothing of what the instruction wrote is read after the mov.
        if live[j].mask(r1) & dst.mask != 0 {
            continue;
        }
        // The sources: lane k of the result is lane swizzle[k] of r1's.
        let mut new = i.clone();
        new.ops[0] = Operand { swizzle: [0, 1, 2, 3], modifier: 0, ..d };
        let lead = (0..4).find(|k| d.mask & (1 << k) != 0).unwrap_or(0);
        if matches!(class, Class::Each | Class::Derivative) {
            for o in new.ops[1..].iter_mut() {
                let old = o.swizzle;
                for k in 0..4 {
                    let from = if d.mask & (1 << k) != 0 { k } else { lead };
                    o.swizzle[k] = old[(s.swizzle[from] & 3) as usize];
                }
            }
        }
        touched[r1 as usize] = true;
        if d.file == file::TEMP {
            touched[d.index[0] as usize] = true;
        }
        code[t] = Some(new);
        code[j] = None;
        changed = true;
    }
    changed
}

/// Dead code: instructions without side effects whose results are not
/// live after them go; a one-result instruction computes only the
/// components that are.
fn sweep(code: &mut [Option<Ins>], live: &[Set], neighbours: &[bool]) -> bool {
    let mut changed = false;
    for at in 0..code.len() {
        let Some(ins) = code[at].as_mut() else { continue };
        let class = ins.class();
        if !matches!(class, Class::Each | Class::Dot(_) | Class::Derivative | Class::Pure) {
            continue;
        }
        let dsts = ins.dsts();
        if dsts == 0 || !ins.ops[..dsts].iter().all(|o| matches!(o.file, file::TEMP | file::NULL) && o.relative.iter().all(Option::is_none)) {
            continue;
        }
        if ins.ops[..dsts].iter().any(|o| o.file == file::TEMP && neighbours.get(o.index[0] as usize).copied().unwrap_or(true)) {
            continue;
        }
        // A mov of a register onto itself does nothing.
        let itself = ins.plain_mov()
            && ins.ops[1].file == file::TEMP
            && ins.ops[1].index[0] == ins.ops[0].index[0]
            && (0..4).all(|c| ins.ops[0].mask & (1 << c) == 0 || ins.ops[1].swizzle[c] & 3 == c as u8);
        let mut wanted = 0u32;
        ins.writes(|r, m| wanted |= u32::from(live[at].mask(r) & m != 0));
        if itself || wanted == 0 {
            code[at] = None;
            changed = true;
            continue;
        }
        if matches!(class, Class::Each | Class::Dot(_)) && ins.ops[0].file == file::TEMP {
            let keep = live[at].mask(ins.ops[0].index[0]) & ins.ops[0].mask;
            if keep != ins.ops[0].mask {
                ins.ops[0].mask = keep;
                changed = true;
            }
        }
    }
    changed
}

/// Temporaries renumbered in the order they first appear: how many there
/// are now.
fn compact(code: &mut [Ins], temps: usize) -> u32 {
    let mut map = vec![u32::MAX; temps];
    let mut next = 0u32;
    let mut number = |r: &mut u32| {
        if let Some(m) = map.get_mut(*r as usize) {
            if *m == u32::MAX {
                *m = next;
                next += 1;
            }
            *r = *m;
        }
    };
    for ins in code.iter_mut() {
        for o in ins.ops.iter_mut() {
            if o.file == file::TEMP {
                number(&mut o.index[0]);
            }
            for r in o.relative.iter_mut().flatten() {
                if r.file == file::TEMP {
                    number(&mut r.index[0]);
                }
            }
        }
    }
    next
}

/// Whether the passes can take the program: no subroutines, no temporary
/// addressed relatively.
fn takes(program: &Program) -> bool {
    !program.instructions.iter().any(|i| matches!(i.opcode, op::LABEL | op::CALL | op::CALLC))
        && !program.operands.iter().any(|o| o.file == file::TEMP && o.relative.iter().any(Option::is_some))
}

/// Optimize `program` (of `temps` temporaries) in place: how many
/// temporaries it uses after.
pub(super) fn optimize(program: &mut Program, temps: u32) -> u32 {
    if !takes(program) {
        return temps;
    }
    let operands = &program.operands;
    let mut code: Vec<Ins> =
        program.instructions.iter().map(|i| Ins { i: *i, ops: operands[i.first as usize..i.first as usize + i.count as usize].to_vec() }).collect();
    if structure(&code).is_none() {
        return temps;
    }
    let n = temps as usize;
    // A pass over the whole program: its liveness, then `f`.
    let pass = |code: Vec<Ins>, f: &dyn Fn(&mut [Option<Ins>], &[Set], &[bool]) -> bool| -> (Vec<Ins>, bool) {
        let Some(partner) = structure(&code) else { return (code, false) };
        let live = liveness(&code, &successors(&code, &partner), n);
        let neighbours = neighbour_read(&code, n);
        let mut slots: Vec<Option<Ins>> = code.into_iter().map(Some).collect();
        let changed = f(&mut slots, &live, &neighbours);
        (slots.into_iter().flatten().collect(), changed)
    };
    for _ in 0..16 {
        let mut changed = propagate(&mut code, n);
        let (swept, a) = pass(code, &sweep);
        let (coalesced, b) = pass(swept, &coalesce);
        code = coalesced;
        changed |= a || b;
        if !changed {
            break;
        }
    }
    let used = compact(&mut code, n);
    program.instructions.clear();
    program.operands.clear();
    for mut ins in code {
        ins.i.first = program.operands.len() as u32;
        ins.i.count = ins.ops.len() as u8;
        program.operands.extend_from_slice(&ins.ops);
        program.instructions.push(ins.i);
    }
    used
}
