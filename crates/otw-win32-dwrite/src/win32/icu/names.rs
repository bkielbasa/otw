//! The converters OTW has and the names they open by, as Windows' own
//! ICU (icuuc.dll, Windows Server 2025) names them: the converter's name
//! (`ucnv_getName`), its MIME and IANA names, the first of its aliases,
//! its sizes and substitution bytes and the aliases that open it with
//! U_AMBIGUOUS_ALIAS_WARNING, each as `icu1875.c` printed it (run
//! 51530066778, testdata/icu1875-windows.txt).
//!
//! Only the converters whose characters OTW has: the Unicode forms,
//! ISO-8859-1 and US-ASCII, and the code pages of Windows itself
//! (`unicode::cp_unit`, `unicode::dbcs`) that Windows' ICU has a
//! converter of the same code page for. Any other name (ISO-8859-2,
//! KOI8-R, EUC-JP, GB18030, ...) is a name ICU does not know:
//! U_FILE_ACCESS_ERROR.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// How a converter's bytes are characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Utf8,
    /// UTF-16: `bom` reads a byte order mark first and writes one (little
    /// endian, Windows' ICU's); `big` the order without one.
    Utf16 { bom: bool, big: bool },
    Utf32 { bom: bool, big: bool },
    Latin1,
    Ascii,
    /// A code page of one byte a character (`unicode::cp_unit`).
    Sbcs(u32),
    /// A code page of one or two (`unicode::dbcs`).
    Dbcs(u32),
}

/// A converter.
#[derive(Debug)]
pub struct Encoding {
    /// Its aliases, its name (`ucnv_getName`) first.
    pub aliases: &'static [&'static str],
    pub mime: Option<&'static str>,
    pub iana: Option<&'static str>,
    /// The aliases `ucnv_open` warns of as U_AMBIGUOUS_ALIAS_WARNING.
    pub ambiguous: &'static [&'static str],
    pub kind: Kind,
    pub max: u8,
    pub min: u8,
    /// The bytes written for a character it has not (`ucnv_getSubstChars`).
    pub subst: &'static [u8],
    /// A single byte that is no character is U+001A, not U+FFFD, in the
    /// substitute callback (Shift_JIS: "T Shift_JIS:upper" begins 001a).
    pub sub1: bool,
    /// Bytes alone the code page's own table has a character for that
    /// ICU's converter has not (the substitute callback is called,
    /// UCNV_UNASSIGNED): 1253's D2 and FF, 852's AA, Shift_JIS's 80 and
    /// FD-FF ("T NAME:upper").
    pub unassigned: &'static [u8],
    /// Bytes alone ICU's converter reads as another character than the
    /// code page's own table (1253's AA, no character of Windows' 1253,
    /// is U+00AA: "T windows-1253:upper").
    pub other: &'static [(u8, u16)],
}

impl Encoding {
    pub fn name(&self) -> &'static str {
        self.aliases[0]
    }
}

#[allow(clippy::too_many_arguments)]
const fn sbcs(
    aliases: &'static [&'static str],
    mime: Option<&'static str>,
    iana: Option<&'static str>,
    ambiguous: &'static [&'static str],
    code_page: u32,
    subst: u8,
    unassigned: &'static [u8],
    other: &'static [(u8, u16)],
) -> Encoding {
    let subst: &'static [u8] = if subst == 0x7F { &[0x7F] } else { &[0x1A] };
    Encoding { aliases, mime, iana, ambiguous, kind: Kind::Sbcs(code_page), max: 1, min: 1, subst, sub1: false, unassigned, other }
}

/// Every converter, in the order `ucnv_getAvailableName` lists them.
pub static ENCODINGS: &[Encoding] = &[
    Encoding {
        aliases: &["UTF-8", "ibm-1208", "ibm-1209", "ibm-5304"],
        mime: Some("UTF-8"),
        iana: Some("UTF-8"),
        ambiguous: &[],
        kind: Kind::Utf8,
        max: 3,
        min: 1,
        subst: &[0xEF, 0xBF, 0xBD],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["UTF-16", "ISO-10646-UCS-2", "ibm-1204", "ibm-1205"],
        mime: Some("UTF-16"),
        iana: Some("UTF-16"),
        ambiguous: &[],
        kind: Kind::Utf16 { bom: true, big: true },
        max: 2,
        min: 2,
        subst: &[0xFD, 0xFF],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["UTF-16LE", "x-utf-16le", "UnicodeLittleUnmarked", "ibm-1202", "UTF16_PlatformEndian"],
        mime: Some("UTF-16LE"),
        iana: Some("UTF-16LE"),
        ambiguous: &[],
        kind: Kind::Utf16 { bom: false, big: false },
        max: 2,
        min: 2,
        subst: &[0xFD, 0xFF],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["UTF-16BE", "x-utf-16be", "UnicodeBigUnmarked", "ibm-1200", "UTF16_OppositeEndian"],
        mime: Some("UTF-16BE"),
        iana: Some("UTF-16BE"),
        ambiguous: &[],
        kind: Kind::Utf16 { bom: false, big: true },
        max: 2,
        min: 2,
        subst: &[0xFF, 0xFD],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["UTF-32", "ISO-10646-UCS-4", "ibm-1236", "ibm-1237"],
        mime: Some("UTF-32"),
        iana: Some("UTF-32"),
        ambiguous: &[],
        kind: Kind::Utf32 { bom: true, big: true },
        max: 4,
        min: 4,
        subst: &[0xFD, 0xFF, 0, 0],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["UTF-32LE", "UTF32_LittleEndian", "ibm-1234", "ibm-1235", "UTF32_PlatformEndian"],
        mime: None,
        iana: Some("UTF-32LE"),
        ambiguous: &[],
        kind: Kind::Utf32 { bom: false, big: false },
        max: 4,
        min: 4,
        subst: &[0xFD, 0xFF, 0, 0],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["UTF-32BE", "UTF32_BigEndian", "ibm-1232", "ibm-1233", "UTF32_OppositeEndian"],
        mime: None,
        iana: Some("UTF-32BE"),
        ambiguous: &[],
        kind: Kind::Utf32 { bom: false, big: true },
        max: 4,
        min: 4,
        subst: &[0, 0, 0xFF, 0xFD],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["ISO-8859-1", "ibm-819", "IBM819", "cp819", "latin1", "l1", "8859_1"],
        mime: Some("ISO-8859-1"),
        iana: Some("ISO_8859-1:1987"),
        ambiguous: &[],
        kind: Kind::Latin1,
        max: 1,
        min: 1,
        subst: &[0x1A],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["US-ASCII", "ASCII", "ANSI_X3.4-1968", "ANSI_X3.4-1986"],
        mime: Some("US-ASCII"),
        iana: Some("ANSI_X3.4-1968"),
        ambiguous: &[],
        kind: Kind::Ascii,
        max: 1,
        min: 1,
        subst: &[0x1A],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    sbcs(&["ibm-5348_P100-1997", "ibm-5348", "windows-1252", "cp1252"], None, Some("windows-1252"), &["windows-1252"], 1252, 0x1A, &[], &[]),
    sbcs(&["ibm-5346_P100-1998", "ibm-5346", "windows-1250", "cp1250"], None, Some("windows-1250"), &["windows-1250"], 1250, 0x1A, &[], &[]),
    sbcs(&["ibm-5347_P100-1998", "ibm-5347", "windows-1251", "cp1251"], None, Some("windows-1251"), &["windows-1251"], 1251, 0x1A, &[], &[]),
    sbcs(
        &["ibm-5349_P100-1998", "ibm-5349", "windows-1253", "cp1253"],
        None,
        Some("windows-1253"),
        &["windows-1253"],
        1253,
        0x1A,
        &[0xD2, 0xFF],
        &[(0xAA, 0x00AA)],
    ),
    Encoding {
        aliases: &["ibm-943_P15A-2003", "ibm-943", "Shift_JIS", "MS_Kanji", "SJIS", "windows-31j", "cp932", "MS932", "windows-932"],
        mime: Some("Shift_JIS"),
        iana: Some("Shift_JIS"),
        ambiguous: &["Shift_JIS", "cp932"],
        kind: Kind::Dbcs(932),
        max: 2,
        min: 1,
        subst: &[0xFC, 0xFC],
        sub1: true,
        unassigned: &[0x80, 0xFD, 0xFE, 0xFF],
        other: &[],
    },
    Encoding {
        aliases: &["windows-936-2000", "GBK", "CP936", "MS936", "windows-936"],
        mime: None,
        iana: Some("GBK"),
        ambiguous: &["windows-936"],
        kind: Kind::Dbcs(936),
        max: 2,
        min: 1,
        subst: &[0x3F],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["windows-949-2000", "windows-949", "KS_C_5601-1987", "KS_C_5601-1989"],
        mime: Some("KSC_5601"),
        iana: None,
        ambiguous: &["windows-949", "KS_C_5601-1987"],
        kind: Kind::Dbcs(949),
        max: 2,
        min: 1,
        subst: &[0x3F],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    Encoding {
        aliases: &["windows-950-2000", "Big5", "csBig5", "windows-950"],
        mime: Some("Big5"),
        iana: Some("Big5"),
        ambiguous: &["windows-950"],
        kind: Kind::Dbcs(950),
        max: 2,
        min: 1,
        subst: &[0x3F],
        sub1: false,
        unassigned: &[],
        other: &[],
    },
    // E6 is the Greek mu here, not the micro sign ("T IBM437:upper").
    sbcs(&["ibm-437_P100-1995", "ibm-437", "IBM437", "cp437", "437"], None, Some("IBM437"), &[], 437, 0x7F, &[], &[(0xE6, 0x03BC)]),
    sbcs(&["ibm-850_P100-1995", "ibm-850", "IBM850", "cp850"], Some("IBM850"), Some("IBM850"), &[], 850, 0x7F, &[], &[]),
    sbcs(&["ibm-852_P100-1995", "ibm-852", "IBM852", "cp852"], None, Some("IBM852"), &[], 852, 0x7F, &[0xAA], &[]),
    sbcs(&["ibm-866_P100-1995", "ibm-866", "IBM866", "cp866"], Some("IBM866"), Some("IBM866"), &[], 866, 0x7F, &[], &[]),
];

/// The converter a NULL name opens (`ucnv_getDefaultName`): the ANSI
/// code page's, windows-1252 ("default=ibm-5348_P100-1997").
pub const DEFAULT: usize = 9;

/// A name as `ucnv_compareNames` compares it: letters in lower case and
/// digits, nothing else, a 0 dropped where it begins a number (it
/// follows no digit and a digit follows it): "u*T@f08" is "utf8",
/// "ibm-0437" "ibm437", "x0" stays "x0" (the "N" lines).
pub fn folded(name: &[u8]) -> Vec<u8> {
    let kept: Vec<u8> = name.iter().filter(|b| b.is_ascii_alphanumeric()).map(|b| b.to_ascii_lowercase()).collect();
    let mut out = Vec::with_capacity(kept.len());
    for (index, &byte) in kept.iter().enumerate() {
        let after_digit = out.last().is_some_and(|b: &u8| b.is_ascii_digit());
        let before_digit = kept.get(index + 1).is_some_and(|b| b.is_ascii_digit());
        if byte == b'0' && !after_digit && before_digit {
            continue;
        }
        out.push(byte);
    }
    out
}

/// `ucnv_compareNames`: below, at or above 0 as `a` folds before, as or
/// after `b`.
pub fn compare(a: &[u8], b: &[u8]) -> i32 {
    match folded(a).cmp(&folded(b)) {
        core::cmp::Ordering::Less => -1,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    }
}

/// The converter `name` opens, and whether the name is an ambiguous one.
pub fn find(name: &[u8]) -> Option<(usize, bool)> {
    let wanted = folded(name);
    if wanted.is_empty() {
        return None;
    }
    ENCODINGS.iter().enumerate().find_map(|(index, encoding)| {
        encoding.aliases.iter().any(|alias| folded(alias.as_bytes()) == wanted).then(|| {
            let ambiguous = encoding.ambiguous.iter().any(|alias| folded(alias.as_bytes()) == wanted);
            (index, ambiguous)
        })
    })
}
