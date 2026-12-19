//! ScriptItemize's levels replayed from Windows (#920):
//! scripts/windows-oracle/uspprobe.c's `bidi60`, `bidi60b` and `bidi60c`
//! rounds, runs 50481309882, 50482740003 and 50484299033 (Windows
//! Server 2025 10.0.26100), kept as `testdata/bidi60-windows.txt`,
//! `bidi60b-windows.txt` (the sequences of up to three codes, and four
//! of the nests) and `bidi60c-windows.txt`. A line is a paragraph level,
//! fUseStandardBidi, and a text as a pattern (`decode`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::state60_tests::fields;
use super::*;

const WINDOWS: &str = include_str!("testdata/bidi60-windows.txt");

/// uspprobe.c's `decode60`.
fn decode(pattern: &str) -> Vec<u16> {
    pattern
        .chars()
        .map(|c| match c {
            'H' => 0x05D0,
            'A' => 0x0627,
            'N' => 0x0661,
            'M' => 0x0301,
            'E' => 0x202B,
            'e' => 0x202A,
            'O' => 0x202E,
            'o' => 0x202D,
            'P' => 0x202C,
            'I' => 0x2067,
            'L' => 0x2066,
            'F' => 0x2068,
            'i' => 0x2069,
            'J' => 0x2329,
            'j' => 0x232A,
            'K' => 0x3008,
            'k' => 0x3009,
            c => c as u16,
        })
        .collect()
}

/// Each character's (uBidiLevel, fRTL, fOverrideDirection) from items
/// of (position, level, rtl, override).
fn spread(items: &[(u32, u32, u32, u32)], n: usize) -> Vec<(u32, u32, u32)> {
    (0..n as u32).map(|i| items.iter().rev().find(|it| it.0 <= i).map_or((0, 0, 0), |it| (it.1, it.2, it.3))).collect()
}

fn shown(v: &[(u32, u32, u32)]) -> String {
    v.iter().map(|i| format!("{}{}{}", i.0, if i.1 != 0 { "r" } else { "" }, if i.2 != 0 { "o" } else { "" })).collect::<Vec<_>>().join(" ")
}

/// The `bidi60` lines of `data` replayed: how many, and the ones whose
/// items (their positions, and each character's level, fRTL and
/// fOverrideDirection, the codes' own too: #973) are not Windows'.
fn replay(data: &str) -> (usize, Vec<String>) {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for line in data.lines() {
        let Some(rest) = line.strip_prefix("bidi60 level ") else { continue };
        // "0 standard 0 <aoHHPb>: hr=00000000 [0 script 5 level 0 rtl 0 layoutrtl 0 override 0] ..."
        let (how, rest) = rest.split_once(" <").unwrap();
        let (pattern, items) = rest.rsplit_once(">: hr=00000000").unwrap();
        let level: u16 = how[..1].parse().unwrap();
        let standard = u32::from(how.ends_with('1'));
        let text = decode(pattern);
        let expected: Vec<(u32, u32, u32, u32)> = fields(items, false).iter().map(|f| (f[0], f[2], f[3], f[5])).collect();
        let got: Vec<(u32, u32, u32, u32)> = itemize_with(&text, &Controls { control: Some(standard << 25), state: Some(level) })
            .into_iter()
            .map(|it| (it.pos as u32, u32::from(it.analysis.level()), u32::from(it.analysis.rtl()), u32::from(it.analysis.override_direction())))
            .collect();
        let positions = |v: &[(u32, u32, u32, u32)]| v.iter().map(|i| i.0).collect::<Vec<u32>>();
        let (got_at, expected_at) = (positions(&got), positions(&expected));
        let (got, expected) = (spread(&got, text.len()), spread(&expected, text.len()));
        checked += 1;
        if got != expected || got_at != expected_at {
            let p = if pattern.len() > 80 { format!("{}..({})", &pattern[..40], pattern.len()) } else { pattern.to_string() };
            let cut = |s: String| if s.len() > 300 { format!("{}..", &s[..300]) } else { s };
            wrong.push(format!("L{level} S{standard} <{p}>: {} at {got_at:?} | Windows {} at {expected_at:?}", cut(shown(&got)), cut(shown(&expected))));
        }
    }
    (checked, wrong)
}

#[test]
fn levels_through_embeddings_and_bracket_pairs_are_windows() {
    let (checked, wrong) = replay(WINDOWS);
    assert_eq!(checked, 3236);
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn each_embedding_code_and_pdf_moves_the_level_as_on_windows() {
    let (checked, wrong) = replay(include_str!("testdata/bidi60b-windows.txt"));
    assert_eq!(checked, 624);
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn neutrals_numbers_and_nested_pairs_beside_codes_are_windows() {
    let (checked, wrong) = replay(include_str!("testdata/bidi60c-windows.txt"));
    assert_eq!(checked, 4772);
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Bracket pairs two and three embeddings deep, and pairs round an
/// override or inside one (#974, run 50498365137, uspprobe's `r945`
/// round, `testdata/bidi60d-windows.txt`).
#[test]
fn bracket_pairs_deep_in_embeddings_and_round_overrides_are_windows() {
    // (The lines OTW does not give yet are in
    // `bidi60d-open-windows.txt`, #990: a pair round two codes whose PDFs are one, "a(RLE LRE a PDF
    // PDF)a"; a pair after a neutral three codes deep; an opening bracket
    // left open after a PDF.)
    let (checked, wrong) = replay(include_str!("testdata/bidi60d-windows.txt"));
    assert_eq!(checked, 2312);
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}
