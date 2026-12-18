//! Without case for all of Unicode ("żółw" finds "Żółw ąę.txt",
//! "strasse" "Straße"); and, a little lower ([`LOOSE`] less), without
//! accents too ("zolw" finds "Żółw"): `shell::fold`. The positions are
//! byte offsets of the name as it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::shell::fold::{self, Fold, Folded};

/// A match: its score (higher is better) and the byte offsets in the
/// name of the characters that matched, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

pub const EXACT: i32 = 1000;
pub const PREFIX: i32 = 900;
pub const WORD: i32 = 800;
pub const INITIALS: i32 = 760;
pub const SUBSTRING: i32 = 700;
pub const WORDS: i32 = 620;
/// The best and worst a scattered (subsequence) match scores.
pub const SCATTERED: i32 = 560;
pub const SCATTERED_MIN: i32 = 300;
/// What a match only without accents scores less than one with them
/// ("zolw" for "Żółw" under "żółw" for it, still above the next class's
/// usual scores).
pub const LOOSE: i32 = 30;

/// Up to 64 bits saying which letters and digits a text has, without case
/// or accents: a name can only match a query whose bits it all has (a
/// quick test before the real one, for big lists such as the file index).
/// a-z and 0-9 have a bit each; other letters share the rest.
pub fn letters(text: &str) -> u64 {
    let mut bits = 0u64;
    for c in text.chars() {
        fold::fold_char(c, Fold::Loose, &mut |c| {
            let bit = match c {
                'a'..='z' => c as u32 - 'a' as u32,
                '0'..='9' => 26 + c as u32 - '0' as u32,
                c if c.is_alphanumeric() => 36 + c as u32 % 28,
                _ => return,
            };
            bits |= 1 << bit;
        });
    }
    bits
}

/// How `query` (already trimmed) matches `name`; None when it does not.
pub fn score(query: &str, name: &str) -> Option<Match> {
    let query = query.trim();
    if query.is_empty() || name.is_empty() {
        return None;
    }
    let (q, n) = (Folded::new(query, Fold::Case), Folded::new(name, Fold::Case));
    if let Some(m) = score_folded(&q, &n) {
        return Some(m);
    }
    let (ql, nl) = (Folded::new(query, Fold::Loose), Folded::new(name, Fold::Loose));
    if ql.chars == q.chars && nl.chars == n.chars {
        return None;
    }
    score_folded(&ql, &nl).map(|m| Match { score: m.score - LOOSE, ..m })
}

fn score_folded(query: &Folded, name: &Folded) -> Option<Match> {
    let (q, n) = (&query.chars[..], &name.chars[..]);
    if q.is_empty() || n.is_empty() {
        return None;
    }
    let spaced = q.iter().any(|c| c.is_whitespace());
    // Shorter names fit better: up to 40 points for the length left over.
    let fit = |len: usize| 40 - (len.saturating_sub(q.len()) as i32).min(40);
    let span = |at: usize| name.offsets(at..at + q.len());
    if n == q {
        return Some(Match { score: EXACT, positions: span(0) });
    }
    if n.starts_with(q) {
        return Some(Match { score: PREFIX + fit(n.len()), positions: span(0) });
    }
    // A later word's start ("pad" in "Word Pad"; "explorer" in
    // "Internet-Explorer"; "pad" in "NotePad").
    if let Some(at) = fold::find_all(n, q).find(|&at| at > 0 && name.starts[at]) {
        return Some(Match { score: WORD + fit(n.len()), positions: span(at) });
    }
    if !spaced && q.len() >= 2 {
        if let Some(positions) = initials(q, name) {
            return Some(Match { score: INITIALS + fit(n.len()), positions: name.offsets(positions) });
        }
    }
    if let Some(at) = fold::find(n, q, 0) {
        return Some(Match { score: SUBSTRING + fit(n.len()), positions: span(at) });
    }
    // Several typed words, each somewhere ("paint brush" in "Brush Paint").
    let words: Vec<&[char]> = q.split(|c| c.is_whitespace()).filter(|w| !w.is_empty()).collect();
    if words.len() > 1 {
        let mut positions = Vec::new();
        for word in &words {
            let at = fold::find(n, word, 0)?;
            positions.extend(at..at + word.len());
        }
        positions.sort_unstable();
        positions.dedup();
        return Some(Match { score: WORDS + fit(n.len()), positions: name.offsets(positions) });
    }
    // The letters in order, scattered. One letter alone does not count.
    if q.len() < 2 || spaced {
        return None;
    }
    scattered(q, name).map(|(points, positions)| Match { score: points, positions: name.offsets(positions) })
}

/// The typed letters as the initials of the name's words, in order
/// ("vsc": Visual Studio Code; "np" NotePad).
fn initials(q: &[char], name: &Folded) -> Option<Vec<usize>> {
    let starts: Vec<usize> = (0..name.len()).filter(|&i| name.starts[i] && name.chars[i].is_alphanumeric()).collect();
    if starts.len() < q.len() {
        return None;
    }
    let mut positions = Vec::new();
    let mut from = 0;
    for &c in q {
        let found = starts[from..].iter().position(|&i| name.chars[i] == c)?;
        positions.push(starts[from + found]);
        from += found + 1;
    }
    // Every letter on a word start, and the first on the first word.
    (positions[0] == starts[0]).then_some(positions)
}

/// The typed letters in order anywhere: the best placing found greedily
/// from each place the first letter could go, scored by word starts,
/// runs of letters and gaps.
fn scattered(q: &[char], name: &Folded) -> Option<(i32, Vec<usize>)> {
    let lower = &name.chars[..];
    let mut best: Option<(i32, Vec<usize>)> = None;
    for first in (0..lower.len()).filter(|&i| lower[i] == q[0]) {
        let mut positions = vec![first];
        let mut at = first + 1;
        let mut ok = true;
        for &c in &q[1..] {
            // Prefer the next word start with this letter; else the next
            // letter.
            let next = (at..lower.len()).find(|&i| lower[i] == c);
            let Some(next) = next else {
                ok = false;
                break;
            };
            let start = (next..lower.len()).find(|&i| lower[i] == c && name.starts[i]);
            let pick = match start {
                // A word start not far past the plain next letter.
                Some(s) if s > next && positions.last() != Some(&(next - 1)) && s - next <= 8 => s,
                _ => next,
            };
            positions.push(pick);
            at = pick + 1;
        }
        if !ok {
            break;
        }
        let mut points = SCATTERED - 120;
        for (k, &p) in positions.iter().enumerate() {
            if name.starts[p] {
                points += 18;
            }
            if k > 0 {
                let gap = p - positions[k - 1] - 1;
                if gap == 0 {
                    points += 12;
                } else {
                    points -= (gap as i32 * 3).min(30);
                }
            }
        }
        if first == 0 {
            points += 25;
        } else {
            points -= (first as i32 * 2).min(30);
        }
        points -= ((lower.len() as i32) - (q.len() as i32)).clamp(0, 40);
        let points = points.clamp(SCATTERED_MIN, SCATTERED);
        if best.as_ref().map_or(true, |(b, _)| points > *b) {
            best = Some((points, positions));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn class(query: &str, name: &str) -> Option<i32> {
        score(query, name).map(|m| m.score)
    }

    #[test]
    fn the_classes_rank_whole_then_start_then_word_then_initials_then_anywhere_then_scattered() {
        assert_eq!(class("notepad", "Notepad"), Some(EXACT));
        assert!(class("note", "Notepad").unwrap() >= PREFIX);
        let word = class("pad", "Word Pad").unwrap();
        assert!((WORD..PREFIX).contains(&word), "{word}");
        let initials = class("vsc", "Visual Studio Code").unwrap();
        assert!((INITIALS..WORD).contains(&initials), "{initials}");
        let anywhere = class("tepa", "Notepad").unwrap();
        assert!((SUBSTRING..INITIALS).contains(&anywhere), "{anywhere}");
        let words = class("paint brush", "Brush Paint").unwrap();
        assert!((WORDS..SUBSTRING).contains(&words), "{words}");
        let scattered = class("ffx", "Firefox").unwrap();
        assert!((SCATTERED_MIN..=SCATTERED).contains(&scattered), "{scattered}");
        assert_eq!(class("zz", "Firefox"), None);
        assert_eq!(class("x", "Paint"), None, "one letter never matches scattered");
        assert_eq!(class("  ", "Paint"), None);
    }

    #[test]
    fn the_issues_examples_match() {
        // "ffx" finds Firefox, "np" Notepad++, "bt" Bluetooth.
        assert!(score("ffx", "Firefox").is_some());
        assert!(score("np", "Notepad++").is_some());
        assert!(score("bt", "Bluetooth").is_some());
        assert!(score("bt", "Bluetooth & devices").is_some());
        // Camel case counts as words: "np" is NotePad's initials.
        assert!(class("np", "NotePad").unwrap() >= INITIALS);
    }

    #[test]
    fn positions_are_the_letters_that_matched() {
        assert_eq!(score("fire", "Firefox").unwrap().positions, vec![0, 1, 2, 3]);
        assert_eq!(score("pad", "Word Pad").unwrap().positions, vec![5, 6, 7]);
        assert_eq!(score("vsc", "Visual Studio Code").unwrap().positions, vec![0, 7, 14]);
        // Scattered letters prefer word starts: the F of "Fox".
        assert_eq!(score("ff", "Fire Fox").unwrap().positions, vec![0, 5]);
        assert_eq!(score("ffx", "Firefox").unwrap().positions, vec![0, 4, 6]);
    }

    #[test]
    fn closer_fits_and_runs_score_more() {
        // A shorter name with the same start fits better.
        assert!(class("fire", "Firefox").unwrap() > class("fire", "Firefox Developer Edition").unwrap());
        // Letters on word starts beat letters in the middle of words.
        assert!(class("ws", "Windows Settings").unwrap() > class("ws", "Owls").unwrap_or(0));
        // Scattered matches near the start beat ones far in.
        assert!(class("fx", "Firefox").unwrap() > class("fx", "Unfixable Effects").unwrap_or(0));
    }

    #[test]
    fn the_letter_bits_filter_names_quickly() {
        let q = letters("ffx");
        assert_eq!(letters("Firefox") & q, q);
        assert_ne!(letters("Notepad") & q, q);
        assert_eq!(letters("A-1 b"), (1 << 0) | (1 << 1) | (1 << 27));
    }

    #[test]
    fn case_is_ignored_for_all_of_unicode_with_byte_positions() {
        // The issue's examples: Ż is highlighted (bytes 0..2 of the name).
        let m = score("żółw", "Żółw ąę.txt").unwrap();
        assert!(m.score >= PREFIX, "{m:?}");
        assert_eq!(m.positions, vec![0, 2, 4, 6]);
        assert_eq!(class("ŁÓDŹ", "Łódź"), Some(EXACT));
        assert_eq!(class("école", "ÉCOLE.doc").map(|s| s >= PREFIX), Some(true));
        // ß is "ss": both s mark the one ß.
        let m = score("strasse", "Straße.txt").unwrap();
        assert!(m.score >= PREFIX);
        assert_eq!(m.positions, vec![0, 1, 2, 3, 4, 6]);
        assert_eq!(&"Straße.txt"[4..6], "ß");
        // A name whose lower case is longer than it (İ is i and a dot)
        // and an accented query against it: no slicing inside a letter.
        assert!(score("i\u{307}stanbul", "İSTANBUL").is_some());
        assert!(score("é", "İİİ").is_none());
        for name in ["İ", "ẞ", "ﬁ", "e\u{301}", "😀ł"] {
            for query in ["ś", "ss", "fi", "é", "l", "ł😀"] {
                if let Some(m) = score(query, name) {
                    assert!(m.positions.iter().all(|&p| name.is_char_boundary(p)), "{query} {name} {m:?}");
                }
            }
        }
    }

    #[test]
    fn accents_ignored_match_a_little_lower() {
        let loose = class("zolw", "Żółw ąę.txt").unwrap();
        let strict = class("żółw", "Żółw ąę.txt").unwrap();
        assert_eq!(loose, strict - LOOSE);
        assert_eq!(score("zolw", "Żółw ąę.txt").unwrap().positions, vec![0, 2, 4, 6], "Ż ó ł w marked");
        assert_eq!(class("lodz", "Łódź"), Some(EXACT - LOOSE));
        assert_eq!(class("ecole", "ÉCOLE.doc"), Some(class("école", "ÉCOLE.doc").unwrap() - LOOSE));
        // Same class without accents still beats the next class with them.
        assert!(class("zolw", "Żółw").unwrap() > class("zolw", "zolwik.txt").unwrap());
        // A name written decomposed: its é is one letter, marked whole.
        let m = score("ecole", "E\u{301}cole").unwrap();
        assert_eq!(m.positions, vec![0, 3, 4, 5, 6]);
        // Accents in the query match only names that have them, or
        // without accents, lower.
        assert_eq!(class("żółw", "Zolw"), Some(EXACT - LOOSE));
        // Without accents nothing changes for plain names.
        assert_eq!(class("zz", "Firefox"), None);
    }

    #[test]
    fn non_latin_letters_set_bits_too() {
        let q = letters("żółw");
        assert_eq!(q, letters("zolw"), "accents do not matter to the filter");
        assert_eq!(letters("Żółw ąę.txt") & q, q);
        let moscow = letters("москва");
        assert_ne!(moscow, 0);
        assert_eq!(letters("МОСКВА") & moscow, moscow);
        assert_eq!(letters("Straße") & letters("strasse"), letters("strasse"));
    }
}
