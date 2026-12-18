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

/// Folding itself is the Win32 core's, which sorts by it too (#697).
pub use crate::win32::collate::{fold_char, key, Fold};
use crate::win32::collate::combining;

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
