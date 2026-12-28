//! A Type 2 charstring run (Adobe Technical Note #5177; `CFF2`'s per the
//! OpenType specification, at the default instance): the path operators,
//! the flex forms, hints counted and passed over (a hint mask is as many
//! bytes as the stems declared so far need bits), subroutines by their
//! biased numbers, the arithmetic operators, the width before the first
//! operator that clears the stack, and `endchar`'s accented form.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{be, quads, Cff, Contour, Glyph, Point, Private, Segment};
use crate::win32::fonts::limits::Trace;

/// The operand stack of a `CFF ` charstring, and of a `CFF2` one.
const STACK: usize = 48;
const STACK_CFF2: usize = 513;
/// How deep subroutines nest.
const MAX_DEPTH: u32 = 10;

/// What a run drew.
pub(super) struct Drawn {
    pub glyph: Glyph,
    /// `endchar`'s accented letter: the accent's offset and the Standard
    /// Encoding codes of the base and the accent.
    pub accented: Option<(f32, f32, u32, u32)>,
}

pub(super) struct Run<'a, 't, 'c> {
    cff: &'a Cff,
    d: &'a [u8],
    /// What the glyph has cost so far (`limits`): the end of subroutines
    /// that call each other many times over.
    trace: &'t mut Trace<'c>,
    private: Private,
    stack: Vec<f32>,
    at: Point,
    contours: Vec<Contour>,
    /// Stem hints declared so far.
    stems: usize,
    width: Option<f32>,
    /// The first stack-clearing operator has run (the width is known).
    cleared: bool,
    transient: [f32; 32],
    vsindex: u16,
    ended: bool,
    accented: Option<(f32, f32, u32, u32)>,
}

impl<'a, 't, 'c> Run<'a, 't, 'c> {
    pub(super) fn new(cff: &'a Cff, d: &'a [u8], trace: &'t mut Trace<'c>) -> Self {
        Run {
            cff,
            d,
            trace,
            private: Private::default(),
            stack: Vec::with_capacity(STACK),
            at: (0.0, 0.0),
            contours: Vec::new(),
            stems: 0,
            width: None,
            cleared: false,
            transient: [0.0; 32],
            vsindex: 0,
            ended: false,
            accented: None,
        }
    }

    /// Run the charstring of `glyph`.
    pub(super) fn glyph(&mut self, glyph: u32) -> Option<()> {
        let code = self.cff.charstrings.get(self.d, glyph)?;
        self.private = *self.cff.privates.get(self.cff.font_dict(self.d, glyph)?)?;
        self.vsindex = self.private.vsindex;
        // (A `CFF ` charstring ends with `endchar`, a `CFF2` one just
        // ends; one that runs out without it is drawn as far as it went.)
        self.run(code, 0)
    }

    pub(super) fn finish(self) -> Drawn {
        // (Arithmetic on the largest numbers may leave no number at all.)
        let width = if self.cff.cff2 { None } else { Some(self.width.unwrap_or(self.private.default_width)).filter(|w| w.is_finite()) };
        let contours = self.contours.into_iter().filter(|c| !c.segments.is_empty()).collect();
        Drawn { glyph: Glyph { contours, width }, accented: self.accented }
    }

    fn push(&mut self, value: f32) -> Option<()> {
        if self.stack.len() >= if self.cff.cff2 { STACK_CFF2 } else { STACK } {
            return None;
        }
        self.stack.push(value);
        Some(())
    }

    fn pop(&mut self) -> Option<f32> {
        self.stack.pop()
    }

    /// The operands of an operator that clears the stack: the stack
    /// taken, and where the operands start in it (after the width, when
    /// this is the first such operator and `has_width` says the stack
    /// holds one more number than the operator takes).
    fn operands(&mut self, has_width: bool) -> (Vec<f32>, usize) {
        let stack = core::mem::take(&mut self.stack);
        let mut from = 0;
        if !self.cleared {
            self.cleared = true;
            if has_width && !self.cff.cff2 && !stack.is_empty() {
                self.width = Some(self.private.nominal_width + stack[0]);
                from = 1;
            }
        }
        (stack, from)
    }

    /// Hand the (emptied) stack's storage back.
    fn done(&mut self, mut stack: Vec<f32>) {
        stack.clear();
        self.stack = stack;
    }

    fn move_to(&mut self, dx: f32, dy: f32) -> Option<()> {
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.contours.push(Contour { start: self.at, segments: Vec::new() });
        self.trace.points(1).then_some(())
    }

    /// A piece more, counted as the points it is handed on as (`quads`),
    /// so that a glyph is drawn whole or not at all whoever asks.
    fn segment(&mut self, segment: Segment, end: Point) -> Option<()> {
        let points = match segment {
            Segment::Line(_) => 1,
            Segment::Cubic(a, b, p) => 2 * quads::pieces(self.at, a, b, p),
        };
        if !self.trace.points(points) {
            return None;
        }
        if self.contours.is_empty() {
            self.contours.push(Contour { start: self.at, segments: Vec::new() });
        }
        self.contours.last_mut()?.segments.push(segment);
        self.at = end;
        Some(())
    }

    fn line(&mut self, dx: f32, dy: f32) -> Option<()> {
        let end = (self.at.0 + dx, self.at.1 + dy);
        self.segment(Segment::Line(end), end)
    }

    /// A curve by its three points' steps, each from the one before.
    fn curve(&mut self, d: [f32; 6]) -> Option<()> {
        let a = (self.at.0 + d[0], self.at.1 + d[1]);
        let b = (a.0 + d[2], a.1 + d[3]);
        let end = (b.0 + d[4], b.1 + d[5]);
        self.segment(Segment::Cubic(a, b, end), end)
    }

    fn run(&mut self, code: &[u8], depth: u32) -> Option<()> {
        let mut at = 0;
        while at < code.len() && !self.ended {
            if !self.trace.step() {
                return None;
            }
            let b = code[at];
            at += 1;
            match b {
                28 => {
                    self.push(f32::from(be(code, at, 2)? as u16 as i16))?;
                    at += 2;
                }
                32..=246 => self.push(f32::from(b) - 139.0)?,
                247..=254 => {
                    let low = i32::from(*code.get(at)?);
                    at += 1;
                    let high = i32::from(b);
                    self.push(if b < 251 { (high - 247) * 256 + low + 108 } else { -(high - 251) * 256 - low - 108 } as f32)?;
                }
                255 => {
                    self.push(be(code, at, 4)? as i32 as f32 / 65536.0)?;
                    at += 4;
                }
                // hstem, vstem, hstemhm, vstemhm: pairs of numbers.
                1 | 3 | 18 | 23 => self.stem_hints(),
                // hintmask, cntrmask: stems left on the stack are
                // vertical ones; then a bit for every stem.
                19 | 20 => {
                    self.stem_hints();
                    at = at.checked_add(self.stems.div_ceil(8))?;
                    if at > code.len() {
                        return None;
                    }
                }
                // rmoveto, hmoveto, vmoveto.
                21 | 22 | 4 => {
                    let takes = if b == 21 { 2 } else { 1 };
                    let (stack, from) = self.operands(self.stack.len() > takes);
                    let a = &stack[from..];
                    if a.len() < takes {
                        return None;
                    }
                    match b {
                        21 => self.move_to(a[0], a[1])?,
                        22 => self.move_to(a[0], 0.0)?,
                        _ => self.move_to(0.0, a[0])?,
                    }
                    self.done(stack);
                }
                5..=8 | 24..=27 | 30 | 31 => {
                    let (stack, from) = self.operands(false);
                    self.path(b, &stack[from..])?;
                    self.done(stack);
                }
                // callsubr, callgsubr: by a number biased by the count.
                10 | 29 => {
                    let subrs = if b == 10 { self.private.subrs? } else { self.cff.global_subrs };
                    let bias = match subrs.count {
                        0..=1239 => 107,
                        1240..=33899 => 1131,
                        _ => 32768,
                    };
                    // (An infinite one is the largest there is, as i64.)
                    let number = (self.pop()? as i64).saturating_add(bias);
                    if depth >= MAX_DEPTH || !(0..i64::from(subrs.count)).contains(&number) {
                        return None;
                    }
                    self.run(subrs.get(self.d, number as u32)?, depth + 1)?;
                }
                11 if !self.cff.cff2 => return Some(()),
                14 if !self.cff.cff2 => {
                    let count = self.stack.len();
                    let (stack, from) = self.operands(count == 1 || count == 5);
                    let a = &stack[from..];
                    if a.len() >= 4 {
                        self.accented = Some((a[0], a[1], a[2] as u32, a[3] as u32));
                    }
                    self.done(stack);
                    self.ended = true;
                }
                12 => {
                    let op = *code.get(at)?;
                    at += 1;
                    self.escaped(op)?;
                }
                // vsindex, and blend at the default instance: of n values
                // and their deltas for each region, the values stay.
                15 if self.cff.cff2 => self.vsindex = self.pop()? as u16,
                16 if self.cff.cff2 => {
                    let values = self.pop()?;
                    let regions = usize::from(self.cff.regions.get(usize::from(self.vsindex)).copied().unwrap_or(0));
                    if !(0.0..=STACK_CFF2 as f32).contains(&values) {
                        return None;
                    }
                    let deltas = values as usize * regions;
                    if self.stack.len() < values as usize + deltas {
                        return None;
                    }
                    self.stack.truncate(self.stack.len() - deltas);
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn stem_hints(&mut self) {
        let (stack, from) = self.operands(self.stack.len() % 2 == 1);
        self.stems += (stack.len() - from) / 2;
        self.done(stack);
    }

    /// The line and curve operators over their operands `a`.
    fn path(&mut self, op: u8, a: &[f32]) -> Option<()> {
        match op {
            // rlineto.
            5 => {
                for pair in a.chunks_exact(2) {
                    self.line(pair[0], pair[1])?;
                }
            }
            // hlineto, vlineto: lines along x and y in turn.
            6 | 7 => {
                for (i, &d) in a.iter().enumerate() {
                    if (i % 2 == 0) == (op == 6) {
                        self.line(d, 0.0)?;
                    } else {
                        self.line(0.0, d)?;
                    }
                }
            }
            // rrcurveto.
            8 => {
                for c in a.chunks_exact(6) {
                    self.curve([c[0], c[1], c[2], c[3], c[4], c[5]])?;
                }
            }
            // rcurveline: curves, then a line.
            24 => {
                let curves = a.len().checked_sub(2)? / 6 * 6;
                for c in a[..curves].chunks_exact(6) {
                    self.curve([c[0], c[1], c[2], c[3], c[4], c[5]])?;
                }
                let line = a.get(curves..curves + 2)?;
                self.line(line[0], line[1])?;
            }
            // rlinecurve: lines, then a curve.
            25 => {
                let lines = a.len().checked_sub(6)? / 2 * 2;
                for pair in a[..lines].chunks_exact(2) {
                    self.line(pair[0], pair[1])?;
                }
                let c = a.get(lines..lines + 6)?;
                self.curve([c[0], c[1], c[2], c[3], c[4], c[5]])?;
            }
            // vvcurveto, hhcurveto: curves that start and end along y
            // (along x), the first with a step across if one is left over.
            26 | 27 => {
                let (mut across, a) = if a.len() % 4 == 1 { (a[0], &a[1..]) } else { (0.0, a) };
                for c in a.chunks_exact(4) {
                    if op == 26 {
                        self.curve([across, c[0], c[1], c[2], 0.0, c[3]])?;
                    } else {
                        self.curve([c[0], across, c[1], c[2], c[3], 0.0])?;
                    }
                    across = 0.0;
                }
            }
            // vhcurveto, hvcurveto: curves that start along y (x) and end
            // along the other, in turn; the last may end with a step
            // along both.
            _ => {
                let mut horizontal = op == 31;
                let mut rest = a;
                while rest.len() >= 4 {
                    let last = if rest.len() == 5 { rest[4] } else { 0.0 };
                    if horizontal {
                        self.curve([rest[0], 0.0, rest[1], rest[2], last, rest[3]])?;
                    } else {
                        self.curve([0.0, rest[0], rest[1], rest[2], rest[3], last])?;
                    }
                    horizontal = !horizontal;
                    rest = &rest[if rest.len() == 5 { 5 } else { 4 }..];
                }
            }
        }
        Some(())
    }

    /// The two-byte operators: the flex forms and arithmetic.
    fn escaped(&mut self, op: u8) -> Option<()> {
        if (34..=37).contains(&op) {
            let (stack, from) = self.operands(false);
            let a = &stack[from..];
            let start = self.at;
            match op {
                // hflex: the joining point as high as the ends' controls.
                34 if a.len() >= 7 => {
                    self.curve([a[0], 0.0, a[1], a[2], a[3], 0.0])?;
                    self.curve([a[4], 0.0, a[5], -a[2], a[6], 0.0])?;
                }
                // flex: two curves and the flex depth.
                35 if a.len() >= 12 => {
                    self.curve([a[0], a[1], a[2], a[3], a[4], a[5]])?;
                    self.curve([a[6], a[7], a[8], a[9], a[10], a[11]])?;
                }
                // hflex1: ends at the height it started at.
                36 if a.len() >= 9 => {
                    self.curve([a[0], a[1], a[2], a[3], a[4], 0.0])?;
                    let dy = start.1 - (self.at.1 + a[7]);
                    self.curve([a[5], 0.0, a[6], a[7], a[8], dy])?;
                }
                // flex1: the last number is the step along the longer of
                // the whole curve's two extents; it ends level with (or
                // straight above) its start on the other.
                37 if a.len() >= 11 => {
                    let (dx, dy) = (a[0] + a[2] + a[4] + a[6] + a[8], a[1] + a[3] + a[5] + a[7] + a[9]);
                    self.curve([a[0], a[1], a[2], a[3], a[4], a[5]])?;
                    let last = if dx.abs() > dy.abs() { (a[10], start.1 - (self.at.1 + a[7] + a[9])) } else { (start.0 - (self.at.0 + a[6] + a[8]), a[10]) };
                    self.curve([a[6], a[7], a[8], a[9], last.0, last.1])?;
                }
                _ => return None,
            }
            self.done(stack);
            return Some(());
        }
        let truth = |b: bool| if b { 1.0 } else { 0.0 };
        match op {
            // not, abs, neg, sqrt, dup.
            5 | 9 | 14 | 26 | 27 => {
                let a = self.pop()?;
                match op {
                    5 => self.push(truth(a == 0.0)),
                    9 => self.push(a.abs()),
                    14 => self.push(-a),
                    26 => self.push(if a > 0.0 { a.sqrt() } else { 0.0 }),
                    _ => {
                        self.push(a)?;
                        self.push(a)
                    }
                }
            }
            // and, or, add, sub, div, eq, mul, exch.
            3 | 4 | 10 | 11 | 12 | 15 | 24 | 28 => {
                let b = self.pop()?;
                let a = self.pop()?;
                match op {
                    3 => self.push(truth(a != 0.0 && b != 0.0)),
                    4 => self.push(truth(a != 0.0 || b != 0.0)),
                    10 => self.push(a + b),
                    11 => self.push(a - b),
                    12 => self.push(if b != 0.0 { a / b } else { 0.0 }),
                    15 => self.push(truth(a == b)),
                    24 => self.push(a * b),
                    _ => {
                        self.push(b)?;
                        self.push(a)
                    }
                }
            }
            // drop.
            18 => self.pop().map(|_| ()),
            // put, get: the 32 numbers a charstring may keep.
            20 => {
                let i = self.pop()?;
                let value = self.pop()?;
                *self.transient.get_mut(i as usize).filter(|_| i >= 0.0)? = value;
                Some(())
            }
            21 => {
                let i = self.pop()?;
                let value = *self.transient.get(i as usize).filter(|_| i >= 0.0)?;
                self.push(value)
            }
            // ifelse: the first of two numbers if a third is no more
            // than a fourth.
            22 => {
                let (v2, v1, s2, s1) = (self.pop()?, self.pop()?, self.pop()?, self.pop()?);
                self.push(if v1 <= v2 { s1 } else { s2 })
            }
            // random: a number above 0, up to 1 (always the same here).
            23 => self.push(0.5),
            // index: a copy of the number so far down the stack.
            29 => {
                let i = self.pop()?.max(0.0) as usize;
                let value = *self.stack.get(self.stack.len().checked_sub(i.checked_add(1)?)?)?;
                self.push(value)
            }
            // roll: the top numbers turned round by so many places.
            30 => {
                let (by, count) = (self.pop()? as i32, self.pop()?);
                // (Nor is a count that is not a number, infinity less
                // itself, one: it would be 0 as a whole number.)
                if !(1.0..=self.stack.len() as f32).contains(&count) {
                    return None;
                }
                let count = count as usize;
                let from = self.stack.len() - count;
                self.stack[from..].rotate_right(by.rem_euclid(count as i32) as usize);
                Some(())
            }
            _ => None,
        }
    }
}
