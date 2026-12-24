//! coll1650.c replayed (#1650): the order Windows gave 270 words in each
//! locale under each flag set (`testdata/coll1650-windows.txt`, run
//! 51662999388), every pair of them against OTW's keys; the LCIDs and
//! names that sort alike; LCMapString's case of the i's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cmp::Ordering;

use super::nls::sort_key_in;
use super::tailor::{lcid_of_name, of_lcid, Tailoring};

const MEASURED: &str = include_str!("testdata/coll1650-windows.txt");

struct Measured {
    words: Vec<Vec<u16>>,
    /// (locale, flags, each word's place: equal words share one).
    orders: Vec<(String, u32, Vec<usize>)>,
    /// (locale, LCMapStringEx flags, what "iIıİ" became).
    maps: Vec<(String, u32, Vec<u16>)>,
}

fn units(hex: &str) -> Vec<u16> {
    hex.split(' ').filter(|t| !t.is_empty() && *t != "->").map(|t| u16::from_str_radix(t.trim_start_matches("U+"), 16).unwrap()).collect()
}

fn measured() -> Measured {
    let mut m = Measured { words: Vec::new(), orders: Vec::new(), maps: Vec::new() };
    for line in MEASURED.lines().filter(|l| !l.starts_with('#')) {
        if let Some(rest) = line.strip_prefix("word ") {
            let (index, text) = rest.split_once(' ').unwrap();
            assert_eq!(index.parse::<usize>().unwrap(), m.words.len());
            m.words.push(units(text));
        } else if let Some(rest) = line.strip_prefix("map ") {
            let (locale, rest) = rest.split_once(' ').unwrap();
            let (flags, rest) = rest.split_once(" -> ").unwrap();
            let text = rest.split(" lcid=").next().unwrap();
            m.maps.push((locale.to_string(), u32::from_str_radix(&flags[2..], 16).unwrap(), units(text)));
        } else {
            let (head, list) = line.split_once(": order ").unwrap();
            let (locale, flags) = head.split_once(' ').unwrap();
            let mut place = vec![usize::MAX; m.words.len()];
            for (rank, group) in list.split(' ').enumerate() {
                for word in group.split('=') {
                    place[word.parse::<usize>().unwrap()] = rank;
                }
            }
            assert!(place.iter().all(|&p| p != usize::MAX), "{line}");
            m.orders.push((locale.to_string(), u32::from_str_radix(&flags[2..], 16).unwrap(), place));
        }
    }
    m
}

/// The tailoring OTW gives a measured locale's name.
fn tailoring(locale: &str) -> Option<&'static Tailoring> {
    match locale {
        "(invariant)" => None,
        name => of_lcid(lcid_of_name(name)),
    }
}

/// Locales OTW sorts as the invariant one though Windows does not.
const NOT_DONE: &[&str] = &["hu-HU_technl"];

/// Each pair of words OTW orders otherwise than Windows in `locale` with
/// `flags`, as "a<b (Windows >)".
fn disagreements(m: &Measured, locale: &str, flags: u32, place: &[usize], allow_invariant: bool) -> Vec<String> {
    let invariant = &m.orders.iter().find(|o| o.0 == "(invariant)" && o.1 == flags).unwrap().2;
    let t = tailoring(locale);
    let keys: Vec<_> = m.words.iter().map(|w| sort_key_in(w, flags, t)).collect();
    let neutral: Vec<_> = m.words.iter().map(|w| sort_key_in(w, flags, None)).collect();
    let show = |i: usize| String::from_utf16_lossy(&m.words[i]);
    let sign = |o: Ordering| ["<", "=", ">"][(o as i32 + 1) as usize];
    let mut bad = Vec::new();
    for i in 0..m.words.len() {
        for j in i + 1..m.words.len() {
            let windows = place[i].cmp(&place[j]);
            let otw = keys[i].cmp(&keys[j]);
            if windows == otw {
                continue;
            }
            // A pair the locale leaves as the invariant order has it, and
            // OTW's invariant order has otherwise (`invariant_order_...`).
            if allow_invariant && windows == invariant[i].cmp(&invariant[j]) && otw == neutral[i].cmp(&neutral[j]) {
                continue;
            }
            bad.push(format!("{}{}{} (Windows {})", show(i), sign(otw), show(j), sign(windows)));
        }
    }
    bad
}

/// Every tailored locale orders every pair of the words as Windows does
/// under each flag set (0, NORM_IGNORECASE, LINGUISTIC_IGNORECASE,
/// SORT_STRINGSORT, NORM_IGNORENONSPACE, SORT_DIGITSASNUMBERS,
/// NORM_LINGUISTIC_CASING with and without NORM_IGNORECASE), but where
/// the invariant order itself differs from Windows'.
#[test]
fn each_locale_orders_the_words_as_windows() {
    let m = measured();
    assert_eq!(m.words.len(), 270);
    assert_eq!(m.orders.len(), 19 * 8);
    let mut failures = Vec::new();
    for (locale, flags, place) in &m.orders {
        if locale == "(invariant)" || NOT_DONE.contains(&locale.as_str()) {
            continue;
        }
        let bad = disagreements(&m, locale, *flags, place, true);
        if !bad.is_empty() {
            failures.push(format!("{locale} 0x{flags:X}: {} pairs: {}", bad.len(), bad.iter().take(12).cloned().collect::<Vec<_>>().join(", ")));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The invariant order's own differences from Windows' (accents' order
/// among themselves, #1650's follow-up): pinned, so that none comes in.
#[test]
fn invariant_order_differs_from_windows_only_where_it_did() {
    let m = measured();
    let mut counts = Vec::new();
    for (locale, flags, place) in &m.orders {
        if locale == "(invariant)" {
            counts.push((*flags, disagreements(&m, locale, *flags, place, false).len()));
        }
    }
    // The 14 pairs, all of accents' order: Windows sorts ö before õ, ü
    // before ū, ň before ñ, ų before ű.
    let want = [(0, 14), (0x1, 14), (0x10, 14), (0x1000, 14), (0x2, 0), (0x8, 14), (0x800_0000, 14), (0x800_0001, 14)];
    assert_eq!(counts, want, "{:?}", disagreements(&m, "(invariant)", 0, &m.orders[0].2, false));
}

/// A tailored locale's names and LCIDs as coll1650's extra lines found
/// them sorting alike.
#[test]
fn names_and_lcids_choose_the_locale_windows_sorts_with() {
    let name = |n: &str| of_lcid(lcid_of_name(n)).map(|t| t.name);
    assert_eq!(name("sv"), Some("sv-SE"));
    assert_eq!(name("sv-FI"), Some("sv-SE"));
    assert_eq!(name("fi-FI"), Some("sv-SE"));
    assert_eq!(name("pl"), Some("pl-PL"));
    assert_eq!(name("es"), Some("es-ES"));
    assert_eq!(name("es-MX"), Some("es-ES"));
    assert_eq!(name("es-ES_tradnl"), Some("es-ES_tradnl"));
    assert_eq!(name("fr-CA"), Some("fr-FR"));
    assert_eq!(name("nn-NO"), Some("da-DK"));
    assert_eq!(name("nb-NO"), Some("da-DK"));
    assert_eq!(name("de-DE"), None);
    assert_eq!(name("de-DE_phoneb"), Some("de-DE_phoneb"));
    assert_eq!(name("hu-HU_technl"), None);
    assert_eq!(name(""), None);
    assert_eq!(name("en-US"), None);
    assert_eq!(name("ja-JP"), None);
    let lcid = |l: u32| of_lcid(l).map(|t| t.name);
    for l in [0, 0x400, 0x800, 0x7F, 0x409, 0x809, 0x413, 0x407, 0x807, 0xC07] {
        assert_eq!(lcid(l), None, "0x{l:X}");
    }
    assert_eq!(lcid(0x81D), Some("sv-SE"));
    assert_eq!(lcid(0x80A), Some("es-ES"));
    assert_eq!(lcid(0x2C0A), Some("es-ES"));
    assert_eq!(lcid(0x40A), Some("es-ES_tradnl"));
    assert_eq!(lcid(0xC0A), Some("es-ES"));
    assert_eq!(lcid(0xC0C), Some("fr-FR"));
    assert_eq!(lcid(0x80C), Some("fr-FR"));
    assert_eq!(lcid(0x814), Some("da-DK"));
    assert_eq!(lcid(0x10407), Some("de-DE_phoneb"));
    assert_eq!(lcid(0x41F), Some("tr-TR"));
}

/// LCMapStringEx's LCMAP_UPPERCASE and LCMAP_LOWERCASE of "iIıİ", with and
/// without LCMAP_LINGUISTIC_CASING, in each measured locale.
#[test]
fn case_maps_of_the_dotted_and_dotless_i_are_windows() {
    use crate::win32::unicode::lcmap_case;
    let m = measured();
    assert_eq!(m.maps.len(), 19 * 4);
    for (locale, flags, want) in &m.maps {
        let turkish = tailoring(locale).is_some_and(|t| t.turkish);
        let got: Vec<u16> = [0x69u16, 0x49, 0x131, 0x130].iter().map(|&u| lcmap_case(u, flags & 0x200 != 0, flags & 0x0100_0000 != 0, turkish)).collect();
        assert_eq!(&got, want, "{locale} 0x{flags:X}");
    }
}

/// What the tables say in words: Polish ł after l, Swedish ä after z,
/// Czech ch after h, German phone book ä as ae, Turkish ı before i.
#[test]
fn the_tailorings_people_meet() {
    let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let cmp = |locale: &str, flags: u32, a: &str, b: &str| sort_key_in(&w(a), flags, tailoring(locale)).cmp(&sort_key_in(&w(b), flags, tailoring(locale)));
    use Ordering::{Equal, Greater, Less};
    assert_eq!(cmp("pl-PL", 0, "łza", "lzy"), Greater);
    assert_eq!(cmp("(invariant)", 0, "łza", "lzy"), Less);
    assert_eq!(cmp("sv-SE", 0, "ä", "z"), Greater);
    assert_eq!(cmp("sv-SE", 0, "ä", "ae"), Greater);
    assert_eq!(cmp("sv-SE", 0, "a\u{30A}", "å"), Equal);
    assert_eq!(cmp("cs-CZ", 0, "chata", "hz"), Greater);
    assert_eq!(cmp("cs-CZ", 0, "cHata", "hz"), Less);
    assert_eq!(cmp("de-DE_phoneb", 0, "ä", "ae"), Equal);
    assert_eq!(cmp("de-DE", 0, "ä", "ae"), Less);
    assert_eq!(cmp("da-DK", 0, "aa", "z"), Greater);
    assert_eq!(cmp("es-ES_tradnl", 0, "llama", "luz"), Greater);
    assert_eq!(cmp("es-ES", 0, "llama", "luz"), Less);
    assert_eq!(cmp("hu-HU", 0, "ccs", "cscs"), Equal);
    assert_eq!(cmp("tr-TR", 0x800_0000, "ız", "ia"), Less);
    assert_eq!(cmp("tr-TR", 0x800_0001, "I", "ı"), Equal);
    assert_eq!(cmp("tr-TR", 0x800_0001, "i", "İ"), Equal);
    assert_eq!(cmp("fr-FR", 0, "côte", "coté"), Less);
    assert_eq!(cmp("(invariant)", 0, "côte", "coté"), Greater);
}
