//! How the shell's searches compare text (#690): the launcher, the Menu
//! button's program search, the folder window's and the desktop's
//! type-ahead, clipboard history, Settings' lists (installed apps, time
//! zones).
//!
//! Two ways, as Windows Search and Raycast match:
//! - [`Fold::Case`]: without case, for all of Unicode, by full case
//!   folding ("żółw" finds "Żółw", "ŁÓDŹ" "Łódź", "strasse" "Straße",
//!   "école" "ÉCOLE"). Rust's own Unicode tables do it: a character's
//!   upper case, then that one's lower case (what CaseFolding.txt's full
//!   folding gives for the letters names use; ẞ and ß become "ss").
//! - [`Fold::Loose`]: also without accents ("zolw" finds "Żółw",
//!   "sao paulo" "São Paulo"): a folded letter loses its marks
//!   (`BASES`, Unicode's canonical decompositions of the Latin, Greek and
//!   Cyrillic letters, taken from the Unicode data), combining marks
//!   are dropped, and the letters with a stroke or other mark that
//!   Unicode does not decompose are mapped by hand (ł l, ø o, đ d, æ ae,
//!   œ oe ...). Callers rank such a match below a [`Fold::Case`] one.
//!
//! A folded text keeps, for each of its characters, the byte offset of
//! the character of the original it came from, so the letters a search
//! matched are marked in the original (a grapheme at a time) even where
//! folding changed the length ("ß" is "ss", "İ" is "i" and a dot).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::glyphs::combining;

/// How two texts are compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fold {
    /// Without case.
    Case,
    /// Without case or accents.
    Loose,
}

/// The lower case letters Unicode decomposes into a letter and marks, and
/// that letter (generated from Python's `unicodedata`: Latin-1, Latin
/// Extended A and B, Greek, Cyrillic, Latin Extended Additional, Greek
/// Extended; sorted, for a binary search).
const BASES: &[(char, char)] = &[
    ('\u{E0}', 'a'), ('\u{E1}', 'a'), ('\u{E2}', 'a'), ('\u{E3}', 'a'), ('\u{E4}', 'a'), ('\u{E5}', 'a'),
    ('\u{E7}', 'c'), ('\u{E8}', 'e'), ('\u{E9}', 'e'), ('\u{EA}', 'e'), ('\u{EB}', 'e'), ('\u{EC}', 'i'),
    ('\u{ED}', 'i'), ('\u{EE}', 'i'), ('\u{EF}', 'i'), ('\u{F1}', 'n'), ('\u{F2}', 'o'), ('\u{F3}', 'o'),
    ('\u{F4}', 'o'), ('\u{F5}', 'o'), ('\u{F6}', 'o'), ('\u{F9}', 'u'), ('\u{FA}', 'u'), ('\u{FB}', 'u'),
    ('\u{FC}', 'u'), ('\u{FD}', 'y'), ('\u{FF}', 'y'), ('\u{101}', 'a'), ('\u{103}', 'a'), ('\u{105}', 'a'),
    ('\u{107}', 'c'), ('\u{109}', 'c'), ('\u{10B}', 'c'), ('\u{10D}', 'c'), ('\u{10F}', 'd'), ('\u{113}', 'e'),
    ('\u{115}', 'e'), ('\u{117}', 'e'), ('\u{119}', 'e'), ('\u{11B}', 'e'), ('\u{11D}', 'g'), ('\u{11F}', 'g'),
    ('\u{121}', 'g'), ('\u{123}', 'g'), ('\u{125}', 'h'), ('\u{129}', 'i'), ('\u{12B}', 'i'), ('\u{12D}', 'i'),
    ('\u{12F}', 'i'), ('\u{135}', 'j'), ('\u{137}', 'k'), ('\u{13A}', 'l'), ('\u{13C}', 'l'), ('\u{13E}', 'l'),
    ('\u{144}', 'n'), ('\u{146}', 'n'), ('\u{148}', 'n'), ('\u{14D}', 'o'), ('\u{14F}', 'o'), ('\u{151}', 'o'),
    ('\u{155}', 'r'), ('\u{157}', 'r'), ('\u{159}', 'r'), ('\u{15B}', 's'), ('\u{15D}', 's'), ('\u{15F}', 's'),
    ('\u{161}', 's'), ('\u{163}', 't'), ('\u{165}', 't'), ('\u{169}', 'u'), ('\u{16B}', 'u'), ('\u{16D}', 'u'),
    ('\u{16F}', 'u'), ('\u{171}', 'u'), ('\u{173}', 'u'), ('\u{175}', 'w'), ('\u{177}', 'y'), ('\u{17A}', 'z'),
    ('\u{17C}', 'z'), ('\u{17E}', 'z'), ('\u{1A1}', 'o'), ('\u{1B0}', 'u'), ('\u{1CE}', 'a'), ('\u{1D0}', 'i'),
    ('\u{1D2}', 'o'), ('\u{1D4}', 'u'), ('\u{1D6}', 'u'), ('\u{1D8}', 'u'), ('\u{1DA}', 'u'), ('\u{1DC}', 'u'),
    ('\u{1DF}', 'a'), ('\u{1E1}', 'a'), ('\u{1E3}', '\u{E6}'), ('\u{1E7}', 'g'), ('\u{1E9}', 'k'), ('\u{1EB}', 'o'),
    ('\u{1ED}', 'o'), ('\u{1EF}', '\u{292}'), ('\u{1F5}', 'g'), ('\u{1F9}', 'n'), ('\u{1FB}', 'a'), ('\u{1FD}', '\u{E6}'),
    ('\u{1FF}', '\u{F8}'), ('\u{201}', 'a'), ('\u{203}', 'a'), ('\u{205}', 'e'), ('\u{207}', 'e'), ('\u{209}', 'i'),
    ('\u{20B}', 'i'), ('\u{20D}', 'o'), ('\u{20F}', 'o'), ('\u{211}', 'r'), ('\u{213}', 'r'), ('\u{215}', 'u'),
    ('\u{217}', 'u'), ('\u{219}', 's'), ('\u{21B}', 't'), ('\u{21F}', 'h'), ('\u{227}', 'a'), ('\u{229}', 'e'),
    ('\u{22B}', 'o'), ('\u{22D}', 'o'), ('\u{22F}', 'o'), ('\u{231}', 'o'), ('\u{233}', 'y'), ('\u{374}', '\u{2B9}'),
    ('\u{3AC}', '\u{3B1}'), ('\u{3AD}', '\u{3B5}'), ('\u{3AE}', '\u{3B7}'), ('\u{3AF}', '\u{3B9}'), ('\u{3CA}', '\u{3B9}'), ('\u{3CB}', '\u{3C5}'),
    ('\u{3CC}', '\u{3BF}'), ('\u{3CD}', '\u{3C5}'), ('\u{3CE}', '\u{3C9}'), ('\u{3D3}', '\u{3D2}'), ('\u{3D4}', '\u{3D2}'), ('\u{439}', '\u{438}'),
    ('\u{450}', '\u{435}'), ('\u{451}', '\u{435}'), ('\u{453}', '\u{433}'), ('\u{457}', '\u{456}'), ('\u{45C}', '\u{43A}'), ('\u{45D}', '\u{438}'),
    ('\u{45E}', '\u{443}'), ('\u{477}', '\u{475}'), ('\u{4C2}', '\u{436}'), ('\u{4D1}', '\u{430}'), ('\u{4D3}', '\u{430}'), ('\u{4D7}', '\u{435}'),
    ('\u{4DB}', '\u{4D9}'), ('\u{4DD}', '\u{436}'), ('\u{4DF}', '\u{437}'), ('\u{4E3}', '\u{438}'), ('\u{4E5}', '\u{438}'), ('\u{4E7}', '\u{43E}'),
    ('\u{4EB}', '\u{4E9}'), ('\u{4ED}', '\u{44D}'), ('\u{4EF}', '\u{443}'), ('\u{4F1}', '\u{443}'), ('\u{4F3}', '\u{443}'), ('\u{4F5}', '\u{447}'),
    ('\u{4F9}', '\u{44B}'), ('\u{1E01}', 'a'), ('\u{1E03}', 'b'), ('\u{1E05}', 'b'), ('\u{1E07}', 'b'), ('\u{1E09}', 'c'),
    ('\u{1E0B}', 'd'), ('\u{1E0D}', 'd'), ('\u{1E0F}', 'd'), ('\u{1E11}', 'd'), ('\u{1E13}', 'd'), ('\u{1E15}', 'e'),
    ('\u{1E17}', 'e'), ('\u{1E19}', 'e'), ('\u{1E1B}', 'e'), ('\u{1E1D}', 'e'), ('\u{1E1F}', 'f'), ('\u{1E21}', 'g'),
    ('\u{1E23}', 'h'), ('\u{1E25}', 'h'), ('\u{1E27}', 'h'), ('\u{1E29}', 'h'), ('\u{1E2B}', 'h'), ('\u{1E2D}', 'i'),
    ('\u{1E2F}', 'i'), ('\u{1E31}', 'k'), ('\u{1E33}', 'k'), ('\u{1E35}', 'k'), ('\u{1E37}', 'l'), ('\u{1E39}', 'l'),
    ('\u{1E3B}', 'l'), ('\u{1E3D}', 'l'), ('\u{1E3F}', 'm'), ('\u{1E41}', 'm'), ('\u{1E43}', 'm'), ('\u{1E45}', 'n'),
    ('\u{1E47}', 'n'), ('\u{1E49}', 'n'), ('\u{1E4B}', 'n'), ('\u{1E4D}', 'o'), ('\u{1E4F}', 'o'), ('\u{1E51}', 'o'),
    ('\u{1E53}', 'o'), ('\u{1E55}', 'p'), ('\u{1E57}', 'p'), ('\u{1E59}', 'r'), ('\u{1E5B}', 'r'), ('\u{1E5D}', 'r'),
    ('\u{1E5F}', 'r'), ('\u{1E61}', 's'), ('\u{1E63}', 's'), ('\u{1E65}', 's'), ('\u{1E67}', 's'), ('\u{1E69}', 's'),
    ('\u{1E6B}', 't'), ('\u{1E6D}', 't'), ('\u{1E6F}', 't'), ('\u{1E71}', 't'), ('\u{1E73}', 'u'), ('\u{1E75}', 'u'),
    ('\u{1E77}', 'u'), ('\u{1E79}', 'u'), ('\u{1E7B}', 'u'), ('\u{1E7D}', 'v'), ('\u{1E7F}', 'v'), ('\u{1E81}', 'w'),
    ('\u{1E83}', 'w'), ('\u{1E85}', 'w'), ('\u{1E87}', 'w'), ('\u{1E89}', 'w'), ('\u{1E8B}', 'x'), ('\u{1E8D}', 'x'),
    ('\u{1E8F}', 'y'), ('\u{1E91}', 'z'), ('\u{1E93}', 'z'), ('\u{1E95}', 'z'), ('\u{1EA1}', 'a'), ('\u{1EA3}', 'a'),
    ('\u{1EA5}', 'a'), ('\u{1EA7}', 'a'), ('\u{1EA9}', 'a'), ('\u{1EAB}', 'a'), ('\u{1EAD}', 'a'), ('\u{1EAF}', 'a'),
    ('\u{1EB1}', 'a'), ('\u{1EB3}', 'a'), ('\u{1EB5}', 'a'), ('\u{1EB7}', 'a'), ('\u{1EB9}', 'e'), ('\u{1EBB}', 'e'),
    ('\u{1EBD}', 'e'), ('\u{1EBF}', 'e'), ('\u{1EC1}', 'e'), ('\u{1EC3}', 'e'), ('\u{1EC5}', 'e'), ('\u{1EC7}', 'e'),
    ('\u{1EC9}', 'i'), ('\u{1ECB}', 'i'), ('\u{1ECD}', 'o'), ('\u{1ECF}', 'o'), ('\u{1ED1}', 'o'), ('\u{1ED3}', 'o'),
    ('\u{1ED5}', 'o'), ('\u{1ED7}', 'o'), ('\u{1ED9}', 'o'), ('\u{1EDB}', 'o'), ('\u{1EDD}', 'o'), ('\u{1EDF}', 'o'),
    ('\u{1EE1}', 'o'), ('\u{1EE3}', 'o'), ('\u{1EE5}', 'u'), ('\u{1EE7}', 'u'), ('\u{1EE9}', 'u'), ('\u{1EEB}', 'u'),
    ('\u{1EED}', 'u'), ('\u{1EEF}', 'u'), ('\u{1EF1}', 'u'), ('\u{1EF3}', 'y'), ('\u{1EF5}', 'y'), ('\u{1EF7}', 'y'),
    ('\u{1EF9}', 'y'), ('\u{1F00}', '\u{3B1}'), ('\u{1F01}', '\u{3B1}'), ('\u{1F02}', '\u{3B1}'), ('\u{1F03}', '\u{3B1}'), ('\u{1F04}', '\u{3B1}'),
    ('\u{1F05}', '\u{3B1}'), ('\u{1F06}', '\u{3B1}'), ('\u{1F07}', '\u{3B1}'), ('\u{1F10}', '\u{3B5}'), ('\u{1F11}', '\u{3B5}'), ('\u{1F12}', '\u{3B5}'),
    ('\u{1F13}', '\u{3B5}'), ('\u{1F14}', '\u{3B5}'), ('\u{1F15}', '\u{3B5}'), ('\u{1F20}', '\u{3B7}'), ('\u{1F21}', '\u{3B7}'), ('\u{1F22}', '\u{3B7}'),
    ('\u{1F23}', '\u{3B7}'), ('\u{1F24}', '\u{3B7}'), ('\u{1F25}', '\u{3B7}'), ('\u{1F26}', '\u{3B7}'), ('\u{1F27}', '\u{3B7}'), ('\u{1F30}', '\u{3B9}'),
    ('\u{1F31}', '\u{3B9}'), ('\u{1F32}', '\u{3B9}'), ('\u{1F33}', '\u{3B9}'), ('\u{1F34}', '\u{3B9}'), ('\u{1F35}', '\u{3B9}'), ('\u{1F36}', '\u{3B9}'),
    ('\u{1F37}', '\u{3B9}'), ('\u{1F40}', '\u{3BF}'), ('\u{1F41}', '\u{3BF}'), ('\u{1F42}', '\u{3BF}'), ('\u{1F43}', '\u{3BF}'), ('\u{1F44}', '\u{3BF}'),
    ('\u{1F45}', '\u{3BF}'), ('\u{1F51}', '\u{3C5}'), ('\u{1F53}', '\u{3C5}'), ('\u{1F55}', '\u{3C5}'), ('\u{1F57}', '\u{3C5}'), ('\u{1F60}', '\u{3C9}'),
    ('\u{1F61}', '\u{3C9}'), ('\u{1F62}', '\u{3C9}'), ('\u{1F63}', '\u{3C9}'), ('\u{1F64}', '\u{3C9}'), ('\u{1F65}', '\u{3C9}'), ('\u{1F66}', '\u{3C9}'),
    ('\u{1F67}', '\u{3C9}'), ('\u{1F70}', '\u{3B1}'), ('\u{1F71}', '\u{3B1}'), ('\u{1F72}', '\u{3B5}'), ('\u{1F73}', '\u{3B5}'), ('\u{1F74}', '\u{3B7}'),
    ('\u{1F75}', '\u{3B7}'), ('\u{1F76}', '\u{3B9}'), ('\u{1F77}', '\u{3B9}'), ('\u{1F78}', '\u{3BF}'), ('\u{1F79}', '\u{3BF}'), ('\u{1F7A}', '\u{3C5}'),
    ('\u{1F7B}', '\u{3C5}'), ('\u{1F7C}', '\u{3C9}'), ('\u{1F7D}', '\u{3C9}'), ('\u{1FB0}', '\u{3B1}'), ('\u{1FB1}', '\u{3B1}'), ('\u{1FD0}', '\u{3B9}'),
    ('\u{1FD1}', '\u{3B9}'), ('\u{1FE0}', '\u{3C5}'), ('\u{1FE1}', '\u{3C5}'), ('\u{1FE5}', '\u{3C1}'),
];

/// What `c` (already case folded) is without its accents, when that is
/// more than dropping marks: the letters Unicode leaves whole.
fn stroke(c: char) -> Option<&'static str> {
    Some(match c {
        'ł' | 'ŀ' | 'ƚ' => "l",
        'ø' => "o",
        'đ' | 'ð' => "d",
        'ħ' => "h",
        'ŧ' => "t",
        'ı' | 'ɨ' => "i",
        'ƀ' => "b",
        'ƶ' => "z",
        'æ' => "ae",
        'œ' => "oe",
        'ĳ' => "ij",
        'þ' => "th",
        _ => return None,
    })
}

/// The base letter of a case folded `c` (itself when it has no accent).
fn base(c: char) -> char {
    match BASES.binary_search_by(|(k, _)| k.cmp(&c)) {
        Ok(i) => BASES[i].1,
        Err(_) => c,
    }
}

/// `c` folded, each character given to `out`.
pub fn fold_char(c: char, fold: Fold, out: &mut impl FnMut(char)) {
    if c.is_ascii() {
        return out(c.to_ascii_lowercase());
    }
    if combining(c as u32) {
        if fold == Fold::Case {
            out(c);
        }
        return;
    }
    for upper in c.to_uppercase() {
        for lower in upper.to_lowercase() {
            // Capital sharp s folds to ß, which folds on to "ss".
            if lower == 'ß' {
                out('s');
                out('s');
                continue;
            }
            match fold {
                Fold::Case => out(lower),
                Fold::Loose if combining(lower as u32) => {}
                Fold::Loose => {
                    // "ǿ" is "ø" and an acute, and "ø" is "o".
                    let plain = base(lower);
                    match stroke(plain) {
                        Some(letters) => letters.chars().for_each(&mut *out),
                        None => out(plain),
                    }
                }
            }
        }
    }
}

/// `text` folded, as a string (to compare or sort by).
pub fn key(text: &str, fold: Fold) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        fold_char(c, fold, &mut |f| out.push(f));
    }
    out
}

/// A folded text: its characters, where each came from in the original
/// (a byte offset) and whether it starts a word there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folded {
    pub chars: Vec<char>,
    pub at: Vec<usize>,
    pub starts: Vec<bool>,
}

impl Folded {
    pub fn new(text: &str, fold: Fold) -> Self {
        let mut out = Self { chars: Vec::with_capacity(text.len()), at: Vec::with_capacity(text.len()), starts: Vec::with_capacity(text.len()) };
        // The character before, marks skipped ("e\u{301}cole": c is not a
        // word start).
        let mut prev: Option<char> = None;
        for (at, c) in text.char_indices() {
            let mark = combining(c as u32);
            let start = !mark && word_start(prev, c);
            let mut first = true;
            fold_char(c, fold, &mut |f| {
                out.chars.push(f);
                out.at.push(at);
                out.starts.push(start && first);
                first = false;
            });
            if !mark {
                prev = Some(c);
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The original's byte offsets of folded characters `positions`
    /// (in order; a character that folded to several, once).
    pub fn offsets(&self, positions: impl IntoIterator<Item = usize>) -> Vec<usize> {
        let mut out: Vec<usize> = positions.into_iter().filter_map(|k| self.at.get(k).copied()).collect();
        out.dedup();
        out
    }
}

/// Whether `here` starts a word after `prev`: the first, one after a
/// space or punctuation, a capital after a small letter ("NotePad"), a
/// digit after a letter.
pub fn word_start(prev: Option<char>, here: char) -> bool {
    let Some(prev) = prev else { return true };
    !prev.is_alphanumeric() && here.is_alphanumeric() || prev.is_lowercase() && here.is_uppercase() || prev.is_alphabetic() && here.is_numeric()
}

/// Where `needle` is in `hay` at or after `from`.
pub fn find(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return (from <= hay.len()).then_some(from);
    }
    if needle.len() > hay.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// Every place `needle` is in `hay`.
pub fn find_all<'a>(hay: &'a [char], needle: &'a [char]) -> impl Iterator<Item = usize> + 'a {
    let mut from = 0;
    core::iter::from_fn(move || {
        let at = find(hay, needle, from)?;
        from = at + 1;
        Some(at)
    })
}

/// How `text` has `part` in it: without case, or only without accents
/// too; None when not at all.
pub fn contains(text: &str, part: &str) -> Option<Fold> {
    [Fold::Case, Fold::Loose].into_iter().find(|&fold| key(text, fold).contains(&key(part, fold)))
}

/// How `text` starts with `part`, as [`contains`].
pub fn starts_with(text: &str, part: &str) -> Option<Fold> {
    [Fold::Case, Fold::Loose].into_iter().find(|&fold| key(text, fold).starts_with(&key(part, fold)))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn case_folds_for_all_of_unicode() {
        assert_eq!(key("Żółw ĄĘ.txt", Fold::Case), "żółw ąę.txt");
        assert_eq!(key("ŁÓDŹ", Fold::Case), "łódź");
        assert_eq!(key("Straße", Fold::Case), "strasse");
        assert_eq!(key("STRASSE", Fold::Case), "strasse");
        assert_eq!(key("ẞ", Fold::Case), "ss");
        assert_eq!(key("ÉCOLE.doc", Fold::Case), "école.doc");
        assert_eq!(key("ΟΔΥΣΣΕΥΣ", Fold::Case), key("οδυσσευς", Fold::Case), "final sigma");
        assert_eq!(key("МОСКВА", Fold::Case), "москва");
        assert_eq!(key("ﬁle", Fold::Case), "file", "ligature");
    }

    #[test]
    fn loose_drops_accents_and_maps_the_letters_unicode_leaves_whole() {
        assert_eq!(key("Żółw ąę", Fold::Loose), "zolw ae");
        assert_eq!(key("Łódź", Fold::Loose), "lodz");
        assert_eq!(key("São Paulo", Fold::Loose), "sao paulo");
        assert_eq!(key("Øresund Ærø Œuvre Ǿ", Fold::Loose), "oresund aero oeuvre o");
        assert_eq!(key("Tiếng Việt", Fold::Loose), "tieng viet", "two marks on a letter");
        // A name written decomposed (as macOS writes them).
        assert_eq!(key("e\u{301}cole", Fold::Loose), "ecole");
        assert_eq!(key("e\u{301}cole", Fold::Case), "e\u{301}cole");
        assert_eq!(key("Ἀθῆναι", Fold::Loose), "αθηναι");
        // Letters without accents stay as they are.
        assert_eq!(key("東京 😀", Fold::Loose), "東京 😀");
    }

    #[test]
    fn the_table_is_sorted_and_maps_lower_case_letters() {
        assert!(BASES.windows(2).all(|w| w[0].0 < w[1].0));
        for &(c, b) in BASES {
            assert_eq!(key(&c.to_string(), Fold::Case), c.to_string(), "{c} is folded already");
            assert!(!combining(b as u32));
        }
    }

    #[test]
    fn folded_characters_keep_their_byte_offsets_and_word_starts() {
        let f = Folded::new("Żółw Straße", Fold::Case);
        assert_eq!(f.chars.iter().collect::<String>(), "żółw strasse");
        // Ż ó ł are two bytes each; ß gives two characters at one offset.
        assert_eq!(f.at, vec![0, 2, 4, 6, 7, 8, 9, 10, 11, 12, 12, 14]);
        assert_eq!(f.offsets([9, 10, 11]), vec![12, 14]);
        assert_eq!(f.starts.iter().filter(|&&s| s).count(), 2);
        assert!(f.starts[0] && f.starts[5]);
        let loose = Folded::new("e\u{301}cole", Fold::Loose);
        assert_eq!(loose.chars.iter().collect::<String>(), "ecole");
        assert_eq!(loose.at, vec![0, 3, 4, 5, 6]);
        assert_eq!(loose.starts, vec![true, false, false, false, false], "a mark does not end a word");
    }

    #[test]
    fn contains_and_starts_with_say_how_they_matched() {
        assert_eq!(contains("Żółw ąę.txt", "żółw"), Some(Fold::Case));
        assert_eq!(contains("Żółw ąę.txt", "zolw"), Some(Fold::Loose));
        assert_eq!(contains("Straße 5", "STRASSE"), Some(Fold::Case));
        assert_eq!(contains("ÉCOLE.doc", "école"), Some(Fold::Case));
        assert_eq!(contains("ÉCOLE.doc", "ecole"), Some(Fold::Loose));
        assert_eq!(contains("Notepad", "zz"), None);
        assert_eq!(starts_with("Żółw", "z"), Some(Fold::Loose));
        assert_eq!(starts_with("Żółw", "ż"), Some(Fold::Case));
        assert_eq!(starts_with("Żółw", "o"), None);
    }

    #[test]
    fn find_finds_every_place() {
        let hay: Vec<char> = "abcabc".chars().collect();
        let needle: Vec<char> = "bc".chars().collect();
        assert_eq!(find_all(&hay, &needle).collect::<Vec<_>>(), vec![1, 4]);
        assert_eq!(find(&hay, &needle, 5), None);
        assert_eq!(find(&hay, &['x'], 0), None);
    }
}
