//! Find and Replace in Notepad's text.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// What is looked for, and how.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: Vec<u16>,
    pub match_case: bool,
    /// Past the end, go on from the start (and the other way round).
    pub wrap: bool,
}

/// A unit as it compares when the case does not matter.
fn fold(unit: u16) -> u16 {
    match char::from_u32(u32::from(unit)) {
        Some(c) => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) if (l as u32) < 0x1_0000 => l as u32 as u16,
                _ => unit,
            }
        }
        None => unit,
    }
}

/// `text` folded for the query (as it is when the case matters).
fn folded(text: &[u16], match_case: bool) -> Vec<u16> {
    if match_case {
        text.to_vec()
    } else {
        text.iter().map(|&unit| fold(unit)).collect()
    }
}

/// Whether the needle (already folded) is at `at` in `units`.
fn matches_at(units: &[u16], at: usize, needle: &[u16], match_case: bool) -> bool {
    let Some(window) = units.get(at..at + needle.len()) else { return false };
    if match_case {
        window == needle
    } else {
        window.iter().zip(needle).all(|(&unit, &wanted)| unit == wanted || fold(unit) == wanted)
    }
}

/// The first place the needle is at or after `from` and before `until`.
fn scan_forward(units: &[u16], from: usize, until: usize, needle: &[u16], match_case: bool) -> Option<usize> {
    let last = until.min(units.len()).checked_sub(needle.len())?;
    (from..=last).find(|&at| matches_at(units, at, needle, match_case))
}

/// The last place the needle ends at or before `before`, starting at or
/// after `from`.
fn scan_backward(units: &[u16], from: usize, before: usize, needle: &[u16], match_case: bool) -> Option<usize> {
    let last = before.min(units.len()).checked_sub(needle.len())?;
    (from..=last).rev().find(|&at| matches_at(units, at, needle, match_case))
}

/// The next occurrence of `query` for a selection `(start, end)`: forward,
/// the first one starting at or after the selection's end; backward, the
/// last one ending at or before its start; with `query.wrap`, going on
/// round the text's ends. The range found, or None.
pub fn find(units: &[u16], selection: (usize, usize), query: &Query, backward: bool) -> Option<(usize, usize)> {
    if query.text.is_empty() {
        return None;
    }
    let needle = folded(&query.text, query.match_case);
    let (start, end) = (selection.0.min(selection.1).min(units.len()), selection.0.max(selection.1).min(units.len()));
    let found = if backward {
        scan_backward(units, 0, start, &needle, query.match_case).or_else(|| query.wrap.then(|| scan_backward(units, start, units.len(), &needle, query.match_case)).flatten())
    } else {
        scan_forward(units, end, units.len(), &needle, query.match_case).or_else(|| query.wrap.then(|| scan_forward(units, 0, end, &needle, query.match_case)).flatten())
    };
    found.map(|at| (at, at + needle.len()))
}

/// Whether the selection is an occurrence of `query` (Replace replaces
/// it; else it only finds the next one).
pub fn selected_is_match(units: &[u16], selection: (usize, usize), query: &Query) -> bool {
    let (start, end) = (selection.0.min(selection.1), selection.0.max(selection.1));
    !query.text.is_empty() && end - start == query.text.len() && matches_at(units, start, &folded(&query.text, query.match_case), query.match_case)
}

/// Every occurrence of `query` replaced by `with`, left to right, none
/// overlapping: the new text and how many were replaced.
pub fn replace_all(units: &[u16], query: &Query, with: &[u16]) -> (Vec<u16>, usize) {
    if query.text.is_empty() {
        return (units.to_vec(), 0);
    }
    let needle = folded(&query.text, query.match_case);
    let mut out = Vec::with_capacity(units.len());
    let (mut at, mut count) = (0, 0);
    while at < units.len() {
        if matches_at(units, at, &needle, query.match_case) {
            out.extend_from_slice(with);
            at += needle.len();
            count += 1;
        } else {
            out.push(units[at]);
            at += 1;
        }
    }
    (out, count)
}
