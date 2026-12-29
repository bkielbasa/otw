//! FoldString's work on the text (#2260), as Windows did it in
//! `kern2260.c` (section `fold`) and `conf2255.c`: digits first, then
//! what the compatibility zone holds, then ligatures, each character by
//! itself, and the canonical composition or decomposition of the whole
//! last. The tables are in [`fold`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fold::{self, Run, Sequence};
use super::multibyte::ERROR_NO_UNICODE_TRANSLATION;

pub const MAP_FOLDCZONE: u32 = 0x10;
pub const MAP_PRECOMPOSED: u32 = 0x20;
pub const MAP_COMPOSITE: u32 = 0x40;
pub const MAP_FOLDDIGITS: u32 = 0x80;
pub const MAP_EXPAND_LIGATURES: u32 = 0x2000;
const ERROR_INVALID_FLAGS: u32 = 1004;

/// `text` as `flags` say, or the error: ERROR_INVALID_FLAGS for none, one
/// there is not, both compositions, or a composition with ligatures;
/// ERROR_NO_UNICODE_TRANSLATION where a composition finds half a
/// surrogate pair, or it or the compatibility zone what Unicode says is
/// no character (the zone's error is the compositions': the probe has
/// only that the call fails).
pub fn fold_string(text: &[u16], flags: u32) -> Result<Vec<u16>, u32> {
    const FORMS: u32 = MAP_PRECOMPOSED | MAP_COMPOSITE;
    let known = MAP_FOLDCZONE | FORMS | MAP_FOLDDIGITS | MAP_EXPAND_LIGATURES;
    if flags == 0 || flags & !known != 0 || flags & FORMS == FORMS || (flags & FORMS != 0 && flags & MAP_EXPAND_LIGATURES != 0) {
        return Err(ERROR_INVALID_FLAGS);
    }
    if flags & MAP_FOLDCZONE != 0 && char::decode_utf16(text.iter().copied()).any(|code| code.is_ok_and(|code| no_character(code.into()))) {
        return Err(ERROR_NO_UNICODE_TRANSLATION);
    }
    let mut text = text.to_vec();
    for (flag, runs, long) in [
        (MAP_FOLDDIGITS, fold::DIGITS, fold::DIGITS_LONG),
        (MAP_FOLDCZONE, fold::ZONE, fold::ZONE_LONG),
        (MAP_EXPAND_LIGATURES, fold::LIGATURES, fold::LIGATURES_LONG),
    ] {
        if flags & flag != 0 {
            text = mapped(&text, runs, long);
        }
    }
    match flags & FORMS {
        0 => Ok(text),
        MAP_COMPOSITE => decomposed(&text).map(|codes| units(&codes)),
        _ => decomposed(&text).map(|codes| units(&composed(&codes))),
    }
}

/// Whether Unicode says `code` is no character, and never will be.
fn no_character(code: u32) -> bool {
    matches!(code, 0xFDD0..=0xFDEF) || code & 0xFFFE == 0xFFFE
}

/// Each character of `text` as the two tables have it (half a surrogate
/// pair as it is).
fn mapped(text: &[u16], runs: &[Run], long: &[Sequence]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    for code in char::decode_utf16(text.iter().copied()) {
        let code = code.map_or_else(|half| u32::from(half.unpaired_surrogate()), u32::from);
        if let Ok(index) = long.binary_search_by_key(&code, |&(of, _)| of) {
            out.extend_from_slice(long[index].1);
            continue;
        }
        let run = runs.partition_point(|&(first, ..)| first <= code).checked_sub(1).map(|index| runs[index]);
        match run {
            Some((first, last, to, step)) if code <= last => out.push(to + (code - first) as u16 * step),
            _ => out.extend(units(&[code])),
        }
    }
    out
}

pub(super) fn units(codes: &[u32]) -> Vec<u16> {
    let mut out = Vec::with_capacity(codes.len());
    for &code in codes {
        match code.checked_sub(0x1_0000) {
            None => out.push(code as u16),
            Some(high) => out.extend([0xD800 + (high >> 10) as u16, 0xDC00 + (high & 0x3FF) as u16]),
        }
    }
    out
}

// Hangul's syllables are arithmetic (The Unicode Standard, 3.12).
const SYLLABLES: u32 = 0xAC00;
const LEADING: u32 = 0x1100;
const VOWEL: u32 = 0x1161;
const TRAILING: u32 = 0x11A7;
const LEADINGS: u32 = 19;
const VOWELS: u32 = 21;
const TRAILINGS: u32 = 28;

fn class(code: u32) -> u8 {
    let index = fold::CLASSES.partition_point(|&(first, ..)| first <= code);
    match index.checked_sub(1).map(|index| fold::CLASSES[index]) {
        Some((_, last, class)) if code <= last => class,
        _ => 0,
    }
}

pub(super) fn take_apart(code: u32, out: &mut Vec<u32>) {
    if let Some(syllable) = code.checked_sub(SYLLABLES).filter(|&s| s < LEADINGS * VOWELS * TRAILINGS) {
        out.extend([LEADING + syllable / (VOWELS * TRAILINGS), VOWEL + syllable % (VOWELS * TRAILINGS) / TRAILINGS]);
        if syllable % TRAILINGS != 0 {
            out.push(TRAILING + syllable % TRAILINGS);
        }
        return;
    }
    match fold::APART.binary_search_by_key(&code, |&(of, ..)| of) {
        Ok(index) => {
            let (_, first, second) = fold::APART[index];
            take_apart(first, out);
            if second != 0 {
                take_apart(second, out);
            }
        }
        Err(_) => out.push(code),
    }
}

/// Normalization form D.
fn decomposed(text: &[u16]) -> Result<Vec<u32>, u32> {
    let mut out = Vec::with_capacity(text.len());
    for code in char::decode_utf16(text.iter().copied()) {
        let code = u32::from(code.map_err(|_| ERROR_NO_UNICODE_TRANSLATION)?);
        if no_character(code) {
            return Err(ERROR_NO_UNICODE_TRANSLATION);
        }
        take_apart(code, &mut out);
    }
    order_marks(&mut out);
    Ok(out)
}

/// The marks after a letter by their class, those of one as they came.
pub(super) fn order_marks(codes: &mut [u32]) {
    let mut start = 0;
    while start < codes.len() {
        let end = codes[start..].iter().position(|&code| class(code) == 0).map_or(codes.len(), |length| start + length);
        codes[start..end].sort_by_key(|&code| class(code));
        start = end + 1;
    }
}

/// Whether what comes before `code` may still change with it there: a mark,
/// which may move before it, or (composing) what joins with a letter.
pub(super) fn follows(code: u32, composing: bool) -> bool {
    class(code) != 0
        || composing
            && code >= 0x300
            && ((VOWEL..VOWEL + VOWELS).contains(&code)
                || (TRAILING + 1..TRAILING + TRAILINGS).contains(&code)
                || fold::TOGETHER.iter().any(|&index| fold::APART[usize::from(index)].2 == code))
}

fn pair(first: u32, second: u32) -> Option<u32> {
    if let (Some(leading), Some(vowel)) = (first.checked_sub(LEADING).filter(|&l| l < LEADINGS), second.checked_sub(VOWEL).filter(|&v| v < VOWELS)) {
        return Some(SYLLABLES + (leading * VOWELS + vowel) * TRAILINGS);
    }
    if let Some(syllable) = first.checked_sub(SYLLABLES).filter(|&s| s < LEADINGS * VOWELS * TRAILINGS && s % TRAILINGS == 0) {
        if let Some(trailing) = second.checked_sub(TRAILING).filter(|t| (1..TRAILINGS).contains(t)) {
            return Some(SYLLABLES + syllable + trailing);
        }
    }
    let entry = |&index: &u16| fold::APART[usize::from(index)];
    let found = fold::TOGETHER.binary_search_by_key(&(first, second), |index| {
        let (_, first, second) = entry(index);
        (first, second)
    });
    found.ok().map(|index| entry(&fold::TOGETHER[index]).0)
}

/// The canonical composition of a decomposed text (form C of form D).
pub(super) fn composed(codes: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(codes.len());
    // The last letter's place in `out`, and the class of what came after.
    let mut letter: Option<usize> = None;
    let mut before = 0;
    for &code in codes {
        let own = class(code);
        if let Some(at) = letter {
            // (Nothing between them, or nothing of the same or a higher class.)
            let next_to = at + 1 == out.len();
            if next_to || (before < own && before != 0) {
                if let Some(both) = pair(out[at], code) {
                    out[at] = both;
                    continue;
                }
            }
        }
        if own == 0 {
            letter = Some(out.len());
        }
        before = own;
        out.push(code);
    }
    out
}

#[cfg(test)]
#[path = "folding_tests.rs"]
mod tests;
