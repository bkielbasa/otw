//! winget's name and publisher normalization, for matching what is
//! installed to packages.
//!
//! winget's index lists, for each package, the normalized names and
//! publishers of its programs (`norm_names2`, `norm_publishers2`). An
//! installed program is matched by normalizing its uninstall entry's
//! `DisplayName` and `Publisher` the same way and looking both up. The
//! rules are those of winget's `NormalizationInitial`
//! (`src/AppInstallerCommonCore/NameNormalization.cpp`): its regular
//! expressions are written out here as small matchers, without a regex
//! engine (winget's use look-behind, which Rust's `regex` lacks).
//!
//! The rules follow winget-cli, Copyright (c) Microsoft Corporation,
//! under the MIT License (https://github.com/microsoft/winget-cli/blob/master/LICENSE):
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to
//! permit persons to whom the Software is furnished to do so, subject to
//! the following conditions: The above copyright notice and this
//! permission notice shall be included in all copies or substantial
//! portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT
//! WARRANTY OF ANY KIND, EXPRESS OR IMPLIED.
//!
//! A name loses its architecture ("x64", "64-bit"), a locale ("en-US"),
//! version numbers ("8.9.9.1", "v8"), bracketed text, file paths, leading
//! and trailing symbols, then every character that is not a letter or a
//! digit: "Mozilla Firefox 161.0 (x64 en-US)" is `mozillafirefox`, with
//! the architecture kept apart (the index lists `mozillafirefox(X64)` as
//! well). A publisher loses versions, brackets, words without letters and
//! everything from a legal-entity suffix on: "Microsoft Corporation" is
//! `microsoft`.

use crate::manifest::Arch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedName {
    /// Lower case, letters and digits only.
    pub name: String,
    pub arch: Option<Arch>,
    /// Lower case, e.g. "en-us".
    pub locale: Option<String>,
}

impl NormalizedName {
    /// The name with its architecture, as the index lists it:
    /// `mozillafirefox(X64)`.
    pub fn with_arch(&self) -> Option<String> {
        let arch = match self.arch.as_ref()? {
            Arch::X86 => "X86",
            Arch::X64 => "X64",
            Arch::Arm => "Arm",
            Arch::Arm64 => "Arm64",
            _ => return None,
        };
        Some(format!("{}({arch})", self.name))
    }
}

type Chars = Vec<char>;

fn is_letter(c: char) -> bool {
    c.is_alphabetic()
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || (c.is_numeric() && c.to_digit(10).is_some())
}

fn is_alnum(c: char) -> bool {
    is_letter(c) || is_digit(c)
}

/// Unicode's Po, Pd and Pc (other, dash and connector punctuation), for
/// the characters names use.
fn is_delimiter(c: char) -> bool {
    matches!(
        c,
        '!' | '"' | '#' | '%' | '&' | '\'' | '*' | ',' | '.' | '/' | ':' | ';' | '?' | '@' | '\\'
            | '-' | '_' | '\u{00a1}' | '\u{00b7}' | '\u{00bf}' | '\u{2010}'..='\u{2015}' | '\u{2016}'
            | '\u{2020}'..='\u{2027}' | '\u{203f}' | '\u{2040}' | '\u{30fb}' | '\u{ff3f}'
    )
}

fn is_open(c: char) -> bool {
    matches!(
        c,
        '(' | '[' | '{' | '\u{2018}' | '\u{201c}' | '\u{300c}' | '\u{ff08}'
    )
}

fn is_close(c: char) -> bool {
    matches!(
        c,
        ')' | ']' | '}' | '\u{2019}' | '\u{201d}' | '\u{300d}' | '\u{ff09}'
    )
}

fn upper(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

/// Whether `word` (upper case) is at `i`, ignoring case.
fn word_at(s: &[char], i: usize, word: &str) -> Option<usize> {
    let mut j = i;
    for w in word.chars() {
        if j >= s.len() || upper(s[j]) != w {
            return None;
        }
        j += 1;
    }
    Some(j)
}

/// The end of the first of `words` at `i`.
fn any_word_at(s: &[char], i: usize, words: &[&str]) -> Vec<usize> {
    words.iter().filter_map(|w| word_at(s, i, w)).collect()
}

fn digits_from(s: &[char], mut j: usize) -> usize {
    while j < s.len() && is_digit(s[j]) {
        j += 1;
    }
    j
}

/// Removes every match of `m` (which gives a match's end for a start), left
/// to right as a regex replace does. Returns whether anything went.
fn remove(s: &mut Chars, m: impl Fn(&[char], usize) -> Option<usize>) -> bool {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    let mut changed = false;
    while i < s.len() {
        match m(s, i) {
            Some(end) if end > i => {
                changed = true;
                i = end;
            }
            _ => {
                out.push(s[i]);
                i += 1;
            }
        }
    }
    if changed {
        *s = out;
    }
    changed
}

fn word_start(s: &[char], i: usize) -> bool {
    i == 0 || !is_alnum(s[i - 1])
}

/// `(?:\sEDITION)?` after an architecture.
fn edition(s: &[char], j: usize) -> usize {
    if j < s.len() && s[j].is_whitespace() {
        if let Some(e) = word_at(s, j + 1, "EDITION") {
            return e;
        }
    }
    j
}

/// `[\p{Pd}\p{Pc}\p{Z}]?BIT S?` from `j`.
fn bit(s: &[char], mut j: usize) -> Option<usize> {
    if j < s.len()
        && (s[j] == '-' || s[j] == '_' || s[j] == ' ' || ('\u{2010}'..='\u{2015}').contains(&s[j]))
    {
        j += 1;
    }
    let mut j = word_at(s, j, "BIT")?;
    if j < s.len() && upper(s[j]) == 'S' {
        j += 1;
    }
    Some(edition(s, j))
}

/// `(?<=^|[^\p{L}\p{Nd}])(WORDS)(?=\P{Nd}|$)(?:\sEDITION)?`
fn arch_word(words: &'static [&'static str]) -> impl Fn(&[char], usize) -> Option<usize> {
    move |s, i| {
        if !word_start(s, i) {
            return None;
        }
        any_word_at(s, i, words)
            .into_iter()
            .filter(|&e| e >= s.len() || !is_digit(s[e]))
            .max()
            .map(|e| edition(s, e))
    }
}

fn x64(s: &[char], i: usize) -> Option<usize> {
    if let Some(e) = arch_word(&["X64", "AMD64"])(s, i) {
        return Some(e);
    }
    // X86[\p{Pd}\p{Pc}]64
    if !word_start(s, i) {
        return None;
    }
    let j = word_at(s, i, "X86")?;
    if j < s.len() && (s[j] == '-' || s[j] == '_') {
        let e = word_at(s, j + 1, "64")?;
        if e >= s.len() || !is_digit(s[e]) {
            return Some(edition(s, e));
        }
    }
    None
}

fn bits(n: &'static str) -> impl Fn(&[char], usize) -> Option<usize> {
    move |s, i| {
        if !word_start(s, i) {
            return None;
        }
        bit(s, word_at(s, i, n)?)
    }
}

fn bits_32_or_64(s: &[char], i: usize) -> Option<usize> {
    if !word_start(s, i) {
        return None;
    }
    let (a, b) = if word_at(s, i, "64").is_some() {
        ("64", "32")
    } else {
        ("32", "64")
    };
    let j = word_at(s, i, a)?;
    if j < s.len() && (s[j] == '/' || s[j] == '\\') {
        return bit(s, word_at(s, j + 1, b)?);
    }
    None
}

fn remove_arch(s: &mut Chars) -> Option<Arch> {
    if remove(s, bits_32_or_64) {
        return None;
    }
    if remove(s, x64) || remove(s, bits("64")) {
        return Some(Arch::X64);
    }
    if remove(s, arch_word(&["X32", "X86"])) || remove(s, bits("32")) {
        return Some(Arch::X86);
    }
    if remove(s, arch_word(&["ARM64", "AARCH64"])) {
        return Some(Arch::Arm64);
    }
    if remove(s, arch_word(&["ARM32"])) {
        return Some(Arch::Arm);
    }
    None
}

const LOCALES: &[&str] = &[
    "af-za",
    "am-et",
    "ar-ae",
    "ar-bh",
    "ar-dz",
    "ar-eg",
    "ar-iq",
    "ar-jo",
    "ar-kw",
    "ar-lb",
    "ar-ly",
    "ar-ma",
    "arn-cl",
    "ar-om",
    "ar-qa",
    "ar-sa",
    "ar-sy",
    "ar-tn",
    "ar-ye",
    "as-in",
    "ba-ru",
    "be-by",
    "bg-bg",
    "bn-bd",
    "bn-in",
    "bo-cn",
    "br-fr",
    "ca-es",
    "ca-es-valencia",
    "co-fr",
    "cs-cz",
    "cy-gb",
    "da-dk",
    "de-at",
    "de-ch",
    "de-de",
    "de-li",
    "de-lu",
    "dsb-de",
    "dv-mv",
    "el-gr",
    "en-au",
    "en-bz",
    "en-ca",
    "en-gb",
    "en-ie",
    "en-in",
    "en-jm",
    "en-my",
    "en-nz",
    "en-ph",
    "en-sg",
    "en-tt",
    "en-us",
    "en-za",
    "en-zw",
    "es-ar",
    "es-bo",
    "es-cl",
    "es-co",
    "es-cr",
    "es-do",
    "es-ec",
    "es-es",
    "es-gt",
    "es-hn",
    "es-mx",
    "es-ni",
    "es-pa",
    "es-pe",
    "es-pr",
    "es-py",
    "es-sv",
    "es-us",
    "es-uy",
    "es-ve",
    "et-ee",
    "eu-es",
    "fa-ir",
    "fi-fi",
    "fil-ph",
    "fo-fo",
    "fr-be",
    "fr-ca",
    "fr-ch",
    "fr-fr",
    "fr-lu",
    "fr-mc",
    "fy-nl",
    "ga-ie",
    "gd-db",
    "gl-es",
    "gsw-fr",
    "gu-in",
    "he-il",
    "hi-in",
    "hr-ba",
    "hr-hr",
    "hsb-de",
    "hu-hu",
    "hy-am",
    "id-id",
    "ig-ng",
    "ii-cn",
    "is-is",
    "it-ch",
    "it-it",
    "ja-jp",
    "ka-ge",
    "kk-kz",
    "kl-gl",
    "km-kh",
    "kn-in",
    "kok-in",
    "ko-kr",
    "ky-kg",
    "lb-lu",
    "lo-la",
    "lt-lt",
    "lv-lv",
    "mi-nz",
    "mk-mk",
    "ml-in",
    "mn-mn",
    "moh-ca",
    "mr-in",
    "ms-bn",
    "ms-my",
    "mt-mt",
    "nb-no",
    "ne-np",
    "nl-be",
    "nl-nl",
    "nn-no",
    "nso-za",
    "oc-fr",
    "or-in",
    "pa-in",
    "pl-pl",
    "prs-af",
    "ps-af",
    "pt-br",
    "pt-pt",
    "qut-gt",
    "quz-bo",
    "quz-ec",
    "quz-pe",
    "rm-ch",
    "ro-ro",
    "ru-ru",
    "rw-rw",
    "sah-ru",
    "sa-in",
    "se-fi",
    "se-no",
    "se-se",
    "si-lk",
    "sk-sk",
    "sl-si",
    "sma-no",
    "sma-se",
    "smj-no",
    "smj-se",
    "smn-fi",
    "sms-fi",
    "sq-al",
    "sv-fi",
    "sv-se",
    "sw-ke",
    "syr-sy",
    "ta-in",
    "te-in",
    "th-th",
    "tk-tm",
    "tn-za",
    "tr-tr",
    "tt-ru",
    "ug-cn",
    "uk-ua",
    "ur-pk",
    "vi-vn",
    "wo-sn",
    "xh-za",
    "yo-ng",
    "zh-cn",
    "zh-hk",
    "zh-mo",
    "zh-sg",
    "zh-tw",
    "zu-za",
    "az-cyrl-az",
    "az-latn-az",
    "bs-cyrl-ba",
    "bs-latn-ba",
    "ha-latn-ng",
    "iu-cans-ca",
    "iu-latn-ca",
    "mn-mong-cn",
    "sr-cyrl-ba",
    "sr-cyrl-cs",
    "sr-cyrl-me",
    "sr-cyrl-rs",
    "sr-latn-ba",
    "sr-latn-cs",
    "sr-latn-me",
    "sr-latn-rs",
    "tg-cyrl-tj",
    "tzm-latn-dz",
    "uz-cyrl-uz",
    "uz-latn-uz",
];

/// `(?<![A-Z])((?:\p{Lu}{2,3}(-(CANS|CYRL|LATN|MONG))?-\p{Lu}{2})(?![A-Z])(?:-VALENCIA)?)`
fn locale_at(s: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_letter(s[i - 1]) {
        return None;
    }
    let letters = |from: usize| s[from..].iter().take_while(|c| is_letter(**c)).count();
    let n = letters(i);
    if !(2..=3).contains(&n) || s.get(i + n) != Some(&'-') {
        return None;
    }
    let mut j = i + n + 1;
    for script in ["CANS", "CYRL", "LATN", "MONG"] {
        if let Some(e) = word_at(s, j, script) {
            if s.get(e) == Some(&'-') {
                j = e + 1;
                break;
            }
        }
    }
    if letters(j) != 2 {
        return None;
    }
    let mut e = j + 2;
    if s.get(e) == Some(&'-') {
        if let Some(v) = word_at(s, e + 1, "VALENCIA") {
            e = v;
        }
    }
    Some(e)
}

fn remove_locale(s: &mut Chars) -> Option<String> {
    let mut found: Option<Option<String>> = None;
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if let Some(end) = locale_at(s, i) {
            let text: String = s[i..end].iter().collect::<String>().to_lowercase();
            if LOCALES.contains(&text.as_str()) {
                found = Some(match found {
                    None => Some(text),
                    Some(Some(prev)) if prev == text => Some(prev),
                    Some(Some(prev)) => {
                        let lang = |t: &str| t.split('-').next().unwrap_or("").to_string();
                        (lang(&prev) == lang(&text)).then(|| lang(&prev))
                    }
                    Some(None) => None,
                });
                i = end;
                continue;
            }
            out.extend_from_slice(&s[i..end]);
            i = end;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    *s = out;
    found.flatten()
}

const VERSION_WORDS: &[&str] = &[
    "VERSIÓN", "VERSION", "VERSÃO", "VERSIE", "WERSJA", "BUILD", "RELEASE", "VER", "RC", "SP", "V",
];

/// `(V|VER|...)\P{L}?` at `i`: every way it can end.
fn version_prefix(s: &[char], i: usize, words: &[&str]) -> Vec<usize> {
    let mut ends = Vec::new();
    for e in any_word_at(s, i, words) {
        if e < s.len() && !is_letter(s[e]) {
            ends.push(e + 1);
        }
        ends.push(e);
    }
    ends
}

/// VersionDelimited:
/// `((?<!\p{L})(?:V|VER|...)\P{L}?)?\p{Nd}+([\p{Po}\p{Pd}\p{Pc}]\p{Nd}?(RC|B|A|R|SP|K)?\p{Nd}+)+([\p{Po}\p{Pd}\p{Pc}]?[\p{L}\p{Nd}]+)*`
fn version_delimited(s: &[char], i: usize) -> Option<usize> {
    let body = |j: usize| -> Option<usize> {
        let start = j;
        let mut j = digits_from(s, start);
        if j == start {
            return None;
        }
        let mut groups = 0;
        loop {
            if j >= s.len() || !is_delimiter(s[j]) {
                break;
            }
            let k = j + 1;
            let mut best = None;
            // \p{Nd}? (RC|B|A|R|SP|K)? \p{Nd}+
            for skip_digit in [true, false] {
                let start = if skip_digit {
                    if k < s.len() && is_digit(s[k]) {
                        k + 1
                    } else {
                        continue;
                    }
                } else {
                    k
                };
                let mut starts = any_word_at(s, start, &["RC", "SP", "B", "A", "R", "K"]);
                starts.push(start);
                for st in starts {
                    let e = digits_from(s, st);
                    if e > st {
                        best = Some(best.map_or(e, |b: usize| b.max(e)));
                    }
                }
            }
            match best {
                Some(e) => {
                    j = e;
                    groups += 1;
                }
                None => break,
            }
        }
        if groups == 0 {
            return None;
        }
        // ([\p{Po}\p{Pd}\p{Pc}]?[\p{L}\p{Nd}]+)*
        loop {
            let k = if j < s.len() && is_delimiter(s[j]) {
                j + 1
            } else {
                j
            };
            let e = k + s[k.min(s.len())..]
                .iter()
                .take_while(|c| is_alnum(**c))
                .count();
            if e == k {
                break;
            }
            j = e;
        }
        Some(j)
    };
    // The look-behind belongs to the prefix: bare digits may follow a
    // letter ("PyPy3.11" is `pypy`).
    if i == 0 || !is_letter(s[i - 1]) {
        for p in version_prefix(s, i, VERSION_WORDS) {
            if let Some(e) = body(p) {
                return Some(e);
            }
        }
    }
    if s.get(i).is_some_and(|c| is_digit(*c)) {
        return body(i);
    }
    None
}

/// Version:
/// `(FOR\s)?(?<!\p{L})(?:P|V|R|VER|...)(?:\P{L}|\P{L}\p{L})?(\p{Nd}|\.\p{Nd})+(?:RC|B|A|R|V|SP)?\p{Nd}?`
fn version_word(s: &[char], i: usize) -> Option<usize> {
    let mut starts = vec![i];
    if let Some(e) = word_at(s, i, "FOR") {
        if e < s.len() && s[e].is_whitespace() {
            starts.insert(0, e + 1);
        }
    }
    for st in starts {
        if st > 0 && is_letter(s[st - 1]) {
            continue;
        }
        let mut words = VERSION_WORDS.to_vec();
        words.extend(["P", "R"]);
        for w in any_word_at(s, st, &words) {
            let mut gaps = vec![w];
            if w < s.len() && !is_letter(s[w]) {
                gaps.push(w + 1);
                if w + 1 < s.len() && is_letter(s[w + 1]) {
                    gaps.push(w + 2);
                }
            }
            for g in gaps {
                // (\p{Nd}|\.\p{Nd})+
                let mut j = g;
                loop {
                    if j < s.len() && is_digit(s[j]) {
                        j += 1;
                    } else if j + 1 < s.len() && s[j] == '.' && is_digit(s[j + 1]) {
                        j += 2;
                    } else {
                        break;
                    }
                }
                if j == g {
                    continue;
                }
                let j = any_word_at(s, j, &["RC", "SP", "B", "A", "R", "V"])
                    .into_iter()
                    .max()
                    .unwrap_or(j);
                let j = if j < s.len() && is_digit(s[j]) {
                    j + 1
                } else {
                    j
                };
                return Some(j);
            }
        }
    }
    None
}

/// VersionLetter:
/// `(?<!\p{L})(?:(?:V|VER|...)\P{L})?\p{Lu}\p{Nd}+(?:[\p{Po}\p{Pd}\p{Pc}]\p{Nd}+)+`
fn version_letter(s: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_letter(s[i - 1]) {
        return None;
    }
    let body = |j: usize| -> Option<usize> {
        if !s.get(j).is_some_and(|c| is_letter(*c)) {
            return None;
        }
        let mut e = digits_from(s, j + 1);
        if e == j + 1 {
            return None;
        }
        let mut groups = 0;
        while e < s.len() && is_delimiter(s[e]) {
            let d = digits_from(s, e + 1);
            if d == e + 1 {
                break;
            }
            e = d;
            groups += 1;
        }
        (groups > 0).then_some(e)
    };
    for w in any_word_at(s, i, VERSION_WORDS) {
        if w < s.len() && !is_letter(s[w]) {
            if let Some(e) = body(w + 1) {
                return Some(e);
            }
        }
    }
    body(i)
}

/// `^\(.*?\)`
fn prefix_parens(s: &[char], i: usize) -> Option<usize> {
    if i != 0 || s.first() != Some(&'(') {
        return None;
    }
    s.iter().position(|c| *c == ')').map(|p| p + 1)
}

/// `(\(\s*\)|\[\s*\]|"\s*")`
fn empty_parens(s: &[char], i: usize) -> Option<usize> {
    let close = match s.get(i)? {
        '(' => ')',
        '[' => ']',
        '"' => '"',
        _ => return None,
    };
    let mut j = i + 1;
    while j < s.len() && s[j].is_whitespace() {
        j += 1;
    }
    (s.get(j) == Some(&close)).then_some(j + 1)
}

/// `[CDEF]:\\` at `i`.
fn drive_at(s: &[char], i: usize) -> bool {
    i + 2 < s.len()
        && matches!(upper(s[i]), 'C' | 'D' | 'E' | 'F')
        && s[i + 1] == ':'
        && s[i + 2] == '\\'
}

/// The end of `[CDEF]:\\(.+?\\)*[^\s]*\\?` from a drive at `i`: up to the
/// last backslash, then to the next white space.
fn path_end(s: &[char], i: usize, stop: Option<char>) -> usize {
    let limit = stop
        .and_then(|c| s[i..].iter().rposition(|x| *x == c).map(|p| i + p))
        .unwrap_or(s.len());
    let last = s[i..limit]
        .iter()
        .rposition(|c| *c == '\\')
        .map(|p| i + p + 1)
        .unwrap_or(i + 3);
    let mut e = last;
    while e < limit && !s[e].is_whitespace() {
        e += 1;
    }
    e
}

/// FilePathParens and FilePathQuotes: a path in brackets or quotes.
fn quoted_path(s: &[char], i: usize) -> Option<usize> {
    let close = match s.get(i)? {
        '(' => ')',
        '"' => '"',
        _ => return None,
    };
    if !drive_at(s, i + 1) {
        return None;
    }
    let e = path_end(s, i + 1, Some(close));
    (s.get(e) == Some(&close)).then_some(e + 1)
}

/// `((INSTALLED\sAT|IN)\s)?[CDEF]:\\(.+?\\)*[^\s]*\\?`
fn file_path(s: &[char], i: usize) -> Option<usize> {
    for prefix in ["INSTALLED AT ", "IN "] {
        if let Some(e) = word_at(s, i, prefix) {
            if drive_at(s, e) {
                return Some(path_end(s, e, None));
            }
        }
    }
    drive_at(s, i).then(|| path_end(s, i, None))
}

/// `\sEN\s*$`
fn trailing_en(s: &[char], i: usize) -> Option<usize> {
    if !s[i].is_whitespace() {
        return None;
    }
    let e = word_at(s, i + 1, "EN")?;
    s[e..].iter().all(|c| c.is_whitespace()).then_some(s.len())
}

/// `\([^\(\)]*\)|\[[^\[\]]*\]`
fn non_nested_bracket(s: &[char], i: usize) -> Option<usize> {
    let (open, close) = match s.get(i)? {
        '(' => ('(', ')'),
        '[' => ('[', ']'),
        _ => return None,
    };
    for (k, c) in s.iter().enumerate().skip(i + 1) {
        if *c == close {
            return Some(k + 1);
        }
        if *c == open {
            return None;
        }
    }
    None
}

/// `(?:\p{Ps}.*\p{Pe}|".*")`: from an opening bracket to the last closing
/// one.
fn bracket_enclosed(s: &[char], i: usize) -> Option<usize> {
    if is_open(s[i]) {
        if let Some(p) = s[i + 1..].iter().rposition(|c| is_close(*c)) {
            return Some(i + 1 + p + 1);
        }
    }
    if s[i] == '"' {
        if let Some(p) = s[i + 1..].iter().rposition(|c| *c == '"') {
            return Some(i + 1 + p + 1);
        }
    }
    None
}

/// `(?<!\p{L})(?:http[s]?|ftp):\/\/`
fn uri_protocol(s: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_letter(s[i - 1]) {
        return None;
    }
    any_word_at(s, i, &["HTTPS://", "HTTP://", "FTP://"])
        .into_iter()
        .max()
}

fn leading_symbols(s: &[char], i: usize) -> Option<usize> {
    (i == 0).then(|| s.iter().take_while(|c| !is_alnum(**c)).count())
}

fn trailing_symbols(s: &[char], i: usize) -> Option<usize> {
    (!is_alnum(s[i]) && s[i..].iter().all(|c| !is_alnum(*c))).then_some(s.len())
}

/// `\P{L}+$`
fn trailing_non_letters(s: &[char], i: usize) -> Option<usize> {
    (!is_letter(s[i]) && s[i..].iter().all(|c| !is_letter(*c))).then_some(s.len())
}

/// `(?<=^|\s)[^\p{L}]+(?=\s|$)`
fn non_letters(s: &[char], i: usize) -> Option<usize> {
    if i > 0 && !s[i - 1].is_whitespace() {
        return None;
    }
    let mut e = i + s[i..].iter().take_while(|c| !is_letter(**c)).count();
    while e > i && e < s.len() && !s[e].is_whitespace() {
        e -= 1;
    }
    (e > i).then_some(e)
}

/// `(?:(?<=^\p{L})|(?<=\P{L}\p{L}))(\.|\/)(?=\p{L}(?:\P{L}|$))`: the dots of
/// "A.B.C".
fn acronym_separator(s: &[char], i: usize) -> Option<usize> {
    if !(s[i] == '.' || s[i] == '/') || i == 0 || !is_letter(s[i - 1]) {
        return None;
    }
    if i >= 2 && is_letter(s[i - 2]) {
        return None;
    }
    if !s.get(i + 1).is_some_and(|c| is_letter(*c)) {
        return None;
    }
    if s.get(i + 2).is_some_and(|c| is_letter(*c)) {
        return None;
    }
    Some(i + 1)
}

/// `\((KB\d+)\)` becomes `KB\d+`.
fn keep_kb_numbers(s: &mut Chars) {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == '(' {
            if let Some(k) = word_at(s, i + 1, "KB") {
                let d = digits_from(s, k);
                if d > k && s.get(d) == Some(&')') {
                    out.extend_from_slice(&s[i + 1..d]);
                    i = d + 1;
                    continue;
                }
            }
        }
        out.push(s[i]);
        i += 1;
    }
    *s = out;
}

const LEGAL_ENTITY_SUFFIXES: &[&str] = &[
    "ab",
    "ad",
    "ag",
    "aps",
    "as",
    "asa",
    "bv",
    "co",
    "cv",
    "doo",
    "ev",
    "ges",
    "gesmbh",
    "gmbh",
    "inc",
    "kg",
    "ks",
    "ps",
    "llc",
    "lp",
    "ltd",
    "ltda",
    "mbh",
    "nv",
    "plc",
    "sl",
    "pty",
    "pvt",
    "sa",
    "sarl",
    "sc",
    "sca",
    "sp",
    "spa",
    "srl",
    "sro",
    "company",
    "corp",
    "corporation",
    "holding",
    "holdings",
    "incorporated",
    "limited",
    "subsidiary",
];

/// Trims, cuts at "@@" and takes off surrounding quotes or parentheses.
fn prepare(text: &str) -> Chars {
    let mut s = text.trim().to_string();
    if let Some(at) = s.get(3..).and_then(|rest| rest.find("@@")) {
        s.truncate(3 + at);
    }
    let mut s: Chars = s.trim().chars().collect();
    while s.len() >= 2
        && ((s[0] == '"' && s[s.len() - 1] == '"') || (s[0] == '(' && s[s.len() - 1] == ')'))
    {
        s = s[1..s.len() - 1].to_vec();
    }
    s
}

/// Splits into words at characters `keep` rejects, leaves out legal-entity
/// suffixes after the first word (or stops at one), and joins the letters
/// and digits in lower case.
fn split_join(s: &[char], keep: impl Fn(char) -> bool, stop_on_suffix: bool) -> String {
    let mut words: Vec<String> = Vec::new();
    for word in s.split(|c| !keep(*c)) {
        if word.is_empty() {
            continue;
        }
        let w: String = word.iter().collect();
        if !words.is_empty() && LEGAL_ENTITY_SUFFIXES.contains(&w.to_lowercase().as_str()) {
            if stop_on_suffix {
                break;
            }
            continue;
        }
        words.push(w);
    }
    words
        .concat()
        .chars()
        .filter(|c| is_alnum(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Normalizes a program's name as winget does.
pub fn normalize_name(text: &str) -> NormalizedName {
    let mut s = prepare(text);
    let arch = remove_arch(&mut s);
    let locale = remove_locale(&mut s);
    keep_kb_numbers(&mut s);
    type Matcher = fn(&[char], usize) -> Option<usize>;
    let rules: [Matcher; 15] = [
        prefix_parens,
        empty_parens,
        quoted_path,
        quoted_path,
        file_path,
        version_letter,
        version_delimited,
        version_word,
        trailing_en,
        non_nested_bracket,
        bracket_enclosed,
        uri_protocol,
        leading_symbols,
        trailing_symbols,
        empty_parens,
    ];
    let mut rounds = 0;
    loop {
        let mut changed = false;
        for rule in rules {
            changed |= remove(&mut s, rule);
        }
        rounds += 1;
        if !changed || rounds > 32 {
            break;
        }
    }
    NormalizedName {
        name: split_join(&s, |c| is_alnum(c) || c == '+' || c == '&', false),
        arch,
        locale,
    }
}

/// Normalizes a publisher's name as winget does.
pub fn normalize_publisher(text: &str) -> String {
    let mut s = prepare(text);
    type Matcher = fn(&[char], usize) -> Option<usize>;
    let rules: [Matcher; 8] = [
        version_delimited,
        version_word,
        non_nested_bracket,
        bracket_enclosed,
        uri_protocol,
        non_letters,
        trailing_non_letters,
        acronym_separator,
    ];
    let mut rounds = 0;
    loop {
        let mut changed = false;
        for rule in rules {
            changed |= remove(&mut s, rule);
        }
        rounds += 1;
        if !changed || rounds > 32 {
            break;
        }
    }
    split_join(&s, is_alnum, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> String {
        normalize_name(s).name
    }

    #[test]
    fn real_uninstall_names() {
        // DisplayName values real installers write, and what winget's
        // index lists for them.
        assert_eq!(name("Notepad++ (64-bit x64)"), "notepad");
        assert_eq!(name("Mozilla Firefox (x64 en-US)"), "mozillafirefox");
        assert_eq!(name("Mozilla Firefox 161.0 (x64 en-US)"), "mozillafirefox");
        assert_eq!(name("VLC media player"), "vlcmediaplayer");
        assert_eq!(name("7-Zip 26.06 (x64)"), "7zip");
        assert_eq!(name("NotepadNext"), "notepadnext");
        assert_eq!(name("LibreOffice 26.8.3.1"), "libreoffice");
        assert_eq!(
            name("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.44.35211"),
            "microsoftvisualcredistributable"
        );
        assert_eq!(name("IrfanView 4.76 (64-bit)"), "irfanview");
    }

    #[test]
    fn architecture_is_kept_apart() {
        let n = normalize_name("Mozilla Firefox (x64 en-US)");
        assert_eq!(n.arch, Some(Arch::X64));
        assert_eq!(n.locale.as_deref(), Some("en-us"));
        assert_eq!(n.with_arch().as_deref(), Some("mozillafirefox(X64)"));
        assert_eq!(normalize_name("Foo (x86)").arch, Some(Arch::X86));
        assert_eq!(normalize_name("Foo 32-bit").arch, Some(Arch::X86));
        assert_eq!(normalize_name("Foo ARM64").arch, Some(Arch::Arm64));
        assert_eq!(normalize_name("Foo x86-64 Edition").arch, Some(Arch::X64));
        // Both: unknown.
        let both = normalize_name("Foo 32/64-bit");
        assert_eq!((both.arch, both.name.as_str()), (None, "foo"));
        assert_eq!(normalize_name("Foo").with_arch(), None);
        // Part of a word or a number is no architecture.
        assert_eq!(normalize_name("Box64").arch, None);
        assert_eq!(name("Box64"), "box64");
    }

    #[test]
    fn versions_go() {
        assert_eq!(name("Foo v1.2.3"), "foo");
        assert_eq!(name("Foo Version 3"), "foo");
        assert_eq!(name("Foo 3.0.24-win64"), "foo");
        assert_eq!(name("Foo build 1234.5"), "foo");
        // Digits after letters too, when delimited.
        assert_eq!(name("PyPy3.11"), "pypy");
        assert_eq!(name("Box64"), "box64");
        // A lone number is part of the name.
        assert_eq!(name("Foo 2"), "foo2");
        assert_eq!(name("Python 3"), "python3");
    }

    #[test]
    fn brackets_paths_and_symbols_go() {
        assert_eq!(name("(Beta) Foo [nightly]"), "foo");
        assert_eq!(name("\"Foo Bar\""), "foobar");
        assert_eq!(name("Foo (C:\\Program Files\\Foo)"), "foo");
        assert_eq!(name("Foo installed at C:\\Tools\\Foo"), "foo");
        assert_eq!(name("Foo ()"), "foo");
        assert_eq!(name("-- Foo --"), "foo");
        assert_eq!(name("Foo EN"), "foo");
        assert_eq!(name("Security Update (KB123456)"), "securityupdatekb123456");
        assert_eq!(name("Foo@@extra"), "foo");
    }

    #[test]
    fn unknown_locales_stay() {
        // "XX-YY" is no locale winget knows.
        assert_eq!(name("Foo XX-YY"), "fooxxyy");
        assert_eq!(normalize_name("Foo de-DE").locale.as_deref(), Some("de-de"));
        // Two of the same language: the language.
        assert_eq!(
            normalize_name("Foo en-US en-GB").locale.as_deref(),
            Some("en")
        );
        assert_eq!(normalize_name("Foo en-US de-DE").locale, None);
    }

    #[test]
    fn legal_suffixes_leave_names() {
        assert_eq!(name("Foo Inc Tool"), "footool");
        // The first word is kept whatever it is.
        assert_eq!(name("Co Pilot"), "copilot");
    }

    #[test]
    fn publishers() {
        assert_eq!(normalize_publisher("Microsoft Corporation"), "microsoft");
        assert_eq!(normalize_publisher("Notepad++ Team"), "notepadteam");
        assert_eq!(normalize_publisher("Igor Pavlov"), "igorpavlov");
        assert_eq!(
            normalize_publisher("The Document Foundation"),
            "thedocumentfoundation"
        );
        assert_eq!(normalize_publisher("VideoLAN"), "videolan");
        assert_eq!(normalize_publisher("Mozilla"), "mozilla");
        // Everything from a legal-entity suffix on goes.
        assert_eq!(normalize_publisher("Foo, Inc. (Europe) Bar"), "foo");
        assert_eq!(normalize_publisher("Foo GmbH 2024"), "foo");
        assert_eq!(normalize_publisher("A.B.C. Software"), "abcsoftware");
        assert_eq!(normalize_publisher("https://example.org"), "exampleorg");
    }

    /// Against winget's real index (`APP_CENTER_INDEX_DB`, the `index.db`
    /// inside source2.msix): a package's own name, normalized here, is
    /// among the names the index lists for it (which winget made from the
    /// same names, or from the registry's).
    #[test]
    #[ignore = "needs APP_CENTER_INDEX_DB"]
    fn agrees_with_the_real_index() {
        let Some(path) = std::env::var_os("APP_CENTER_INDEX_DB") else {
            return;
        };
        let index = crate::index::Index::from_sqlite(&std::fs::read(path).unwrap()).unwrap();
        let (mut tried, mut same, mut misses) = (0, 0, Vec::new());
        for p in index.packages.iter().filter(|p| !p.norm_names.is_empty()) {
            tried += 1;
            let n = normalize_name(&p.name);
            if p.norm_names.contains(&n.name)
                || n.with_arch().is_some_and(|a| p.norm_names.contains(&a))
            {
                same += 1;
            } else if misses.len() < 40 {
                misses.push(format!(
                    "{:?} -> {:?}, index {:?}",
                    p.name, n.name, p.norm_names
                ));
            }
        }
        let rate = same as f64 / tried as f64;
        eprintln!(
            "{same} of {tried} ({:.1}%) agree; some that do not:\n{}",
            rate * 100.0,
            misses.join("\n")
        );
        assert!(rate > 0.8, "{rate}");
    }
}
