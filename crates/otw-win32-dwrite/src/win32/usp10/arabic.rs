//! Arabic joining (#794): which form each letter takes (isolated,
//! initial, medial, final) from its neighbours' Unicode joining types
//! (the Joining_Type property of Unicode's ArabicShaping.txt), as the
//! OpenType features `isol`, `init`, `medi` and `fina` then draw them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::dwrite::analyzer;

/// Unicode's joining types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joining {
    /// Non-joining.
    U,
    /// Right-joining: joins the letter before it (alef, dal, reh, waw).
    R,
    /// Dual-joining.
    D,
    /// Join-causing (tatweel, ZWJ).
    C,
    /// Transparent (marks): skipped.
    T,
}

/// A character's joining type.
pub fn joining(code: u32) -> Joining {
    use Joining::*;
    match code {
        0x200D | 0x0640 | 0x07FA => C,
        0x200C => U,
        0x0620 | 0x0626 | 0x0628 | 0x062A..=0x062E | 0x0633..=0x063F | 0x0641..=0x0647 | 0x0649 | 0x064A => D,
        0x0622..=0x0625 | 0x0627 | 0x0629 | 0x062F..=0x0632 | 0x0648 => R,
        0x066E | 0x066F | 0x0678..=0x0687 | 0x069A..=0x06BF | 0x06C1 | 0x06C2 | 0x06CC | 0x06CE | 0x06D0 | 0x06D1 | 0x06FA..=0x06FC | 0x06FF => D,
        0x0671..=0x0673 | 0x0675..=0x0677 | 0x0688..=0x0699 | 0x06C0 | 0x06C3..=0x06CB | 0x06CD | 0x06CF | 0x06D2 | 0x06D3 | 0x06D5 | 0x06EE | 0x06EF => R,
        0x0750..=0x0758 | 0x075C..=0x076A | 0x076D..=0x0770 | 0x0772 | 0x0775..=0x0777 | 0x077A..=0x077F => D,
        0x0759..=0x075B | 0x076B | 0x076C | 0x0771 | 0x0773 | 0x0774 | 0x0778 | 0x0779 => R,
        // Arabic Extended-A (#928). Windows' ScriptShape joins a letter
        // after the dual-joining ones and after no other (measured: run
        // 50470916569, `letter6`: the beh after U+08A0 has the final
        // form's class); which of the others join the letter before
        // them is Unicode's (the measured classes do not show it).
        // U+08C9 is not skipped as a mark is (behs around it do not
        // join).
        0x08A0..=0x08A9 | 0x08AF | 0x08B0 | 0x08B3..=0x08B8 | 0x08BA..=0x08C8 => D,
        0x08AA..=0x08AC | 0x08AE | 0x08B1 | 0x08B2 | 0x08B9 => R,
        0x08C9 => U,
        // N'Ko's letters.
        0x07CA..=0x07EA => D,
        // Format characters (the Arabic letter mark, bidi controls) and
        // marks are skipped.
        0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069 => T,
        _ if analyzer::is_mark(code) => T,
        _ => U,
    }
}

/// The form a letter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// None (a non-joining or transparent character).
    None,
    Isol,
    Fina,
    Medi,
    Init,
}

/// Each code unit's form (a surrogate pair's both units alike), from
/// the joining types of the characters around it, marks skipped.
#[cfg(test)]
pub fn forms(text: &[u16]) -> Vec<Form> {
    forms_linked(text, false, false)
}

/// `forms`, the text joined to a letter before it (SCRIPT_ANALYSIS'
/// fLinkBefore) or after it (fLinkAfter), as a join-causing character
/// there would join it.
pub fn forms_linked(text: &[u16], link_before: bool, link_after: bool) -> Vec<Form> {
    let points = analyzer::code_points(text);
    let types: Vec<Joining> = points.iter().map(|&(_, code, _)| joining(code)).collect();
    let mut out = vec![Form::None; text.len()];
    for (k, &(at, _, units)) in points.iter().enumerate() {
        let t = types[k];
        if !matches!(t, Joining::R | Joining::D) {
            continue;
        }
        let linked = |on: bool| if on { Some(&Joining::C) } else { None };
        let before = types[..k].iter().rev().find(|&&t| t != Joining::T).or(linked(link_before));
        // (The grapheme joiner, a mark the letter after it reads
        // through, ends what the letter before it reads: beh, U+034F,
        // beh on Windows is an isolated beh and a final one, #979, run
        // 50481723269, `zero60` lines.)
        let after = points[k + 1..].iter().zip(&types[k + 1..]).find(|&(p, &t)| t != Joining::T || p.1 == 0x034F).and_then(|(p, t)| (p.1 != 0x034F).then_some(t)).or(linked(link_after));
        // The letter before joins forward; the one after joins back.
        let joins_before = matches!(before, Some(Joining::D | Joining::C));
        let joins_after = t == Joining::D && matches!(after, Some(Joining::D | Joining::R | Joining::C));
        let form = match (joins_before, joins_after) {
            (true, true) => Form::Medi,
            (true, false) => Form::Fina,
            (false, true) => Form::Init,
            (false, false) => Form::Isol,
        };
        out[at..at + units].fill(form);
    }
    out
}

/// SCRIPT_VISATTR::uJustification of a character of an Arabic item in
/// the form it takes: the class ScriptJustify finds its kashida points
/// by (SCRIPT_JUSTIFY_ARABIC_NORMAL 7, _KASHIDA 8, _ALEF 9, _HA 10,
/// _RA 11, _BA 12, _BARA 13, _SEEN 14, _SEEN_M 15; 0 for none, 1 for a
/// blank).
///
/// As Windows' ScriptShape gives them (measured, #849: runs 50334625634
/// and 50470916569, uspprobe's `letter`, `letter6` and `classes6`
/// lines: every letter of U+0600 to U+06FF, U+0750 to U+077F and
/// U+08A0 to U+08FF alone, first, in the middle and last beside behs,
/// the same in DejaVu Sans and Tahoma, so by the letter and its form
/// and not by the font):
/// - a space inside the item is 1 and a tatweel 8 wherever it stands;
/// - an isolated letter is 0, and so is an initial one but a seen (14):
///   the first letter of a word takes no kashida itself;
/// - a medial seen is 15, a medial beh, noon or yeh 12, most other
///   medial letters 7;
/// - a final letter by its shape: alef, beh, kaf and lam 9, dal and heh
///   10, waw, ain and feh 11, reh and yeh 13, the hah, seen, sad, tah,
///   meem and noon 7;
/// - punctuation, a mark, a joiner and any letter not listed 0.
///
/// A ligature has its first letter's class (lam-alef after a letter 7,
/// alone 0; `shaping::rebuild`).
pub fn justification(code: u32, form: Form) -> u8 {
    match (code, form) {
        (0x20, _) => 1,
        (0x0640, _) => 8,
        (0x0633..=0x0636 | 0x069A..=0x069E | 0x06FA..=0x06FB | 0x075C | 0x076D, Form::Init) => 14,
        (_, Form::Medi) => match code {
            0x062C..=0x062E | 0x0637..=0x063A | 0x0641..=0x0645 | 0x0647 | 0x066F | 0x0681..=0x0687 | 0x069F..=0x06AF | 0x06B5..=0x06B8 | 0x06BE..=0x06BF | 0x06C1 | 0x06FC | 0x0757..=0x0758 | 0x075D..=0x076A => 7,
            0x0626 | 0x0628 | 0x062A..=0x062B | 0x0646 | 0x064A | 0x066E | 0x0678..=0x0680 | 0x06B9..=0x06BD | 0x06CC | 0x06CE | 0x06D0..=0x06D1 | 0x0750..=0x0756 => 12,
            0x0633..=0x0636 | 0x069A..=0x069E | 0x06FA..=0x06FB | 0x075C | 0x076D => 15,
            _ => 0,
        },
        (_, Form::Fina) => match code {
            0x062C..=0x062E | 0x0633..=0x0638 | 0x0645..=0x0646 | 0x0681..=0x0687 | 0x0690 | 0x069F | 0x06B9..=0x06BD | 0x06BF | 0x06D2..=0x06D3 | 0x06FA..=0x06FB | 0x0750..=0x0757 | 0x0760..=0x076A | 0x076D => 7,
            0x0622..=0x0623 | 0x0625 | 0x0627..=0x0628 | 0x062A..=0x062B | 0x0643..=0x0644 | 0x066E | 0x0671..=0x0673 | 0x0675 | 0x0678..=0x0680 | 0x06A9..=0x06B8 => 9,
            0x0629 | 0x062F..=0x0630 | 0x0647 | 0x0688..=0x068F | 0x06BE | 0x06C0..=0x06C3 | 0x0759..=0x075A => 10,
            0x0624 | 0x0639..=0x063A | 0x0641..=0x0642 | 0x0648 | 0x066F | 0x0676..=0x0677 | 0x06A0..=0x06A8 | 0x06C4..=0x06CB | 0x06CF | 0x06FC | 0x075B | 0x076B..=0x076C => 11,
            0x0626 | 0x0631..=0x0632 | 0x0649..=0x064A | 0x0691..=0x0699 | 0x06CC..=0x06CE | 0x06D0..=0x06D1 => 13,
            _ => 0,
        },
        _ => 0,
    }
}

/// Whether a character is one whose uJustification an Arabic item gives
/// by `justification`: a space, and the characters of the Arabic blocks
/// (letters, punctuation, marks) and the joiners. Anything else in such
/// an item keeps a character's class.
pub fn classed(code: u32) -> bool {
    matches!(code, 0x20 | 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0x200C | 0x200D)
}
