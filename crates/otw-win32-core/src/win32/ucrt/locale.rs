//! The C run-time's locale (setlocale, _wsetlocale) as far as text
//! conversions go: LC_CTYPE says how the narrow functions convert wide
//! text (wcstombs, wcstombs_s, `%ls` in printf, fputwc and fputws on a
//! narrow stream), as Microsoft's C run-time converts it (#782).
//!
//! - The "C" locale, the one a program starts in: a character up to
//!   U+00FF is its byte (Latin-1), any other fails (EILSEQ), without
//!   best fits.
//! - A code page locale ("", ".ACP", ".1250", "Polish_Poland.1250",
//!   "pl-PL"): WideCharToMultiByte of the code page with no flags, so a
//!   character it lacks is its best fit (ż as 'z' in 1252); one with no
//!   best fit fails (the run-time checks lpUsedDefaultChar).
//! - ".UTF8": UTF-8; a lone surrogate fails.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::unicode;

/// How LC_CTYPE converts wide text to narrow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ctype {
    /// The "C" locale: Latin-1.
    #[default]
    C,
    /// A code page OTW has (1250, 1251, 1252; 437, 850 as a console's).
    CodePage(u32),
    /// ".UTF8".
    Utf8,
}

impl Ctype {
    /// Wide text as the locale's bytes; Err with the bytes of the
    /// characters before the first that does not convert (EILSEQ).
    pub fn narrow(self, units: &[u16]) -> Result<Vec<u8>, Vec<u8>> {
        let mut bytes = Vec::with_capacity(units.len());
        if self == Ctype::Utf8 {
            for decoded in char::decode_utf16(units.iter().copied()) {
                let Ok(c) = decoded else { return Err(bytes) };
                let mut buffer = [0; 4];
                bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
            return Ok(bytes);
        }
        for &unit in units {
            match self.byte(unit) {
                Some(byte) => bytes.push(byte),
                None => return Err(bytes),
            }
        }
        Ok(bytes)
    }

    /// One unit's byte (not UTF-8), None: it does not convert.
    fn byte(self, unit: u16) -> Option<u8> {
        match self {
            Ctype::C | Ctype::Utf8 => u8::try_from(unit).ok(),
            Ctype::CodePage(cp @ (437 | 850)) => {
                let byte = crate::win32::console::codepage::encode_unit(cp, unit);
                (byte != b'?' || unit == u16::from(b'?')).then_some(byte)
            }
            Ctype::CodePage(cp) => match unicode::wide_to_multibyte(cp, 0, &[unit], None) {
                Ok((bytes, false)) => bytes.first().copied(),
                _ => None,
            },
        }
    }

    /// The most bytes a character takes (MB_CUR_MAX).
    pub fn max_bytes(self) -> u32 {
        if self == Ctype::Utf8 { 4 } else { 1 }
    }
}

/// The categories, LC_COLLATE (1) to LC_TIME (5); LC_ALL is 0.
const CATEGORIES: [&str; 5] = ["LC_COLLATE", "LC_CTYPE", "LC_MONETARY", "LC_NUMERIC", "LC_TIME"];
const LC_CTYPE: usize = 2;

/// The locale of each category, by the name setlocale gives back.
#[derive(Clone, Debug)]
pub struct Locales {
    names: [String; 5],
    ctype: Ctype,
}

impl Default for Locales {
    fn default() -> Self {
        Self { names: core::array::from_fn(|_| "C".to_string()), ctype: Ctype::C }
    }
}

/// Languages setlocale knows by their English names, their countries,
/// their ISO codes and their ANSI code pages.
const LANGUAGES: &[(&str, &str, &str, u32)] = &[
    ("English", "United States", "en-US", 1252),
    ("Polish", "Poland", "pl-PL", 1250),
    ("Russian", "Russia", "ru-RU", 1251),
    ("German", "Germany", "de-DE", 1252),
    ("French", "France", "fr-FR", 1252),
    ("Czech", "Czechia", "cs-CZ", 1250),
    ("Ukrainian", "Ukraine", "uk-UA", 1251),
];

/// A locale name as setlocale takes it: the name it gives back and how
/// it converts; None: a name it does not know (setlocale gives NULL).
pub fn parse(name: &str) -> Option<(String, Ctype)> {
    if name == "C" {
        return Some(("C".into(), Ctype::C));
    }
    let (language, code_page) = match name.rsplit_once('.') {
        Some((language, code_page)) => (language, Some(code_page)),
        None => (name, None),
    };
    // (The user's language for "" and ".ACP": English (United States).)
    let (english, country, _, default) = if language.is_empty() {
        LANGUAGES[0]
    } else {
        let lower = language.to_ascii_lowercase();
        let found = LANGUAGES.iter().find(|(english, country, iso, _)| {
            let english = english.to_ascii_lowercase();
            lower == english
                || lower == format!("{english}_{}", country.to_ascii_lowercase())
                || lower == iso.to_ascii_lowercase()
                || lower == iso[..2]
        })?;
        *found
    };
    let ctype = match code_page.map(str::to_ascii_lowercase).as_deref() {
        None | Some("acp") => Ctype::CodePage(default),
        Some("ocp") => Ctype::CodePage(match default {
            1250 => 852,
            1251 => 866,
            _ => 437,
        }),
        Some("utf8" | "utf-8") => Ctype::Utf8,
        Some(number) => Ctype::CodePage(number.parse().ok()?),
    };
    match ctype {
        Ctype::CodePage(1250 | 1251 | 1252 | 437 | 850) | Ctype::Utf8 => {}
        _ => return None,
    }
    let suffix = match ctype {
        Ctype::CodePage(cp) => cp.to_string(),
        _ => "utf8".into(),
    };
    // A name like "pl-PL" comes back as it was given (with ".utf8" if
    // asked for), the others in Windows' long form.
    let given_iso = !language.is_empty() && language.contains('-');
    let text = if given_iso {
        match code_page {
            Some(_) => format!("{language}.{suffix}"),
            None => language.to_string(),
        }
    } else {
        format!("{english}_{country}.{suffix}")
    };
    Some((text, ctype))
}

impl Locales {
    /// How LC_CTYPE converts.
    pub fn ctype(&self) -> Ctype {
        self.ctype
    }

    /// setlocale(category, locale): the locale's name, or the category's
    /// with no `locale` (LC_ALL: the one name, or each category's as
    /// "LC_COLLATE=...;LC_CTYPE=...;..."). None: a category or name it
    /// does not take, nothing changed.
    pub fn set(&mut self, category: u32, locale: Option<&str>) -> Option<String> {
        if category > 5 {
            return None;
        }
        let Some(locale) = locale else {
            return Some(self.name(category));
        };
        if category == 0 && locale.contains('=') {
            // A name LC_ALL gave back: each category's.
            let mut next = self.clone();
            for part in locale.split(';').filter(|p| !p.is_empty()) {
                let (key, value) = part.split_once('=')?;
                let index = CATEGORIES.iter().position(|c| *c == key)?;
                next.set(index as u32 + 1, Some(value))?;
            }
            *self = next;
            return Some(self.name(0));
        }
        let (name, ctype) = parse(locale)?;
        let range = if category == 0 { 0..5 } else { category as usize - 1..category as usize };
        for index in range {
            self.names[index] = name.clone();
            if index == LC_CTYPE - 1 {
                self.ctype = ctype;
            }
        }
        Some(self.name(category))
    }

    fn name(&self, category: u32) -> String {
        if category != 0 {
            return self.names[category as usize - 1].clone();
        }
        if self.names.iter().all(|n| *n == self.names[0]) {
            return self.names[0].clone();
        }
        CATEGORIES.iter().zip(&self.names).map(|(c, n)| format!("{c}={n}")).collect::<Vec<_>>().join(";")
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn the_c_locale_passes_latin_1_and_fails_past_it() {
        assert_eq!(Ctype::C.narrow(&wide("caf\u{E9}")), Ok(b"caf\xE9".to_vec()));
        // Not Windows-1252's euro: U+0080 is 0x80, € fails.
        assert_eq!(Ctype::C.narrow(&[0x80]), Ok(vec![0x80]));
        assert_eq!(Ctype::C.narrow(&wide("a\u{20AC}")), Err(b"a".to_vec()));
        // No best fits: ż fails, after "Za".
        assert_eq!(Ctype::C.narrow(&wide("Za\u{17C}\u{F3}\u{142}\u{107}")), Err(b"Za".to_vec()));
    }

    #[test]
    fn a_code_page_locale_best_fits_and_fails_only_without_one() {
        let acp = Ctype::CodePage(1252);
        assert_eq!(acp.narrow(&wide("Za\u{17C}\u{F3}\u{142}\u{107}")), Ok(b"Zaz\xF3lc".to_vec()));
        assert_eq!(acp.narrow(&wide("\u{20AC}")), Ok(vec![0x80]));
        // Cyrillic has no best fit in 1252.
        assert_eq!(acp.narrow(&wide("a\u{436}")), Err(b"a".to_vec()));
        assert_eq!(acp.narrow(&wide("?")), Ok(b"?".to_vec()), "a '?' given is no failure");
        assert_eq!(Ctype::CodePage(1250).narrow(&wide("\u{17B}\u{F3}\u{142}w")), Ok(b"\xAF\xF3\xB3w".to_vec()));
        assert_eq!(Ctype::CodePage(1251).narrow(&wide("\u{436}")), Ok(vec![0xE6]));
        assert_eq!(Ctype::CodePage(437).narrow(&wide("\u{E9}")), Ok(vec![0x82]));
        assert_eq!(Ctype::Utf8.narrow(&wide("\u{17C}")), Ok("\u{17C}".as_bytes().to_vec()));
        assert_eq!(Ctype::Utf8.narrow(&[b'a' as u16, 0xD800]), Err(b"a".to_vec()));
        assert_eq!(Ctype::Utf8.max_bytes(), 4);
        assert_eq!(acp.max_bytes(), 1);
    }

    #[test]
    fn setlocale_names_as_the_microsoft_run_time_gives_them() {
        let mut l = Locales::default();
        assert_eq!(l.ctype(), Ctype::C);
        assert_eq!(l.set(0, None).as_deref(), Some("C"));
        assert_eq!(l.set(0, Some("")).as_deref(), Some("English_United States.1252"));
        assert_eq!(l.ctype(), Ctype::CodePage(1252));
        assert_eq!(l.set(0, Some(".ACP")).as_deref(), Some("English_United States.1252"));
        assert_eq!(l.set(0, Some(".1250")).as_deref(), Some("English_United States.1250"));
        assert_eq!(l.ctype(), Ctype::CodePage(1250));
        assert_eq!(l.set(0, Some(".OCP")).as_deref(), Some("English_United States.437"));
        assert_eq!(l.set(0, Some(".UTF8")).as_deref(), Some("English_United States.utf8"));
        assert_eq!(l.ctype(), Ctype::Utf8);
        assert_eq!(l.set(0, Some("Polish")).as_deref(), Some("Polish_Poland.1250"));
        assert_eq!(l.set(0, Some("russian_russia.1251")).as_deref(), Some("Russian_Russia.1251"));
        assert_eq!(l.set(0, Some("pl-PL")).as_deref(), Some("pl-PL"));
        assert_eq!(l.ctype(), Ctype::CodePage(1250));
        // Not known: NULL, nothing changed.
        assert_eq!(l.set(0, Some("Klingon")), None);
        assert_eq!(l.set(0, Some(".932")), None);
        assert_eq!(l.set(9, Some("C")), None);
        assert_eq!(l.set(0, None).as_deref(), Some("pl-PL"));
        // One category: LC_ALL tells each.
        assert_eq!(l.set(0, Some("C")).as_deref(), Some("C"));
        assert_eq!(l.set(2, Some("")).as_deref(), Some("English_United States.1252"));
        assert_eq!(l.ctype(), Ctype::CodePage(1252));
        let all = l.set(0, None).unwrap();
        assert_eq!(all, "LC_COLLATE=C;LC_CTYPE=English_United States.1252;LC_MONETARY=C;LC_NUMERIC=C;LC_TIME=C");
        // LC_NUMERIC leaves the conversions be.
        assert_eq!(l.set(4, Some(".1251")).as_deref(), Some("English_United States.1251"));
        assert_eq!(l.ctype(), Ctype::CodePage(1252));
        // What LC_ALL gave back puts it all back.
        l.set(0, Some("C"));
        assert_eq!(l.set(0, Some(&all)).as_deref(), Some(all.as_str()));
        assert_eq!(l.ctype(), Ctype::CodePage(1252));
    }
}
