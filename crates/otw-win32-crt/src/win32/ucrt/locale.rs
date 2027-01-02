//! The C run-time's locale (setlocale, _wsetlocale) as far as text
//! conversions go: LC_CTYPE says how the narrow functions convert wide
//! text (wcstombs, wcstombs_s, `%ls` in printf, fputwc and fputws on a
//! narrow stream, #782) and narrow text to wide (mbstowcs, mbtowc, `%s`
//! in wprintf, fgetwc on a narrow stream, #785), as Microsoft's C
//! run-time converts it.
//!
//! - The "C" locale, the one a program starts in: a character up to
//!   U+00FF is its byte (Latin-1), any other fails (EILSEQ), without
//!   best fits; a byte is the character of the same number (0x80 is
//!   U+0080, not the euro sign).
//! - A code page locale ("", ".ACP", ".1250", "Polish_Poland.1250",
//!   "pl-PL", ".OCP"): WideCharToMultiByte of the code page with no
//!   flags, so a character it lacks is its best fit (ż as 'z' in 1252);
//!   one with no best fit fails (the run-time checks lpUsedDefaultChar).
//!   A byte is MultiByteToWideChar's character (0xB3 is ł in 1250).
//! - ".UTF8": UTF-8; a lone surrogate fails, so does a bad sequence.
//!
//! A program can also convert in a locale of its own, a `_locale_t` from
//! `_create_locale` (`create`), with the `_l` functions (#796); what they
//! write and answer, character by character, is in `Narrowed`, `first`
//! and their callers in `runtime`, as measured on Windows
//! (`testdata/crtlocale-*.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::unicode;
use core::sync::atomic::{AtomicBool, Ordering};

/// How LC_CTYPE converts wide text to narrow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ctype {
    /// The "C" locale: Latin-1.
    #[default]
    C,
    /// A code page OTW has (1250, 1251, 1252, 1253; the OEM ones 437,
    /// 850, 852, 866; the double-byte ones 932, 936, 949, 950, #915).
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
            match self.bytes_of(unit) {
                Some(of) => bytes.extend(of),
                None => return Err(bytes),
            }
        }
        Ok(bytes)
    }

    /// Wide text as the bytes a narrow stream gets from wide output
    /// (`fwprintf`, #915): each character's byte or best fit; one with
    /// neither is `missing`, or left out when there is none. Also
    /// whether any was.
    pub fn stream_bytes(self, units: &[u16], missing: Option<u8>) -> (Vec<u8>, bool) {
        let mut bytes = Vec::with_capacity(units.len());
        let mut lost = false;
        let mut lose = |bytes: &mut Vec<u8>| {
            bytes.extend(missing);
            lost = true;
        };
        if self == Ctype::Utf8 {
            for decoded in char::decode_utf16(units.iter().copied()) {
                match decoded {
                    Ok(c) => bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                    Err(_) => lose(&mut bytes),
                }
            }
            return (bytes, lost);
        }
        for &unit in units {
            match self.bytes_of(unit) {
                Some(of) => bytes.extend(of),
                None => lose(&mut bytes),
            }
        }
        (bytes, lost)
    }

    /// One unit's bytes (not UTF-8): one, or two in a double-byte code
    /// page (932, 936, 949, 950); None: it does not convert.
    fn bytes_of(self, unit: u16) -> Option<Vec<u8>> {
        match self {
            Ctype::C | Ctype::Utf8 => u8::try_from(unit).ok().map(|byte| vec![byte]),
            Ctype::CodePage(cp) => match unicode::wide_to_multibyte(cp, 0, &[unit], None) {
                Ok((bytes, false)) if !bytes.is_empty() => Some(bytes),
                _ => None,
            },
        }
    }

    /// Whether the locale's code page is a double-byte one.
    pub fn double_byte(self) -> bool {
        matches!(self, Ctype::CodePage(cp) if unicode::dbcs(cp).is_some())
    }

    /// Narrow text in the locale as wide (mbstowcs); Err with the units
    /// of the characters before the first that does not convert (EILSEQ:
    /// only UTF-8 has bytes that do not, a bad or cut-short sequence).
    pub fn widen(self, bytes: &[u8]) -> Result<Vec<u16>, Vec<u16>> {
        let mut units = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            let Some((c, length)) = self.character(&bytes[at..]) else { return Err(units) };
            let mut buffer = [0; 2];
            units.extend_from_slice(c.encode_utf16(&mut buffer));
            at += length;
        }
        Ok(units)
    }

    /// The first character of `bytes` (not empty) and how many bytes it
    /// takes (mbtowc); None: they are no character, or only the start of
    /// one.
    pub fn character(self, bytes: &[u8]) -> Option<(char, usize)> {
        let &first = bytes.first()?;
        match self {
            Ctype::C => Some((char::from(first), 1)),
            Ctype::CodePage(cp) => match unicode::dbcs(cp) {
                // (A double-byte code page: a lead byte and the byte
                // after it; a lead byte alone, or two bytes that are no
                // character, are none, as mbstowcs of "B3 80 E6" in
                // ".932" fails after two characters,
                // testdata/crtlocale-*.txt, #915.)
                Some(table) => {
                    if table.is_lead(first) && bytes.len() < 2 {
                        return None;
                    }
                    let next = table.next(bytes);
                    if !next.valid {
                        return None;
                    }
                    Some((char::from_u32(u32::from(next.unit))?, next.bytes))
                }
                // (A byte the code page has no character for, 1253's
                // 0xAA, 0xD2 and 0xFF, is none: mbstowcs fails there,
                // testdata/crtlocale-dbcs-*.txt, #963.)
                None if unicode::cp_refuses(cp, first) => None,
                None => Some((char::from_u32(u32::from(unicode::cp_unit(cp, first)))?, 1)),
            },
            Ctype::Utf8 => {
                let length = match first {
                    0x00..=0x7F => 1,
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    0xF0..=0xF4 => 4,
                    _ => return None,
                };
                // (from_utf8 refuses overlong forms, surrogates and what
                // is past U+10FFFF.)
                let text = core::str::from_utf8(bytes.get(..length)?).ok()?;
                Some((text.chars().next()?, length))
            }
        }
    }

    /// The unit MultiByteToWideChar without MB_ERR_INVALID_CHARS gives a
    /// byte at the start of `bytes` that is no character of a code
    /// page (1253's 0xAA is U+F8F9, 932's 0xFF U+F8F3): mbtowc and
    /// mbstowcs write it before they fail (#963). None for anything else
    /// (a lead byte cut short, a locale that is no code page).
    pub fn refused_unit(self, bytes: &[u8]) -> Option<u16> {
        let Ctype::CodePage(cp) = self else { return None };
        let &first = bytes.first()?;
        match unicode::dbcs(cp) {
            Some(table) if table.is_lead(first) => None,
            Some(table) => Some(table.next(bytes).unit),
            None => Some(unicode::cp_unit(cp, first)),
        }
    }

    /// Where `widen` stops: the unit of the byte that is no character
    /// (`refused_unit`), if it has one.
    pub fn widen_failure(self, bytes: &[u8]) -> Option<u16> {
        let mut at = 0;
        while at < bytes.len() {
            match self.character(&bytes[at..]) {
                Some((_, length)) => at += length,
                None => return self.refused_unit(&bytes[at..]),
            }
        }
        None
    }

    /// What wcstombs writes of `units` (no terminator among them) into
    /// room for `most` bytes (`usize::MAX` to count only), and whether
    /// it fails:
    /// - "C": byte by byte until the room is used; a character past
    ///   U+00FF before that fails, what came before it written.
    /// - a code page: every character, '?' for one without a byte or a
    ///   best fit, cut at the room; it fails when such a character is
    ///   among those written.
    /// - UTF-8: whole characters only; a lone surrogate before the room
    ///   is used fails, what came before it written.
    ///
    /// The terminator follows when there is room for it.
    pub fn narrowed(self, units: &[u16], most: usize) -> Narrowed {
        let mut bytes = Vec::new();
        match self {
            Ctype::C => {
                for &unit in units {
                    if bytes.len() == most {
                        return Narrowed { bytes, terminated: false, failed: false };
                    }
                    match u8::try_from(unit) {
                        Ok(byte) => bytes.push(byte),
                        Err(_) => return Narrowed { bytes, terminated: false, failed: true },
                    }
                }
            }
            Ctype::CodePage(_) => {
                let mut failed = false;
                for &unit in units {
                    if bytes.len() == most {
                        return Narrowed { bytes, terminated: false, failed };
                    }
                    match self.bytes_of(unit) {
                        // (A character of two bytes with room for one:
                        // nothing of it is written, "wcstombs_l
                        // loc=.932 ... n=1 => ret=0", #963.)
                        Some(of) if bytes.len() + of.len() > most => return Narrowed { bytes, terminated: false, failed },
                        Some(of) => bytes.extend(of),
                        None => {
                            bytes.push(b'?');
                            failed = true;
                        }
                    }
                }
                return Narrowed { terminated: bytes.len() < most, bytes, failed };
            }
            Ctype::Utf8 => {
                for decoded in char::decode_utf16(units.iter().copied()) {
                    if bytes.len() == most {
                        return Narrowed { bytes, terminated: false, failed: false };
                    }
                    let Ok(c) = decoded else { return Narrowed { bytes, terminated: false, failed: true } };
                    if bytes.len() + c.len_utf8() > most {
                        return Narrowed { bytes, terminated: false, failed: false };
                    }
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
                }
            }
        }
        Narrowed { terminated: bytes.len() < most, bytes, failed: false }
    }

    /// What mbtowc and mblen make of the bytes at hand (`bytes`: up to
    /// the count they were given, not empty, not starting with the
    /// terminator).
    pub fn first(self, bytes: &[u8]) -> First {
        if self != Ctype::Utf8 {
            return match self.character(bytes) {
                Some((c, length)) => First::Character(c, length),
                None => First::Invalid,
            };
        }
        let length = match bytes[0] {
            0x00..=0x7F => 1,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return First::Invalid,
        };
        if bytes.len() < length {
            // (Continuation bytes so far: the rest may still come.)
            return if bytes[1..].iter().all(|b| b & 0xC0 == 0x80) { First::Incomplete } else { First::Invalid };
        }
        match self.character(bytes) {
            Some((c, length)) => First::Character(c, length),
            None => First::Invalid,
        }
    }

    /// How many characters the bytes are (_mbstrlen), looking at no more
    /// than `most` bytes (_mbstrnlen); None: a byte among them is no
    /// character (EILSEQ; UTF-8 and the double-byte code pages).
    ///
    /// In a double-byte code page (#963, testdata/crtlocale-dbcs-*.txt)
    /// the first `most` bytes are checked, a lead byte they cut short
    /// being none ("mbstrnlen_l loc=.932 src=928661 n=1 => ret=-1"), and
    /// a string as long as `most` or longer is `most`, whatever its
    /// characters (n=2 and n=3 of that string: 2 and 3).
    pub fn characters(self, bytes: &[u8], most: usize) -> Option<usize> {
        if self != Ctype::Utf8 && !self.double_byte() {
            return Some(bytes.len().min(most));
        }
        if let (Ctype::CodePage(cp), true) = (self, most != usize::MAX) {
            let table = unicode::dbcs(cp)?;
            let span = &bytes[..bytes.len().min(most)];
            if !table.to_wide(span).1 {
                return None;
            }
            if bytes.len() >= most {
                return Some(most);
            }
        }
        let (mut at, mut count) = (0, 0);
        while at < bytes.len() && at < most {
            let (_, length) = self.character(&bytes[at..])?;
            at += length;
            count += 1;
        }
        Some(count)
    }

    /// One character as wctomb writes it: its bytes, or what is left in
    /// the buffer when it has none (EILSEQ): a zero in "C", the code
    /// page's '?'.
    pub fn one(self, unit: u16) -> Result<Vec<u8>, Vec<u8>> {
        match self {
            Ctype::C => u8::try_from(unit).map(|b| vec![b]).map_err(|_| vec![0]),
            Ctype::CodePage(_) => self.bytes_of(unit).ok_or_else(|| vec![b'?']),
            Ctype::Utf8 => self.narrow(&[unit]).map_err(|_| Vec::new()),
        }
    }

    /// The most bytes a character takes (MB_CUR_MAX).
    pub fn max_bytes(self) -> u32 {
        // (".932": "mb_cur_max=2", testdata/crtlocale-ucrtbase.txt.)
        if self == Ctype::Utf8 {
            4
        } else if self.double_byte() {
            2
        } else {
            1
        }
    }
}

/// What `Ctype::narrowed` wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Narrowed {
    pub bytes: Vec<u8>,
    /// A terminator follows the bytes.
    pub terminated: bool,
    /// A character did not convert (-1 and EILSEQ).
    pub failed: bool,
}

/// What the bytes at hand start with (`Ctype::first`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// A character and how many bytes it takes.
    Character(char, usize),
    /// The start of one that needs more bytes than there are: -1, errno
    /// left alone.
    Incomplete,
    /// No character: -1 and EILSEQ.
    Invalid,
}

/// _create_locale(category, name): how the locale made converts. A
/// locale of one category has the others as in "C", so only LC_ALL and
/// LC_CTYPE change the conversions. None: a category or a name it does
/// not take (NULL comes back).
pub fn create(category: u32, name: &str) -> Option<Ctype> {
    made(category, name).map(|made| made.ctype())
}

/// The locales of a `_locale_t` `_create_locale(category, name)` makes.
pub fn made(category: u32, name: &str) -> Option<Locales> {
    // (".65001" is UTF-8 as ".UTF8" is.)
    let name = match name.rsplit_once('.') {
        Some((language, "65001")) => format!("{language}.utf8"),
        _ => name.to_string(),
    };
    let mut made = Locales::default();
    made.set(category, Some(&name))?;
    Some(made)
}

/// Whether MSVCRT.DLL's `setlocale` and `_create_locale` take a name the
/// UCRT's do: MSVCRT knows no UTF-8, no "pl-PL" names, and a language
/// without its country only by itself ("Polish", not "Polish.1250",
/// "Polish.ACP" or "Polish.OCP"; "Polish_Poland.OCP" it takes).
pub fn msvcrt_takes(name: &str) -> bool {
    if name.contains('=') {
        return name
            .split(';')
            .filter(|part| !part.is_empty())
            .all(|part| part.split_once('=').is_none_or(|(_, value)| !value.contains('=') && msvcrt_takes(value)));
    }
    // (The names #2924 measured for the UCRT alone: MSVCRT keeps refusing
    // them, as it did. Nor does it know two letters alone, but "uk".)
    let whole_language = name.rsplit_once('.').map_or(name, |(language, _)| language);
    if (whole_language.len() == 2 && !whole_language.eq_ignore_ascii_case("uk"))
        || iso_shaped(whole_language) || whole_language.eq_ignore_ascii_case("eng") || whole_language.contains("United Kingdom") {
        return false;
    }
    let Some((language, code_page)) = name.rsplit_once('.') else {
        return !name.contains('-');
    };
    let code_page = code_page.to_ascii_lowercase();
    !(language.contains('-')
        || matches!(code_page.as_str(), "utf8" | "utf-8" | "65001")
        || (!language.is_empty() && !language.contains('_')))
}

/// The categories, LC_COLLATE (1) to LC_TIME (5); LC_ALL is 0.
const CATEGORIES: [&str; 5] = ["LC_COLLATE", "LC_CTYPE", "LC_MONETARY", "LC_NUMERIC", "LC_TIME"];
const LC_CTYPE: usize = 2;
const LC_NUMERIC: usize = 4;

/// The locale of each category, by the name setlocale gives back.
#[derive(Clone, Debug)]
pub struct Locales {
    names: [String; 5],
    ctype: Ctype,
    numeric: Numeric,
}

impl Default for Locales {
    fn default() -> Self {
        Self { names: core::array::from_fn(|_| "C".to_string()), ctype: Ctype::C, numeric: Numeric::C }
    }
}

/// Languages setlocale knows by their English names, their countries,
/// their ISO codes and their LANGIDs (which give their code pages).
const LANGUAGES: &[(&str, &str, &str, u32)] = &[
    ("English", "United States", "en-US", 0x0409),
    // (#2924: "English_United Kingdom.1252", "en_GB", "en-GB" and "eng".)
    ("English", "United Kingdom", "en-GB", 0x0809),
    ("Polish", "Poland", "pl-PL", 0x0415),
    ("Russian", "Russia", "ru-RU", 0x0419),
    ("German", "Germany", "de-DE", 0x0407),
    ("French", "France", "fr-FR", 0x040C),
    ("Czech", "Czechia", "cs-CZ", 0x0405),
    ("Ukrainian", "Ukraine", "uk-UA", 0x0422),
    // (#963: "Japanese_Japan.932", "ja-JP" and "Greek_Greece.1253" in
    // the UCRT, testdata/crtlocale-dbcs-*.txt.)
    ("Japanese", "Japan", "ja-JP", 0x0411),
    ("Greek", "Greece", "el-GR", 0x0408),
];

/// How a locale's numbers are written (localeconv's decimal point and
/// separators).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Numeric {
    /// An ASCII character, the same narrow and wide.
    pub decimal: u8,
    /// The wide thousands separator, 0 for none.
    pub thousands: u16,
    /// The size of the groups of digits (repeated).
    pub grouping: u8,
}

impl Numeric {
    /// The "C" locale's: a point and nothing else.
    pub const C: Numeric = Numeric { decimal: b'.', thousands: 0, grouping: 0 };

    /// localeconv's narrow thousands separator, in LC_CTYPE's conversion
    /// whatever named the numbers: a no-break space is A0 in "C" and 1250,
    /// FF in 852 and C2 A0 in UTF-8.
    pub fn thousands_bytes(self, ctype: Ctype) -> Vec<u8> {
        match self.thousands {
            0 => Vec::new(),
            unit => ctype.narrow(&[unit]).unwrap_or_default(),
        }
    }
}

impl Default for Numeric {
    fn default() -> Self {
        Numeric::C
    }
}

/// Set once any locale with a decimal point of its own was made, in any
/// program: until then no number's reader or writer looks a locale up.
static COMMA: AtomicBool = AtomicBool::new(false);

/// Whether a decimal point other than '.' can be in force anywhere.
pub fn comma_chosen() -> bool {
    COMMA.load(Ordering::Relaxed)
}

/// The numbers of the locales measured on Windows (#2924, the UCRT's
/// localeconv for each name): en-US, en-GB, ja-JP a point and a comma in
/// threes; pl-PL, fr-FR, ru-RU, cs-CZ and uk-UA a comma and a no-break
/// space (Server 2025 gives fr-FR's wide one as U+202F, Server 2022 as
/// U+00A0, kept here); de-DE and el-GR a comma and a point.
fn numeric_of(iso: &str) -> Numeric {
    let (decimal, thousands) = match iso {
        "en-US" | "en-GB" | "ja-JP" => (b'.', b',' as u16),
        "pl-PL" | "fr-FR" | "ru-RU" | "cs-CZ" | "uk-UA" => (b',', 0xA0),
        "de-DE" | "el-GR" => (b',', b'.' as u16),
        _ => return Numeric::C,
    };
    Numeric { decimal, thousands, grouping: 3 }
}

/// Whether `language` (in small letters) is the two letters of `iso`
/// that setlocale takes alone: "pl", "de". "uk" is the United Kingdom,
/// not Ukraine (#2924).
fn short_name_of(language: &str, iso: &str) -> bool {
    match language {
        "uk" => iso == "en-GB",
        _ => language == &iso[..2],
    }
}

/// Whether a language is written as ISO gives it: "en-GB" or "en_GB"
/// (#2924).
fn iso_shaped(language: &str) -> bool {
    let b = language.as_bytes();
    b.len() == 5 && b[..2].iter().all(u8::is_ascii_alphabetic) && (b[2] == b'-' || b[2] == b'_') && b[3..].iter().all(u8::is_ascii_alphabetic)
}

/// A locale name as setlocale takes it: the name it gives back, how it
/// converts and its numbers; None: a name it does not know (setlocale
/// gives NULL).
pub fn parse(name: &str) -> Option<(String, Ctype, Numeric)> {
    if name == "C" {
        return Some(("C".into(), Ctype::C, Numeric::C));
    }
    let (language, code_page) = match name.rsplit_once('.') {
        Some((language, code_page)) => (language, Some(code_page)),
        None => (name, None),
    };
    // (#2924: an ISO name ("en_GB", "pl-PL") takes no numeric code page,
    // and is given back as it was typed, with "" or UTF-8 after it.)
    let lowered = language.to_ascii_lowercase();
    // (The two letters alone, "pl", are an ISO name too.)
    let iso_form = iso_shaped(language) || (language.len() == 2 && LANGUAGES.iter().any(|l| short_name_of(&lowered, l.2)) && lowered != "uk");
    if iso_form && code_page.is_some_and(|c| c.parse::<u32>().is_ok()) {
        return None;
    }
    let as_typed = iso_form && matches!(code_page.map(str::to_ascii_lowercase).as_deref(), None | Some("" | "utf8" | "utf-8"));
    // (The user's language for "" and ".ACP": English (United States).)
    let (english, country, iso, langid) = if language.is_empty() {
        LANGUAGES[0]
    } else {
        let lower = language.to_ascii_lowercase();
        let iso_lower = lower.replace('_', "-");
        let found = LANGUAGES.iter().find(|(english, country, iso, _)| {
            let english = english.to_ascii_lowercase();
            lower == english
                || lower == format!("{english}_{}", country.to_ascii_lowercase())
                || iso_lower == iso.to_ascii_lowercase()
                || short_name_of(&lower, iso)
                || (lower == "eng" && *iso == "en-GB")
        })?;
        *found
    };
    let default = Ctype::CodePage(match langid {
        0x0411 => 932,
        0x0408 => 1253,
        _ => unicode::code_page_of_language(langid),
    });
    let ctype = match code_page.map(str::to_ascii_lowercase).as_deref() {
        // (Japanese's code page is 932, Greek's 1253; their OEM ones,
        // 932 and 737, OTW does not take here.)
        None | Some("acp") => default,
        Some("") if iso_form => default,
        Some("ocp") if matches!(langid, 0x0411 | 0x0408) => return None,
        Some("ocp") => Ctype::CodePage(unicode::oem_code_page_of_language(langid)),
        Some("utf8" | "utf-8" | "65001") => Ctype::Utf8,
        Some(number) => Ctype::CodePage(number.parse().ok()?),
    };
    match ctype {
        Ctype::CodePage(1250 | 1251 | 1252 | 1253 | 437 | 850 | 852 | 866 | 932 | 936 | 949 | 950) | Ctype::Utf8 => {}
        _ => return None,
    }
    let suffix = match ctype {
        Ctype::CodePage(cp) => cp.to_string(),
        _ => "utf8".into(),
    };
    // A name like "pl-PL" comes back as it was given (with its code
    // page as given if it has one), the others in Windows' long form.
    let text = if as_typed {
        match code_page {
            Some(given) => format!("{language}.{given}"),
            None => language.to_string(),
        }
    } else if iso_form {
        format!("{language}.{suffix}")
    } else {
        format!("{english}_{country}.{suffix}")
    };
    Some((text, ctype, numeric_of(iso)))
}

/// The LANGID of the language a locale's name (as setlocale gives it
/// back) is of; None for "C".
pub fn langid_of(name: &str) -> Option<u32> {
    let language = name.split(['_', '.']).next()?;
    let whole = name.split('.').next()?.replace('_', "-");
    let short = language.to_ascii_lowercase();
    LANGUAGES
        .iter()
        .find(|(english, _, iso, _)| language.eq_ignore_ascii_case(english) || whole.eq_ignore_ascii_case(iso))
        .or_else(|| LANGUAGES.iter().find(|l| short_name_of(&short, l.2)))
        .map(|l| l.3)
}

impl Locales {
    /// The categories' names, LC_COLLATE to LC_TIME.
    pub fn names(&self) -> &[String; 5] {
        &self.names
    }

    /// How LC_CTYPE converts.
    pub fn ctype(&self) -> Ctype {
        self.ctype
    }

    /// How LC_NUMERIC writes its numbers (localeconv).
    pub fn numeric(&self) -> Numeric {
        self.numeric
    }

    /// LC_TIME's locale name (`_Gettnames`, `_Getdays`, `strftime`, #2604).
    pub fn time(&self) -> &str {
        &self.names[4]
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
        let (name, ctype, numeric) = parse(locale)?;
        let range = if category == 0 { 0..5 } else { category as usize - 1..category as usize };
        for index in range {
            self.names[index] = name.clone();
            if index == LC_CTYPE - 1 {
                self.ctype = ctype;
            }
            if index == LC_NUMERIC - 1 {
                self.numeric = numeric;
                if numeric.decimal != b'.' {
                    COMMA.store(true, Ordering::Relaxed);
                }
            }
        }
        Some(self.name(category))
    }

    /// setlocale(category, NULL): a `category` of 0 to 5.
    pub(super) fn name(&self, category: u32) -> String {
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

    /// #785: narrow to wide in the locale.
    #[test]
    fn narrow_text_widens_in_the_locale() {
        // "C": the byte's own number, not Windows-1252's euro.
        assert_eq!(Ctype::C.widen(b"a\x80\xE9"), Ok(vec![0x61, 0x80, 0xE9]));
        assert_eq!(Ctype::CodePage(1252).widen(b"\x80"), Ok(vec![0x20AC]));
        assert_eq!(Ctype::CodePage(1250).widen(b"\xB3"), Ok(vec![0x0142]));
        assert_eq!(Ctype::CodePage(437).widen(b"\x82\xC9"), Ok(vec![0x00E9, 0x2554]));
        assert_eq!(Ctype::Utf8.widen("ż😀".as_bytes()), Ok(wide("ż😀")));
        // A stray continuation byte, a sequence cut short, an overlong one.
        assert_eq!(Ctype::Utf8.widen(b"a\x80"), Err(vec![0x61]));
        assert_eq!(Ctype::Utf8.widen(b"\xC5"), Err(vec![]));
        assert_eq!(Ctype::Utf8.widen(b"\xC0\xAF"), Err(vec![]));
        assert_eq!(Ctype::Utf8.character("żx".as_bytes()), Some(('ż', 2)));
        assert_eq!(Ctype::C.character(b"\xFF"), Some(('\u{FF}', 1)));
        assert_eq!(Ctype::Utf8.character(b""), None);
    }

    /// #915: locales of the code pages 932 (double-byte) and 1253, as
    /// far as Windows was asked (testdata/crtlocale-*.txt: `create
    /// name=".932" => made mb_cur_max=2 widen=-1 units=0000,0080,cccc
    /// errno=42` and `name=".1253" => made mb_cur_max=1 widen=3
    /// units=00b3,20ac,03b6` of the bytes B3 80 E6); the other
    /// conversions are WideCharToMultiByte's and MultiByteToWideChar's
    /// of the code page.
    #[test]
    fn locales_of_a_double_byte_code_page_and_of_1253() {
        let japanese = create(0, ".932").unwrap();
        assert_eq!(japanese, Ctype::CodePage(932));
        assert!(japanese.double_byte());
        assert_eq!(japanese.max_bytes(), 2);
        // B3 and 80 are characters, the lead byte E6 with nothing after
        // it is none.
        assert_eq!(japanese.widen(b"\xB3\x80\xE6"), Err(vec![0xFF73, 0x80]));
        assert_eq!(japanese.widen(b"A\x82\xA0\xB1"), Ok(vec![0x41, 0x3042, 0xFF71]));
        assert_eq!(japanese.widen(b"\x82A"), Err(vec![]));
        assert_eq!(japanese.character(b"\x82\xA0A"), Some(('あ', 2)));
        assert_eq!(japanese.first(b"\x82"), First::Invalid);
        assert_eq!(japanese.characters(b"A\x82\xA0\xB1", usize::MAX), Some(3));
        assert_eq!(japanese.narrow(&wide("Aあｱ")), Ok(b"A\x82\xA0\xB1".to_vec()));
        assert_eq!(japanese.narrow(&wide("A가")), Err(b"A".to_vec()));
        assert_eq!(japanese.one(0x3042), Ok(vec![0x82, 0xA0]));
        assert_eq!(japanese.narrowed(&wide("Aあ"), 2), Narrowed { bytes: b"A".to_vec(), terminated: false, failed: false });
        assert_eq!(japanese.narrowed(&wide("Aあ"), 8), Narrowed { bytes: b"A\x82\xA0".to_vec(), terminated: true, failed: false });
        for (name, cp) in [(".936", 936), (".949", 949), (".950", 950)] {
            assert_eq!(create(0, name), Some(Ctype::CodePage(cp)));
        }
        let greek = create(0, ".1253").unwrap();
        assert_eq!((greek, greek.max_bytes(), greek.double_byte()), (Ctype::CodePage(1253), 1, false));
        assert_eq!(greek.widen(b"\xB3\x80\xE6"), Ok(vec![0xB3, 0x20AC, 0x3B6]));
        assert_eq!(greek.narrow(&wide("ζ€")), Ok(b"\xE6\x80".to_vec()));
        assert!(Locales::default().set(0, Some(".932")).is_some());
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
        // The OEM code page of the language (#787).
        assert_eq!(l.set(0, Some("Polish.OCP")).as_deref(), Some("Polish_Poland.852"));
        assert_eq!(l.ctype(), Ctype::CodePage(852));
        assert_eq!(l.set(0, Some("Russian.OCP")).as_deref(), Some("Russian_Russia.866"));
        assert_eq!(l.set(0, Some("German.OCP")).as_deref(), Some("German_Germany.850"));
        assert_eq!(l.set(0, Some(".850")).as_deref(), Some("English_United States.850"));
        assert_eq!(l.set(0, Some(".UTF8")).as_deref(), Some("English_United States.utf8"));
        assert_eq!(l.ctype(), Ctype::Utf8);
        assert_eq!(l.set(0, Some("Polish")).as_deref(), Some("Polish_Poland.1250"));
        assert_eq!(l.set(0, Some("russian_russia.1251")).as_deref(), Some("Russian_Russia.1251"));
        assert_eq!(l.set(0, Some("pl-PL")).as_deref(), Some("pl-PL"));
        assert_eq!(l.ctype(), Ctype::CodePage(1250));
        // Not known: NULL, nothing changed.
        assert_eq!(l.set(0, Some("Klingon")), None);
        assert_eq!(l.set(0, Some(".12345")), None);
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
        assert!(msvcrt_takes(&all));
        assert!(!msvcrt_takes("LC_COLLATE=C;LC_CTYPE=.UTF8;LC_MONETARY=C;LC_NUMERIC=C;LC_TIME=C"));
        assert!(!msvcrt_takes("LC_COLLATE=C;LC_CTYPE=en-US;LC_MONETARY=C;LC_NUMERIC=C;LC_TIME=C"));
    }
}
