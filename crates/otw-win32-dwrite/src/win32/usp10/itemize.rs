//! SCRIPT_ANALYSIS, SCRIPT_CONTROL and SCRIPT_STATE, and ScriptItemize: a string cut into items by script and bidi level, and ScriptLayout.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── SCRIPT_ANALYSIS ──────────────────────────────────────────────────────

/// A SCRIPT_ANALYSIS (with its SCRIPT_STATE) as the DWORD it is: eScript
/// in bits 0-9, fRTL 10, fLayoutRTL 11, fLinkBefore 12, fLinkAfter 13,
/// fLogicalOrder 14, fNoGlyphIndex 15; the state's uBidiLevel in bits
/// 16-20, fOverrideDirection 21, and its other flags above
/// (fDigitSubstitute 24, fDisplayZWG 26).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Analysis(pub u32);

impl Analysis {
    pub fn new(script: u16, rtl: bool, level: u8) -> Self {
        Self(u32::from(script & 0x3FF) | u32::from(rtl) << 10 | u32::from(rtl) << 11 | u32::from(level & 0x1F) << 16)
    }
    pub fn script(self) -> u16 {
        (self.0 & 0x3FF) as u16
    }
    pub fn rtl(self) -> bool {
        self.0 & 1 << 10 != 0
    }
    pub fn layout_rtl(self) -> bool {
        self.0 & 1 << 11 != 0
    }
    pub fn logical_order(self) -> bool {
        self.0 & 1 << 14 != 0
    }
    pub fn no_glyph_index(self) -> bool {
        self.0 & 1 << 15 != 0
    }
    pub fn level(self) -> u8 {
        (self.0 >> 16 & 0x1F) as u8
    }
    pub fn override_direction(self) -> bool {
        self.0 & 1 << 21 != 0
    }
    /// The state's fDigitSubstitute.
    pub fn digit_substitute(self) -> bool {
        self.0 & 1 << 24 != 0
    }
    /// The state's fDisplayZWG.
    pub fn display_zwg(self) -> bool {
        self.0 & 1 << 26 != 0
    }
    /// The state's fInhibitSymSwap: mirrored characters (brackets) are
    /// not mirrored in a right-to-left run.
    pub fn inhibit_sym_swap(self) -> bool {
        self.0 & 1 << 22 != 0
    }
    /// The state's fCharShape, which Windows does not implement
    /// (SCRIPT_STATE: "Not implemented"): read, and no different.
    pub fn char_shape(self) -> bool {
        self.0 & 1 << 23 != 0
    }
    /// The state's fInhibitLigate: no ligatures in Arabic or Hebrew.
    pub fn inhibit_ligate(self) -> bool {
        self.0 & 1 << 25 != 0
    }
    /// fLinkBefore and fLinkAfter: the item joins the text before or
    /// after it.
    pub fn link_before(self) -> bool {
        self.0 & 1 << 12 != 0
    }
    pub fn link_after(self) -> bool {
        self.0 & 1 << 13 != 0
    }
    /// The run's characters mirrored: right to left, and fInhibitSymSwap
    /// off or the item one of a complex script, whose engine mirrors
    /// whatever the flag. Measured on Windows (#829): the "(" item of
    /// "alef ( bet" at level 1 shapes as ")"'s glyph and with
    /// fInhibitSymSwap as "("'s (run 50315332375, DejaVu Sans), but the
    /// whole string shaped as one Hebrew item has ")"'s glyph with the
    /// flag too (runs 50305170450 and 50315332375, the USP guest).
    pub fn mirrors(self) -> bool {
        self.rtl() && !(self.inhibit_sym_swap() && !has_engine(self.script()))
    }
    /// Its glyphs run right to left (fRTL, not fLogicalOrder).
    pub fn reversed(self) -> bool {
        self.rtl() && !self.logical_order()
    }
    pub(super) fn with(self, bit: u32, on: bool) -> Self {
        Self(if on { self.0 | 1 << bit } else { self.0 & !(1 << bit) })
    }
}

/// An item of ScriptItemize: where it starts, and its analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub pos: usize,
    pub analysis: Analysis,
}

/// What ScriptItemize is given besides the text: SCRIPT_CONTROL (its
/// DWORD) and SCRIPT_STATE (its WORD), each None when the caller passes
/// none. Uniscribe runs the bidi algorithm only with both (Wine's
/// `_ItemizeInternal`; its tests, run on Windows, itemize Hebrew and
/// Arabic without them at their scripts' own levels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    pub control: Option<u32>,
    pub state: Option<u16>,
}

impl Controls {
    /// Both given, the paragraph at `level`.
    pub fn at_level(level: u8) -> Self {
        Self { control: Some(0), state: Some(u16::from(level & 0x1F)) }
    }
    pub(super) fn control(&self) -> u32 {
        self.control.unwrap_or(0)
    }
    pub(super) fn state(&self) -> u16 {
        self.state.unwrap_or(0)
    }
    /// SCRIPT_STATE's uBidiLevel: the paragraph's level.
    pub fn level(&self) -> u8 {
        (self.state() & 0x1F) as u8
    }
    /// fOverrideDirection: every character at the paragraph's direction.
    pub fn override_direction(&self) -> bool {
        self.state() & 1 << 5 != 0
    }
    /// fDigitSubstitute: digits in the language's own (ScriptShape).
    pub fn digit_substitute(&self) -> bool {
        self.state() & 1 << 8 != 0
    }
    /// SCRIPT_CONTROL's uDefaultLanguage.
    pub fn language(&self) -> u16 {
        (self.control() & 0xFFFF) as u16
    }
    /// fContextDigits: digits in the language of the text before them.
    pub fn context_digits(&self) -> bool {
        self.control() & 1 << 16 != 0
    }
    /// fInvertPreBoundDir and fInvertPostBoundDir: the context before
    /// (after) the string is the paragraph's opposite direction.
    pub fn invert_pre_bound(&self) -> bool {
        self.control() & 1 << 17 != 0
    }
    pub fn invert_post_bound(&self) -> bool {
        self.control() & 1 << 18 != 0
    }
    /// fLinkStringBefore and fLinkStringAfter: the first item joins what
    /// is before the string, the last what is after it.
    pub fn link_string_before(&self) -> bool {
        self.control() & 1 << 19 != 0
    }
    pub fn link_string_after(&self) -> bool {
        self.control() & 1 << 20 != 0
    }
    /// fNeutralOverride and fNumericOverride: neutrals (numbers) strong in
    /// their embedding's direction.
    pub fn neutral_override(&self) -> bool {
        self.control() & 1 << 21 != 0
    }
    pub fn numeric_override(&self) -> bool {
        self.control() & 1 << 22 != 0
    }
    /// The options only Unicode's full algorithm (`bidi`) applies.
    fn needs_full_bidi(&self) -> bool {
        self.invert_pre_bound() || self.invert_post_bound() || self.neutral_override() || self.numeric_override() || self.arabic_num_context()
    }
    /// fLegacyBidiClass: '+' and '-' are neutral.
    pub fn legacy_bidi_class(&self) -> bool {
        self.control() & 1 << 23 != 0
    }
    /// fMergeNeutralItems: neutrals join the strong text beside them.
    pub fn merge_neutral_items(&self) -> bool {
        self.control() & 1 << 24 != 0
    }
    /// fUseStandardBidi: the "matching pair algorithm" (the paired
    /// brackets, by a rule of Uniscribe's own: #806, #920) skipped.
    pub fn use_standard_bidi(&self) -> bool {
        self.control() & 1 << 25 != 0
    }
    /// SCRIPT_STATE's fArabicNumContext: the strong text before the
    /// paragraph was Arabic ("for EN->AN Unicode rule", W2): European
    /// digits before any strong letter are Arabic numbers, and with
    /// fContextDigits fDigitSubstitute's digits are Arabic until other
    /// text (#807).
    pub fn arabic_num_context(&self) -> bool {
        self.state() & 1 << 11 != 0
    }
    /// The state's flags each item's SCRIPT_STATE carries over
    /// (fInhibitSymSwap to fGcpClusters), in a SCRIPT_ANALYSIS.
    fn item_flags(&self) -> u32 {
        u32::from(self.state() & 0x1FC0) << 16
    }
}

const NUMERIC_SPACE: u16 = 0x20;


/// Whether a script is numeric (SCRIPT_PROPERTIES::fNumeric).
pub(super) fn is_numeric(script: u16) -> bool {
    script_info(script).props[0] != 0
}

/// A script's default analysis (Wine's `scriptInformation[].a`): its
/// direction and level; a numeric script at level 2 (Arabic and Persian
/// digits) lays out right to left.
fn default_analysis(script: u16) -> Analysis {
    let info = script_info(script);
    Analysis::new(script, info.rtl, info.level).with(11, info.rtl || (info.level == 2 && info.props[0] != 0))
}

/// The numeric script of a language's own digits (LANGID's primary
/// language), for SCRIPT_STATE's fDigitSubstitute; None: European digits.
pub fn language_digits(language: u16) -> Option<u16> {
    use script::*;
    Some(match language & 0x3FF {
        0x01 => ARABIC_NUMERIC,
        0x29 => PERSIAN,
        0x39 | 0x4E | 0x57 | 0x4F | 0x61 => DEVANAGARI_NUMERIC,
        0x45 => BENGALI_NUMERIC,
        0x46 => GURMUKHI_NUMERIC,
        0x47 => GUJARATI_NUMERIC,
        0x48 => ORIYA_NUMERIC,
        0x49 => TAMIL_NUMERIC,
        0x4A => TELUGU_NUMERIC,
        0x4B => KANNADA_NUMERIC,
        0x4C => MALAYALAM_NUMERIC,
        0x1E => THAI_NUMERIC,
        0x54 => LAO_NUMERIC,
        0x51 => TIBETAN_NUMERIC,
        0x55 => MYANMAR_NUMERIC,
        0x53 => KHMER_NUMERIC,
        0x50 => MONGOLIAN_NUMERIC,
        _ => return None,
    })
}

/// The digit zero of a numeric script with digits of its own: ASCII
/// digits in an item of it, its state's fDigitSubstitute set, are shaped
/// as these.
pub fn native_zero(script: u16) -> Option<u32> {
    use script::*;
    Some(match script {
        ARABIC_NUMERIC => 0x660,
        PERSIAN => 0x6F0,
        DEVANAGARI_NUMERIC => 0x966,
        BENGALI_NUMERIC => 0x9E6,
        GURMUKHI_NUMERIC => 0xA66,
        GUJARATI_NUMERIC => 0xAE6,
        ORIYA_NUMERIC => 0xB66,
        TAMIL_NUMERIC => 0xBE6,
        TELUGU_NUMERIC => 0xC66,
        KANNADA_NUMERIC => 0xCE6,
        MALAYALAM_NUMERIC => 0xD66,
        THAI_NUMERIC => 0xE50,
        LAO_NUMERIC => 0xED0,
        TIBETAN_NUMERIC => 0xF20,
        MYANMAR_NUMERIC => 0x1040,
        KHMER_NUMERIC => 0x17E0,
        MONGOLIAN_NUMERIC => 0x1810,
        _ => return None,
    })
}

/// The code an item's character is shaped as: an ASCII digit in a
/// numeric item with fDigitSubstitute, the script's own digit.
pub fn substituted(code: u32, analysis: Analysis) -> u32 {
    match native_zero(analysis.script()) {
        Some(zero) if analysis.digit_substitute() && (0x30..=0x39).contains(&code) => zero + code - 0x30,
        _ => code,
    }
}

/// ScriptItemize without SCRIPT_CONTROL's options: the items of `text`
/// in a paragraph that is right to left (`base_rtl`) or not.
pub fn itemize(text: &[u16], base_rtl: bool) -> Vec<Item> {
    itemize_with(text, &Controls::at_level(u8::from(base_rtl)))
}

// The marks of ScriptItemize, as Windows 10.0.26100 has them (#889, runs
// 50468559694 and 50469329291, uspprobe's `marks5`, `markclass` and
// `marks6` lines: each mark after "a", after zhe, after "1", after a
// space and alone, at paragraph level 0 and 1).

/// A mark that joins the character before it whatever its script: after
/// a Latin, Greek, Cyrillic, Armenian or Georgian letter, a digit or
/// punctuation the two are an item of the script `DIACRITICAL`
/// (`marked_runs`); after a Hebrew, Arabic, Thai, Devanagari, Han, kana
/// or Hangul character it is one of that character's item. After a
/// space it is a letter of the Latin script, the space with it.
pub(super) fn joining_mark(unit: u16) -> bool {
    matches!(unit, 0x0300..=0x036F | 0x0485..=0x0486 | 0x1AB0..=0x1ACE | 0x1DC0..=0x1DFF | 0x20D0..=0x20F0 | 0xFE20..=0xFE2D)
}

/// The joining marks that, alone at the start of the text, take the
/// paragraph's direction (level 1 in a right-to-left one), where the
/// others read left to right there (level 2): the grapheme joiner, the
/// double diacritics and the left half marks.
fn neutral_alone(unit: u16) -> bool {
    matches!(unit, 0x034F | 0x035C..=0x0362 | 0x1DCD | 0x1DFC | 0xFE20 | 0xFE22 | 0xFE24 | 0xFE26 | 0xFE27 | 0xFE29 | 0xFE2B | 0xFE2D)
}

/// An Arabic mark: after a letter of another script, a digit or
/// punctuation it joins as `joining_mark` does ("a" and a fatha are an
/// item of `DIACRITICAL`); alone or after a space it is an Arabic item,
/// right to left, the space with it.
pub(super) fn arabic_mark(unit: u16) -> bool {
    matches!(unit, 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED | 0x08D3..=0x08E1 | 0x08E3..=0x08FF)
}

/// A Hebrew point or accent: a Hebrew item wherever it stands, right to
/// left after a Latin letter too, and a space before it with it.
pub(super) fn hebrew_mark(unit: u16) -> bool {
    matches!(unit, 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7)
}

/// The Cyrillic marks Windows has as characters of the Latin script,
/// which read left to right and join no letter: the titlo, the
/// palatalization, the pokrytie, the hundred thousands and millions
/// signs, the combining Cyrillic letters and the right half of the
/// titlo. "a titlo b" is one Latin item, zhe and a titlo two, a space
/// and a titlo one. (U+0485 and U+0486 are `joining_mark`s.)
pub(super) fn latin_mark(unit: u16) -> bool {
    matches!(unit, 0x0483..=0x0484 | 0x0487..=0x0489 | 0x2DE0..=0x2DFF | 0xA66F..=0xA672 | 0xA674..=0xA67D | 0xA69E..=0xA69F | 0xFE2F)
}

/// The Arabic signs that are neutral to Windows and read left to right
/// where nothing says otherwise: the rub el hizb and the place of
/// sajdah (#912: alone they are an Arabic item at level 0 in a
/// left-to-right paragraph and with no SCRIPT_CONTROL, at level 1 in a
/// right-to-left one; between Latin letters there at level 2).
fn arabic_sign(unit: u16) -> bool {
    matches!(unit, 0x06DE | 0x06E9)
}

/// A combining mark of a script that reads left to right and has its
/// marks in its own block (Devanagari's nukta, Thai's mai han-akat,
/// the ideographic tone marks, kana's voiced sound mark): a letter of
/// that script to the bidi algorithm, at level 2 alone in a
/// right-to-left paragraph (#912; measured for U+093C, U+0E31, U+0E47,
/// U+302A and U+3099, taken for the other such marks).
fn script_mark(unit: u16, script: u16) -> bool {
    analyzer::is_mark(u32::from(unit))
        && !(joining_mark(unit) || latin_mark(unit) || arabic_mark(unit) || hebrew_mark(unit) || (0xFE00..=0xFE0F).contains(&unit) || (0xD800..0xE000).contains(&unit))
        && !matches!(script, script::UNDEFINED | script::DIACRITICAL | script::LATIN | script::CYRILLIC | script::GREEK)
        && !default_analysis(script).rtl()
}

/// The character a mark stands on: the one before it, joiners skipped.
fn stands_on(text: &[u16], i: usize) -> Option<usize> {
    (0..i).rev().find(|&j| !is_joiner(text[j]))
}

/// The scripts whose letters make an item with their marks.
fn marked_letters(script: u16) -> bool {
    use script::*;
    matches!(script, LATIN | GREEK | CYRILLIC | ARMENIAN | GEORGIAN)
}

/// The scripts a `joining_mark` makes an item of `DIACRITICAL` with:
/// those letters, the European digits and punctuation.
fn marked_base(script: u16) -> bool {
    use script::*;
    marked_letters(script) || matches!(script, NUMERIC | NUMERIC2 | PUNCTUATION | PUNCTUATION2)
}

/// The text the bidi algorithm resolves for ScriptItemize: `text` with
/// the characters Windows gives another class than Unicode's replaced
/// by a letter of that class (#889):
/// - a `latin_mark`, and a `joining_mark` after a space, are left to
///   right, and so is the one space before them (" " and U+0301 in a
///   right-to-left paragraph are one item at level 2, where " a" is the
///   space at level 1 and the letter at 2);
/// - a Hebrew point not after a Hebrew character, and an Arabic mark
///   alone or after a space, are right to left, the space before them
///   too ("a", sheva, "b" at level 1: the sheva at level 1);
/// - a marked run of letters reads left to right; one of digits or
///   punctuation, or of marks alone, has the direction of the strong
///   character before it, left to right when there is none: "1" and
///   U+0301, "." and U+0301 and U+0301 alone are at level 2 in a
///   right-to-left paragraph, and at level 1 after an alef in either.
fn bidi_text(text: &[u16], scripts: &[u16], joins: &[bool], marked: &[bool], base: &[u16], legacy: bool) -> Vec<u16> {
    const LEFT: u16 = 0x61;
    const RIGHT: u16 = 0x5D0;
    const ARABIC: u16 = 0x627;
    const ARABIC_NUMBER: u16 = 0x661;
    const NEUTRAL: u16 = 0x21;
    let n = text.len();
    let mut out = text.to_vec();
    let blank = |i: usize| i > 0 && matches!(text[i - 1], 0x20 | 0xA0);
    let selector = |u: u16| (0xFE00..=0xFE0F).contains(&u);
    for i in 0..n {
        let u = text[i];
        // (#912: the Arabic signs that are no marks, the Slavonic
        // asterisk and the code points Windows has no script for are
        // neutral, the ends of ayah Arabic numbers; U+FE2E, a mark of a
        // left-to-right script and a variation selector with nothing
        // before it are left to right, the space before them not.)
        let alone = match u {
            0x06DD | 0x08E2 => Some(ARABIC_NUMBER),
            0x06DE | 0x06E9 | 0xA673 | 0x1ACF..=0x1AFF => Some(NEUTRAL),
            0xFE2E => Some(LEFT),
            _ if script_mark(u, scripts[i]) && (i == 0 || !default_analysis(scripts[i - 1]).rtl()) => Some(LEFT),
            _ if selector(u) && (i == 0 || scripts[i - 1] == script::CONTROL || second_selector(text, i)) => Some(LEFT),
            _ => None,
        };
        if let Some(letter) = alone {
            out[i] = letter;
            continue;
        }
        let joiner_before = i > 0 && is_joiner(text[i - 1]);
        let letter = if latin_mark(u) || (joining_mark(u) && !joins[i]) {
            LEFT
        } else if hebrew_mark(u) && (i == 0 || scripts[i - 1] != script::HEBREW || (joiner_before && stands_on(text, i).is_none_or(|j| scripts[j] != script::HEBREW))) {
            RIGHT
        } else if arabic_mark(u) && !joins[i] && (i == 0 || blank(i) || joiner_before) {
            ARABIC
        } else {
            continue;
        };
        out[i] = letter;
        if blank(i) {
            out[i - 1] = letter;
        }
    }
    // A mark in the item of another script's character (an Arabic-Indic
    // digit, a Hebrew letter) reads as that character, joiners between
    // them skipped.
    // (and so does a variation selector.)
    for i in 1..n {
        if (joins[i] && !marked[i] && !is_joiner(text[i])) || (selector(text[i]) && !matches!(text[i - 1], 0x20 | 0xA0) && scripts[i - 1] != script::CONTROL && !second_selector(text, i)) {
            out[i] = out[stands_on(text, i).unwrap_or(i - 1)];
        }
    }
    let mut start = 0;
    while start < n {
        if !marked[start] {
            start += 1;
            continue;
        }
        let end = (start..n).find(|&i| !marked[i] || base[i] != base[start]).unwrap_or(n);
        // (A sign of the Latin script is no letter: alef, U+00A9, U+0301
        // in a left-to-right paragraph is [alef] [U+00A9 U+0301] both at
        // level 1, #1012.)
        let letter = char::from_u32(u32::from(text[start])).is_none_or(|c| c.is_alphanumeric() || !(text[start] < 0x300 || (0x2000..=0x2BFF).contains(&text[start])));
        if marked_letters(base[start]) && letter {
            for i in start..end {
                if joins[i] {
                    out[i] = LEFT;
                }
            }
        } else if !(joins[start] && neutral_alone(text[start])) {
            let before = analyzer::code_points(&out[..start]).into_iter().rev().find_map(|(_, code, _)| match analyzer::bidi_class_as(code, legacy) {
                analyzer::Bidi::L => Some(LEFT),
                analyzer::Bidi::R => Some(RIGHT),
                analyzer::Bidi::AL => Some(ARABIC),
                _ => None,
            });
            out[start..end].fill(before.unwrap_or(LEFT));
        }
        start = end;
    }
    // A joiner reads as the character after it, as it is of that
    // character's item; the last one as the character before it, and
    // one alone left to right (#912: a zero-width joiner alone, before
    // "a" and after it is a Latin item at level 2 in a right-to-left
    // paragraph, before a sheva or a fatha of their items).
    // (And so does a variation selector after a tab or a line end,
    // `after_blank_control`.)
    for i in (0..n).rev() {
        if after_blank_control(text, i) {
            out[i] = text.get(i + 1).filter(|&&next| !selector(next)).map_or(LEFT, |_| out[i + 1]);
        }
        if is_joiner(text[i]) {
            out[i] = match (i + 1..n).find(|&j| !is_joiner(text[j])) {
                Some(j) => out[j],
                None => stands_on(text, i).map_or(LEFT, |j| out[j]),
            };
        }
    }
    out
}

/// ScriptItemize: the items of `text`, the last one followed by none
/// (the caller's sentinel is not among them), as Wine's itemizer makes
/// them (`_ItemizeInternal`, whose tests run on Windows): by script,
/// and with SCRIPT_CONTROL and SCRIPT_STATE by bidi level too — the
/// paragraph's level, fOverrideDirection, fLegacyBidiClass,
/// fMergeNeutralItems; numbers the algorithm leaves at level 0 raised to
/// 2, the punctuation between digits joined to them; fDigitSubstitute's
/// digits of uDefaultLanguage's (or with fContextDigits the text
/// before's) numeric script.
pub fn itemize_with(text: &[u16], controls: &Controls) -> Vec<Item> {
    itemize_classes(text, controls, None)
}

/// `itemize_with`, the characters' bidi classes given as
/// GetCharacterPlacement's (ScriptStringAnalyse's pbInClass, a GCPCLASS
/// byte per character). Text with explicit embeddings, overrides,
/// isolates or directional marks, the classes given, or SCRIPT_CONTROL's
/// fNeutralOverride, fNumericOverride, fInvertPreBoundDir or
/// fInvertPostBoundDir, is resolved by Unicode's full algorithm (`bidi`,
/// #799); fLinkStringBefore and fLinkStringAfter set the first item's
/// fLinkBefore and the last one's fLinkAfter.
pub fn itemize_classes(text: &[u16], controls: &Controls, classes: Option<&[u8]>) -> Vec<Item> {
    itemize_how(text, controls, classes, false)
}

/// ScriptItemizeOpenType's items. They are ScriptItemize's but for the
/// combining marks (#911; Windows Server 2025 10.0.26100.34034, run
/// 50482272516, uspprobe's `tags9` lines, kept as
/// `usp10/testdata/tags911-windows.txt`): a letter, digit or
/// punctuation and its mark are no item apart of the marked item's
/// script. The mark is of the item of the character before it, whatever
/// that is ("x" U+0301 "y" is one Latin item, "1" U+0301 "a" [1 U+0301]
/// [a], "." U+0301 a punctuation item, zhe and a fatha one Cyrillic
/// item), and after a space it is a space ("a", space, U+0301 in a
/// right-to-left paragraph: the letter at level 2, the other two at
/// level 1). Only marks with nothing before them keep the marked item's
/// script (U+0301 alone; U+0301 "a" is [U+0301] [a]). Hebrew points,
/// the titlo and its like are as in ScriptItemize.
pub fn itemize_open_type(text: &[u16], controls: &Controls) -> Vec<Item> {
    itemize_how(text, controls, None, true)
}

/// The OpenType script tag ScriptItemizeOpenType gives an item (#911,
/// the same run): the script's, and none for digits, for the
/// punctuation Windows numbers 2 ("." "-" "("), for spaces and control
/// characters and for the marked item's script; `latn` for the Latin
/// letters and the punctuation Windows numbers 3 ("," "$"), and for the
/// symbols and the emoji (#1002, run 50510770440, items979.c's `e1002`
/// lines: "a" U+2019 "b" and "a" U+2139 "b" are three items, each
/// `latn`; an unassigned code point's and U+2061's items none).
pub fn item_tag(s: u16) -> opentype::Tag {
    use script::*;
    match s {
        NUMERIC | NUMERIC2 | PUNCTUATION | DIACRITICAL | CR | CONTROL | UNDEFINED => [0; 4],
        VARIATION_SELECTOR => *b"qavs",
        _ => shaping::script_tag(s),
    }
}

fn itemize_how(text: &[u16], controls: &Controls, classes: Option<&[u8]>, open_type: bool) -> Vec<Item> {
    let mut items = itemize_inner(text, controls, classes, open_type);
    if controls.control.is_some() && controls.state.is_some() {
        embedding_directions(text, controls.level(), &mut items);
        number_items(text, controls, &mut items);
    }
    if controls.link_string_before() {
        if let Some(first) = items.first_mut() {
            first.analysis = first.analysis.with(12, true);
        }
    }
    if controls.link_string_after() {
        if let Some(last) = items.last_mut() {
            last.analysis = last.analysis.with(13, true);
        }
    }
    items
}

/// The items of the embedding and override codes as Windows makes them
/// with a SCRIPT_CONTROL and SCRIPT_STATE. The level is the one of the
/// character before the code (the bidi algorithm's, kept). (#829, run
/// 50312675457; #973, runs 50481309882, 50482740003 and 50484299033,
/// the 8632 `bidi60` lines, every code's item as Windows has it:)
/// - fRTL and fLayoutRTL: an RLE's or RLO's 1, an LRE's or LRO's 0,
///   whether it opens a level or is past the deepest one; a PDF's the
///   direction of the embedding innermost before it (the one it closes,
///   the paragraph's when it closes none: "a PDF H" in a right-to-left
///   paragraph is fRTL 1, "H PDF a" in a left-to-right one 0);
/// - fOverrideDirection: the character's before it, whatever the code
///   is ("RLO abc PDF": `[0 level 0 rtl 1] [1 level 1 rtl 1 override 1]
///   [4 level 1 rtl 1 override 1]`; an RLO with nothing in it is closed
///   by a PDF with no fOverrideDirection, an LRE inside an override has
///   it);
/// - a run of one code is one item, as the bidi algorithm takes it as one
///   code (`bidi::resolve`): "a RLE b PDF PDF c" is `[0] [1] [2] [3] [5]`.
fn embedding_directions(text: &[u16], base_level: u8, items: &mut Vec<Item>) {
    let odd = |l: u8| l & 1 != 0;
    // The open embeddings' levels, and the codes past the deepest one.
    let mut stack: Vec<u8> = vec![base_level];
    let mut overflow = 0usize;
    let mut at = 0;
    for (i, &unit) in text.iter().enumerate() {
        if !matches!(unit, 0x202A..=0x202E) || (i > 0 && text[i - 1] == unit) {
            continue;
        }
        let top = *stack.last().unwrap();
        let rtl = match unit {
            0x202C => {
                if overflow > 0 {
                    overflow -= 1;
                } else if stack.len() > 1 {
                    stack.pop();
                }
                odd(top)
            }
            _ => {
                let rtl = matches!(unit, 0x202B | 0x202E);
                let level = if rtl { (top + 1) | 1 } else { (top + 2) & !1 };
                if level <= bidi::UNISCRIBE_MAX_DEPTH && overflow == 0 {
                    stack.push(level);
                } else {
                    overflow += 1;
                }
                rtl
            }
        };
        while at + 1 < items.len() && items[at + 1].pos <= i {
            at += 1;
        }
        if items[at].pos == i {
            let over = if at > 0 { items[at - 1].analysis.override_direction() } else { items[at].analysis.override_direction() };
            items[at].analysis = items[at].analysis.with(10, rtl).with(11, rtl).with(21, over);
        }
    }
    // The run's other codes are of its first one's item.
    let mut k = 1;
    while k < items.len() {
        let pos = items[k].pos;
        // (A code's selector between two of them keeps them one: PDF,
        // U+FE00, PDF is one item, #988.)
        let before = if pos >= 2 && on_control(text, pos - 1) { pos - 2 } else { pos - 1 };
        if matches!(text[pos], 0x202A..=0x202E) && text[before] == text[pos] && text[items[k - 1].pos] == text[pos] {
            items.remove(k);
        } else {
            k += 1;
        }
    }
}

/// fMergeNeutralItems with no SCRIPT_STATE (#1002): Uniscribe runs no
/// bidi algorithm then, and merges by script alone. Punctuation (Windows'
/// scripts 2 and 3) and European digits (4) take the script of what is
/// before them unless that is right to left (Hebrew, Arabic and their
/// like, or an Arabic-Indic number), else of the first character after
/// them that is neither; with neither, punctuation takes the digits'
/// script, or the second punctuation's. Spaces are in whatever item they
/// are in. Measured on Windows Server 2025 (run 50509428693, items979.c's
/// `m1002` lines, every three of 16 characters, all of them so): "a.b",
/// "a1b", "a(b" one Latin item; "a" U+2019 "1" [a] [U+2019 1] (a symbol
/// takes them too, and stays an item of its own); alef "." "a" [alef]
/// [.a]; alef "." alef three items; alef "." "1" [alef] [.1 of the
/// digits]; "." "," one item of 3.
///
/// With a SCRIPT_STATE it is the same within each run of one level
/// (`merge_neutrals` without the barrier), and so in a line with nothing
/// right to left, whose font's kerning then reaches across (#964:
/// "Ty." one Latin item, where without the flag the full stop is an
/// item of its own; DrawText and an edit control shape their lines so,
/// `gdi::LineFont::line`, `controls::EditFont`; run 50497184524,
/// scripts/windows-oracle/text964.c's `items` lines: "Ty. Ty.", "(Ty)",
/// "y.1", "1.y", " .T" one item each). Control and format items
/// (script 23: U+200E, U+200F, embeddings, tabs, C0/C1) stay barriers
/// either way, so the closing bracket of WinDirStat's
/// `"All Local Drives (\u{200E}C:\u{200E})"` keeps its punctuation item
/// instead of vanishing into U+200E's control item (#2849, run
/// 53271822195, scripts/windows-oracle/btn2849.c).
fn merge_without_state(text: &[u16], scripts: &mut [u16]) {
    merge_neutrals(text, scripts, true, &[]);
}

/// `merge_without_state`; `barrier_rtl`: whether right-to-left letters
/// give nothing to the neutrals after them (no state), or are as any
/// other script (within one level). Arabic-Indic numbers give nothing
/// either way: "1" U+0661 at level 2 is two items; with levels
/// (`en` non-empty), European digits that bidi rule W7 left as numbers
/// (`en[i]`) keep their number item ("1aa" at level 1 is `[0 NUMERIC
/// level 2] [1 LATIN level 2]`, while "a1a" and U+200E "1a" merge the
/// digit into Latin, `btn2849.c`).
fn merge_neutrals(text: &[u16], scripts: &mut [u16], barrier_rtl: bool, en: &[bool]) {
    use script::*;
    let is_en = |i: usize, s: u16| s == NUMERIC && en.get(i).copied().unwrap_or(false);
    let rank = |i: usize, s: u16| match s {
        PUNCTUATION => Some(0),
        PUNCTUATION2 => Some(1),
        NUMERIC if !en.get(i).copied().unwrap_or(false) => Some(2),
        _ => None,
    };
    let barrier = |s: u16| {
        let info = script_info(s);
        s == CONTROL || (barrier_rtl && info.rtl) || info.level == 2
    };
    let original = scripts.to_vec();
    let at: Vec<usize> = (0..text.len().min(scripts.len()))
        .filter(|&i| text[i] != NUMERIC_SPACE || (i > 0 && scripts[i - 1] == CONTROL && (barrier_rtl || scripts.get(i + 1) == Some(&NUMERIC))))
        .collect();
    for (k, &i) in at.iter().enumerate() {
        let Some(own) = rank(i, original[i]) else { continue };
        if k > 0 && !barrier(scripts[at[k - 1]]) && (original[i] != NUMERIC || !is_en(at[k - 1], scripts[at[k - 1]]) || scripts[at[k - 1]] == NUMERIC) {
            scripts[i] = scripts[at[k - 1]];
            continue;
        }
        let mut best = (own, original[i]);
        let mut taken = None;
        for &j in &at[k + 1..] {
            match rank(j, original[j]) {
                Some(r) => {
                    if r > best.0 {
                        best = (r, original[j]);
                    }
                }
                None => {
                    if !barrier(original[j]) && !(original[i] == NUMERIC && is_en(j, original[j])) {
                        taken = Some(original[j]);
                    }
                    break;
                }
            }
        }
        scripts[i] = taken.unwrap_or(best.1);
    }
}

/// Each code unit: whether it is an ASCII digit that bidi rule W7 leaves
/// as a European number (`EN`), not turned into `L` by a preceding
/// left-to-right strong character.
fn unresolved_en(text: &[u16], base_level: u8, legacy: bool) -> Vec<bool> {
    use analyzer::Bidi;
    let mut out = vec![false; text.len()];
    let mut after_latin = base_level & 1 == 0;
    for (at, code, units) in analyzer::code_points(text) {
        match code {
            0x200E | 0x202A | 0x202D => after_latin = true,
            0x200F | 0x061C | 0x202B | 0x202E => after_latin = false,
            _ => match analyzer::bidi_class_as(code, legacy) {
                Bidi::L => after_latin = true,
                Bidi::R | Bidi::AL => after_latin = false,
                _ => {}
            },
        }
        if !after_latin && (0x30..=0x39).contains(&code) {
            out[at..at + units].fill(true);
        }
    }
    out
}

/// Each code unit: whether it is a European digit the bidi algorithm
/// makes an Arabic number, one whose last strong character before it is
/// an Arabic letter (rule W2).
fn arabic_numbers(text: &[u16]) -> Vec<bool> {
    use analyzer::Bidi;
    let mut out = vec![false; text.len()];
    let mut after_arabic = false;
    for (at, code, units) in analyzer::code_points(text) {
        match analyzer::bidi_class_as(code, false) {
            Bidi::L | Bidi::R => after_arabic = false,
            Bidi::AL => after_arabic = true,
            _ => {}
        }
        if after_arabic && (0x30..=0x39).contains(&code) {
            out[at..at + units].fill(true);
        }
    }
    out
}

/// The items of numbers as Windows makes them with a SCRIPT_CONTROL and
/// SCRIPT_STATE (#851, measured: run 50334625634, scripts/windows-oracle/
/// uspprobe.c's `items3` lines):
/// - a currency or percent sign beside a number at level 2, and a
///   separator between two such numbers, are in the number's item: in a
///   right-to-left paragraph "12$", "$12" and "12%" are one item at
///   level 2 and "a 12$" is `[0 level 2] [2 level 2]`; with
///   fDigitSubstitute in a left-to-right one "12$", "12.5" and "12%" are
///   one item at level 2 (a number at level 0 keeps them apart: "12.5"
///   is three items; and a full stop after a number is none of it);
/// - with fDigitSubstitute, in a paragraph with nothing right to left,
///   the digits (at level 2) have fLayoutRTL 0 and a space is no part of
///   their item: "123 abc" is `[0 level 2] [3 level 0]`, "abc 123 def"
///   `[0] [4 level 2] [7 level 0]`, "12 34" `[0 level 2] [2 level 0]
///   [3 level 2]`.
fn number_items(text: &[u16], controls: &Controls, items: &mut Vec<Item>) {
    let n = text.len();
    let end = |items: &[Item], k: usize| items.get(k + 1).map_or(n, |it| it.pos);
    // Under fOverrideDirection the number and its sign are both at the
    // paragraph's level, and one item (#914, run 50481309882: "12$" and
    // "$12" with state 0x21, and with 0x120).
    let over = |it: &Item| controls.override_direction() && it.analysis.override_direction() && it.analysis.level() == controls.level();
    let number = |it: &Item| is_numeric(it.analysis.script()) && (it.analysis.level() == 2 || over(it));
    // (A sign at an odd level is not the number's: with fArabicNumContext
    // the '$' of "12$" is neutral, right to left.)
    let even = |it: &Item| it.analysis.level() & 1 == 0 || over(it);
    let all = |items: &[Item], k: usize, test: &dyn Fn(u16) -> bool| text[items[k].pos..end(items, k)].iter().all(|&u| test(u));
    // European terminators (the bidi class ET) and separators (ES, CS).
    let terminator = |u: u16| matches!(u, 0x23..=0x25 | 0xA2..=0xA5 | 0xB0 | 0xB1 | 0x2030..=0x2034 | 0x20A0..=0x20CF);
    let separator = |u: u16| matches!(u, 0x2B..=0x2F | 0x3A | 0xA0 | 0x2044 | 0x2212);
    // (An Arabic number takes no sign, and only a common separator
    // between it and another: U+0661 "$" "$" is [U+0661] [$$ level 0],
    // U+0661 "-" U+0661 three items; beh "1" "$" [beh] [1] [$], the "1"
    // after an Arabic letter an Arabic number; #1012.)
    let after_arabic = arabic_numbers(text);
    // (Arabic-Indic digits of European ones' item, U+0661 "1", are none.)
    let arabic = |it: &Item| (it.analysis.script() == script::ARABIC_NUMERIC && text.get(it.pos).is_some_and(|u| (0x660..=0x669).contains(u))) || after_arabic.get(it.pos).copied().unwrap_or(false);
    let european = |it: &Item| number(it) && !arabic(it);
    let common = |u: u16| matches!(u, 0x2C | 0x2E | 0x2F | 0x3A | 0xA0 | 0x2044);
    let mut k = 0;
    while k < items.len() {
        if !number(&items[k]) && even(&items[k]) && all(items, k, &terminator) {
            // The number after it, or before it.
            if k + 1 < items.len() && european(&items[k + 1]) {
                let pos = items[k].pos;
                items.remove(k);
                items[k].pos = pos;
                continue;
            }
            if k > 0 && european(&items[k - 1]) {
                items.remove(k);
                continue;
            }
        }
        if k > 0 && k + 1 < items.len() && end(items, k) - items[k].pos == 1 && separator(text[items[k].pos]) && !is_numeric(items[k].analysis.script()) && even(&items[k]) && number(&items[k - 1]) && number(&items[k + 1]) && ((european(&items[k - 1]) && european(&items[k + 1])) || (arabic(&items[k - 1]) && arabic(&items[k + 1]) && common(text[items[k].pos]))) {
            items.drain(k..k + 2);
            continue;
        }
        k += 1;
    }
    // (Under fOverrideDirection the spaces stay where they are: "12 34"
    // with state 0x120 is one item, "12 a" two, the space the number's.)
    if !controls.digit_substitute() || controls.override_direction() || controls.level() != 0 || items.iter().any(|it| it.analysis.rtl() || it.analysis.level() & 1 != 0) {
        return;
    }
    let substituted = |items: &[Item], k: usize| number(&items[k]) && text[items[k].pos..end(items, k)].iter().any(|u| (0x30..=0x39).contains(u));
    let mut k = 0;
    while k < items.len() {
        if !substituted(items, k) {
            k += 1;
            continue;
        }
        items[k].analysis = items[k].analysis.with(11, false);
        let stop = end(items, k);
        let Some(space) = (items[k].pos..stop).find(|&i| text[i] == NUMERIC_SPACE) else {
            k += 1;
            continue;
        };
        let after = (space..stop).find(|&i| text[i] != NUMERIC_SPACE);
        match after {
            // More of the number after the spaces: they are an item.
            Some(next) => {
                let digits = Item { pos: next, analysis: items[k].analysis };
                let blank = Item { pos: space, analysis: Analysis(default_analysis(script::CR).0 | controls.item_flags()) };
                items.insert(k + 1, blank);
                items.insert(k + 2, digits);
                k += 2;
            }
            // The spaces go with what follows the number.
            None if k + 1 < items.len() => {
                items[k + 1].pos = space;
                k += 1;
            }
            None => {
                items.insert(k + 1, Item { pos: space, analysis: Analysis(default_analysis(script::CR).0 | controls.item_flags()) });
                k += 2;
            }
        }
    }
}

fn itemize_inner(text: &[u16], controls: &Controls, classes: Option<&[u8]>, open_type: bool) -> Vec<Item> {
    use script::*;
    let n = text.len();
    if n == 0 {
        return Vec::new();
    }
    let mut scripts = vec![UNDEFINED; n];
    // fDigitSubstitute: the text has levels whatever is in it, so its
    // European digits are a number at level 2 with any uDefaultLanguage
    // (none, English, Hebrew, ones with digits of their own) and every
    // item keeps the state's flags. (Windows, #914, run 50481309882,
    // `state60` lines: "12" with state 0x100 is an item of state 0x102,
    // "a 12" [0x100] [0x102]; with fOverrideDirection too, 0x120, "a"
    // alone is an item of state 0x120, where 0x020 alone gives 0.)
    let mut force_levels = controls.digit_substitute();
    let mut i = 0;
    while i < n {
        let (script, units) = char_script(text, i);
        for s in scripts.iter_mut().skip(i).take(units) {
            *s = script;
        }
        for &u in &text[i..i + units] {
            force_levels |= script == CONTROL || matches!(u, 0x200B..=0x200F | 0x202A..=0x202E);
        }
        i += units;
    }
    // A combining mark goes with the character before it (`joins`), and
    // the two are an item apart from the letters after them, of the
    // script `DIACRITICAL` (`marked`); `base`: the scripts they had.
    let mut joins = vec![false; n];
    // The marks that make the letters before them an item apart
    // (`marked_runs`): ScriptItemize's marks that follow their letter
    // directly, ScriptItemizeOpenType's that follow it after a joiner.
    // Measured (#912, run 50482272516, `marks9` and `tags9` lines): "a",
    // a zero-width joiner, U+0301, "b" is one Latin item to ScriptItemize
    // and [a ZWJ U+0301] [b] to ScriptItemizeOpenType, the reverse of "a"
    // U+0301 "b"; "a" U+0301 ZWJ U+0301 "b" is four characters and "b" to
    // both.
    let mut marking = vec![false; n];
    // Joiners and the marks after them that have no character to stand
    // on (the text's start, a space or a control character before the
    // joiners): an item of the marks' script, the joiners with them.
    let mut lone = vec![false; n];
    // The marks after a space that are letters of the Latin script, and
    // the marks after them: a space and two U+0301 are one Latin item,
    // no marked one (#1012, run 50509428693, `m1002` lines).
    let mut letter_mark = vec![false; n];
    for i in 0..n {
        let u = text[i];
        let blank = i > 0 && matches!(text[i - 1], 0x20 | 0xA0);
        if i > 0 && is_joiner(text[i - 1]) && (joining_mark(u) || arabic_mark(u)) {
            let on = stands_on(text, i).filter(|&j| text[j] != NUMERIC_SPACE && scripts[j] != CONTROL && !lone[j]);
            let first = stands_on(text, i).map_or(0, |j| j + 1);
            match on {
                Some(j) => {
                    joins[i] = joining_mark(u) || joins[j] || marked_base(scripts[j]) || scripts[j] == HEBREW;
                    if joins[i] {
                        let on = scripts[j];
                        scripts[first..=i].fill(on);
                        marking[i] = open_type || marking[j];
                    }
                }
                None if joining_mark(u) => {
                    scripts[first..=i].fill(DIACRITICAL);
                    joins[first..=i].fill(true);
                    lone[first..=i].fill(true);
                }
                None => {}
            }
            continue;
        }
        if on_control(text, i) {
            // In the control character's item (`on_control`).
            scripts[i] = scripts[i - 1];
            continue;
        }
        if second_selector(text, i) {
            // A second selector is one with nothing before it.
            scripts[i] = VARIATION_SELECTOR;
            continue;
        }
        if after_blank_control(text, i) {
            // Of the script of what follows it, as a joiner is (Latin
            // with nothing, or a selector, after it).
            scripts[i] = text.get(i + 1).filter(|&&next| !selector(next)).map_or(LATIN, |_| scripts[i + 1]);
            continue;
        }
        if joining_mark(u) {
            if (blank || (i > 0 && letter_mark[i - 1])) && !open_type {
                // A letter of the Latin script, a no-break space before
                // it too.
                scripts[i] = LATIN;
                letter_mark[i] = true;
                if text[i - 1] == 0xA0 {
                    scripts[i - 1] = LATIN;
                }
            } else {
                scripts[i] = DIACRITICAL;
                joins[i] = true;
            }
        } else if arabic_mark(u) && i > 0 && (!blank || open_type) {
            joins[i] = joins[i - 1] || marked_base(scripts[i - 1]) || scripts[i - 1] == HEBREW || blank;
            // (ScriptItemizeOpenType's digits before an Arabic mark are
            // at level 2 in a left-to-right paragraph too: "1" and a
            // fatha, where "1" and U+0301 are at level 0.)
            force_levels |= open_type && joins[i];
        } else if (0xFE00..=0xFE0F).contains(&u) && i > 0 && !blank && scripts[i - 1] != CONTROL {
            // A variation selector is of the character before it, and of
            // a mark's item after a mark: "a", U+FE00, "b" is one item,
            // "x", U+0301, U+FE00, "y" [x U+0301 U+FE00] [y].
            joins[i] = joins[i - 1];
            scripts[i] = scripts[i - 1];
        }
        if i > 0 && joins[i] && scripts[i - 1] != CONTROL {
            scripts[i] = scripts[i - 1];
        }
        if joins[i] {
            lone[i] = i > 0 && lone[i - 1];
            marking[i] = if i > 0 && joins[i - 1] { marking[i - 1] } else { !open_type };
        }
    }
    // (An Arabic-Indic digit right before a European one is of the
    // European digits' run for the marks too: U+0661 "1" U+0301 is one
    // marked item, #1012.)
    let mut run_scripts = scripts.clone();
    for i in (0..n.saturating_sub(1)).rev() {
        if run_scripts[i] == ARABIC_NUMERIC && (0x660..=0x669).contains(&text[i]) && run_scripts[i + 1] == NUMERIC {
            run_scripts[i] = NUMERIC;
        }
    }
    let mut marked = marked_runs(text, &run_scripts, &joins, &marking);
    for i in 0..n {
        marked[i] |= lone[i];
    }
    let mut base = run_scripts;
    for i in 0..n {
        if marked[i] {
            scripts[i] = DIACRITICAL;
        }
    }
    // Joiners go with what follows them.
    // (The text's first character too: a joiner and a sheva are one
    // Hebrew item, a joiner and a fatha an Arabic one, #912.)
    for i in 0..n {
        if is_joiner(text[i]) {
            scripts[i] = (i + 1..n).find(|&j| !is_joiner(text[j]) && text[j] != NUMERIC_SPACE).map_or(scripts[i.saturating_sub(1)], |j| scripts[j]);
        }
    }
    // fDigitSubstitute: European digits in the language's own script.
    if controls.digit_substitute() {
        // The context before the string (fContextDigits): in a
        // right-to-left paragraph uDefaultLanguage's, in a left-to-right
        // one none (European digits). fArabicNumContext is no part of
        // it: measured on Windows (#829, run 50312675457), "12 ab 34"
        // with fContextDigits shapes its first digits the same with the
        // flag as without, Arabic-Indic only for LANG_ARABIC at an odd
        // uBidiLevel; digits after an Arabic letter are Arabic-Indic
        // whatever the language.
        // (That is the language's digits where the language reads the
        // paragraph's way: Thai digits in a left-to-right paragraph,
        // European ones in a right-to-left one, the reverse of Arabic's;
        // #974, run 50481309882, `state60` lines with uDefaultLanguage
        // LANG_THAI.)
        let language_rtl = matches!(language_digits(controls.language()), Some(ARABIC_NUMERIC | PERSIAN));
        let mut context: Option<u16> = if (controls.level() & 1 != 0) == language_rtl { None } else { Some(0) };
        for i in 0..n {
            let s = scripts[i];
            if (0x30..=0x39).contains(&text[i]) && !marked[i] {
                let language = if controls.context_digits() { context.unwrap_or(controls.language()) } else { controls.language() };
                if let Some(digits) = language_digits(language) {
                    scripts[i] = digits;
                }
            } else if !is_numeric(s) && !matches!(s, UNDEFINED | CR | CONTROL | PUNCTUATION | PUNCTUATION2 | SYMBOL | EMOJI | DIACRITICAL | VARIATION_SELECTOR) {
                context = Some(script_info(s).lang);
            }
        }
    }
    let flags = controls.item_flags();
    let bidi = controls.control.is_some() && controls.state.is_some();
    let base_level = controls.level();
    let legacy = controls.legacy_bidi_class();
    // The levels (with fOverrideDirection all the paragraph's, overridden)
    // and the levels the text would have without the override, which lay
    // numbers out.
    let mut levels: Option<Vec<u8>> = None;
    let mut layout_levels: Vec<u8> = Vec::new();
    // Each character under an override (fOverrideDirection, LRO, RLO).
    let mut overridden = vec![false; n];
    let mut strength: Vec<u8> = Vec::new();
    // Paired brackets need their rule (unless fUseStandardBidi), which only
    // the full algorithm has.
    let brackets = !controls.use_standard_bidi();
    // The text as the bidi algorithm reads it (`bidi_text`).
    let resolved_text = if bidi { bidi_text(text, &scripts, &joins, &marked, &base, legacy) } else { Vec::new() };
    let full = bidi && (bidi::has_explicit(text) || classes.is_some() || controls.needs_full_bidi() || (brackets && bidi::has_bracket(text)));
    if full {
        // Unicode's full algorithm (#799).
        let options = |over: bool| bidi::Options {
            base: base_level,
            legacy,
            override_direction: over,
            neutral_override: controls.neutral_override(),
            numeric_override: controls.numeric_override(),
            invert_pre: controls.invert_pre_bound(),
            invert_post: controls.invert_post_bound(),
            classes: classes.map(|c| c.iter().copied().chain(core::iter::repeat(0)).take(n).collect()),
            brackets,
            arabic_context: controls.arabic_num_context(),
            direct_write: false,
        };
        let resolved = bidi::resolve(&resolved_text, &options(controls.override_direction()));
        let natural = if controls.override_direction() { bidi::resolve(&resolved_text, &options(false)).levels } else { resolved.levels.clone() };
        let computed = resolved.levels;
        overridden = resolved.overridden;
        let uniform = computed.iter().all(|&l| l == computed[0]);
        if !(uniform && computed[0] & 1 == 0 && base_level & 1 == 0 && !force_levels) {
            layout_levels = natural;
            strength = resolved.strengths;
            levels = Some(computed);
        }
    } else if bidi {
        let natural = {
            // No explicit codes, and no brackets rule N0 would pair.
            let options = bidi::Options { base: base_level & 1, legacy, ..Default::default() };
            let mut l = bidi::resolve(&resolved_text, &options).levels;
            let raise = base_level & !1;
            l.iter_mut().for_each(|v| *v += raise);
            l
        };
        let computed = if controls.override_direction() {
            if !force_levels {
                force_levels = natural[0] & 1 != 0 || natural.iter().any(|&l| l != natural[0]);
            }
            overridden = vec![true; n];
            vec![base_level; n]
        } else {
            natural.clone()
        };
        let uniform = computed.iter().all(|&l| l == computed[0]);
        if !(uniform && computed[0] & 1 == 0 && base_level & 1 == 0 && !force_levels) {
            layout_levels = natural;
            strength = analyzer::bidi_strengths(&resolved_text, legacy);
            levels = Some(computed);
        }
    }
    // (The Slavonic asterisk, neutral, parts no Cyrillic item: zhe,
    // U+A673, zhe is one item; #912.)
    for (s, &u) in strength.iter_mut().zip(text) {
        if u == 0xA673 {
            *s = 2;
        }
    }
    if let Some(mut levels_v) = levels.take() {
        if controls.numeric_override() {
            // fNumericOverride: European digits are letters of their
            // embedding's direction, not numbers: at an even level with
            // the Latin letters' items, at an odd one right to left with
            // the Arabic ones' (a space beside them theirs, a sign between
            // them an item of its own). Arabic-Indic digits stay numbers.
            // A left-to-right line with nothing right to left in it has
            // no levels and keeps its number items.
            // (Windows, #867, run 50334625634, `items3` lines: "abc 123"
            // at paragraph level 1 is [abc, level 2] [" 123", level 1,
            // fRTL]; "alef 12" at level 0 [alef] [" 12", level 0]; "12.5"
            // at level 1 three items; "seen 12" at level 1 one item; run
            // 50362900312, `numeric` lines: ScriptStringOut draws "123"
            // at level 1 as TextOutW draws "321".)
            for i in 0..n {
                if (0x30..=0x39).contains(&text[i]) && scripts[i] == NUMERIC {
                    scripts[i] = if levels_v[i] & 1 != 0 { ARABIC } else { LATIN };
                    if let Some(s) = strength.get_mut(i) {
                        *s = 2;
                    }
                }
            }
        }
        {
            // An Arabic-Indic number with European digits right after it
            // is of their item: U+0661 "1" is one item of the European
            // digits' script, "1" U+0661 two (Windows, #973, run
            // 50484299033).
            for i in (0..n.saturating_sub(1)).rev() {
                if scripts[i] == ARABIC_NUMERIC && ((0x660..=0x669).contains(&text[i]) || joins[i]) && scripts[i + 1] == NUMERIC {
                    scripts[i] = NUMERIC;
                }
            }
            // Punctuation between numbers joins them.
            // (An Arabic number, of Arabic-Indic digits or of European
            // ones after an Arabic letter, only with a common separator
            // and another Arabic number; no terminator joins it: U+0661
            // "-" U+0661 and U+0661 "." "1" are three items, U+0661 "."
            // U+0661 one, U+0661 "$" "1" [U+0661] [$1], #1012.)
            let after_arabic = arabic_numbers(text);
            let arabic_at: Vec<bool> = (0..n).map(|i| ((0x660..=0x669).contains(&text[i]) && scripts[i] == ARABIC_NUMERIC) || after_arabic[i]).collect();
            let arabic = |i: usize| arabic_at[i];
            let common = |u: u16| matches!(u, 0x2C | 0x2E | 0x2F | 0x3A | 0xA0 | 0x2044);
            let mut i = 1;
            while i + 1 < n {
                if is_numeric(scripts[i - 1]) && "#$%+,-./:\u{2212}\u{2044}\u{a0}".encode_utf16().any(|c| c == text[i]) {
                    let either = arabic(i - 1) || arabic(i + 1);
                    if is_numeric(scripts[i + 1]) && (!either || (arabic(i - 1) && arabic(i + 1) && common(text[i]))) {
                        scripts[i] = scripts[i + 1];
                        levels_v[i] = levels_v[i - 1];
                        strength[i] = strength[i - 1];
                        i += 1;
                    } else if !arabic(i - 1) && "#$%+-/\u{2212}\u{2044}".encode_utf16().any(|c| c == text[i]) {
                        let mut j = i + 1;
                        while j < n {
                            if is_numeric(scripts[j]) {
                                // (Before an Arabic number a terminator
                                // is of the European one before it, and
                                // a separator of neither: "1" "$" U+0661
                                // is [1$] [U+0661], "1" "-" U+0661 three
                                // items.)
                                if arabic(j) {
                                    let of = scripts[i - 1];
                                    while i < j && matches!(text[i], 0x23..=0x25) {
                                        scripts[i] = of;
                                        levels_v[i] = levels_v[i - 1];
                                        strength[i] = strength[i - 1];
                                        i += 1;
                                    }
                                    break;
                                }
                                while i < j {
                                    scripts[i] = scripts[j];
                                    levels_v[i] = levels_v[i - 1];
                                    strength[i] = strength[i - 1];
                                    i += 1;
                                }
                            } else if text[i] != text[j] {
                                break;
                            }
                            j += 1;
                        }
                    }
                }
                i += 1;
            }
            // A selector or mark of a control character's item is at the
            // character's level (`on_control`), and so are the codes
            // after it.
            let mut on = false;
            for i in 1..n {
                if on_control(text, i) {
                    // (A C0 or C1 control character with one is at the
                    // paragraph's level: alef, U+0001, U+FE00, bet is
                    // `[0 level 1] [1 script 23 level 0] [3 level 1]`.)
                    if matches!(text[i - 1], 0..=0x1F | 0x7F..=0x9F) {
                        levels_v[i - 1] = base_level;
                    }
                    levels_v[i] = levels_v[i - 1];
                    strength[i] = strength[i - 1];
                    overridden[i] = overridden[i - 1];
                    on = true;
                } else if on && matches!(text[i], 0x202A..=0x202E) {
                    levels_v[i] = levels_v[i - 1];
                } else {
                    on = false;
                }
            }
            // (The embedding codes after such a number are at its level,
            // as after any character: "a 1 RLE b PDF 1 c" is 0 2 2 2 2
            // 2 0. Windows, #920, run 50481309882.)
            let mut raised = false;
            for i in 0..n {
                raised &= matches!(text[i], 0x202A..=0x202E);
                if raised {
                    levels_v[i] = 2;
                }
                // Numbers the algorithm left at level 0 (or at the level
                // above a right-to-left paragraph's) are at level 2.
                if !overridden[i] && !controls.numeric_override() && (levels_v[i] == 0 || (base_level & 1 != 0 && levels_v[i] == base_level + 1)) && is_numeric(scripts[i]) {
                    levels_v[i] = 2;
                    raised = true;
                }
                // A joiner is as strong as what follows it.
                if i > 0 && is_joiner(text[i]) {
                    if i + 1 == n && levels_v[i - 1] == levels_v[i] {
                        strength[i] = strength[i - 1];
                    } else if let Some(j) = (i + 1..n).take_while(|&j| levels_v[i] == levels_v[j]).find(|&j| !is_joiner(text[j]) && text[j] != NUMERIC_SPACE) {
                        strength[i] = strength[j];
                    }
                }
            }
            if controls.merge_neutral_items() {
                // Within each run of one level as with no state
                // (`merge_without_state`), but right-to-left letters are
                // no barrier there: alef "." alef at level 1 is one item
                // (#1012, run 50509428693, `m1002` lines).
                let en = unresolved_en(text, base_level, legacy);
                let mut start = 0;
                while start < n {
                    let end = (start + 1..n).find(|&j| levels_v[j] != levels_v[start]).unwrap_or(n);
                    merge_neutrals(&text[start..end], &mut scripts[start..end], false, &en[start..end]);
                    start = end;
                }
            }
            levels = Some(levels_v);
        }
    }
    if bidi && levels.is_none() && controls.merge_neutral_items() {
        merge_without_state(text, &mut scripts);
    }
    if levels.is_none() {
        // An Arabic-Indic number with European digits right after it is
        // of their item with no levels too: "a" U+0661 "1" is [a] [U+0661
        // 1] with no SCRIPT_CONTROL (Windows, #1002, run 50509428693,
        // `m1002` lines).
        for i in (0..n.saturating_sub(1)).rev() {
            // (Its marks too: U+0661 U+0301 "1" is one item of the
            // European digits, #1012.)
            if scripts[i] == ARABIC_NUMERIC && ((0x660..=0x669).contains(&text[i]) || joins[i]) && scripts[i + 1] == NUMERIC {
                scripts[i] = NUMERIC;
            }
        }
    }
    if controls.control.is_some() && controls.state.is_none() && controls.merge_neutral_items() {
        merge_without_state(text, &mut scripts);
    }
    if controls.merge_neutral_items() {
        // Punctuation and digits merged into a marked item are of it
        // ("a" U+0301 "1" and "1" "a" U+0301 are one item of the marks'
        // script, #1012).
        for i in 0..n {
            if scripts[i] == DIACRITICAL && !marked[i] && text[i] != NUMERIC_SPACE {
                if let Some(j) = (0..i).rev().find(|&j| marked[j]).or_else(|| (i + 1..n).find(|&j| marked[j])) {
                    marked[i] = true;
                    base[i] = base[j];
                }
            }
        }
    }
    let odd = |l: u8| l & 1 != 0;
    // The one space before a mark that joins nothing is of the mark's
    // item (`bidi_text`), like a letter before it: no space to the items.
    let mut unspaced = text.to_vec();
    for i in 0..n.saturating_sub(1) {
        let next = text[i + 1];
        if text[i] == NUMERIC_SPACE && !joins[i + 1] && (latin_mark(next) || joining_mark(next) || hebrew_mark(next) || arabic_mark(next)) {
            unspaced[i] = 0x61;
            scripts[i] = scripts[i + 1];
        }
    }
    for i in 1..n {
        // ScriptItemizeOpenType's mark after a space is a space, and so
        // is either function's variation selector (#912: a space and
        // U+FE00 are one item of the space's script).
        let mark = open_type && joins[i] && !marked[i] && (joining_mark(text[i]) || arabic_mark(text[i]));
        if unspaced[i - 1] == NUMERIC_SPACE && (mark || (0xFE00..=0xFE0F).contains(&text[i])) {
            unspaced[i] = NUMERIC_SPACE;
            scripts[i] = scripts[i - 1];
        }
    }
    let text = &unspaced[..];
    // Leading spaces take the script of what follows them.
    let mut cnt = 0;
    while cnt < n && text[cnt] == NUMERIC_SPACE && levels.as_ref().is_none_or(|l| cnt + 1 < n && l[cnt + 1] == l[0]) {
        cnt += 1;
    }
    if cnt == n || scripts[cnt] == CONTROL {
        cnt = 0;
    }
    let mut str_ = if strength.is_empty() {
        0
    } else if strength[cnt] == 2 {
        2
    } else {
        strength[0]
    };
    let mut layout_rtl = false;
    // An item's analysis at character `at` of `script`.
    // (The state's flags are the items' only when the text has levels:
    // text all left to right in a left-to-right paragraph keeps
    // fDigitSubstitute alone. Windows, #812, run 50469329291,
    // `stateitems` lines: "abc", "a 12" and "a.b" at level 0 with
    // fInhibitSymSwap, fCharShape, fInhibitLigate, fDisplayZWG,
    // fArabicNumContext or fGcpClusters have items of state 0, with
    // fDigitSubstitute of 0x100; at level 1, and beside Hebrew or
    // Arabic at level 0, every item has the flag.)
    let flags = if levels.is_some() { flags } else { flags & 1 << 24 };
    let make = |script: u16, at: usize, layout_rtl: bool| -> Analysis {
        let mut a = Analysis(default_analysis(script).0 | flags);
        // (An item of the Arabic signs that are neutral reads left to
        // right where there are no levels: #912.)
        if levels.is_none() && (at..n).find(|&j| text[j] != NUMERIC_SPACE).is_some_and(|j| arabic_sign(text[j])) {
            a = Analysis(a.0 & !(0x1F << 16 | 3 << 10));
        }
        if let Some(levels) = &levels {
            let level = levels[at];
            a = Analysis((a.0 & !(0x1F << 16 | 3 << 10)) | u32::from(level & 0x1F) << 16).with(10, odd(level)).with(21, overridden[at]);
            a = a.with(11, if is_numeric(script) { layout_rtl } else { odd(level) });
        }
        a
    };
    if levels.is_some() {
        layout_rtl = if strength[0] == 2 { odd(layout_levels[0]) } else { base_level != 0 || odd(layout_levels[0]) };
    }
    let mut items = vec![Item { pos: 0, analysis: make(scripts[cnt], 0, layout_rtl) }];
    // Whether the item's characters so far are of a marked run (None:
    // only spaces so far, which go with either).
    let mut in_marked = (text[0] != NUMERIC_SPACE).then_some((marked[0], base[0]));
    for cnt in 1..n {
        let mut space_apart = false;
        let new_script = if text[cnt] != NUMERIC_SPACE {
            scripts[cnt]
        } else if let Some(levels) = &levels {
            let mut j = 1;
            while cnt + j < n - 1 && text[cnt + j] == NUMERIC_SPACE && levels[cnt] == levels[cnt + j] {
                j += 1;
            }
            let current = items.last().map_or(UNDEFINED, |it| it.analysis.script());
            if cnt + j < n && levels[cnt] == levels[cnt + j] {
                match scripts[cnt + j] {
                    // (#973, Windows, run 50484299033: a space before an
                    // embedding code is of the item before it, "a RLE a
                    // PDF a" with spaces between is [a ] [RLE] [ a ]
                    // [PDF] [ a]; one between an Arabic-Indic number
                    // and a European one an item of its own, U+0661, a
                    // space, "1" in a right-to-left paragraph three
                    // items at level 2.)
                    CONTROL => {
                        if levels[cnt] == items.last().map_or(0, |it| it.analysis.level()) {
                            current
                        } else {
                            CR
                        }
                    }
                    NUMERIC if current == ARABIC_NUMERIC && !overridden[cnt] => {
                        space_apart = true;
                        CR
                    }
                    s => s,
                }
            } else {
                scripts[cnt]
            }
        } else {
            // Without levels a space keeps the item it is in, unless
            // that item is a control character (`0031 200e 0020`:
            // `[0 NUMERIC] [1 CONTROL] [2 CR]`, never `[2 CONTROL]`).
            items.last().map(|it| it.analysis.script()).filter(|&s| s != CONTROL).unwrap_or(scripts[cnt])
        };
        let current = items.last().map_or(UNDEFINED, |it| it.analysis.script());
        if !strength.is_empty() {
            // A space between strong characters keeps the run strong.
            if strength[cnt] == 2 && str_ != 2 && new_script == current {
                str_ = 2;
            }
            if strength[cnt] == 0 && str_ == 2 && text[cnt] != NUMERIC_SPACE && new_script == current {
                str_ = 0;
            }
        }
        let level_break = levels.as_ref().is_some_and(|l| l[cnt] != items.last().map_or(0, |it| it.analysis.level()));
        // (With fMergeNeutralItems the items are of one script and level
        // whatever the strength.)
        let strength_break = !level_break && !strength.is_empty() && !controls.merge_neutral_items() && text[cnt] != NUMERIC_SPACE && str_ != strength[cnt];
        // A control item is never joined by a space after it ("1\u{200E} "
        // is `[0 NUMERIC] [1 CONTROL] [2 CR]`, #2849); and an embedding
        // code or PDF is an item alone ("a LRE a PDF a" with spaces
        // between, in a right-to-left paragraph, is five items at
        // level 2; Windows, #920, run 50484299033).
        let after_code = ((levels.is_some() && cnt > 0 && matches!(text[cnt - 1], 0x202A..=0x202E)) || (text[cnt] == NUMERIC_SPACE && current == CONTROL)) && !on_control(text, cnt);
        let script_break = (text[cnt] != NUMERIC_SPACE && new_script != current) || (new_script == CONTROL && !on_control(text, cnt) && !after_blank_control(text, cnt - 1)) || after_code || space_apart;
        // Letters with a mark are an item of their own (`marked_runs`).
        // (and two marked runs of different scripts two items).
        // (Marks with nothing before them and a marked run after them
        // are one item: U+0301 "a" U+0301, #1012.)
        let marked_break = text[cnt] != NUMERIC_SPACE && in_marked.is_some_and(|(m, b)| m != marked[cnt] || (m && b != base[cnt] && b != DIACRITICAL));
        let new_run = level_break || strength_break || script_break || marked_break;
        if text[cnt] != NUMERIC_SPACE {
            in_marked = Some((marked[cnt], base[cnt]));
        } else if new_run {
            in_marked = None;
        }
        if levels.is_some() && !new_run && str_ == 2 {
            layout_rtl = odd(layout_levels[cnt]);
            if let Some(last) = items.last_mut() {
                if is_numeric(last.analysis.script()) {
                    last.analysis = last.analysis.with(11, layout_rtl);
                }
            }
        }
        if new_run {
            if !strength.is_empty() {
                str_ = strength[cnt];
            }
            if levels.is_some() {
                layout_rtl = layout_levels[cnt] != 0 && (layout_rtl || odd(layout_levels[cnt]));
            }
            items.push(Item { pos: cnt, analysis: make(new_script, cnt, layout_rtl) });
        }
    }
    if levels.is_some() {
        // A number under fOverrideDirection in a right-to-left paragraph
        // lays out right to left, wherever it stands; and Arabic-Indic
        // digits no override holds lay out right to left in any
        // paragraph. (Windows, #914, run 50481309882, `state60` lines:
        // "a 12" with state 0x21 is [rtl 1 layoutrtl 1] twice, where
        // state 1 has the digits' fLayoutRTL 0; "a" U+0661 U+0662 with
        // state 0 is [0] [2 layoutrtl 1 level 2], with 0x20 fLayoutRTL
        // 0.)
        for k in 0..items.len() {
            let a = items[k].analysis;
            if !is_numeric(a.script()) {
                continue;
            }
            let end = items.get(k + 1).map_or(n, |it| it.pos);
            // (Not when they are of European digits' item: U+0661 "1"
            // lays out as "1" does.)
            let arabic_indic = a.script() != NUMERIC && text[items[k].pos..end].iter().any(|u| (0x660..=0x669).contains(u));
            if (controls.override_direction() && odd(base_level) && a.override_direction()) || (arabic_indic && !a.override_direction()) {
                items[k].analysis = a.with(11, true);
            }
        }
    }
    if levels.is_some() && controls.numeric_override() {
        // Arabic-Indic digits stay a number at level 2 under
        // fNumericOverride, and their layout is right to left wherever
        // they stand (Windows, #867, run 50334625634: "a" and U+0661
        // U+0662 at paragraph level 0 is fLayoutRTL 1, as after alef and
        // at level 1).
        for item in &mut items {
            if item.analysis.script() == ARABIC_NUMERIC {
                item.analysis = item.analysis.with(11, true);
            }
        }
    }
    items
}

fn selector(unit: u16) -> bool {
    (0xFE00..=0xFE0F).contains(&unit)
}

/// Whether the character at `i` is a variation selector or a combining
/// mark right after a control character that takes it: one of the
/// control script but a tab, a line feed, a carriage return or the
/// paragraph separator (a C0 or C1 control, LRM, RLM, an embedding or
/// override code, a PDF), or the Arabic letter mark. Windows puts it in
/// the character's item, at the character's level, and the selector
/// after it is one with nothing before it (#988, Windows Server 2025
/// and 2022, run 50504287109, scripts/windows-oracle/items979.c's
/// `vs979` lines, `usp10/testdata/vs988-windows.txt`): RLE, U+FE00, PDF
/// is `[0 script 23 level 0 rtl 1] [2 script 23 level 0 rtl 1]` at
/// paragraph level 0; U+0001, U+FE00, U+FE01, "a" `[0 script 23] [2
/// script 93] [3 script 5]`; LRM, U+0301, "a" `[0 script 23] [2 script
/// 5]`; ALM, U+FE00 one Arabic item at level 1.
fn on_control(text: &[u16], i: usize) -> bool {
    if i == 0 || !(selector(text[i]) || joining_mark(text[i])) {
        return false;
    }
    let before = text[i - 1];
    before == 0x061C || (!matches!(before, 0x09 | 0x0A | 0x0D | 0x2029) && char_script(text, i - 1).0 == script::CONTROL)
}

/// Whether the character at `i` is a variation selector after one that
/// `on_control` or `after_blank_control` takes: one with nothing before
/// it to Windows (script 93), left to right.
fn second_selector(text: &[u16], i: usize) -> bool {
    i > 0 && selector(text[i]) && (on_control(text, i - 1) || after_blank_control(text, i - 1))
}

/// Whether the character at `i` is a variation selector after a tab, a
/// line feed, a carriage return or the paragraph separator, which
/// Windows itemizes as a joiner, of what follows it (`on_control`'s
/// run): tab, U+FE00, "a" is `[0 script 23] [1 script 5]`, alef, tab,
/// U+FE00, bet `[0 Hebrew] [1 script 23 level 0] [2 Hebrew level 1]`,
/// tab, U+FE00 alone `[0] [1 script 5]` (level 2 in a right-to-left
/// paragraph).
fn after_blank_control(text: &[u16], i: usize) -> bool {
    i > 0 && selector(text[i]) && matches!(text[i - 1], 0x09 | 0x0A | 0x0D | 0x2029)
}

/// The characters Windows itemizes apart because of a combining mark
/// (`joins`: each mark that joins the character before it; `scripts`:
/// the characters' scripts, a mark's the one of what it joins): a run of
/// letters, digits or punctuation of one script (`marked_base`) up to
/// the last mark in it, and marks with nothing before them that start
/// the text or follow a control character. Windows gives such an item a
/// script of its own (73 on Windows 10.0.26100; here `DIACRITICAL`,
/// Wine's `Script_Diacritical`: complex, fNeedsCaretInfo, fCDM,
/// fAmbiguousCharSet), whose properties keep its clusters whole.
///
/// Measured (#868, run 50362900312, uspprobe's `items3` lines of the mark
/// texts, with a SCRIPT_CONTROL and without, at paragraph level 0 and 1;
/// #889, runs 50468559694 and 50469329291), x' an x with U+0301:
/// "abx'cd" is [abx'] [cd]; "ab x' cd" is [ab ] [x' ] [cd]; "x'y" [x']
/// [y]; "a'b'c" [a'b'] [c]; "a' b'" one item; "a b'" [a ] [b']; "12a'"
/// [12] [a']; "a.'" [a] [.']; "a" zhe' [a] [zhe']; U+0301 "a" [U+0301]
/// [a]; "1'", "12'", ".'", ",'" and "$'" one item; a mark after a space
/// is none (`joining_mark`); a Hebrew, Arabic, Thai, Devanagari, Han,
/// kana or Hangul character with U+0301 keeps its script and is no item
/// apart (alef' bet is one Hebrew item), nor are Arabic-Indic digits.
///
/// A mark after a character that is no letter or digit (punctuation, a
/// symbol: "U+2019" and "U+00A9", which Windows itemizes as Latin) marks
/// the run of that same character only: "a" U+00A9 U+0301 is [a]
/// [U+00A9 U+0301], "(" "." U+0301 [(] [. U+0301], "." "." U+0301 one
/// item, as "a" "b" U+0301 and "1" "1" U+0301 are (#1012, run
/// 50509428693, items979.c's `m1002` lines).
fn marked_runs(text: &[u16], scripts: &[u16], joins: &[bool], marking: &[bool]) -> Vec<bool> {
    use script::*;
    let n = scripts.len();
    let mut marked = vec![false; n];
    // Each character's run: its script, and the character itself when it
    // is punctuation or a symbol (of Latin-1 or of U+2000 to U+2BFF, the
    // ones measured), a bracket alone; a mark, selector or joiner that of
    // the one before it.
    let mut class: Vec<(u16, u32)> = Vec::with_capacity(n);
    for i in 0..n {
        let u = text[i];
        let sign = (u < 0x300 || (0x2000..=0x2BFF).contains(&u)) && char::from_u32(u32::from(u)).is_some_and(|c| !c.is_alphanumeric());
        // (A bracket is a run alone: "(" "(" U+0301 is [(] [( U+0301].)
        let own = if matches!(u, 0x28 | 0x29 | 0x5B | 0x5D | 0x7B | 0x7D) { 0x1_0000 + i as u32 } else if sign { u32::from(u) + 1 } else { 0 };
        let c = if i > 0 && (joins[i] || is_joiner(u) || selector(u)) { class[i - 1] } else { (scripts[i], own) };
        class.push(c);
    }
    let mut start = 0;
    while start < n {
        if joins[start] {
            // Marks with nothing before them.
            let end = (start..n).find(|&i| !joins[i]).unwrap_or(n);
            if start == 0 || scripts[start - 1] == CONTROL {
                marked[start..end].fill(true);
            }
            start = end;
            continue;
        }
        let base = scripts[start];
        let end = (start + 1..n).find(|&i| scripts[i] != base || class[i] != class[start]).unwrap_or(n);
        if marked_base(base) || base == SYMBOL {
            if let Some(last) = (start..end).rev().find(|&i| joins[i] && marking[i]) {
                marked[start..=last].fill(true);
            }
        }
        start = end;
    }
    marked
}

/// ScriptLayout: the visual order of runs at these bidi levels (each
/// entry the logical run shown there), and the logical runs' visual
/// positions.
pub fn layout(levels: &[u8]) -> (Vec<usize>, Vec<usize>) {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let highest = levels.iter().copied().max().unwrap_or(0);
    let lowest_odd = levels.iter().copied().filter(|l| l & 1 == 1).min().unwrap_or(highest + 1);
    let mut level = highest;
    while level >= lowest_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    let mut position = vec![0; order.len()];
    for (visual, &logical) in order.iter().enumerate() {
        position[logical] = visual;
    }
    (order, position)
}
