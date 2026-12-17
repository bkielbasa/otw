//! Fuzzy matching for the launcher: how well a name matches what was
//! typed, and which of its letters matched (drawn highlighted).
//!
//! The classes, best first: the whole name; its start; the start of a
//! later word; the initials of its words ("vsc" for "Visual Studio Code");
//! anywhere in it; every typed word somewhere; the typed letters in order
//! ("ffx" for "Firefox", "bt" for "Bluetooth"). Within a class, letters
//! on word starts and letters next to each other score more, gaps less,
//! and shorter names more (a closer fit).
//!
//! Plain ASCII case folding: names are Windows file and program names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A match: its score (higher is better) and the character positions in
/// the name that matched, in order.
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

/// Whether character `i` of `name` starts a word: the first, one after a
/// space or punctuation, or a capital after a small letter ("NotePad").
fn word_start(name: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let (prev, here) = (name[i - 1], name[i]);
    !prev.is_ascii_alphanumeric() && here.is_ascii_alphanumeric()
        || prev.is_ascii_lowercase() && here.is_ascii_uppercase()
        || prev.is_ascii_alphabetic() && here.is_ascii_digit()
}

/// Up to 64 bits saying which letters and digits a text has: a name can
/// only match a query whose bits it all has (a quick test before the
/// real one, for big lists such as the file index).
pub fn letters(text: &str) -> u64 {
    let mut bits = 0u64;
    for b in text.bytes() {
        let b = b.to_ascii_lowercase();
        let bit = match b {
            b'a'..=b'z' => b - b'a',
            b'0'..=b'9' => 26 + b - b'0',
            _ => continue,
        };
        bits |= 1 << bit;
    }
    bits
}

/// How `query` (already trimmed) matches `name`; None when it does not.
pub fn score(query: &str, name: &str) -> Option<Match> {
    let query = query.trim();
    if query.is_empty() || name.is_empty() {
        return None;
    }
    let q = query.to_ascii_lowercase();
    let lower = name.to_ascii_lowercase();
    let raw = name.as_bytes();
    let (qb, nb) = (q.as_bytes(), lower.as_bytes());
    // Shorter names fit better: up to 40 points for the length left over.
    let fit = |len: usize| 40 - (len.saturating_sub(q.len()) as i32).min(40);
    let span = |at: usize| (at..at + qb.len()).collect::<Vec<_>>();
    if lower == q {
        return Some(Match { score: EXACT, positions: span(0) });
    }
    if lower.starts_with(&q) {
        return Some(Match { score: PREFIX + fit(nb.len()), positions: span(0) });
    }
    // A later word's start ("pad" in "Word Pad"; "explorer" in
    // "Internet-Explorer"; "pad" in "NotePad").
    if let Some(at) = lower.match_indices(&q).map(|(at, _)| at).find(|&at| at > 0 && word_start(raw, at)) {
        return Some(Match { score: WORD + fit(nb.len()), positions: span(at) });
    }
    if !q.contains(' ') && qb.len() >= 2 {
        if let Some(positions) = initials(qb, raw, nb) {
            return Some(Match { score: INITIALS + fit(nb.len()), positions });
        }
    }
    if let Some(at) = lower.find(&q) {
        return Some(Match { score: SUBSTRING + fit(nb.len()), positions: span(at) });
    }
    // Several typed words, each somewhere ("paint brush" in "Brush Paint").
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.len() > 1 {
        let mut positions = Vec::new();
        for word in &words {
            let at = lower.find(word)?;
            positions.extend(at..at + word.len());
        }
        positions.sort_unstable();
        positions.dedup();
        return Some(Match { score: WORDS + fit(nb.len()), positions });
    }
    // The letters in order, scattered. One letter alone does not count.
    if qb.len() < 2 || q.contains(' ') {
        return None;
    }
    scattered(qb, raw, nb).map(|(points, positions)| Match { score: points, positions })
}

/// The typed letters as the initials of the name's words, in order
/// ("vsc": Visual Studio Code; "np" NotePad).
fn initials(q: &[u8], raw: &[u8], lower: &[u8]) -> Option<Vec<usize>> {
    let starts: Vec<usize> = (0..raw.len()).filter(|&i| word_start(raw, i) && raw[i].is_ascii_alphanumeric()).collect();
    if starts.len() < q.len() {
        return None;
    }
    let mut positions = Vec::new();
    let mut from = 0;
    for &c in q {
        let found = starts[from..].iter().position(|&i| lower[i] == c)?;
        positions.push(starts[from + found]);
        from += found + 1;
    }
    // Every letter on a word start, and the first on the first word.
    (positions[0] == starts[0]).then_some(positions)
}

/// The typed letters in order anywhere: the best placing found greedily
/// from each place the first letter could go, scored by word starts,
/// runs of letters and gaps.
fn scattered(q: &[u8], raw: &[u8], lower: &[u8]) -> Option<(i32, Vec<usize>)> {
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
            let start = (next..lower.len()).find(|&i| lower[i] == c && word_start(raw, i));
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
            if word_start(raw, p) {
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
}
