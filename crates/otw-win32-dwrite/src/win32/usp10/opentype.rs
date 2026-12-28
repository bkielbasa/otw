//! OpenType Layout for Uniscribe (#794): the GSUB, GPOS and GDEF tables
//! of a font, as Microsoft's OpenType specification lays them out, over
//! a buffer of glyphs in logical order.
//!
//! * the lists: a table's scripts, a script's language systems, a
//!   language system's features and a feature's lookups (a script the
//!   font lacks falls back to `DFLT`, `dflt`, then `latn`);
//! * GSUB lookups 1-4 (single, multiple, alternate, ligature), 5 and 6
//!   (context and chaining context, formats 1-3) and 7 (extension);
//! * GPOS lookups 1, 2 (single and pair adjustment: kerning), 4, 5, 6
//!   (mark to base, to ligature, to mark), 7 and 8 (context) and 9
//!   (extension); cursive attachment (3) is not done;
//! * the lookup flags (ignore base glyphs, ligatures, marks; mark
//!   attachment classes and mark filtering sets) by GDEF's classes.
//!
//! Every read is bounds-checked: a short or broken table reads as zeros
//! and matches nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// An OpenType tag: four ASCII bytes.
pub type Tag = [u8; 4];

pub const DFLT: Tag = *b"DFLT";

fn be16(d: &[u8], at: usize) -> u16 {
    match d.get(at..at + 2) {
        Some(b) => u16::from_be_bytes([b[0], b[1]]),
        None => 0,
    }
}

fn bei16(d: &[u8], at: usize) -> i32 {
    i32::from(be16(d, at) as i16)
}

fn be32(d: &[u8], at: usize) -> u32 {
    match d.get(at..at + 4) {
        Some(b) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

fn tag_at(d: &[u8], at: usize) -> Tag {
    match d.get(at..at + 4) {
        Some(b) => [b[0], b[1], b[2], b[3]],
        None => [0; 4],
    }
}

/// What a 16-bit offset at `at` of `base` points to (empty when null or
/// out of the table).
fn sub16(base: &[u8], at: usize) -> &[u8] {
    match be16(base, at) as usize {
        0 => &[],
        o => base.get(o..).unwrap_or(&[]),
    }
}

fn sub32(base: &[u8], at: usize) -> &[u8] {
    match be32(base, at) as usize {
        0 => &[],
        o => base.get(o..).unwrap_or(&[]),
    }
}

fn values(d: &[u8], at: usize, count: usize) -> Vec<u16> {
    (0..count).map(|i| be16(d, at + 2 * i)).collect()
}

/// A glyph's index in a Coverage table.
pub fn coverage(t: &[u8], glyph: u16) -> Option<usize> {
    match be16(t, 0) {
        1 => {
            let n = be16(t, 2) as usize;
            let (mut low, mut high) = (0, n);
            while low < high {
                let mid = (low + high) / 2;
                match be16(t, 4 + 2 * mid).cmp(&glyph) {
                    core::cmp::Ordering::Equal => return Some(mid),
                    core::cmp::Ordering::Less => low = mid + 1,
                    core::cmp::Ordering::Greater => high = mid,
                }
            }
            None
        }
        2 => {
            let n = be16(t, 2) as usize;
            let (mut low, mut high) = (0, n);
            while low < high {
                let mid = (low + high) / 2;
                let at = 4 + 6 * mid;
                let (start, end) = (be16(t, at), be16(t, at + 2));
                if glyph < start {
                    high = mid;
                } else if glyph > end {
                    low = mid + 1;
                } else {
                    return Some(be16(t, at + 4) as usize + usize::from(glyph - start));
                }
            }
            None
        }
        _ => None,
    }
}

/// A glyph's class in a ClassDef table (0 for one it does not name).
pub fn class_of(t: &[u8], glyph: u16) -> u16 {
    match be16(t, 0) {
        1 => {
            let (start, n) = (be16(t, 2), be16(t, 4));
            if glyph >= start && glyph - start < n {
                be16(t, 6 + 2 * usize::from(glyph - start))
            } else {
                0
            }
        }
        2 => {
            let n = be16(t, 2) as usize;
            let (mut low, mut high) = (0, n);
            while low < high {
                let mid = (low + high) / 2;
                let at = 4 + 6 * mid;
                if glyph < be16(t, at) {
                    high = mid;
                } else if glyph > be16(t, at + 2) {
                    low = mid + 1;
                } else {
                    return be16(t, at + 4);
                }
            }
            0
        }
        _ => 0,
    }
}

// ── GDEF ─────────────────────────────────────────────────────────────────

/// GDEF's glyph classes.
pub const BASE: u8 = 1;
pub const LIGATURE: u8 = 2;
pub const MARK: u8 = 3;

/// A font's GDEF table (empty: none).
#[derive(Clone, Copy, Default)]
pub struct Gdef<'a>(pub &'a [u8]);

impl Gdef<'_> {
    /// The glyph's class (1 base, 2 ligature, 3 mark, 4 component; 0
    /// when the font does not say).
    pub fn class(&self, glyph: u16) -> u8 {
        class_of(sub16(self.0, 4), glyph) as u8
    }

    fn attach_class(&self, glyph: u16) -> u16 {
        class_of(sub16(self.0, 10), glyph)
    }

    /// Whether the glyph is in mark filtering set `set` (GDEF 1.2).
    fn in_mark_set(&self, set: u16, glyph: u16) -> bool {
        if be16(self.0, 2) < 2 {
            return false;
        }
        let sets = sub16(self.0, 12);
        if set >= be16(sets, 2) {
            return false;
        }
        let at = be32(sets, 4 + 4 * usize::from(set)) as usize;
        at != 0 && coverage(sets.get(at..).unwrap_or(&[]), glyph).is_some()
    }
}

// ── The lists ────────────────────────────────────────────────────────────

/// A GSUB or GPOS table (empty: the font has none).
#[derive(Clone, Copy)]
pub struct Layout<'a> {
    data: &'a [u8],
    gpos: bool,
}

/// A lookup: its type (an extension's resolved), flags, mark filtering
/// set and subtables.
pub struct Lookup<'a> {
    pub kind: u16,
    pub flag: u16,
    pub mark_set: u16,
    pub subtables: Vec<&'a [u8]>,
}

impl<'a> Layout<'a> {
    pub fn gsub(data: Option<&'a [u8]>) -> Self {
        Self { data: data.unwrap_or(&[]), gpos: false }
    }

    pub fn gpos(data: Option<&'a [u8]>) -> Self {
        Self { data: data.unwrap_or(&[]), gpos: true }
    }

    fn script_list(&self) -> &'a [u8] {
        sub16(self.data, 4)
    }

    /// The scripts the table has.
    pub fn scripts(&self) -> Vec<Tag> {
        let list = self.script_list();
        (0..be16(list, 0) as usize).map(|i| tag_at(list, 2 + 6 * i)).collect()
    }

    fn script(&self, tag: Tag) -> Option<&'a [u8]> {
        let list = self.script_list();
        (0..be16(list, 0) as usize).find(|&i| tag_at(list, 2 + 6 * i) == tag).map(|i| sub16(list, 2 + 6 * i + 4)).filter(|s| !s.is_empty())
    }

    /// The first of `tags` the table has a script for, else `DFLT`,
    /// `dflt` or `latn`, as shaping engines fall back.
    pub fn find_script(&self, tags: &[Tag]) -> Option<Tag> {
        tags.iter().copied().chain([DFLT, *b"dflt", *b"latn"]).find(|&t| t != [0; 4] && self.script(t).is_some())
    }

    /// The language systems of a script (the default one not among them).
    pub fn languages(&self, script: Tag) -> Vec<Tag> {
        let Some(s) = self.script(script) else { return Vec::new() };
        (0..be16(s, 2) as usize).map(|i| tag_at(s, 4 + 6 * i)).collect()
    }

    /// A script's language system `lang` (0 or `dflt`: the default; one
    /// it does not have: the default).
    fn lang_sys(&self, script: Tag, lang: Tag) -> Option<&'a [u8]> {
        let s = self.script(script)?;
        if lang != [0; 4] && lang != *b"dflt" {
            if let Some(i) = (0..be16(s, 2) as usize).find(|&i| tag_at(s, 4 + 6 * i) == lang) {
                let ls = sub16(s, 4 + 6 * i + 4);
                if !ls.is_empty() {
                    return Some(ls);
                }
            }
        }
        let ls = sub16(s, 0);
        (!ls.is_empty()).then_some(ls)
    }

    /// The feature indices of a language system, its required one first.
    fn feature_indices(&self, script: Tag, lang: Tag) -> Vec<u16> {
        let Some(ls) = self.lang_sys(script, lang) else { return Vec::new() };
        let required = be16(ls, 2);
        let mut out: Vec<u16> = if required != 0xFFFF { vec![required] } else { Vec::new() };
        out.extend(values(ls, 6, (be16(ls, 4) as usize).min(MAX_FEATURES)));
        out
    }

    fn feature(&self, index: u16) -> (Tag, &'a [u8]) {
        let list = sub16(self.data, 6);
        if index >= be16(list, 0) {
            return ([0; 4], &[]);
        }
        let at = 2 + 6 * usize::from(index);
        (tag_at(list, at), sub16(list, at + 4))
    }

    /// The features of a language system, each tag once.
    pub fn features(&self, script: Tag, lang: Tag) -> Vec<Tag> {
        let mut out: Vec<Tag> = Vec::new();
        for index in self.feature_indices(script, lang) {
            let (tag, _) = self.feature(index);
            if tag != [0; 4] && !out.contains(&tag) {
                out.push(tag);
            }
        }
        out
    }

    /// The lookups of a feature of a language system, in order.
    pub fn lookups(&self, script: Tag, lang: Tag, feature: Tag) -> Vec<u16> {
        let mut out = Vec::new();
        for index in self.feature_indices(script, lang) {
            let (tag, f) = self.feature(index);
            // (Features that name every lookup again and again.)
            if tag == feature && out.len() <= 0xFFFF {
                out.extend(values(f, 4, be16(f, 2) as usize));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The lookup `index`, an extension's subtables resolved.
    pub fn lookup(&self, index: u16) -> Option<Lookup<'a>> {
        let list = sub16(self.data, 8);
        if index >= be16(list, 0) {
            return None;
        }
        let t = sub16(list, 2 + 2 * usize::from(index));
        let (mut kind, flag, n) = (be16(t, 0), be16(t, 2), be16(t, 4) as usize);
        let mark_set = if flag & 0x10 != 0 { be16(t, 6 + 2 * n) } else { 0 };
        let extension = if self.gpos { 9 } else { 7 };
        let wrapped = kind == extension;
        let mut subtables = Vec::with_capacity(n);
        for k in 0..n {
            let st = sub16(t, 6 + 2 * k);
            if !wrapped {
                subtables.push(st);
            } else if be16(st, 0) == 1 {
                // Every extension subtable wraps the same type.
                if k == 0 {
                    kind = be16(st, 2);
                }
                if be16(st, 2) == kind {
                    subtables.push(sub32(st, 4));
                }
            }
        }
        if kind == extension {
            return None;
        }
        Some(Lookup { kind, flag, mark_set, subtables })
    }
}

// ── The buffer ───────────────────────────────────────────────────────────

/// A glyph being shaped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Glyph {
    pub id: u16,
    /// The first character of its cluster.
    pub cluster: usize,
    /// The features that apply to it (bits of the caller's feature list).
    pub mask: u64,
    /// GDEF's class (or the caller's guess: 3 for a combining mark).
    pub class: u8,
    /// The ligature it is or is a mark of (0: none), and which of its
    /// components a mark follows (1 based; 0 for after the last).
    pub lig_id: u16,
    pub component: u16,
    /// What the caller keeps with it (a ligature: its first glyph's).
    pub data: u32,
}

/// A glyph's placement, in font units: more advance, an offset, and the
/// glyph it is attached to (a mark's base), its offset then from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub x_advance: i32,
    pub y_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub attach: Option<usize>,
}

#[derive(Clone, Copy)]
enum Match<'a> {
    Glyph,
    Class(&'a [u8]),
    /// Coverage tables at offsets from this subtable.
    Coverage(&'a [u8]),
}

fn test(m: Match, value: u16, glyph: u16) -> bool {
    match m {
        Match::Glyph => value == glyph,
        Match::Class(cd) => class_of(cd, glyph) == value,
        Match::Coverage(st) => coverage(st.get(usize::from(value)..).unwrap_or(&[]), glyph).is_some(),
    }
}

/// A context rule to match: backtrack (nearest first), input after the
/// first glyph, lookahead, and the lookups to apply (sequence index,
/// lookup index).
struct Rule<'a> {
    backtrack: (Vec<u16>, Match<'a>),
    input: (Vec<u16>, Match<'a>),
    lookahead: (Vec<u16>, Match<'a>),
    records: Vec<(u16, u16)>,
}

fn records(d: &[u8], at: usize, n: usize) -> Vec<(u16, u16)> {
    (0..n).map(|i| (be16(d, at + 4 * i), be16(d, at + 4 * i + 2))).collect()
}

/// The rules of a context (`chain`: chaining context) subtable that may
/// match at `glyph`.
/// Read while `work` lasts: each rule and value read is taken from it.
fn context_rules<'a>(st: &'a [u8], glyph: u16, chain: bool, work: &Work) -> Vec<Rule<'a>> {
    let mut out = Vec::new();
    let values = |d: &[u8], at: usize, count: usize| if work.spend(1 + count) { values(d, at, count) } else { Vec::new() };
    let records = |d: &[u8], at: usize, count: usize| if work.spend(1 + count) { records(d, at, count) } else { Vec::new() };
    // A rule of formats 1 and 2: values are glyphs or classes.
    let parse = |r: &'a [u8], bm: Match<'a>, im: Match<'a>, lm: Match<'a>| -> Rule<'a> {
        if chain {
            let bn = be16(r, 0) as usize;
            let backtrack = values(r, 2, bn);
            let at = 2 + 2 * bn;
            let inn = (be16(r, at) as usize).max(1);
            let input = values(r, at + 2, inn - 1);
            let at = at + 2 + 2 * (inn - 1);
            let ln = be16(r, at) as usize;
            let lookahead = values(r, at + 2, ln);
            let at = at + 2 + 2 * ln;
            Rule { backtrack: (backtrack, bm), input: (input, im), lookahead: (lookahead, lm), records: records(r, at + 2, be16(r, at) as usize) }
        } else {
            let inn = (be16(r, 0) as usize).max(1);
            let input = values(r, 4, inn - 1);
            Rule { backtrack: (Vec::new(), bm), input: (input, im), lookahead: (Vec::new(), lm), records: records(r, 4 + 2 * (inn - 1), be16(r, 2) as usize) }
        }
    };
    let rule_set = |set: &'a [u8], bm, im, lm, out: &mut Vec<Rule<'a>>| {
        for k in 0..be16(set, 0) as usize {
            let r = sub16(set, 2 + 2 * k);
            if !work.spend(1) {
                break;
            }
            if !r.is_empty() {
                out.push(parse(r, bm, im, lm));
            }
        }
    };
    match be16(st, 0) {
        1 => {
            let Some(idx) = coverage(sub16(st, 2), glyph) else { return out };
            if idx < be16(st, 4) as usize {
                rule_set(sub16(st, 6 + 2 * idx), Match::Glyph, Match::Glyph, Match::Glyph, &mut out);
            }
        }
        2 => {
            if coverage(sub16(st, 2), glyph).is_none() {
                return out;
            }
            if chain {
                let (bc, ic, lc) = (sub16(st, 4), sub16(st, 6), sub16(st, 8));
                let class = class_of(ic, glyph) as usize;
                if class < be16(st, 10) as usize {
                    rule_set(sub16(st, 12 + 2 * class), Match::Class(bc), Match::Class(ic), Match::Class(lc), &mut out);
                }
            } else {
                let cd = sub16(st, 4);
                let class = class_of(cd, glyph) as usize;
                if class < be16(st, 6) as usize {
                    rule_set(sub16(st, 8 + 2 * class), Match::Class(cd), Match::Class(cd), Match::Class(cd), &mut out);
                }
            }
        }
        3 => {
            let m = Match::Coverage(st);
            if chain {
                let bn = be16(st, 2) as usize;
                let backtrack = values(st, 4, bn);
                let at = 4 + 2 * bn;
                let inn = be16(st, at) as usize;
                let input = values(st, at + 2, inn);
                let at = at + 2 + 2 * inn;
                let ln = be16(st, at) as usize;
                let lookahead = values(st, at + 2, ln);
                let at = at + 2 + 2 * ln;
                if input.first().is_some_and(|&c| test(m, c, glyph)) {
                    out.push(Rule { backtrack: (backtrack, m), input: (input[1..].to_vec(), m), lookahead: (lookahead, m), records: records(st, at + 2, be16(st, at) as usize) });
                }
            } else {
                let inn = be16(st, 2) as usize;
                let input = values(st, 6, inn);
                if input.first().is_some_and(|&c| test(m, c, glyph)) {
                    out.push(Rule { backtrack: (Vec::new(), m), input: (input[1..].to_vec(), m), lookahead: (Vec::new(), m), records: records(st, 6 + 2 * inn, be16(st, 4) as usize) });
                }
            }
        }
        _ => {}
    }
    out
}

fn anchor(t: &[u8]) -> Option<(i32, i32)> {
    (!t.is_empty() && (1..=3).contains(&be16(t, 0))).then(|| (bei16(t, 2), bei16(t, 4)))
}

/// A ValueRecord of `format` at `at`: (x placement, y placement, x
/// advance, y advance); device tables are not read.
fn value_record(d: &[u8], at: usize, format: u16) -> [i32; 4] {
    let mut v = [0; 4];
    let mut o = at;
    for bit in 0..8 {
        if format & 1 << bit != 0 {
            if bit < 4 {
                v[bit] = bei16(d, o);
            }
            o += 2;
        }
    }
    v
}

fn value_size(format: u16) -> usize {
    (format & 0xFF).count_ones() as usize * 2
}

fn add(p: &mut Position, v: [i32; 4]) {
    p.x_offset = p.x_offset.saturating_add(v[0]);
    p.y_offset = p.y_offset.saturating_add(v[1]);
    p.x_advance = p.x_advance.saturating_add(v[2]);
    p.y_advance = p.y_advance.saturating_add(v[3]);
}

/// The most features of a language system read.
const MAX_FEATURES: usize = 4096;

/// What shaping a run may still cost, in table entries and glyphs looked
/// at. A font's rules may name each other, 65,535 at a time and eight
/// deep: when this runs out no further rule applies (#2473).
struct Work(core::cell::Cell<usize>);

impl Work {
    /// Enough for a run of `glyphs` through any real font's lookups.
    fn of(glyphs: usize) -> Work {
        Work(core::cell::Cell::new(glyphs.saturating_mul(1 << 16).clamp(1 << 22, 1 << 28)))
    }

    /// Take `n`: whether there was as much left.
    fn spend(&self, n: usize) -> bool {
        let left = self.0.get().checked_sub(n);
        self.0.set(left.unwrap_or(0));
        left.is_some()
    }
}

/// Applies a table's lookups to a buffer.
pub struct Engine<'a> {
    pub table: Layout<'a>,
    pub gdef: Gdef<'a>,
    /// The alternate an alternate substitution takes (1: the first; 0:
    /// none).
    pub alternate: u32,
    next_lig: u16,
    work: Work,
    /// The most glyphs the run may grow to.
    longest: usize,
}

const MAX_DEPTH: u32 = 8;

impl<'a> Engine<'a> {
    pub fn new(table: Layout<'a>, gdef: Gdef<'a>) -> Self {
        Self { table, gdef, alternate: 1, next_lig: 0, work: Work::of(0), longest: 0 }
    }

    /// The class of a glyph the font names, else `fallback`.
    pub fn class(&self, glyph: u16, fallback: u8) -> u8 {
        match self.gdef.class(glyph) {
            0 => fallback,
            c => c,
        }
    }

    fn skip(&self, lk: &Lookup, g: &Glyph) -> bool {
        match g.class {
            BASE => lk.flag & 2 != 0,
            LIGATURE => lk.flag & 4 != 0,
            MARK => {
                if lk.flag & 8 != 0 {
                    return true;
                }
                if lk.flag & 0x10 != 0 {
                    return !self.gdef.in_mark_set(lk.mark_set, g.id);
                }
                let class = lk.flag >> 8;
                class != 0 && self.gdef.attach_class(g.id) != class
            }
            _ => false,
        }
    }

    fn next(&self, lk: &Lookup, buf: &[Glyph], from: usize) -> Option<usize> {
        (from..buf.len()).take_while(|_| self.work.spend(1)).find(|&j| !self.skip(lk, &buf[j]))
    }

    fn prev(&self, lk: &Lookup, buf: &[Glyph], before: usize) -> Option<usize> {
        (0..before).rev().take_while(|_| self.work.spend(1)).find(|&j| !self.skip(lk, &buf[j]))
    }

    /// The input positions of a rule matched at `i`.
    fn match_rule(&self, lk: &Lookup, buf: &[Glyph], i: usize, rule: &Rule) -> Option<Vec<usize>> {
        let mut positions = vec![i];
        let mut j = i;
        for &v in &rule.input.0 {
            j = self.next(lk, buf, j + 1)?;
            if !test(rule.input.1, v, buf[j].id) {
                return None;
            }
            positions.push(j);
        }
        let mut k = i;
        for &v in &rule.backtrack.0 {
            k = self.prev(lk, buf, k)?;
            if !test(rule.backtrack.1, v, buf[k].id) {
                return None;
            }
        }
        let mut k = j;
        for &v in &rule.lookahead.0 {
            k = self.next(lk, buf, k + 1)?;
            if !test(rule.lookahead.1, v, buf[k].id) {
                return None;
            }
        }
        Some(positions)
    }

    /// A context lookup matched at `i`: its input positions and records.
    fn context(&self, lk: &Lookup, st: &[u8], buf: &[Glyph], i: usize, chain: bool) -> Option<(Vec<usize>, Vec<(u16, u16)>)> {
        context_rules(st, buf[i].id, chain, &self.work).into_iter().find_map(|rule| self.match_rule(lk, buf, i, &rule).map(|p| (p, rule.records)))
    }

    // ── GSUB ──

    /// Applies GSUB lookups (index, the features' mask), each over the
    /// whole buffer, in the order given.
    pub fn substitute(&mut self, buf: &mut Vec<Glyph>, lookups: &[(u16, u64, u32)]) {
        self.work = Work::of(buf.len());
        self.longest = (buf.len() * 64).max(16384);
        for &(index, mask, alternate) in lookups {
            let Some(lk) = self.lookup(index) else { continue };
            self.alternate = alternate;
            let mut i = 0;
            while i < buf.len() {
                if buf[i].mask & mask != 0 && !self.skip(&lk, &buf[i]) {
                    if let Some(next) = self.subst_at(&lk, buf, i, 0) {
                        i = next.max(i + 1);
                        continue;
                    }
                }
                i += 1;
            }
        }
    }

    /// The lookup `index`, while there is work left for it.
    fn lookup(&self, index: u16) -> Option<Lookup<'a>> {
        let lk = self.work.spend(1).then(|| self.table.lookup(index)).flatten()?;
        self.work.spend(lk.subtables.len()).then_some(lk)
    }

    fn subst_at(&mut self, lk: &Lookup, buf: &mut Vec<Glyph>, i: usize, depth: u32) -> Option<usize> {
        if !self.work.spend(1 + lk.subtables.len()) {
            return None;
        }
        lk.subtables.iter().find_map(|st| self.subst_sub(lk, st, buf, i, depth))
    }

    fn set_glyph(&self, g: &mut Glyph, id: u16) {
        g.id = id;
        g.class = self.class(id, if g.class == LIGATURE { BASE } else { g.class });
    }

    fn subst_sub(&mut self, lk: &Lookup, st: &[u8], buf: &mut Vec<Glyph>, i: usize, depth: u32) -> Option<usize> {
        let glyph = buf[i].id;
        match lk.kind {
            1 => {
                let idx = coverage(sub16(st, 2), glyph)?;
                let new = match be16(st, 0) {
                    1 => (i32::from(glyph) + bei16(st, 4)) as u16,
                    2 if idx < be16(st, 4) as usize => be16(st, 6 + 2 * idx),
                    _ => return None,
                };
                let mut g = buf[i];
                self.set_glyph(&mut g, new);
                buf[i] = g;
                Some(i + 1)
            }
            2 => {
                let idx = coverage(sub16(st, 2), glyph)?;
                if be16(st, 0) != 1 || idx >= be16(st, 4) as usize {
                    return None;
                }
                let seq = sub16(st, 6 + 2 * idx);
                let ids = values(seq, 2, be16(seq, 0) as usize);
                if ids.is_empty() || buf.len() + ids.len() > self.longest || !self.work.spend(ids.len() + (buf.len() - i) / 16) {
                    return None;
                }
                let base = buf[i];
                let glyphs: Vec<Glyph> = ids
                    .iter()
                    .map(|&id| {
                        let mut g = base;
                        self.set_glyph(&mut g, id);
                        g
                    })
                    .collect();
                let n = glyphs.len();
                buf.splice(i..i + 1, glyphs);
                Some(i + n)
            }
            3 => {
                let idx = coverage(sub16(st, 2), glyph)?;
                if be16(st, 0) != 1 || idx >= be16(st, 4) as usize || self.alternate == 0 {
                    return None;
                }
                let set = sub16(st, 6 + 2 * idx);
                let k = self.alternate as usize - 1;
                if k >= be16(set, 0) as usize {
                    return None;
                }
                let mut g = buf[i];
                self.set_glyph(&mut g, be16(set, 2 + 2 * k));
                buf[i] = g;
                Some(i + 1)
            }
            4 => {
                let idx = coverage(sub16(st, 2), glyph)?;
                if be16(st, 0) != 1 || idx >= be16(st, 4) as usize {
                    return None;
                }
                let set = sub16(st, 6 + 2 * idx);
                for k in 0..be16(set, 0) as usize {
                    let lig = sub16(set, 2 + 2 * k);
                    let count = be16(lig, 2) as usize;
                    if !self.work.spend(1) {
                        return None;
                    }
                    // (More components than glyphs left: not here.)
                    if count == 0 || count > buf.len() - i {
                        continue;
                    }
                    let components = values(lig, 4, count - 1);
                    let mut positions = vec![i];
                    let mut j = i;
                    let matched = components.iter().all(|&c| match self.next(lk, buf, j + 1) {
                        Some(n) if buf[n].id == c => {
                            j = n;
                            positions.push(n);
                            true
                        }
                        _ => false,
                    });
                    if matched {
                        if !self.work.spend(positions.len() * (j - i + 1 + (buf.len() - i) / 16)) {
                            return None;
                        }
                        self.ligate(buf, &positions, be16(lig, 0));
                        return Some(i + 1);
                    }
                }
                None
            }
            5 | 6 => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                let (positions, records) = self.context(lk, st, buf, i, lk.kind == 6)?;
                let end = *positions.last().unwrap_or(&i);
                let before = buf.len();
                let mut positions = positions;
                for (seq, index) in records {
                    let seq = usize::from(seq);
                    let Some(&p) = positions.get(seq) else { continue };
                    let Some(nested) = self.lookup(index) else { continue };
                    if p >= buf.len() || self.skip(&nested, &buf[p]) {
                        continue;
                    }
                    let len = buf.len();
                    let saved = self.alternate;
                    self.alternate = 1;
                    self.subst_at(&nested, buf, p, depth + 1);
                    self.alternate = saved;
                    let delta = buf.len() as isize - len as isize;
                    if delta != 0 {
                        for q in positions.iter_mut().skip(seq + 1) {
                            *q = (*q as isize + delta).max(p as isize) as usize;
                        }
                    }
                }
                Some(((end + 1) as isize + buf.len() as isize - before as isize).max(i as isize + 1) as usize)
            }
            _ => None,
        }
    }

    /// The glyphs at `positions` become one ligature glyph at the first;
    /// the marks between them stay, marks of its components.
    fn ligate(&mut self, buf: &mut Vec<Glyph>, positions: &[usize], id: u16) {
        self.next_lig = self.next_lig.wrapping_add(1).max(1);
        let lig_id = self.next_lig;
        let (first, last) = (positions[0], *positions.last().unwrap_or(&positions[0]));
        let cluster = buf[first..=last].iter().map(|g| g.cluster).min().unwrap_or(buf[first].cluster);
        let mut component = 0u16;
        for j in first..=last {
            if positions.contains(&j) {
                component += 1;
            } else {
                buf[j].lig_id = lig_id;
                buf[j].component = component;
            }
            buf[j].cluster = cluster;
        }
        // Marks right after it belong to its last component.
        buf[first].id = id;
        buf[first].class = self.class(id, LIGATURE);
        buf[first].lig_id = lig_id;
        buf[first].component = positions.len() as u16;
        for &p in positions[1..].iter().rev() {
            buf.remove(p);
        }
    }

    // ── GPOS ──

    /// Applies GPOS lookups (index, the features' mask) to the buffer's
    /// positions.
    pub fn position(&mut self, buf: &[Glyph], pos: &mut [Position], lookups: &[(u16, u64)]) {
        self.work = Work::of(buf.len());
        for &(index, mask) in lookups {
            let Some(lk) = self.lookup(index) else { continue };
            let mut i = 0;
            while i < buf.len() {
                if buf[i].mask & mask != 0 && !self.skip(&lk, &buf[i]) {
                    if let Some(next) = self.pos_at(&lk, buf, pos, i, 0) {
                        i = next.max(i + 1);
                        continue;
                    }
                }
                i += 1;
            }
        }
    }

    fn pos_at(&mut self, lk: &Lookup, buf: &[Glyph], pos: &mut [Position], i: usize, depth: u32) -> Option<usize> {
        if !self.work.spend(1 + lk.subtables.len()) {
            return None;
        }
        lk.subtables.iter().find_map(|st| self.pos_sub(lk, st, buf, pos, i, depth))
    }

    /// The glyph before `i` a mark attaches to: the nearest that is not a
    /// mark.
    fn mark_base(buf: &[Glyph], i: usize) -> Option<usize> {
        (0..i).rev().find(|&j| buf[j].class != MARK)
    }

    fn pos_sub(&mut self, lk: &Lookup, st: &[u8], buf: &[Glyph], pos: &mut [Position], i: usize, depth: u32) -> Option<usize> {
        let glyph = buf[i].id;
        match lk.kind {
            1 => {
                let idx = coverage(sub16(st, 2), glyph)?;
                let format = be16(st, 4);
                let v = match be16(st, 0) {
                    1 => value_record(st, 6, format),
                    2 if idx < be16(st, 6) as usize => value_record(st, 8 + idx * value_size(format), format),
                    _ => return None,
                };
                add(&mut pos[i], v);
                Some(i + 1)
            }
            2 => {
                let idx = coverage(sub16(st, 2), glyph)?;
                let j = self.next(lk, buf, i + 1)?;
                let (f1, f2) = (be16(st, 4), be16(st, 6));
                let (s1, s2) = (value_size(f1), value_size(f2));
                let (v1, v2) = match be16(st, 0) {
                    1 => {
                        if idx >= be16(st, 8) as usize {
                            return None;
                        }
                        let set = sub16(st, 10 + 2 * idx);
                        let size = 2 + s1 + s2;
                        let (mut low, mut high) = (0, be16(set, 0) as usize);
                        let mut found = None;
                        while low < high {
                            let mid = (low + high) / 2;
                            let at = 2 + mid * size;
                            match be16(set, at).cmp(&buf[j].id) {
                                core::cmp::Ordering::Equal => {
                                    found = Some(at);
                                    break;
                                }
                                core::cmp::Ordering::Less => low = mid + 1,
                                core::cmp::Ordering::Greater => high = mid,
                            }
                        }
                        let at = found?;
                        (value_record(set, at + 2, f1), value_record(set, at + 2 + s1, f2))
                    }
                    2 => {
                        let (c1, c2) = (class_of(sub16(st, 8), glyph) as usize, class_of(sub16(st, 10), buf[j].id) as usize);
                        let (n1, n2) = (be16(st, 12) as usize, be16(st, 14) as usize);
                        if c1 >= n1 || c2 >= n2 {
                            return None;
                        }
                        let at = 16 + (c1 * n2 + c2) * (s1 + s2);
                        (value_record(st, at, f1), value_record(st, at + s1, f2))
                    }
                    _ => return None,
                };
                add(&mut pos[i], v1);
                add(&mut pos[j], v2);
                Some(if f2 != 0 { j + 1 } else { j })
            }
            4 | 5 => {
                let mark = coverage(sub16(st, 2), glyph)?;
                let j = Self::mark_base(buf, i)?;
                if !self.work.spend(i - j) {
                    return None;
                }
                let base = coverage(sub16(st, 4), buf[j].id)?;
                let classes = be16(st, 6) as usize;
                let marks = sub16(st, 8);
                if mark >= be16(marks, 0) as usize {
                    return None;
                }
                let class = be16(marks, 2 + 4 * mark) as usize;
                let mark_anchor = anchor(sub16(marks, 2 + 4 * mark + 2))?;
                if class >= classes {
                    return None;
                }
                let bases = sub16(st, 10);
                if base >= be16(bases, 0) as usize {
                    return None;
                }
                let base_anchor = if lk.kind == 4 {
                    anchor(sub16(bases, 2 + 2 * (base * classes + class)))?
                } else {
                    let attach = sub16(bases, 2 + 2 * base);
                    let count = be16(attach, 0);
                    if count == 0 {
                        return None;
                    }
                    let component = if buf[i].lig_id != 0 && buf[i].lig_id == buf[j].lig_id && buf[i].component > 0 { buf[i].component.min(count) } else { count } - 1;
                    anchor(sub16(attach, 2 + 2 * (usize::from(component) * classes + class)))?
                };
                pos[i].x_offset = base_anchor.0 - mark_anchor.0;
                pos[i].y_offset = base_anchor.1 - mark_anchor.1;
                pos[i].attach = Some(j);
                Some(i + 1)
            }
            6 => {
                let mark = coverage(sub16(st, 2), glyph)?;
                let j = self.prev(lk, buf, i)?;
                if buf[j].class != MARK {
                    return None;
                }
                let base = coverage(sub16(st, 4), buf[j].id)?;
                let classes = be16(st, 6) as usize;
                let marks = sub16(st, 8);
                if mark >= be16(marks, 0) as usize {
                    return None;
                }
                let class = be16(marks, 2 + 4 * mark) as usize;
                let mark_anchor = anchor(sub16(marks, 2 + 4 * mark + 2))?;
                let bases = sub16(st, 10);
                if class >= classes || base >= be16(bases, 0) as usize {
                    return None;
                }
                let base_anchor = anchor(sub16(bases, 2 + 2 * (base * classes + class)))?;
                pos[i].x_offset = base_anchor.0 - mark_anchor.0;
                pos[i].y_offset = base_anchor.1 - mark_anchor.1;
                pos[i].attach = Some(j);
                Some(i + 1)
            }
            7 | 8 => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                let (positions, records) = self.context(lk, st, buf, i, lk.kind == 8)?;
                for (seq, index) in records {
                    let Some(&p) = positions.get(usize::from(seq)) else { continue };
                    let Some(nested) = self.lookup(index) else { continue };
                    if !self.skip(&nested, &buf[p]) {
                        self.pos_at(&nested, buf, pos, p, depth + 1);
                    }
                }
                Some(positions.last().map_or(i + 1, |&e| e + 1))
            }
            _ => None,
        }
    }
}

/// The glyphs a feature's single and alternate substitutions offer for
/// `glyph` (ScriptGetFontAlternateGlyphs), and what lookup type 1 or 3
/// makes of it with `alternate` (ScriptSubstituteSingleGlyph).
pub fn alternates(table: Layout, lookups: &[u16], glyph: u16) -> Vec<u16> {
    let mut out = Vec::new();
    for &index in lookups {
        let Some(lk) = table.lookup(index) else { continue };
        for st in &lk.subtables {
            let Some(idx) = coverage(sub16(st, 2), glyph) else { continue };
            match (lk.kind, be16(st, 0)) {
                (1, 1) => out.push((i32::from(glyph) + bei16(st, 4)) as u16),
                (1, 2) if idx < be16(st, 4) as usize => out.push(be16(st, 6 + 2 * idx)),
                (3, 1) if idx < be16(st, 4) as usize => {
                    let set = sub16(st, 6 + 2 * idx);
                    out.extend(values(set, 2, be16(set, 0) as usize));
                }
                _ => continue,
            }
            break;
        }
    }
    out
}
