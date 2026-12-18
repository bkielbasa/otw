//! Font linking: the fonts a character comes from when the font asked for
//! has no glyph for it. Windows fills such characters from linked fonts:
//! GDI from `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\FontLink\
//! SystemLink` (a list of "FILE,Family" per face name), DirectWrite from
//! IDWriteFontFallback (`IDWriteFactory2::GetSystemFontFallback`). So
//! "Segoe UI" text with Chinese in it, or a Japanese UI in "MS Gothic"
//! with Latin digits, draws every character (#107).
//!
//! OTW's stand-ins have gaps Windows' fonts have not: Selawik (Segoe UI)
//! is Latin alone, Droid Sans Fallback (MS Gothic, SimSun, Meiryo...) has
//! no Latin letters, Nanum Gothic (Malgun Gothic) is Korean. Each face
//! links to the others of OTW's set (scripts/fonts.manifest) in an order
//! by what it lacks: a Latin face to DejaVu Sans (Greek, Cyrillic,
//! symbols), then Droid Sans Fallback (Chinese, Japanese), Nanum Gothic
//! (Korean) and Noto Emoji; a CJK face to Liberation Sans and DejaVu Sans
//! for Latin first. GDI's text by character (`ttfont`) and DirectWrite's
//! MapCharacters (`dwrite`) both take the chain from here, and the
//! registry's SystemLink (`registry`) is written from it.
//!
//! What a face has itself stays its own: GetGlyphIndices still marks the
//! characters it lacks, and text drawn by glyph index is not linked, as on
//! Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::fonts::{self, FaceData};

/// What a Latin face (Selawik, Carlito, Liberation, Tahoma...) links to.
pub const LATIN: &[&str] = &["DejaVu Sans", "Droid Sans Fallback", "NanumGothic", "Noto Emoji"];
/// What a Chinese or Japanese face (Droid Sans Fallback) links to: Latin
/// first, which it has none of.
pub const CJK: &[&str] = &["Liberation Sans", "DejaVu Sans", "NanumGothic", "Noto Emoji"];
/// What a Korean face (Nanum Gothic) links to.
pub const KOREAN: &[&str] = &["Liberation Sans", "DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"];
/// What the emoji face (Noto Emoji) links to.
pub const EMOJI: &[&str] = &["DejaVu Sans", "Liberation Sans", "Droid Sans Fallback", "NanumGothic"];

/// The files of the linked families in the guest's fonts folder, for
/// SystemLink's "FILE,Family" entries (as `fonts` names them: upper case).
const FILES: &[(&str, &str)] = &[
    ("DejaVu Sans", "DEJAVUSANS.TTF"),
    ("Liberation Sans", "LIBERATIONSANS-REGULAR.TTF"),
    ("Droid Sans Fallback", "DROIDSANSFALLBACKFULL.TTF"),
    ("NanumGothic", "NANUMGOTHIC-REGULAR.TTF"),
    ("Noto Emoji", "NOTOEMOJI-REGULAR.TTF"),
];

/// The families linked to a face of `family` (its family name, or its
/// Windows family), in the order they are tried; never the face's own.
/// A symbol face (Symbol, Wingdings, OTW's caption icons) links to
/// nothing: its codes are not characters.
pub fn links(family: &str, symbol: bool) -> Vec<&'static str> {
    if symbol || family.eq_ignore_ascii_case("OTW Caption Icons") {
        return Vec::new();
    }
    let is = |names: &[&str]| names.iter().any(|n| n.eq_ignore_ascii_case(family));
    let chain = if is(&["Droid Sans Fallback", "WenQuanYi Micro Hei"]) {
        CJK
    } else if is(&["NanumGothic", "Nanum Gothic"]) {
        KOREAN
    } else if is(&["Noto Emoji"]) {
        EMOJI
    } else {
        LATIN
    };
    chain.iter().copied().filter(|n| !n.eq_ignore_ascii_case(family)).collect()
}

/// Hangul: the jamo, compatibility jamo and syllables.
fn hangul(code: u32) -> bool {
    matches!(code, 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF)
}

/// The emoji blocks: emoticons, pictographs, transport and the rest
/// (U+1F300 to U+1FAFF).
fn emoji(code: u32) -> bool {
    (0x1F300..=0x1FAFF).contains(&code)
}

/// Whether a linked face of `family` is to give `code`. It does when it
/// has a glyph for it, but for the few of a script a font has besides
/// its own: Droid Sans Fallback's three Hangul syllables of 11,172 (a
/// Korean word is not to be drawn in two fonts), and DejaVu Sans' 😀 and
/// its like, which are Noto Emoji's, as Windows draws them in Segoe UI
/// Emoji.
pub fn covers(family: &str, data: &FaceData, code: u32) -> bool {
    if hangul(code) && family.eq_ignore_ascii_case("Droid Sans Fallback") {
        return false;
    }
    if emoji(code) && family.eq_ignore_ascii_case("DejaVu Sans") {
        return false;
    }
    data.glyph_index(code) != 0
}

/// Characters that need no glyph of their own: controls, and the joiners
/// and variation selectors that only change their neighbours. They stay
/// with the font of the text around them.
pub fn invisible(code: u32) -> bool {
    code < 0x20 || matches!(code, 0x7F..=0x9F | 0x200B..=0x200F | 0x206A..=0x206F | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF | 0xFEFF)
}

/// The SystemLink values OTW writes: for each Windows face name standing
/// for one of its fonts (`fonts::ALIASES`), the "FILE,Family" entries of
/// what that font links to.
pub fn system_link() -> Vec<(&'static str, Vec<String>)> {
    let mut out = Vec::new();
    for (name, targets) in fonts::ALIASES {
        if !name.is_ascii() || targets[0] == "OTW Caption Icons" {
            continue;
        }
        let entries: Vec<String> = links(targets[0], false)
            .into_iter()
            .filter_map(|family| FILES.iter().find(|(f, _)| *f == family).map(|(_, file)| format!("{file},{family}")))
            .collect();
        out.push((*name, entries));
    }
    out
}

/// A REG_MULTI_SZ's data: each string and a terminator, then an empty
/// string.
pub fn multi_sz(entries: &[String]) -> Vec<u8> {
    let mut data = Vec::new();
    for entry in entries {
        data.extend_from_slice(entry.as_bytes());
        data.push(0);
    }
    data.push(0);
    data
}

/// UTF-16 text as code points with where each starts (a pair of
/// surrogates is one).
pub fn code_points(units: &[u16]) -> Vec<(usize, u32)> {
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let unit = units[i] as u32;
        if (0xD800..0xDC00).contains(&unit) {
            if let Some(&low) = units.get(i + 1).filter(|&&l| (0xDC00..0xE000).contains(&l)) {
                out.push((i, 0x10000 + ((unit - 0xD800) << 10) + (low as u32 - 0xDC00)));
                i += 2;
                continue;
            }
        }
        out.push((i, unit));
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_face_links_to_what_it_lacks_never_itself() {
        assert_eq!(links("Selawik", false), ["DejaVu Sans", "Droid Sans Fallback", "NanumGothic", "Noto Emoji"]);
        assert_eq!(links("DejaVu Sans", false), ["Droid Sans Fallback", "NanumGothic", "Noto Emoji"]);
        assert_eq!(links("Droid Sans Fallback", false), ["Liberation Sans", "DejaVu Sans", "NanumGothic", "Noto Emoji"]);
        assert_eq!(links("NanumGothic", false), ["Liberation Sans", "DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"]);
        assert_eq!(links("Noto Emoji", false), ["DejaVu Sans", "Liberation Sans", "Droid Sans Fallback", "NanumGothic"]);
        assert!(links("Symbol", true).is_empty());
        assert!(links("OTW Caption Icons", false).is_empty());
    }

    #[test]
    fn system_link_names_the_files_of_the_set() {
        let all = system_link();
        let value = |name: &str| all.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(
            value("Segoe UI"),
            ["DEJAVUSANS.TTF,DejaVu Sans", "DROIDSANSFALLBACKFULL.TTF,Droid Sans Fallback", "NANUMGOTHIC-REGULAR.TTF,NanumGothic", "NOTOEMOJI-REGULAR.TTF,Noto Emoji"]
        );
        assert_eq!(value("MS Gothic")[0], "LIBERATIONSANS-REGULAR.TTF,Liberation Sans");
        assert_eq!(value("Malgun Gothic")[2], "DROIDSANSFALLBACKFULL.TTF,Droid Sans Fallback");
        assert!(all.iter().all(|(n, _)| n.is_ascii() && *n != "Segoe MDL2 Assets"));
        // Each file is one of the manifest's (as the fonts folder names it).
        let manifest = include_str!("../../../../scripts/fonts.manifest");
        let files: Vec<String> = manifest
            .lines()
            .filter(|l| l.trim().starts_with("font "))
            .map(|l| l.split('|').nth(3).unwrap().trim().to_uppercase())
            .collect();
        for (family, file) in FILES {
            assert!(files.contains(&file.to_string()), "{family}: {file}");
        }
        assert_eq!(multi_sz(&["A,B".into(), "C,D".into()]), b"A,B\0C,D\0\0");
    }

    #[test]
    fn surrogate_pairs_are_one_code_point() {
        let text: Vec<u16> = "a中😀".encode_utf16().chain([0xD800]).collect();
        assert_eq!(code_points(&text), [(0, 'a' as u32), (1, 0x4E2D), (2, 0x1F600), (4, 0xD800)]);
    }

    #[test]
    fn controls_and_joiners_need_no_glyph() {
        assert!(invisible(0x0D) && invisible(0x200D) && invisible(0xFE0F));
        assert!(!invisible(' ' as u32) && !invisible(0x4E2D));
    }
}
