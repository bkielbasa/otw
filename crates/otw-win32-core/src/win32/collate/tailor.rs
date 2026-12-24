//! The locales whose linguistic order is not the invariant one (#1650):
//! what each changes in it, and which LCIDs and locale names have which.
//!
//! Derived from what Windows measured, not from any sort table:
//! scripts/windows-oracle/coll1650.c sorted 270 words with
//! CompareStringEx in 19 locales under 8 flag sets (run 51662999388,
//! Windows Server 2025 and 2022, 32- and 64-bit alike; kept as
//! `testdata/coll1650-windows.txt`, replayed by `tailor_tests`). Each
//! entry below is what that order shows:
//! - a letter of its own after a base letter (Polish ą after a, ł after
//!   l; Swedish å ä ö after z; Czech ch after h ...): [`Place::After`];
//! - a variant of another letter, after that letter's own accents
//!   (Swedish ü is y, Danish ä is æ, Lithuanian y is i, Estonian w is v):
//!   [`Place::As`];
//! - a letter sorted as other letters (German phone book ä is "ae",
//!   Hungarian "ccs" is "cs" "cs"): [`Place::Expand`].
//! Contractions ("ch", "ll", "cs", "dzs", Danish "aa") are one element
//! only where their case is "ch", "Ch" or "CH" ("cH" is two letters) and
//! nothing stands between their letters ("c-h" is two); a letter written
//! with a combining mark ("a\u{30A}") is the composed one.
//!
//! Not done: hu-HU_technl (an order of its own), de-AT_phoneb (220 pairs
//! otherwise than de-DE_phoneb), az-Latn-AZ and lv-LV (tailored, not
//! measured word by word): they sort as the invariant locale.

/// Where a tailored letter or contraction sorts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A letter of its own: after the base letter and every word that
    /// goes on from it with another letter (`rank`, 1 to 7, orders those
    /// after the same base).
    After(char, u8),
    /// The other letter (itself maybe tailored) with this accent weight,
    /// above the letter's own accents.
    As(char, u8),
    /// These letters (lower case), with the case of the original.
    Expand(&'static str),
}

/// A locale's changes to the invariant order.
#[derive(Debug)]
pub struct Tailoring {
    pub name: &'static str,
    /// Letters (lower case) that sort otherwise.
    pub letters: &'static [(char, Place)],
    /// Letter sequences (lower case) that sort as one, longest first.
    pub contractions: &'static [(&'static str, Place)],
    /// Combining marks whose accent weight differs (on the tailored
    /// locales' scale, twice the invariant's).
    pub marks: &'static [(u32, u8)],
    /// Accents compared from the end of the text (French).
    pub french: bool,
    /// With NORM_LINGUISTIC_CASING: "I" is the capital of "ı", a letter
    /// before "i", and "İ" that of "i" (Turkish).
    pub turkish: bool,
}

impl Tailoring {
    pub fn letter(&self, c: char) -> Option<Place> {
        self.letters.iter().find(|e| e.0 == c).map(|e| e.1)
    }
}

use Place::{After, As, Expand};

/// After the letter's own accents.
const VARIANT: u8 = 0xF0;

// Polish: ą ć ę ł ń ó ś ź ż are letters after their base.
pub static PL: Tailoring = Tailoring {
    name: "pl-PL",
    letters: &[
        ('ą', After('a', 1)), ('ć', After('c', 1)), ('ę', After('e', 1)), ('ł', After('l', 1)), ('ń', After('n', 1)),
        ('ó', After('o', 1)), ('ś', After('s', 1)), ('ź', After('z', 1)), ('ż', After('z', 2)),
    ],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: false,
};

// German phone book (de-DE_phoneb, 0x10407): ä ö ü are ae oe ue.
pub static DE_PHONEBOOK: Tailoring = Tailoring {
    name: "de-DE_phoneb",
    letters: &[('ä', Expand("ae")), ('ö', Expand("oe")), ('ü', Expand("ue"))],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: false,
};

// Swedish and Finnish: å ä ö after z; ő ø are ö, ű ü are y.
pub static SV: Tailoring = Tailoring {
    name: "sv-SE",
    letters: &[
        ('å', After('z', 1)), ('ä', After('z', 2)), ('ö', After('z', 3)), ('ő', As('ö', VARIANT)), ('ø', As('ö', VARIANT + 1)),
        ('ű', As('y', VARIANT)), ('ü', As('y', VARIANT + 1)),
    ],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: false,
};

// Danish and Norwegian: æ ø å after z, "aa" is å; ä is æ, ö ő are ø,
// ű ü are y.
pub static DA: Tailoring = Tailoring {
    name: "da-DK",
    letters: &[
        ('æ', After('z', 1)), ('ä', As('æ', VARIANT)), ('ø', After('z', 2)), ('ö', As('ø', VARIANT)), ('ő', As('ø', VARIANT + 1)),
        ('å', After('z', 3)), ('ű', As('y', VARIANT)), ('ü', As('y', VARIANT + 1)),
    ],
    contractions: &[("aa", As('å', VARIANT))],
    marks: &[],
    french: false,
    turkish: false,
};

// Spanish (modern): ñ after n.
pub static ES: Tailoring = Tailoring {
    name: "es-ES",
    letters: &[('ñ', After('n', 1))],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: false,
};

// Spanish, traditional (es-ES_tradnl, 0x40A): also ch after c, ll after l.
pub static ES_TRADITIONAL: Tailoring = Tailoring {
    name: "es-ES_tradnl",
    letters: &[('ñ', After('n', 1))],
    contractions: &[("ch", After('c', 1)), ("ll", After('l', 1))],
    marks: &[],
    french: false,
    turkish: false,
};

/// Czech and Slovak accents: a diaeresis and a dot above before an acute
/// ("ä" before "á", "ż" before "ź"), the dot as the dotless i's stroke
/// ("İ" is "ı" but for case).
const CZECH_MARKS: &[(u32, u8)] = &[(0x307, 2), (0x308, 7)];

// Czech: č after c, ch after h, ř after r, š after s, ž after z.
pub static CS: Tailoring = Tailoring {
    name: "cs-CZ",
    letters: &[('č', After('c', 1)), ('ř', After('r', 1)), ('š', After('s', 1)), ('ž', After('z', 1))],
    contractions: &[("ch", After('h', 1))],
    marks: CZECH_MARKS,
    french: false,
    turkish: false,
};

// Slovak: Czech's, and ä after a, ô after o.
pub static SK: Tailoring = Tailoring {
    name: "sk-SK",
    letters: &[
        ('ä', After('a', 1)), ('č', After('c', 1)), ('ô', After('o', 1)), ('ř', After('r', 1)), ('š', After('s', 1)),
        ('ž', After('z', 1)),
    ],
    contractions: &[("ch", After('h', 1))],
    marks: CZECH_MARKS,
    french: false,
    turkish: false,
};

// Hungarian: cs dz dzs gy ly ny sz ty zs ö ü letters of their own, ő ű
// their variants, a doubled first letter the letter twice ("ccs").
pub static HU: Tailoring = Tailoring {
    name: "hu-HU",
    letters: &[('ö', After('o', 1)), ('ő', As('ö', VARIANT)), ('ü', After('u', 1)), ('ű', As('ü', VARIANT))],
    contractions: &[
        ("ddzs", Expand("dzsdzs")),
        ("ccs", Expand("cscs")), ("ddz", Expand("dzdz")), ("dzs", After('d', 2)), ("ggy", Expand("gygy")), ("lly", Expand("lyly")),
        ("nny", Expand("nyny")), ("ssz", Expand("szsz")), ("tty", Expand("tyty")), ("zzs", Expand("zszs")),
        ("cs", After('c', 1)), ("dz", After('d', 1)), ("gy", After('g', 1)), ("ly", After('l', 1)), ("ny", After('n', 1)),
        ("sz", After('s', 1)), ("ty", After('t', 1)), ("zs", After('z', 1)),
    ],
    marks: &[],
    french: false,
    turkish: false,
};

// Turkish: ç ğ ö ş ü after their base; ı before i with
// NORM_LINGUISTIC_CASING.
pub static TR: Tailoring = Tailoring {
    name: "tr-TR",
    letters: &[('ç', After('c', 1)), ('ğ', After('g', 1)), ('ö', After('o', 1)), ('ş', After('s', 1)), ('ü', After('u', 1))],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: true,
};

// Lithuanian: č š ž after their base; y is i, ė after e's accents.
pub static LT: Tailoring = Tailoring {
    name: "lt-LT",
    letters: &[('č', After('c', 1)), ('š', After('s', 1)), ('ž', After('z', 1)), ('y', As('i', VARIANT)), ('ė', As('e', VARIANT))],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: false,
};

// Estonian: š z ž after s; w is v; õ ä ö ü after w.
pub static ET: Tailoring = Tailoring {
    name: "et-EE",
    letters: &[
        ('š', After('s', 1)), ('z', After('s', 2)), ('ž', After('s', 3)), ('w', As('v', VARIANT)), ('õ', After('w', 1)),
        ('ä', After('w', 2)), ('ö', After('w', 3)), ('ü', After('w', 4)),
    ],
    contractions: &[],
    marks: &[],
    french: false,
    turkish: false,
};

// French: accents compared from the end ("côte" before "coté").
pub static FR: Tailoring = Tailoring { name: "fr-FR", letters: &[], contractions: &[], marks: &[], french: true, turkish: false };

/// The tailoring of an LCID (its language, its sort id), none for the
/// invariant order (the user's and system's locales are en-US).
pub fn of_lcid(lcid: u32) -> Option<&'static Tailoring> {
    let sort = (lcid >> 16) & 0xF;
    Some(match (lcid & 0x3FF, sort) {
        (0x15, 0) => &PL,
        (0x07, 1) if lcid & 0xFFFF == 0x0407 => &DE_PHONEBOOK,
        (0x1D | 0x0B, 0) => &SV,
        (0x06 | 0x14, 0) => &DA,
        (0x0A, 0) if lcid & 0xFFFF == 0x040A => &ES_TRADITIONAL,
        (0x0A, 0) => &ES,
        (0x05, 0) => &CS,
        (0x1B, 0) => &SK,
        (0x0E, 0) => &HU,
        (0x1F, 0) => &TR,
        (0x27, 0) => &LT,
        (0x25, 0) => &ET,
        (0x0C, 0) => &FR,
        _ => return None,
    })
}

/// An LCID that sorts as the locale `name` (CompareStringEx's and
/// LCMapStringEx's): "pl-PL", "pl", "sv-FI", "es-ES_tradnl",
/// "de-DE_phoneb" ...; en-US (0x409) for any other, for the invariant ("")
/// and the user's and system's locales.
pub fn lcid_of_name(name: &str) -> u32 {
    let (locale, sort) = name.split_once('_').unwrap_or((name, ""));
    let language = locale.split('-').next().unwrap_or("").to_ascii_lowercase();
    let primary = match language.as_str() {
        "pl" => 0x15,
        "de" => 0x07,
        "sv" => 0x1D,
        "fi" => 0x0B,
        "da" => 0x06,
        "nb" | "nn" | "no" => 0x14,
        "es" => 0x0A,
        "cs" => 0x05,
        "sk" => 0x1B,
        "hu" => 0x0E,
        "tr" => 0x1F,
        "lt" => 0x27,
        "et" => 0x25,
        "fr" => 0x0C,
        _ => return 0x409,
    };
    match (primary, sort.to_ascii_lowercase().as_str()) {
        (0x07, "phoneb") if locale.eq_ignore_ascii_case("de-DE") => 0x10407,
        (0x0A, "tradnl") => 0x040A,
        (_, "") if primary == 0x0A => 0x0C0A,
        (_, "") => 0x400 | primary,
        _ => 0x409,
    }
}
