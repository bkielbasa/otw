//! Unicode's bidirectional algorithm (UAX #9) with the explicit
//! formatting characters, for ScriptItemize (#799) and DirectWrite's
//! AnalyzeBidi (#808, #813; `analyzer::bidi_resolve`): embeddings and
//! overrides (LRE, RLE, LRO, RLO, PDF: rules X1-X8), isolates (LRI, RLI,
//! FSI, PDI: X5a-X6a), the level runs chained into isolating run
//! sequences (X10, BD13) each resolved on its own with its sos and eos;
//! and SCRIPT_CONTROL's options on it: fNeutralOverride and
//! fNumericOverride (neutrals or numbers strong in their embedding's
//! direction), fInvertPreBoundDir and fInvertPostBoundDir (the context
//! before and after the string the paragraph's opposite), and
//! ScriptStringAnalyse's pbInClass (GetCharacterPlacement's classes).
//! Paired brackets take the direction of the text they enclose (rule N0,
//! with BD14-BD16's pairing, #806) unless SCRIPT_CONTROL's
//! fUseStandardBidi skips that "matching pair algorithm"; SCRIPT_STATE's
//! fArabicNumContext puts Arabic before the paragraph for rule W2
//! (European digits before any strong letter are Arabic numbers, #807).
//!
//! Within a sequence the weak, neutral and implicit rules are the ones
//! the analyzer applied to a whole paragraph before (its W1, W4 and
//! neutral quirks included), so text without explicit formatting or
//! brackets gets the very levels it did.
//!
//! DirectWrite's AnalyzeBidi (`Options::direct_write`) differs where
//! Windows does, as Wine's dwrite tests (dlls/dwrite/tests/analyzer.c,
//! test_AnalyzeBidi, which pass on Windows) show: the isolates are
//! neutrals there ("RLI a b PDI" all at level 0, explicit levels too),
//! and an embedding code at the end keeps the level before it ("LRE a b
//! PDF": 0 2 2 2). Measured on Windows itself (#818,
//! scripts/windows-oracle/textanalyzer.cpp, run 50305170450; the lines
//! are in the analyzer's tests): the same, and that DirectWrite pairs
//! brackets (N0) although it has no isolates, that LRO and RLO report
//! the level they start as LRE and RLE do, and that LRM, RLM and ALM
//! are strong.
//!
//! And what #834 measured (run 50469593390, 716 texts in both paragraph
//! directions, kept as `testdata/analyzebidi-windows.txt` and replayed
//! by the analyzer's tests): DirectWrite's bidi is Unicode's of before
//! the isolates and the paired brackets, with a bracket rule of its own.
//!
//! - LRI, RLI, FSI and PDI are left out as the embedding codes are (rule
//!   X9): they take the level of the character before them, at the
//!   paragraph's end too, and the neutrals on either side meet across
//!   them.
//! - The deepest embedding is 61, the limit Unicode had before 6.3 (the
//!   codes past it start nothing and report the level they are in).
//! - Brackets pair across the embeddings between them: a pair's two
//!   brackets are at one level, with only deeper text between them, and
//!   that deeper text counts as a strong character of its embedding's
//!   direction, inside the pair and beside it. However deeply they nest
//!   (600 were tried); U+2329 and U+232A do not pair with U+3008 and
//!   U+3009.
//! - A pair takes the embedding's direction when strong text of it is
//!   inside. Else, with strong text of the other direction inside, it
//!   takes that other direction when the strong text before the pair or
//!   after it has it too (Unicode's N0 looks before only), and with no
//!   strong text inside only when both have. Arabic digits are strong
//!   right-to-left text in this; European digits are nothing.
//! - A part of a text (AnalyzeBidi with a position) is resolved alone:
//!   the source is never asked for the text before it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::analyzer::{self, Bidi};
use super::brackets::BRACKETS;

/// A character's bidi class, the explicit formatting ones included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    L,
    R,
    AL,
    EN,
    ES,
    ET,
    AN,
    CS,
    NSM,
    BN,
    B,
    S,
    WS,
    ON,
    LRE,
    LRO,
    RLE,
    RLO,
    PDF,
    LRI,
    RLI,
    FSI,
    PDI,
}

use Class::*;

/// The class of a character (`legacy`: SCRIPT_CONTROL's
/// fLegacyBidiClass): the explicit formatting characters and the marks
/// LRM, RLM and ALM by name, the rest as the analyzer classes them.
pub fn class(code: u32, legacy: bool) -> Class {
    match code {
        0x202A => LRE,
        0x202B => RLE,
        0x202C => PDF,
        0x202D => LRO,
        0x202E => RLO,
        0x2066 => LRI,
        0x2067 => RLI,
        0x2068 => FSI,
        0x2069 => PDI,
        0x200E => L,
        0x200F => R,
        0x061C => AL,
        _ => match analyzer::bidi_class_as(code, legacy) {
            Bidi::L => L,
            Bidi::R => R,
            Bidi::AL => AL,
            Bidi::EN => EN,
            Bidi::ES => ES,
            Bidi::ET => ET,
            Bidi::AN => AN,
            Bidi::CS => CS,
            Bidi::NSM => NSM,
            Bidi::BN => BN,
            Bidi::B => B,
            Bidi::S => S,
            Bidi::WS => WS,
            Bidi::ON => ON,
        },
    }
}

/// A paired bracket's pair and whether it opens (Bidi_Paired_Bracket and
/// Bidi_Paired_Bracket_Type, UAX #9 BD14, BD15); None: no bracket.
pub fn bracket(code: u32) -> Option<(u32, bool)> {
    let code = u16::try_from(code).ok()?;
    let at = BRACKETS.binary_search_by_key(&code, |&(c, _, _)| c).ok()?;
    let (_, pair, opening) = BRACKETS[at];
    Some((u32::from(pair), opening))
}

/// Whether text has an opening paired bracket (one rule N0 could pair).
pub fn has_bracket(text: &[u16]) -> bool {
    text.iter().any(|&u| bracket(u32::from(u)).is_some_and(|(_, opening)| opening))
}

/// A bracket as BD16 compares it: U+2329 and U+232A as their canonical
/// equivalents U+3008 and U+3009.
fn canonical(code: u32) -> u32 {
    match code {
        0x2329 => 0x3008,
        0x232A => 0x3009,
        _ => code,
    }
}

/// GetCharacterPlacement's class of a character (GCPCLASS_*, the low
/// bits of a pbInClass byte) as a bidi class; 0 (or another): its own.
pub fn gcp_class(value: u8) -> Option<Class> {
    Some(match value & 0x0F {
        1 => L,
        2 => R,
        3 => ON,
        4 => AN,
        5 => EN,
        6 => ET,
        7 => ES,
        8 => CS,
        _ => return None,
    })
}

const GCPCLASS_PREBOUNDLTR: u8 = 0x80;
const GCPCLASS_PREBOUNDRTL: u8 = 0x40;
const GCPCLASS_POSTBOUNDLTR: u8 = 0x20;
const GCPCLASS_POSTBOUNDRTL: u8 = 0x10;

/// What the levels are resolved with besides the text.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The paragraph's embedding level.
    pub base: u8,
    /// fLegacyBidiClass.
    pub legacy: bool,
    /// SCRIPT_STATE's fOverrideDirection: the paragraph starts with an
    /// override of its own direction (the explicit codes reset it).
    pub override_direction: bool,
    /// fNeutralOverride and fNumericOverride.
    pub neutral_override: bool,
    pub numeric_override: bool,
    /// fInvertPreBoundDir and fInvertPostBoundDir.
    pub invert_pre: bool,
    pub invert_post: bool,
    /// pbInClass: a GCPCLASS byte per code unit.
    pub classes: Option<Vec<u8>>,
    /// Rule N0, the paired brackets (ScriptItemize's "matching pair
    /// algorithm": on unless SCRIPT_CONTROL's fUseStandardBidi).
    pub brackets: bool,
    /// SCRIPT_STATE's fArabicNumContext: the strong text before the
    /// paragraph is Arabic (rule W2).
    pub arabic_context: bool,
    /// DirectWrite's AnalyzeBidi: LRI, RLI, FSI and PDI are left out as
    /// the embedding codes are, the deepest embedding is 61, and the
    /// brackets pair by its own rule (`direct_write_brackets`).
    pub direct_write: bool,
}

/// The resolved paragraph: each code unit's level, its strength as
/// Uniscribe's itemizer reads it (2 strong, 1 weak, 0 neutral), and
/// whether an override (fOverrideDirection, LRO or RLO) holds it; and
/// its explicit level (rules X1-X8: an embedding or override code's the
/// one it starts, PDF's the one it ends), AnalyzeBidi's explicitLevel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub levels: Vec<u8>,
    pub explicit: Vec<u8>,
    pub strengths: Vec<u8>,
    pub overridden: Vec<bool>,
}

/// The deepest embedding level (UAX #9's max_depth).
const MAX_DEPTH: u8 = 125;
/// DirectWrite's: Unicode's before 6.3 (Windows, #834: the 31st of 31
/// nested RLEs in a left-to-right paragraph reports 61 and the 32nd 61
/// again; alternating RLE and LRE stop at 61 too).
const DIRECT_WRITE_MAX_DEPTH: u8 = 61;

fn odd(level: u8) -> bool {
    level & 1 != 0
}

fn dir_of(level: u8) -> Class {
    if odd(level) {
        R
    } else {
        L
    }
}

/// Whether text needs the full algorithm: it has an explicit formatting
/// character or a directional mark.
pub fn has_explicit(text: &[u16]) -> bool {
    text.iter().any(|&u| matches!(u, 0x200E | 0x200F | 0x061C | 0x202A..=0x202E | 0x2066..=0x2069))
}

/// A strength as the itemizer reads it (Wine's `BIDI_GetStrengths`): the
/// embeddings and overrides strong, PDF weak.
fn strength(class: Class) -> u8 {
    match class {
        L | R | AL | LRE | LRO | RLE | RLO => 2,
        EN | ES | ET | AN | CS | BN | PDF => 1,
        _ => 0,
    }
}

#[derive(Clone, Copy)]
struct Entry {
    level: u8,
    /// The override's class (L or R), or None.
    over: Option<Class>,
    isolate: bool,
}

/// The levels of a paragraph.
pub fn resolve(text: &[u16], options: &Options) -> Resolved {
    let points = analyzer::code_points(text);
    let n = points.len();
    let max_depth = if options.direct_write { DIRECT_WRITE_MAX_DEPTH } else { MAX_DEPTH };
    let base = options.base.min(max_depth);
    // The classes: the characters', or the caller's.
    let mut types: Vec<Class> = points.iter().map(|&(_, code, _)| class(code, options.legacy)).collect();
    // Neither DirectWrite nor Uniscribe has isolates: AnalyzeBidi leaves
    // them out as it does the embedding codes (measured, #834: "a LRI
    // HEBREW PDI b" has its PDI at the Hebrew's level 1 and "a RLI" in a
    // right-to-left paragraph its RLI at 2, the level before them); to
    // ScriptItemize they are letters of the left-to-right run (measured,
    // #829: "seen RLI seen" itemizes the RLI at level 0, "alef RLI a PDI
    // bet" in a right-to-left paragraph all three at level 2).
    let isolate_as = if options.direct_write { BN } else { L };
    let mut left_out = vec![false; n];
    for (i, t) in types.iter_mut().enumerate().filter(|(_, t)| matches!(t, LRI | RLI | FSI | PDI)) {
        *t = isolate_as;
        left_out[i] = options.direct_write;
    }
    let mut sos_given = None;
    let mut eos_given = None;
    if let Some(given) = &options.classes {
        for (k, &(at, _, _)) in points.iter().enumerate() {
            if let Some(c) = given.get(at).and_then(|&v| gcp_class(v)) {
                types[k] = c;
            }
        }
        let flags = |at: usize| given.get(at).copied().unwrap_or(0);
        if let Some(&(first, _, _)) = points.first() {
            let f = flags(first);
            sos_given = if f & GCPCLASS_PREBOUNDRTL != 0 { Some(R) } else if f & GCPCLASS_PREBOUNDLTR != 0 { Some(L) } else { None };
        }
        if let Some(&(last, _, _)) = points.last() {
            let f = flags(last);
            eos_given = if f & GCPCLASS_POSTBOUNDRTL != 0 { Some(R) } else if f & GCPCLASS_POSTBOUNDLTR != 0 { Some(L) } else { None };
        }
    }
    let original = types.clone();
    let mut levels = vec![base; n];
    let mut overridden = vec![false; n];

    // BD9: each isolate initiator's matching PDI.
    let mut matching: Vec<Option<usize>> = vec![None; n];
    let mut matched_pdi = vec![false; n];
    {
        let mut open: Vec<usize> = Vec::new();
        for i in 0..n {
            match types[i] {
                LRI | RLI | FSI => open.push(i),
                PDI => {
                    if let Some(start) = open.pop() {
                        matching[start] = Some(i);
                        matched_pdi[i] = true;
                    }
                }
                B => open.clear(),
                _ => {}
            }
        }
    }
    // P2, P3 for FSI: the first strong character up to its matching PDI
    // (isolates inside skipped).
    let first_strong_rtl = |from: usize, to: usize, types: &[Class]| -> bool {
        let mut i = from;
        while i < to {
            match types[i] {
                L => return false,
                R | AL => return true,
                LRI | RLI | FSI => {
                    i = matching[i].unwrap_or(to);
                }
                _ => {}
            }
            i += 1;
        }
        false
    };

    // X1-X8.
    let mut stack: Vec<Entry> = vec![Entry { level: base, over: None, isolate: false }];
    if options.override_direction {
        stack[0].over = Some(dir_of(base));
    }
    let (mut overflow_isolates, mut overflow_embeddings, mut valid_isolates) = (0usize, 0usize, 0usize);
    for i in 0..n {
        let top = *stack.last().unwrap();
        match types[i] {
            RLE | LRE | RLO | LRO => {
                let rtl = matches!(types[i], RLE | RLO);
                let level = if rtl { (top.level + 1) | 1 } else { (top.level + 2) & !1 };
                levels[i] = top.level;
                if level <= max_depth && overflow_isolates == 0 && overflow_embeddings == 0 {
                    // Its explicit level: the one it starts (X9 removes
                    // it; its resolved level is set at the end).
                    levels[i] = level;
                    let over = match types[i] {
                        RLO => Some(R),
                        LRO => Some(L),
                        _ => None,
                    };
                    stack.push(Entry { level, over, isolate: false });
                } else if overflow_isolates == 0 {
                    overflow_embeddings += 1;
                }
            }
            RLI | LRI | FSI => {
                levels[i] = top.level;
                if let Some(o) = top.over {
                    overridden[i] = true;
                    types[i] = o;
                }
                let end = matching[i].unwrap_or(n);
                let rtl = match original[i] {
                    RLI => true,
                    LRI => false,
                    _ => first_strong_rtl(i + 1, end, &original),
                };
                let level = if rtl { (top.level + 1) | 1 } else { (top.level + 2) & !1 };
                if level <= max_depth && overflow_isolates == 0 && overflow_embeddings == 0 {
                    valid_isolates += 1;
                    stack.push(Entry { level, over: None, isolate: true });
                } else {
                    overflow_isolates += 1;
                }
            }
            PDI => {
                if overflow_isolates > 0 {
                    overflow_isolates -= 1;
                } else if valid_isolates > 0 {
                    overflow_embeddings = 0;
                    while stack.last().is_some_and(|e| !e.isolate) {
                        stack.pop();
                    }
                    stack.pop();
                    valid_isolates -= 1;
                }
                let top = *stack.last().unwrap();
                levels[i] = top.level;
                if let Some(o) = top.over {
                    overridden[i] = true;
                    types[i] = o;
                }
            }
            PDF => {
                levels[i] = top.level;
                if overflow_isolates > 0 {
                } else if overflow_embeddings > 0 {
                    overflow_embeddings -= 1;
                } else if !top.isolate && stack.len() >= 2 {
                    stack.pop();
                }
            }
            B => levels[i] = base,
            BN => levels[i] = top.level,
            _ => {
                levels[i] = top.level;
                if let Some(o) = top.over {
                    overridden[i] = true;
                    types[i] = o;
                }
            }
        }
    }

    let explicit = levels.clone();

    // fNeutralOverride, fNumericOverride: strong in their embedding's
    // direction. European digits only: Arabic-Indic ones stay numbers
    // (Windows, #867, run 50334625634: U+0661 U+0662 with
    // fNumericOverride at paragraph level 1 is an item at level 2, as
    // without it).
    for i in 0..n {
        let t = types[i];
        if (options.neutral_override && matches!(t, WS | ON | S)) || (options.numeric_override && t == EN) {
            types[i] = dir_of(levels[i]);
        }
    }

    // X9: the embeddings, overrides and BN are left out.
    let removed = |t: Class| matches!(t, RLE | LRE | RLO | LRO | PDF | BN);
    let live: Vec<usize> = (0..n).filter(|&i| !removed(original[i])).collect();

    // X10: level runs, chained into isolating run sequences.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for &i in &live {
        match runs.last_mut() {
            Some(run) if levels[*run.last().unwrap()] == levels[i] => run.push(i),
            _ => runs.push(vec![i]),
        }
    }
    let mut run_of = vec![usize::MAX; n];
    for (r, run) in runs.iter().enumerate() {
        for &i in run {
            run_of[i] = r;
        }
    }
    let mut sequences: Vec<Vec<usize>> = Vec::new();
    let mut taken = vec![false; runs.len()];
    for r in 0..runs.len() {
        if taken[r] {
            continue;
        }
        // A run starting with a matched PDI continues its initiator's.
        if matched_pdi[runs[r][0]] {
            let initiator = (0..runs[r][0]).rev().find(|&s| matching[s] == Some(runs[r][0]));
            if initiator.is_some_and(|s| !removed(original[s])) {
                continue;
            }
        }
        let mut seq = Vec::new();
        let mut cur = r;
        loop {
            taken[cur] = true;
            seq.extend_from_slice(&runs[cur]);
            let last = *runs[cur].last().unwrap();
            match (matches!(original[last], LRI | RLI | FSI), matching[last]) {
                (true, Some(pdi)) if run_of[pdi] != usize::MAX && !taken[run_of[pdi]] => cur = run_of[pdi],
                _ => break,
            }
        }
        sequences.push(seq);
    }
    // A sequence a PDI starts whose initiator was its own run's end but
    // never reached (cannot happen) is still resolved.
    for (r, run) in runs.iter().enumerate() {
        if !taken[r] {
            sequences.push(run.clone());
        }
    }

    // Each sequence's level and the directions before and after it (by
    // the explicit levels: an earlier sequence's resolved ones are not
    // the embedding's), and rules W1-W7 over it.
    let mut resolved: Vec<Sequence> = Vec::with_capacity(sequences.len());
    for seq in &sequences {
        let first = seq[0];
        let last = *seq.last().unwrap();
        let level = explicit[first];
        let prev_level = live.iter().rev().find(|&&i| i < first).map(|&i| explicit[i]);
        let next_level = if matches!(original[last], LRI | RLI | FSI) { None } else { live.iter().find(|&&i| i > last).map(|&i| explicit[i]) };
        let at_start = prev_level.is_none();
        let at_end = next_level.is_none() && !matches!(original[last], LRI | RLI | FSI);
        let mut sos = dir_of(level.max(prev_level.unwrap_or(base)));
        let mut eos = dir_of(level.max(next_level.unwrap_or(base)));
        if at_start {
            if options.invert_pre {
                sos = if odd(base) { L } else { R };
            }
            if let Some(given) = sos_given {
                sos = given;
            }
        }
        if at_end {
            if options.invert_post {
                eos = if odd(base) { L } else { R };
            }
            if let Some(given) = eos_given {
                eos = given;
            }
        }
        let context = if at_start && options.arabic_context { AL } else { sos };
        let s = Sequence { level, sos, eos, context, original: &original };
        resolve_weak(seq, &mut types, &s);
        resolved.push(s);
    }
    // N0: the paired brackets.
    if options.brackets && options.direct_write {
        direct_write_brackets(&sequences, &resolved, &live, &explicit, &mut types, &points);
    } else if options.brackets {
        for (seq, s) in sequences.iter().zip(&resolved) {
            let pairs = bracket_pairs(seq, &types, &points);
            resolve_brackets(seq, &mut types, s, &pairs);
        }
    }
    // N1, N2, I1, I2.
    for (seq, s) in sequences.iter().zip(&resolved) {
        resolve_neutrals(seq, &mut types, &mut levels, s);
    }

    // The removed characters take the level of the character before them
    // (the paragraph's at the start).
    let mut level = base;
    for i in 0..n {
        if removed(original[i]) {
            levels[i] = level;
        } else {
            level = levels[i];
        }
    }
    // L1: separators, and whitespace, isolates and removed characters
    // before them and at the end, at the paragraph's level.
    let mut trailing = true;
    for i in (0..n).rev() {
        match original[i] {
            B | S => {
                levels[i] = base;
                trailing = true;
            }
            // (DirectWrite's isolates keep the level before them, as
            // the embedding codes do: "a RLI" right to left is 2 2.)
            BN if left_out[i] && trailing => {}
            WS | BN | LRI | RLI | FSI | PDI if trailing => levels[i] = base,
            // (The embedding codes keep the level of the character
            // before them, at the end too: Windows' ScriptItemize gives
            // "RLO abc PDF" its PDF at level 1, as AnalyzeBidi does.)
            LRE | RLE | LRO | RLO | PDF if trailing => {}
            _ => trailing = false,
        }
    }
    let mut out = Resolved::default();
    for (k, &(_, _, units)) in points.iter().enumerate() {
        let s = match options.classes.as_ref().and_then(|c| c.get(points[k].0)).and_then(|&v| gcp_class(v)) {
            Some(c) => strength(c),
            None if left_out[k] => 0,
            None => strength(original[k]),
        };
        for _ in 0..units {
            out.levels.push(levels[k]);
            out.explicit.push(explicit[k]);
            out.strengths.push(s);
            out.overridden.push(overridden[k]);
        }
    }
    out
}

/// The deepest BD16 bracket stack: an opening bracket past it leaves the
/// sequence without pairs.
const MAX_BRACKETS: usize = 63;

/// BD16: the bracket pairs of an isolating run sequence (positions in
/// it, by opening bracket); a bracket is one only while its class is ON
/// (not under an override, nor a class pbInClass gave it).
fn bracket_pairs(seq: &[usize], types: &[Class], points: &[(usize, u32, usize)]) -> Vec<(usize, usize)> {
    let mut stack: Vec<(u32, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (k, &i) in seq.iter().enumerate() {
        if types[i] != ON {
            continue;
        }
        let code = points[i].1;
        match bracket(code) {
            Some((pair, true)) => {
                if stack.len() == MAX_BRACKETS {
                    return Vec::new();
                }
                stack.push((canonical(pair), k));
            }
            Some((_, false)) => {
                let closing = canonical(code);
                if let Some(at) = stack.iter().rposition(|&(want, _)| want == closing) {
                    pairs.push((stack[at].1, k));
                    stack.truncate(at);
                }
            }
            None => {}
        }
    }
    pairs.sort_unstable();
    pairs
}

/// What an isolating run sequence is resolved with besides its
/// characters.
struct Sequence<'a> {
    /// Its embedding level, and the directions before and after it.
    level: u8,
    sos: Class,
    eos: Class,
    /// The strong type rule W2 starts from: sos, or AL with
    /// fArabicNumContext at the paragraph's start.
    context: Class,
    /// The characters' classes before the weak rules (N0's marks).
    original: &'a [Class],
}

/// W1-W7 over an isolating run sequence (indices of characters, in
/// order), as the analyzer resolves a whole paragraph.
fn resolve_weak(seq: &[usize], types: &mut [Class], s: &Sequence) {
    let sos = s.sos;
    // W1: a mark takes the type before it (neutral after a separator or
    // an isolate's start or end).
    let mut previous = sos;
    for &i in seq {
        if types[i] == NSM {
            types[i] = if matches!(previous, B | S | WS | LRI | RLI | FSI | PDI) { ON } else { previous };
        }
        previous = types[i];
    }
    // W2, W3.
    let mut strong = s.context;
    for &i in seq {
        match types[i] {
            L | R | AL => strong = types[i],
            EN if strong == AL => types[i] = AN,
            _ => {}
        }
    }
    for &i in seq {
        if types[i] == AL {
            types[i] = R;
        }
    }
    // W4.
    for k in 1..seq.len().saturating_sub(1) {
        let (a, i, b) = (types[seq[k - 1]], types[seq[k]], types[seq[k + 1]]);
        if a == EN && b == EN && matches!(i, ES | CS) {
            types[seq[k]] = EN;
        } else if a == AN && b == AN && i == CS {
            types[seq[k]] = AN;
        }
    }
    // W5.
    let mut k = 0;
    while k < seq.len() {
        if types[seq[k]] == ET {
            let start = k;
            while k < seq.len() && types[seq[k]] == ET {
                k += 1;
            }
            let touches = (start > 0 && types[seq[start - 1]] == EN) || (k < seq.len() && types[seq[k]] == EN);
            if touches {
                for &i in &seq[start..k] {
                    types[i] = EN;
                }
            }
        } else {
            k += 1;
        }
    }
    // W6, W7.
    for &i in seq {
        if matches!(types[i], ES | ET | CS) {
            types[i] = ON;
        }
    }
    let mut strong = sos;
    for &i in seq {
        match types[i] {
            L | R => strong = types[i],
            EN if strong == L => types[i] = L,
            _ => {}
        }
    }
}

/// A class's direction for the neutral rules: numbers are right to left.
fn direction(t: Class) -> Option<Class> {
    match t {
        L => Some(L),
        R | EN | AN => Some(R),
        _ => None,
    }
}

/// Unicode's N0 over a sequence's bracket pairs (`bracket_pairs`,
/// positions in the sequence): a pair takes the embedding's direction
/// when strong text of it is inside; else, with strong text of the other
/// inside, the direction of the strong text before it (sos at the
/// start); else stays neutral. Marks after a changed bracket follow it.
fn resolve_brackets(seq: &[usize], types: &mut [Class], s: &Sequence, pairs: &[(usize, usize)]) {
    let e = dir_of(s.level);
    for &(open, close) in pairs {
        let mut opposite = false;
        let mut embedding = false;
        for &i in &seq[open + 1..close] {
            match direction(types[i]) {
                Some(d) if d == e => {
                    embedding = true;
                    break;
                }
                Some(_) => opposite = true,
                None => {}
            }
        }
        let resolved = if embedding {
            e
        } else if opposite {
            seq[..open].iter().rev().find_map(|&i| direction(types[i])).unwrap_or(s.sos)
        } else {
            continue;
        };
        for at in [open, close] {
            types[seq[at]] = resolved;
            for &i in seq[at + 1..].iter().take_while(|&&i| s.original[i] == NSM) {
                types[i] = resolved;
            }
        }
    }
}

/// One thing in a chain of level runs (`direct_write_brackets`): a
/// character, or the deeper text between two runs as the directions of
/// its embeddings, in order.
enum Link {
    Character(usize),
    Deeper(Vec<Class>),
}

/// DirectWrite's paired brackets (Windows, #834; the module's notes).
/// The level runs (`sequences`, with what `resolved` says of each) of
/// one level with only deeper text between them make a chain; brackets
/// pair along it (BD16, without the canonical equivalents and with a
/// stack as deep as the text), the deeper text counting as strong text
/// of its embedding's direction. A pair takes the embedding's direction
/// `e` when strong text of it is inside; else the other direction when
/// strong text of it is inside and before or after the pair, or is both
/// before and after a pair with no strong text inside; else `e`. Arabic
/// numbers are strong right-to-left text here and European ones nothing.
/// Marks after a bracket follow it.
fn direct_write_brackets(sequences: &[Vec<usize>], resolved: &[Sequence], live: &[usize], explicit: &[u8], types: &mut [Class], points: &[(usize, u32, usize)]) {
    struct Chain {
        level: u8,
        sos: Class,
        eos: Class,
        links: Vec<Link>,
        last: usize,
        open: bool,
    }
    let mut chains: Vec<Chain> = Vec::new();
    for (seq, s) in sequences.iter().zip(resolved) {
        // A run ends the chains of deeper levels.
        for chain in chains.iter_mut().filter(|c| c.level > s.level) {
            chain.open = false;
        }
        match chains.iter_mut().find(|c| c.open && c.level == s.level) {
            Some(chain) => {
                let (from, to) = (chain.last, seq[0]);
                chain.links.push(Link::Deeper(live.iter().filter(|&&i| from < i && i < to).map(|&i| dir_of(explicit[i])).collect()));
                chain.links.extend(seq.iter().map(|&i| Link::Character(i)));
                chain.eos = s.eos;
                chain.last = *seq.last().unwrap();
            }
            None => chains.push(Chain { level: s.level, sos: s.sos, eos: s.eos, links: seq.iter().map(|&i| Link::Character(i)).collect(), last: *seq.last().unwrap(), open: true }),
        }
    }
    let original = resolved.first().map(|s| s.original).unwrap_or(&[]);
    for chain in &chains {
        // BD16 along the chain.
        let mut stack: Vec<(u32, usize)> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (k, link) in chain.links.iter().enumerate() {
            let &Link::Character(i) = link else { continue };
            if types[i] != ON {
                continue;
            }
            let code = points[i].1;
            match bracket(code) {
                Some((pair, true)) => stack.push((pair, k)),
                Some((_, false)) => {
                    if let Some(at) = stack.iter().rposition(|&(want, _)| want == code) {
                        pairs.push((stack[at].1, k));
                        stack.truncate(at);
                    }
                }
                None => {}
            }
        }
        pairs.sort_unstable();
        let e = dir_of(chain.level);
        let other = if e == L { R } else { L };
        // A link's strong directions: all of them, its last or its first.
        let strong = |types: &[Class], link: &Link, which: u8| -> Vec<Class> {
            match link {
                Link::Deeper(directions) => match which {
                    0 => directions.clone(),
                    1 => directions.last().copied().into_iter().collect(),
                    _ => directions.first().copied().into_iter().collect(),
                },
                &Link::Character(i) => match types[i] {
                    L => vec![L],
                    R | AN => vec![R],
                    _ => Vec::new(),
                },
            }
        };
        for (open, close) in pairs {
            let inside: Vec<Class> = chain.links[open + 1..close].iter().flat_map(|link| strong(types, link, 0)).collect();
            let before = chain.links[..open].iter().rev().find_map(|link| strong(types, link, 1).first().copied()).unwrap_or(chain.sos);
            let after = chain.links[close + 1..].iter().find_map(|link| strong(types, link, 2).first().copied()).unwrap_or(chain.eos);
            let direction = if inside.contains(&e) {
                e
            } else if inside.contains(&other) {
                if before == other || after == other { other } else { e }
            } else if before == other && after == other {
                other
            } else {
                e
            };
            for at in [open, close] {
                let Link::Character(i) = chain.links[at] else { continue };
                types[i] = direction;
                for link in &chain.links[at + 1..] {
                    match link {
                        &Link::Character(mark) if original[mark] == NSM => types[mark] = direction,
                        _ => break,
                    }
                }
            }
        }
    }
}

/// N1-N2 and I1-I2 over an isolating run sequence.
fn resolve_neutrals(seq: &[usize], types: &mut [Class], levels: &mut [u8], s: &Sequence) {
    let (level, sos, eos) = (s.level, s.sos, s.eos);
    let e = dir_of(level);
    let mut k = 0;
    while k < seq.len() {
        if direction(types[seq[k]]).is_none() {
            let start = k;
            while k < seq.len() && direction(types[seq[k]]).is_none() {
                k += 1;
            }
            let before = if start == 0 { sos } else { direction(types[seq[start - 1]]).unwrap_or(e) };
            let after = if k == seq.len() { eos } else { direction(types[seq[k]]).unwrap_or(e) };
            let resolved = if before == after { before } else { e };
            for &i in &seq[start..k] {
                types[i] = resolved;
            }
        } else {
            k += 1;
        }
    }
    // I1, I2.
    for &i in seq {
        levels[i] = match (odd(level), types[i]) {
            (false, R) => level + 1,
            (false, AN | EN) => level + 2,
            (true, L | EN | AN) => level + 1,
            _ => level,
        };
    }
}
