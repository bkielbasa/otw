//! NormalizeString's work on the text (#2572): Unicode's four normalization
//! forms, over FoldString's canonical tables (`folding`) and the
//! compatibility mappings of [`compat`]. The errors, their places and the
//! answers to too little room are Windows', as it gave them to
//! `norm2572.c`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::compat;
use super::folding::{composed, follows, order_marks, take_apart, units};

/// A NORM_FORM: NormalizationC (1), D (2), KC (5) or KD (6).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Form {
    pub compatibility: bool,
    pub composed: bool,
    /// Unassigned code points have no form either.
    pub strict: bool,
}

/// NORM_FORM's bit that refuses unassigned code points, private use among
/// them (`idn2622.c`, #2622).
const STRICT: u32 = 0x100;

impl Form {
    pub fn from_number(form: u32) -> Option<Form> {
        let (compatibility, composed) = match form & !STRICT {
            1 => (false, true),
            2 => (false, false),
            5 => (true, true),
            6 => (true, false),
            _ => return None,
        };
        Some(Form { compatibility, composed, strict: form & STRICT != 0 })
    }

    /// The units a text of `length` units may need, as NormalizeString says
    /// with no buffer: whatever the text is, three times as many (18 times
    /// for KC and KD) up to 64, and an eighth more than the text's own.
    pub fn estimate(self, length: usize) -> u64 {
        let length = length as u64;
        let each = if self.compatibility { 18 } else { 3 };
        (length * each).min(64).max(length + length / 8)
    }
}

/// Why a text was not normalized.
#[derive(PartialEq, Eq, Debug)]
pub enum Failure {
    /// Half a surrogate pair, or what is no character, at this unit: of a
    /// noncharacter pair the low half, of a high half without a low one the
    /// unit after it.
    Bad(usize),
    /// Longer than the room; what NormalizeString's negative answer counts:
    /// the room, and the estimate (an eighth more) for the text from the
    /// character that did not fit.
    Short(u64),
}

/// The first of what has no normalization form: where the character starts,
/// and the place Windows gives for it.
fn bad(text: &[u16], strict: bool) -> Option<(usize, usize)> {
    let mut at = 0;
    for code in char::decode_utf16(text.iter().copied()) {
        match code {
            Ok(code) => {
                let code = u32::from(code);
                let length = if code > 0xFFFF { 2 } else { 1 };
                if matches!(code, 0xFDD0..=0xFDEF) || code & 0xFFFE == 0xFFFE || (strict && super::idna::unassigned(code)) {
                    return Some((at, at + length - 1));
                }
                at += length;
            }
            Err(half) => {
                let high = half.unpaired_surrogate() < 0xDC00;
                return Some((at, if high { (at + 1).min(text.len() - 1) } else { at }));
            }
        }
    }
    None
}

fn apart(form: Form, code: u32, out: &mut Vec<u32>) {
    if form.compatibility {
        if let Some(mapping) = compatibility(code) {
            out.extend(char::decode_utf16(mapping.units()).map(|code| code.map_or(0xFFFD, u32::from)));
            return;
        }
    }
    take_apart(code, out);
}

/// What `code` becomes in form KD where form D does not say so.
enum Mapping {
    One(u16),
    Many(&'static [u16]),
}

impl Mapping {
    fn units(&self) -> impl Iterator<Item = u16> + '_ {
        let (one, many): (Option<u16>, &[u16]) = match *self {
            Mapping::One(unit) => (Some(unit), &[]),
            Mapping::Many(units) => (None, units),
        };
        one.into_iter().chain(many.iter().copied())
    }
}

const CODE: u32 = 0x1F_FFFF;

fn compatibility(code: u32) -> Option<Mapping> {
    if let Ok(index) = compat::LONG.binary_search_by_key(&code, |&key| key & CODE) {
        let at = usize::from(compat::LONG_AT[index]);
        return Some(Mapping::Many(&compat::UNITS[at..at + (compat::LONG[index] >> 21) as usize]));
    }
    let index = compat::RUNS.partition_point(|&key| key & CODE <= code).checked_sub(1)?;
    let key = compat::RUNS[index];
    let along = code - (key & CODE);
    (along < key >> 21 & 0x3FF).then(|| Mapping::One(compat::RUN_TO[index] + (along * (key >> 31)) as u16))
}

/// Decomposed characters in the form's order, composed if it composes.
fn finished(form: Form, codes: &[u32]) -> Vec<u16> {
    let mut codes = codes.to_vec();
    order_marks(&mut codes);
    units(&if form.composed { composed(&codes) } else { codes })
}

/// `text` (which [`bad`] finds nothing in) in `form`, if every start of it
/// fits in `room` units; Windows writes as it goes, so one that does not
/// ends it. The output so far, and where it stopped.
fn run(form: Form, text: &[u16], room: usize) -> (Vec<u16>, Option<usize>) {
    let mut out = Vec::with_capacity(text.len().min(room));
    // The characters since the last one nothing before it can change.
    let mut open: Vec<u32> = Vec::new();
    let mut open_units = 0;
    let mut new = Vec::new();
    let mut end = 0;
    for code in char::decode_utf16(text.iter().copied()) {
        let code = code.map_or(0xFFFD, u32::from);
        end += if code > 0xFFFF { 2 } else { 1 };
        new.clear();
        apart(form, code, &mut new);
        for &code in &new {
            if !follows(code, form.composed) {
                out.extend(finished(form, &open));
                open.clear();
                open_units = 0;
            }
            open.push(code);
            open_units += if code > 0xFFFF { 2 } else { 1 };
            // Composing only shortens: it is done where it may matter.
            if out.len() + open_units > room {
                let now = finished(form, &open);
                if out.len() + now.len() > room {
                    // A mark that moves before others and does not fit is
                    // left out whole, unless the letter composes.
                    let before = finished(form, &open[..open.len() - 1]);
                    out.extend(if form.composed || now.starts_with(&before) { now } else { before });
                    out.truncate(room);
                    return (out, Some(end - 1));
                }
            }
        }
    }
    out.extend(finished(form, &open));
    (out, None)
}

/// `text` in `form` in at most `room` units: what was written, and why it
/// is not all of it.
pub fn normalize_into(form: Form, text: &[u16], room: usize) -> (Vec<u16>, Option<Failure>) {
    let bad = bad(text, form.strict);
    let good = bad.map_or(text, |(start, _)| &text[..start]);
    let (out, short) = run(form, good, room);
    let failure = match short {
        Some(at) => {
            let estimate = form.estimate(text.len() - at);
            Some(Failure::Short(room as u64 + estimate + estimate / 8))
        }
        None => bad.map(|(_, place)| Failure::Bad(place)),
    };
    (out, failure)
}

/// Whether `text` is in `form` already: false at the first that is not, the
/// place of what has no form if that comes first.
pub fn is_normalized(form: Form, text: &[u16]) -> Result<bool, usize> {
    let bad = bad(text, form.strict);
    let good = bad.map_or(text, |(start, _)| &text[..start]);
    if run(form, good, usize::MAX).0 != good {
        return Ok(false);
    }
    bad.map_or(Ok(true), |(_, place)| Err(place))
}

#[cfg(test)]
#[path = "normalize_tests.rs"]
mod tests;
