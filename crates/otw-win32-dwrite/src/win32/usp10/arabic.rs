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
        let after = types[k + 1..].iter().find(|&&t| t != Joining::T).or(linked(link_after));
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
