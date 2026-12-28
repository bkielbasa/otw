//! UrlFixup: a URL typed wrong, put right. Measured (`shl2264.c`,
//! testdata/shl2264-windows.txt, #2477):
//!
//! - Only the scheme and the slashes after it change. The scheme ends at a
//!   colon or a semicolon; a text without one is left alone.
//! - A scheme Windows knows, or one registered as a protocol, stays; any
//!   other becomes the one of [`GUESSED`] that is most like it, if one is
//!   like enough (`htpp` is http, `fiel` is file, `foo` nothing).
//! - After http, https and ftp two characters of `/\:;?` are the `//`, and
//!   what lacks of them is added.
//!
//! How alike two schemes are is counted here as the cost of the changes
//! between them, with weights that give Windows' answer for all but four of
//! the 146 misspelt or unknown schemes measured: `wss` and `ssh` stay as
//! they are (Windows: res and shell), `hpts` becomes http (ftp) and `newss`
//! news (snews).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The schemes a misspelt one is taken for, the first of equally good ones.
/// (Never https, whose misspellings become http.)
const GUESSED: [&str; 18] = [
    "ftp", "http", "gopher", "mailto", "news", "nntp", "telnet", "wais", "file", "mk", "shell", "snews", "local", "javascript", "vbscript", "about", "res", "hcp",
];

/// What a change costs: another letter, one missing or too many, two
/// swapped; more for the first letter, less for what is missing or too much
/// at the end.
const OTHER: usize = 6;
const MISSING: usize = 7;
const TOO_MANY: usize = 7;
const SWAPPED: usize = 7;
const FIRST: usize = 2;
const MISSING_LAST: usize = 4;
const TOO_MANY_LAST: usize = 6;

/// What it costs to make `right` of `wrong`.
fn cost(wrong: &[u8], right: &[u8]) -> usize {
    let mut rows = vec![vec![0usize; right.len() + 1]; wrong.len() + 1];
    for i in 0..=wrong.len() {
        for j in 0..=right.len() {
            if i + j == 0 {
                continue;
            }
            let mut least = usize::MAX;
            let mut or = |cost: usize| least = least.min(cost);
            if i > 0 && j > 0 {
                let same = wrong[i - 1] == right[j - 1];
                or(rows[i - 1][j - 1] + if same { 0 } else { OTHER + if i == 1 && j == 1 { FIRST } else { 0 } });
            }
            if j > 0 {
                or(rows[i][j - 1] + if i == wrong.len() { MISSING_LAST } else { MISSING } + if i == 0 && j == 1 { FIRST } else { 0 });
            }
            if i > 0 {
                or(rows[i - 1][j] + if j == right.len() { TOO_MANY_LAST } else { TOO_MANY } + if j == 0 && i == 1 { FIRST } else { 0 });
            }
            if i > 1 && j > 1 && wrong[i - 1] == right[j - 2] && wrong[i - 2] == right[j - 1] {
                or(rows[i - 2][j - 2] + SWAPPED);
            }
            rows[i][j] = least;
        }
    }
    rows[wrong.len()][right.len()]
}

/// The scheme `wrong` (lower case) was meant to be.
fn guessed(wrong: &str) -> Option<&'static str> {
    let (cost, right) = GUESSED.iter().map(|right| (cost(wrong.as_bytes(), right.as_bytes()), *right)).min_by_key(|(cost, _)| *cost)?;
    (4 * cost <= 9 * wrong.len() + 18).then_some(right)
}

/// `url` put right, for a buffer of `room` units with the terminating zero
/// (the `//` is written whole or not at all, the rest as far as it goes);
/// None for a text left alone. `known`: whether a scheme (lower case) is one
/// there is.
pub fn fixed(url: &[u16], room: usize, known: impl FnOnce(&str) -> bool) -> Option<Vec<u16>> {
    let of_scheme = |unit: &u16| u8::try_from(*unit).is_ok_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
    let end = url.iter().position(|unit| !of_scheme(unit))?;
    let ends = |unit: u16| matches!(u8::try_from(unit), Ok(b':' | b';'));
    if end < 2 || !ends(url[end]) {
        return None;
    }
    let given = String::from_utf16_lossy(&url[..end]).to_ascii_lowercase();
    let scheme = if known(&given) { given.as_str() } else { guessed(&given)? };
    let mut rest = &url[end + 1..];
    let after = if matches!(scheme, "http" | "https" | "ftp") {
        let slash = |unit: &&u16| matches!(u8::try_from(**unit), Ok(b'/' | b'\\' | b':' | b';' | b'?'));
        rest = &rest[rest.iter().take(2).take_while(slash).count()..];
        "://"
    } else {
        ":"
    };
    let room = room.saturating_sub(1);
    let mut out: Vec<u16> = scheme.encode_utf16().take(room).collect();
    if out.len() + after.len() <= room {
        out.extend(after.encode_utf16());
        out.extend(rest.iter().copied().take(room - out.len()));
    }
    Some(out)
}
