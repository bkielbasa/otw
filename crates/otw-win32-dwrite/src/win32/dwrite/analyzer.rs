//! IDWriteTextAnalyzer and IDWriteTextAnalyzer1 (#439): what WPF measures
//! every piece of its text with (DirectWriteForwarder's TextAnalyzer).
//!
//! The analyses (script, bidi levels, line breakpoints, number
//! substitution) read the program's IDWriteTextAnalysisSource and tell its
//! IDWriteTextAnalysisSink; GetGlyphs shapes simply, a glyph per
//! character from the font's cmap, and the placements are the font's
//! advances with its `kern` table's pairs. A run of a complex script
//! (Arabic, Hebrew, the Indic scripts, combining marks: what GDI's text
//! hands Uniscribe, `win32::lpk`) is shaped by Uniscribe's OpenType
//! engine instead (#798): GSUB's joining forms and ligatures in
//! GetGlyphs, GPOS's kerning and marks on their bases in
//! GetGlyphPlacements. The values
//! follow what Windows 11's DirectWrite answers for the same strings and
//! font (scripts/windows-oracle/textanalyzer.cpp, run 49656817041): its
//! script numbers, the bits it sets in the shaping properties, the
//! conditions at the edges of a part of the text.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// DWRITE_SCRIPT_SHAPES_NO_VISUAL: control characters.
pub(super) const NO_VISUAL: u32 = 1;

/// DirectWrite's script numbers (DWRITE_SCRIPT_ANALYSIS::script): 0 for
/// text of no script (spaces, digits, symbols on their own), 1 for
/// control characters (with NO_VISUAL), then Unicode 6.0's scripts in
/// alphabetical order. Seen on Windows: Arabic 3, Cyrillic 22, Greek 30,
/// Han 33, Hebrew 36, Katakana 44, Latin 49; the others follow from the
/// order.
pub(super) mod script {
    pub const NONE: u16 = 0;
    pub const COMMON: u16 = 1;
    pub const ARABIC: u16 = 3;
    pub const ARMENIAN: u16 = 4;
    pub const BENGALI: u16 = 9;
    pub const CYRILLIC: u16 = 22;
    pub const DEVANAGARI: u16 = 24;
    pub const GEORGIAN: u16 = 27;
    pub const GREEK: u16 = 30;
    pub const GUJARATI: u16 = 31;
    pub const GURMUKHI: u16 = 32;
    pub const HAN: u16 = 33;
    pub const HANGUL: u16 = 34;
    pub const HEBREW: u16 = 36;
    pub const HIRAGANA: u16 = 37;
    pub const KANNADA: u16 = 43;
    pub const KATAKANA: u16 = 44;
    pub const KHMER: u16 = 47;
    pub const LAO: u16 = 48;
    pub const LATIN: u16 = 49;
    pub const MALAYALAM: u16 = 56;
    pub const TAMIL: u16 = 87;
    pub const TELUGU: u16 = 88;
    pub const THAI: u16 = 90;
}

/// The code points of a UTF-16 text: (index of its first unit, code
/// point, units). A lone surrogate is a code point of its own.
pub(crate) fn code_points(text: &[u16]) -> Vec<(usize, u32, usize)> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let unit = text[i];
        if (0xD800..0xDC00).contains(&unit) && text.get(i + 1).is_some_and(|&low| (0xDC00..0xE000).contains(&low)) {
            let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(text[i + 1]) - 0xDC00);
            out.push((i, code, 2));
            i += 2;
        } else {
            out.push((i, u32::from(unit), 1));
            i += 1;
        }
    }
    out
}

/// Characters DirectWrite gives the control script, NO_VISUAL: the C0 and
/// C1 controls, the soft hyphen, zero-width and direction marks, the line
/// and paragraph separators, the byte order mark.
pub(crate) fn is_control(code: u32) -> bool {
    matches!(code, 0..=0x1F | 0x7F..=0x9F | 0xAD | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF)
}

/// Unicode's White_Space characters: DWRITE_LINE_BREAKPOINT's
/// isWhitespace, and the blank justification of their glyphs.
pub(crate) fn is_whitespace(code: u32) -> bool {
    matches!(code, 0x09..=0x0D | 0x20 | 0x85 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000)
}

/// Combining marks (Unicode's Mn, the common blocks): part of the
/// cluster of the character before them.
pub(crate) fn is_mark(code: u32) -> bool {
    matches!(
        code,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0900..=0x0902
            | 0x093A
            | 0x093C
            | 0x0941..=0x0948
            | 0x094D
            | 0x0951..=0x0957
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200C..=0x200D
            | 0x20D0..=0x20FF
            | 0x302A..=0x302D
            | 0x3099..=0x309A
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF
    )
}

/// The script of a character, None for one of no script of its own
/// (spaces, digits, punctuation, symbols, marks), which takes its
/// neighbours'.
pub(super) fn script_of(code: u32) -> Option<u16> {
    use script::*;
    if is_control(code) {
        return Some(COMMON);
    }
    if is_mark(code) {
        return None;
    }
    Some(match code {
        0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2AF | 0x1D00..=0x1D25 | 0x1E00..=0x1EFF => LATIN,
        0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xFB00..=0xFB06 | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A => LATIN,
        0x370..=0x373 | 0x375..=0x377 | 0x37A..=0x37D | 0x37F..=0x383 | 0x386 | 0x388..=0x3E1 | 0x3F0..=0x3FF | 0x1F00..=0x1FFF => GREEK,
        0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => CYRILLIC,
        0x531..=0x58F | 0xFB13..=0xFB17 => ARMENIAN,
        0x591..=0x5FF | 0xFB1D..=0xFB4F => HEBREW,
        0x600..=0x604 | 0x606..=0x60B | 0x60D..=0x61A | 0x61C..=0x61E | 0x620..=0x63F | 0x641..=0x64A | 0x656..=0x66F | 0x671..=0x6DC | 0x6DE..=0x6FF => ARABIC,
        0x750..=0x77F | 0x8A0..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE => ARABIC,
        0x900..=0x950 | 0x953..=0x963 | 0x966..=0x97F | 0xA8E0..=0xA8FF => DEVANAGARI,
        0x980..=0x9FF => BENGALI,
        0xA00..=0xA7F => GURMUKHI,
        0xA80..=0xAFF => GUJARATI,
        0xB80..=0xBFF => TAMIL,
        0xC00..=0xC7F => TELUGU,
        0xC80..=0xCFF => KANNADA,
        0xD00..=0xD7F => MALAYALAM,
        0xE01..=0xE3A | 0xE40..=0xE5B => THAI,
        0xE80..=0xEFF => LAO,
        0x10A0..=0x10FF | 0x2D00..=0x2D2F => GEORGIAN,
        0x1100..=0x11FF | 0x3131..=0x318E | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xFFA0..=0xFFDC => HANGUL,
        0x1780..=0x17FF | 0x19E0..=0x19FF => KHMER,
        0x3041..=0x3096 | 0x309D..=0x309F => HIRAGANA,
        0x30A1..=0x30FA | 0x30FD..=0x30FF | 0x31F0..=0x31FF | 0x32D0..=0x32FE | 0xFF66..=0xFF6F | 0xFF71..=0xFF9D => KATAKANA,
        0x2E80..=0x2FDF | 0x3005 | 0x3007 | 0x3021..=0x3029 | 0x3038..=0x303B | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => HAN,
        _ => return None,
    })
}

/// A run of AnalyzeScript: (first unit, units, script, shapes).
pub(super) type ScriptRun = (u32, u32, u16, u32);

/// The script runs of a text, as AnalyzeScript reports them: characters
/// of no script take the script of the run before them, else of the one
/// after, within the stretch between control characters (which are runs
/// of their own, NO_VISUAL); a stretch of no script at all is script 0.
pub(super) fn script_runs(text: &[u16]) -> Vec<ScriptRun> {
    let points = code_points(text);
    let mut scripts: Vec<Option<u16>> = points.iter().map(|&(_, code, _)| script_of(code)).collect();
    let control: Vec<bool> = points.iter().map(|&(_, code, _)| is_control(code)).collect();
    // Forwards: from the strong script before (not across a control).
    let mut last: Option<u16> = None;
    for (i, s) in scripts.iter_mut().enumerate() {
        if control[i] {
            last = None;
        } else if s.is_some() {
            last = *s;
        } else {
            *s = last;
        }
    }
    // Backwards: what is still open takes the script after it.
    let mut next: Option<u16> = None;
    for i in (0..scripts.len()).rev() {
        if control[i] {
            next = None;
        } else if scripts[i].is_some() {
            next = scripts[i];
        } else {
            scripts[i] = next;
        }
    }
    let mut runs: Vec<ScriptRun> = Vec::new();
    for (i, &(at, _, units)) in points.iter().enumerate() {
        let (script, shapes) = if control[i] { (script::COMMON, NO_VISUAL) } else { (scripts[i].unwrap_or(script::NONE), 0) };
        match runs.last_mut() {
            Some(run) if run.2 == script && run.3 == shapes => run.1 += units as u32,
            _ => runs.push((at as u32, units as u32, script, shapes)),
        }
    }
    runs
}

/// DWRITE_SCRIPT_PROPERTIES of a script: (ISO 15924 code, its number,
/// cluster lookahead, justification character, the flags'
/// restrictCaretToClusters 1, usesWordDividers 2, isDiscreteWriting 4,
/// isBlockWriting 8, isDistributedWithinCluster 16, isConnectedWriting
/// 32, isCursiveWriting 64). Latin, Greek, Han and the control script's
/// as Windows has them.
pub(super) fn script_properties(script: u16) -> (&'static [u8; 4], u32, u32, u32, u32) {
    use script::*;
    const WORDS: u32 = 2 | 4;
    match script {
        COMMON => (b"Zyyy", 998, 1, 0x20, WORDS),
        LATIN => (b"Latn", 215, 1, 0x20, WORDS),
        GREEK => (b"Grek", 200, 1, 0x20, WORDS),
        CYRILLIC => (b"Cyrl", 220, 1, 0x20, WORDS),
        ARMENIAN => (b"Armn", 230, 1, 0x20, WORDS),
        GEORGIAN => (b"Geor", 240, 1, 0x20, WORDS),
        HEBREW => (b"Hebr", 125, 1, 0x20, 1 | 2),
        ARABIC => (b"Arab", 160, 1, 0x640, 1 | 2 | 32 | 64),
        DEVANAGARI => (b"Deva", 315, 8, 0x20, 1 | 2 | 32),
        BENGALI => (b"Beng", 325, 8, 0x20, 1 | 2 | 32),
        GURMUKHI => (b"Guru", 310, 8, 0x20, 1 | 2 | 32),
        GUJARATI => (b"Gujr", 320, 8, 0x20, 1 | 2 | 32),
        TAMIL => (b"Taml", 346, 8, 0x20, 1 | 2),
        TELUGU => (b"Telu", 340, 8, 0x20, 1 | 2),
        KANNADA => (b"Knda", 345, 8, 0x20, 1 | 2),
        MALAYALAM => (b"Mlym", 347, 8, 0x20, 1 | 2),
        THAI => (b"Thai", 352, 1, 0x20, 1 | 4),
        LAO => (b"Laoo", 356, 1, 0x20, 1 | 4),
        KHMER => (b"Khmr", 355, 8, 0x20, 1 | 4),
        HANGUL => (b"Hang", 286, 1, 0x20, WORDS),
        HAN => (b"Hani", 500, 8, 0x20, 4 | 8),
        HIRAGANA => (b"Hira", 410, 8, 0x20, 4 | 8),
        KATAKANA => (b"Kana", 411, 8, 0x20, 4 | 8),
        _ => (b"Zzzz", 999, 1, 0x20, WORDS),
    }
}

// ── Bidi classes and levels (Unicode's algorithm for one paragraph) ──

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Bidi {
    L,
    R,
    AL,
    EN,
    ES,
    ET,
    AN,
    CS,
    NSM,
    BN,
    B,
    S,
    WS,
    ON,
}

fn bidi_class(code: u32) -> Bidi {
    use Bidi::*;
    match code {
        0x0A | 0x0D | 0x1C..=0x1E | 0x85 | 0x2029 => B,
        0x09 | 0x0B | 0x1F => S,
        0x0C | 0x20 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x205F | 0x3000 => WS,
        0x00..=0x08 | 0x0E..=0x1B | 0x7F..=0x84 | 0x86..=0x9F | 0xAD | 0x200B..=0x200D | 0x2060..=0x2064 | 0xFEFF => BN,
        0x30..=0x39 | 0xB2 | 0xB3 | 0xB9 | 0x6F0..=0x6F9 | 0x2070..=0x2079 | 0x2080..=0x2089 | 0xFF10..=0xFF19 => EN,
        0x660..=0x669 | 0x66B | 0x66C | 0x600..=0x605 => AN,
        0x2B | 0x2D | 0x207A | 0x207B | 0x208A | 0x208B | 0x2212 | 0xFE62 | 0xFE63 | 0xFF0B | 0xFF0D => ES,
        0x23..=0x25 | 0xA2..=0xA5 | 0xB0 | 0xB1 | 0x2030..=0x2034 | 0x20A0..=0x20CF | 0x212E | 0x2213 | 0xFF03..=0xFF05 => ET,
        0x2C | 0x2E | 0x2F | 0x3A | 0xA0 | 0x60C | 0x202F | 0x2044 | 0xFE50 | 0xFE52 | 0xFE55 | 0xFF0C | 0xFF0E | 0xFF0F | 0xFF1A => CS,
        0x5BE | 0x5C0 | 0x5C3 | 0x5C6 | 0x5D0..=0x5FF | 0x7C0..=0x85F | 0xFB1D..=0xFB4F | 0x10800..=0x10FFF => R,
        0x608 | 0x60B | 0x60D | 0x61B..=0x64A | 0x66D..=0x66F | 0x671..=0x6D5 | 0x6E5 | 0x6E6 | 0x6EE | 0x6EF | 0x6FA..=0x7BF => AL,
        0x860..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE => AL,
        _ if is_mark(code) => NSM,
        _ if script_of(code).is_some_and(|s| s > script::COMMON) => L,
        // Other letters (no script of OTW's table) are left to right;
        // punctuation, symbols and emoji are neutral.
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F => L,
        _ if code < 0x2000 && char::from_u32(code).is_some_and(|c| c.is_alphabetic()) => L,
        _ if char::from_u32(code).is_some_and(|c| c.is_alphabetic()) && !(0x1F000..=0x1FAFF).contains(&code) => L,
        _ => ON,
    }
}

/// A character's bidi class as Uniscribe's SCRIPT_CONTROL
/// fLegacyBidiClass sees it: '+' and '-' neutral, not separators.
pub(crate) fn bidi_class_as(code: u32, legacy: bool) -> Bidi {
    match bidi_class(code) {
        Bidi::ES if legacy && matches!(code, 0x2B | 0x2D) => Bidi::ON,
        class => class,
    }
}

/// Uniscribe's strength of each code unit's bidi class (Wine's
/// `BIDI_GetStrengths`): 2 strong (L, R, AL), 1 weak (numbers, their
/// separators and terminators, BN), 0 neutral (spaces, other neutrals,
/// marks).
pub(crate) fn bidi_strengths(text: &[u16], legacy: bool) -> Vec<u8> {
    use Bidi::*;
    let mut out = Vec::with_capacity(text.len());
    for (_, code, units) in code_points(text) {
        let strength = match bidi_class_as(code, legacy) {
            L | R | AL => 2,
            EN | ES | ET | AN | CS | BN => 1,
            _ => 0,
        };
        out.extend(core::iter::repeat_n(strength, units));
    }
    out
}

/// AnalyzeBidi's resolution of a paragraph whose direction is right to
/// left (`rtl`) or left to right (`super::bidi`; `legacy`: Uniscribe's
/// fLegacyBidiClass): the directional marks LRM, RLM and ALM strong,
/// the embeddings and overrides by rules X1-X8 (#808), paired brackets
/// by DirectWrite's own rule (#813, #834); the isolates left out, as
/// Windows' DirectWrite has them. Text without those gets the levels
/// Unicode's weak, neutral and implicit rules give the whole paragraph,
/// as before. All of it is what Windows answered (#818: the oracle's
/// lines in `bidi_runs_with_marks_embeddings_and_brackets_are_windows`;
/// #834: `testdata/analyzebidi-windows.txt`, see `super::bidi`).
pub(crate) fn bidi_resolve(text: &[u16], rtl: bool, legacy: bool) -> super::bidi::Resolved {
    let options = super::bidi::Options { base: u8::from(rtl), legacy, brackets: true, direct_write: true, ..Default::default() };
    super::bidi::resolve(text, &options)
}

// ── Line breakpoints (Unicode's line breaking, simplified) ──

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Break {
    /// A hard break: BK, CR, LF, NL.
    Hard,
    Cr,
    Lf,
    Space,
    ZeroWidth,
    Glue,
    /// Closing punctuation and separators no line starts with: CL, CP,
    /// EX, IS, SY.
    Close,
    Open,
    Quote,
    /// Break after: BA, HY (hyphens, tabs, the soft hyphen).
    After,
    Mark,
    Ideographic,
    Alphabetic,
}

fn break_class(code: u32) -> Break {
    use Break::*;
    match code {
        0x0D => Cr,
        0x0A => Lf,
        0x0B | 0x0C | 0x85 | 0x2028 | 0x2029 => Hard,
        0x20 => Space,
        0x200B => ZeroWidth,
        0xA0 | 0x202F | 0x2007 | 0x2011 | 0x2060 | 0xFEFF | 0x034F => Glue,
        0x21 | 0x29 | 0x2C | 0x2E | 0x2F | 0x3A | 0x3B | 0x3F | 0x5D | 0x7D | 0x3001 | 0x3002 | 0xFF09 | 0xFF0C | 0xFF0E | 0xFF1A
        | 0xFF1B | 0xFF01 | 0xFF1F | 0x300D | 0x300F | 0x3011 | 0x3009 | 0x300B => Close,
        0x28 | 0x5B | 0x7B | 0xA1 | 0xBF | 0x300C | 0x300E | 0x3010 | 0x3008 | 0x300A | 0xFF08 => Open,
        0x22 | 0x27 | 0xAB | 0xBB | 0x2018 | 0x2019 | 0x201C | 0x201D => Quote,
        0x09 | 0x2D | 0xAD | 0x2010 | 0x2012 | 0x2013 | 0x1680 | 0x2000..=0x2006 | 0x2008..=0x200A => After,
        _ if is_mark(code) => Mark,
        _ if matches!(script_of(code), Some(script::HAN | script::HIRAGANA | script::KATAKANA))
            || (0x1F300..=0x1FAFF).contains(&code)
            || (0x3000..=0x303F).contains(&code)
            || (0xFF01..=0xFF60).contains(&code) =>
        {
            Ideographic
        }
        _ => Alphabetic,
    }
}

/// DWRITE_BREAK_CONDITION's NEUTRAL, CAN_BREAK, MAY_NOT_BREAK and
/// MUST_BREAK.
pub(crate) const NEUTRAL: u8 = 0;
pub(crate) const CAN_BREAK: u8 = 1;
pub(crate) const MAY_NOT_BREAK: u8 = 2;
pub(crate) const MUST_BREAK: u8 = 3;

/// The condition between two characters of these classes.
fn break_between(a: Break, b: Break) -> u8 {
    use Break::*;
    match (a, b) {
        (Cr, Lf) => MAY_NOT_BREAK,
        (Hard | Cr | Lf, _) => MUST_BREAK,
        (_, Hard | Cr | Lf | Space | ZeroWidth) => MAY_NOT_BREAK,
        (ZeroWidth, _) => CAN_BREAK,
        (_, Mark) => MAY_NOT_BREAK,
        (Glue, _) | (_, Glue) => MAY_NOT_BREAK,
        (_, Close) => MAY_NOT_BREAK,
        (Open, _) => MAY_NOT_BREAK,
        (Space, _) => CAN_BREAK,
        (Quote, _) | (_, Quote) => MAY_NOT_BREAK,
        (_, After) => MAY_NOT_BREAK,
        (After, _) => CAN_BREAK,
        (Ideographic, _) | (_, Ideographic) => CAN_BREAK,
        _ => MAY_NOT_BREAK,
    }
}

/// The DWRITE_LINE_BREAKPOINT of each code unit of `text`: the condition
/// before it (bits 0-1), after it (2-3), whether it is whitespace (bit 4)
/// and a soft hyphen (bit 5). `at_start`: the text starts the program's
/// (no break before it), else the condition before is neutral; `at_end`:
/// nothing follows it (a break may come after), else neutral.
pub(crate) fn line_breakpoints(text: &[u16], at_start: bool, at_end: bool) -> Vec<u8> {
    let points = code_points(text);
    let classes: Vec<Break> = points.iter().map(|&(_, code, _)| break_class(code)).collect();
    let mut out = vec![0u8; text.len()];
    for (i, &(at, code, units)) in points.iter().enumerate() {
        let before = if i == 0 {
            if at_start { MAY_NOT_BREAK } else { NEUTRAL }
        } else {
            break_between(classes[i - 1], classes[i])
        };
        let after = if i + 1 == points.len() {
            if !at_end {
                NEUTRAL
            } else if matches!(classes[i], Break::Hard | Break::Cr | Break::Lf) {
                MUST_BREAK
            } else {
                CAN_BREAK
            }
        } else {
            break_between(classes[i], classes[i + 1])
        };
        let flags = u8::from(is_whitespace(code)) << 4 | u8::from(code == 0xAD) << 5;
        out[at] = before | after << 2 | flags;
        // The second unit of a pair: inside the character.
        if units == 2 {
            out[at] = before | MAY_NOT_BREAK << 2 | flags;
            out[at + 1] = MAY_NOT_BREAK | after << 2 | flags;
        }
    }
    out
}

// ── Shaping ──

/// What GetGlyphs makes of a text: for each code unit its cluster's first
/// glyph and its DWRITE_SHAPING_TEXT_PROPERTIES, and the glyphs with
/// their DWRITE_SHAPING_GLYPH_PROPERTIES.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Shaped {
    pub clusters: Vec<u16>,
    pub text_props: Vec<u16>,
    pub glyphs: Vec<u16>,
    pub glyph_props: Vec<u16>,
}

/// DWRITE_SHAPING_TEXT_PROPERTIES' isShapedAlone and canBreakShapingAfter.
const SHAPED_ALONE: u16 = 1;
const CAN_BREAK_SHAPING_AFTER: u16 = 4;
/// DWRITE_SHAPING_GLYPH_PROPERTIES: justification (bits 0-3: 2 a
/// character, 4 a blank), isClusterStart, isDiacritic, isZeroWidthSpace;
/// Windows also sets bit 8 (reserved) on every glyph of a cmap.
const JUSTIFY_CHARACTER: u16 = 2;
const JUSTIFY_BLANK: u16 = 4;
const CLUSTER_START: u16 = 0x10;
const DIACRITIC: u16 = 0x20;
const ZERO_WIDTH_SPACE: u16 = 0x40;
const MAPPED: u16 = 0x100;

/// The character a right-to-left run draws in place of a mirrored one.
pub(crate) fn mirrored(code: u32) -> u32 {
    match code {
        0x28 => 0x29,
        0x29 => 0x28,
        0x3C => 0x3E,
        0x3E => 0x3C,
        0x5B => 0x5D,
        0x5D => 0x5B,
        0x7B => 0x7D,
        0x7D => 0x7B,
        0xAB => 0xBB,
        0xBB => 0xAB,
        0x2039 => 0x203A,
        0x203A => 0x2039,
        0x2264 => 0x2265,
        0x2265 => 0x2264,
        0x3008 => 0x3009,
        0x3009 => 0x3008,
        0x300A => 0x300B,
        0x300B => 0x300A,
        0x300C => 0x300D,
        0x300D => 0x300C,
        0x3010 => 0x3011,
        0x3011 => 0x3010,
        _ => code,
    }
}

/// Simple shaping, a glyph per character in the text's order (right to
/// left too: a run's glyphs are drawn from its right): `glyph_of` the
/// font's glyph of a character (0 when it has none). A combining mark is
/// a glyph of the cluster of the character before it; the zero-width
/// space is the space's glyph, of no width.
pub(super) fn shape(text: &[u16], rtl: bool, glyph_of: impl Fn(u32) -> u16) -> Shaped {
    let mut shaped = Shaped { clusters: vec![0; text.len()], text_props: vec![0; text.len()], ..Shaped::default() };
    let points = code_points(text);
    let mut cluster_start = 0u16;
    for (i, &(at, code, units)) in points.iter().enumerate() {
        let joins = i > 0 && is_mark(code);
        let glyph_index = shaped.glyphs.len() as u16;
        if !joins {
            cluster_start = glyph_index;
        }
        let code = if rtl { mirrored(code) } else { code };
        let (glyph, props) = if code == 0x200B {
            (glyph_of(0x20), MAPPED | CLUSTER_START | ZERO_WIDTH_SPACE)
        } else if joins {
            (glyph_of(code), MAPPED | DIACRITIC)
        } else if is_whitespace(code) || is_control(code) && code != 0xAD {
            (glyph_of(code), MAPPED | CLUSTER_START | JUSTIFY_BLANK)
        } else {
            (glyph_of(code), MAPPED | CLUSTER_START | JUSTIFY_CHARACTER)
        };
        shaped.glyphs.push(glyph);
        shaped.glyph_props.push(props);
        for unit in at..at + units {
            shaped.clusters[unit] = cluster_start;
        }
        // A cluster's last character may end a shaping run; the one
        // before a mark joined to it may not.
        if joins && at > 0 {
            shaped.text_props[at - 1] &= !CAN_BREAK_SHAPING_AFTER;
        }
        shaped.text_props[at + units - 1] = CAN_BREAK_SHAPING_AFTER | if code == 0x20 { SHAPED_ALONE } else { 0 };
    }
    shaped
}

/// The Uniscribe script whose OpenType features a run of a complex
/// script takes (`win32::lpk::needs_shaping`): its first character of a
/// complex script, else Latin (combining marks on Latin letters); None
/// for a run GDI would not shape.
fn complex_script(text: &[u16]) -> Option<u16> {
    use crate::win32::usp10::{self, script};
    if !crate::win32::lpk::needs_shaping(text) {
        return None;
    }
    let mut i = 0;
    while i < text.len() {
        let (s, units) = usp10::char_script(text, i);
        if usp10::is_complex_script(s) && !matches!(s, script::DIACRITICAL | script::SYMBOL | script::EMOJI | script::CONTROL | script::HANGUL | script::SURROGATES) {
            return Some(s);
        }
        i += units;
    }
    Some(script::LATIN)
}

/// GetGlyphs of a run of a complex script (`complex_script`) in a face:
/// simple shaping then the script's GSUB features (Arabic's joining
/// forms, lam-alef, the font's ligatures), the glyphs in logical order;
/// and the glyphs as GPOS places them. None when the run needs no
/// shaping or the face has no OpenType layout for it.
pub(super) fn shape_open_type(data: &crate::win32::fonts::FaceData, text: &[u16], rtl: bool) -> Option<(Shaped, Vec<crate::win32::usp10::opentype::Glyph>, u16)> {
    use crate::win32::{ttfont::LinkedGlyph, usp10::{self, shaping}};
    let s = complex_script(text)?;
    let tables = shaping::Tables { gsub: data.table(b"GSUB"), gpos: data.table(b"GPOS"), gdef: data.table(b"GDEF") };
    if tables.gsub.is_none() && tables.gpos.is_none() {
        return None;
    }
    if !shaping::script_in_font(s, text, |c| data.glyph_index(c), tables.gsub, tables.gpos) {
        return None;
    }
    let analysis = usp10::Analysis::new(s, rtl, u8::from(rtl));
    let logical = usp10::shape_logical(text, analysis, data.glyph_index(0x20), |_, code| LinkedGlyph { font: 0, glyph: data.glyph_index(code), visible: true });
    let ids: Vec<u16> = logical.glyphs.iter().map(|g| g.glyph).collect();
    let (run, buf) = shaping::substitute(tables, shaping::script_tag(s), [0; 4], s, text, &[], &logical, &ids, 0);
    let mut shaped = Shaped { clusters: run.cluster_of.iter().map(|&c| c as u16).collect(), text_props: vec![0; text.len()], ..Shaped::default() };
    shaped.glyphs = run.glyphs.iter().map(|g| g.glyph).collect();
    // Uniscribe's SCRIPT_VISATTR bits are DirectWrite's glyph
    // properties' (justification, cluster start, diacritic, zero width).
    shaped.glyph_props = run.attrs.iter().map(|&a| (a & 0x7F) | MAPPED).collect();
    for u in 0..text.len() {
        if shaped.clusters.get(u + 1) != Some(&shaped.clusters[u]) {
            shaped.text_props[u] = CAN_BREAK_SHAPING_AFTER | if text[u] == 0x20 { SHAPED_ALONE } else { 0 };
        }
    }
    Some((shaped, buf, s))
}

/// GetGlyphPlacements of a run of a complex script, in design units:
/// each glyph's advance (logical order) with GPOS's kerning, an attached
/// mark's none, and its offset (along the run's direction, up) that puts
/// it on its anchor. None when the glyphs are not what `shape_open_type`
/// makes of the text (the program's own), or the face has no GPOS.
pub(super) fn place_open_type(data: &crate::win32::fonts::FaceData, text: &[u16], rtl: bool, glyphs: &[u16], props: &[u16], advance: impl Fn(u16) -> i32) -> Option<(Vec<i32>, Vec<(i32, i32)>)> {
    use crate::win32::usp10::shaping;
    let (shaped, buf, s) = shape_open_type(data, text, rtl)?;
    if shaped.glyphs != glyphs || buf.len() != glyphs.len() {
        return None;
    }
    let tables = shaping::Tables { gsub: data.table(b"GSUB"), gpos: data.table(b"GPOS"), gdef: data.table(b"GDEF") };
    tables.gpos?;
    let positions = shaping::position(tables, shaping::script_tag(s), [0; 4], shaping::default_gpos(s), &buf);
    let n = glyphs.len();
    // Uniscribe's placements work in visual order (a right-to-left run's
    // from its right).
    let v = |l: usize| if rtl { n - 1 - l } else { l };
    let mut visual = vec![0; n];
    for l in 0..n {
        visual[v(l)] = if props.get(l).is_some_and(|&p| zero_width(p)) { 0 } else { advance(glyphs[l]) };
    }
    let offsets = shaping::placements(&positions, &buf, rtl, &mut visual, (1.0, 1.0));
    let advances = (0..n).map(|l| visual[v(l)]).collect();
    // DirectWrite's advanceOffset goes the run's way.
    let offsets = (0..n).map(|l| (if rtl { -offsets[v(l)].0 } else { offsets[v(l)].0 }, offsets[v(l)].1)).collect();
    Some((advances, offsets))
}

/// Whether a glyph of these DWRITE_SHAPING_GLYPH_PROPERTIES takes no
/// room: the zero-width space's, a combining mark's.
pub(super) fn zero_width(props: u16) -> bool {
    props & (ZERO_WIDTH_SPACE | DIACRITIC) != 0
}

/// The advances of glyphs in design units: each glyph's own (`advance`)
/// with the font's kerning with the glyph after it (`kern`), none for a
/// glyph of no width.
pub(super) fn design_advances(glyphs: &[u16], props: &[u16], advance: impl Fn(u16) -> i32, kern: impl Fn(u16, u16) -> i32) -> Vec<i32> {
    (0..glyphs.len())
        .map(|i| {
            if props.get(i).is_some_and(|&p| zero_width(p)) {
                return 0;
            }
            let next = (i + 1..glyphs.len()).find(|&j| !props.get(j).is_some_and(|&p| zero_width(p)));
            advance(glyphs[i]) + next.map_or(0, |j| kern(glyphs[i], glyphs[j]))
        })
        .collect()
}

/// A design-unit advance as GDI-compatible placements have it: in whole
/// pixels at the whole number of pixels per em nearest `ppem` (13 DIPs at
/// 1.25 pixels per DIP: 16), back in DIPs (`pixels_per_dip`). The
/// glyphs' own advances come in as GDI's widths in that size's design
/// units (`super::gdi_advance`), which this turns back into their pixels.
pub(super) fn gdi_advance(advance: i32, units_per_em: u16, ppem: f32, pixels_per_dip: f32) -> f32 {
    let ppem = (ppem + 0.5).floor();
    if !(ppem > 0.0) || units_per_em == 0 || !(pixels_per_dip > 0.0) {
        return advance as f32 * ppem.max(0.0) / f32::from(units_per_em.max(1));
    }
    (advance as f32 * ppem / f32::from(units_per_em)).round() / pixels_per_dip
}

/// GetTextComplexity: whether the text is all simple (a glyph per
/// character, nothing for shaping to change), how many characters from
/// its start are of the same kind as the first, and the glyphs of the
/// simple ones.
pub(super) fn text_complexity(text: &[u16], glyph_of: impl Fn(u32) -> u16) -> (bool, u32, Vec<u16>) {
    let simple = |unit: u16| {
        let code = u32::from(unit);
        !(0xD800..0xE000).contains(&code)
            && !is_control(code)
            && !is_mark(code)
            && matches!(script_of(code), None | Some(script::LATIN | script::GREEK | script::CYRILLIC | script::ARMENIAN | script::GEORGIAN))
            && !matches!(bidi_class(code), Bidi::R | Bidi::AL | Bidi::AN)
    };
    let Some(&first) = text.first() else { return (true, 0, Vec::new()) };
    let kind = simple(first);
    let run = text.iter().take_while(|&&u| simple(u) == kind).count();
    let glyphs = text[..run].iter().map(|&u| if kind { glyph_of(u32::from(u)) } else { 0 }).collect();
    (kind, run as u32, glyphs)
}

// ── The COM methods ──

use super::{coords_of, db_of, face_data, float_arg, int_at, kern_adjustment, object_in, program_call, release, trace, Object};
use super::{ApiContext, GuestMemory, E_INVALIDARG, E_NOT_SUFFICIENT_BUFFER, S_OK};

/// IDWriteTextAnalysisSource's GetTextAtPosition, GetParagraphReadingDirection
/// and GetNumberSubstitution; IDWriteTextAnalysisSink's SetScriptAnalysis,
/// SetLineBreakpoints, SetBidiLevel and SetNumberSubstitution.
const GET_TEXT_AT_POSITION: u32 = 3;
const GET_PARAGRAPH_READING_DIRECTION: u32 = 5;
const GET_LOCALE_NAME: u32 = 6;
const GET_NUMBER_SUBSTITUTION: u32 = 7;
const SET_SCRIPT_ANALYSIS: u32 = 3;
const SET_LINE_BREAKPOINTS: u32 = 4;
const SET_BIDI_LEVEL: u32 = 5;
const SET_NUMBER_SUBSTITUTION: u32 = 6;

/// The methods OTW has; the others answer E_NOTIMPL.
pub(super) fn implemented(method: &str) -> bool {
    matches!(
        method,
        "AnalyzeScript"
            | "AnalyzeBidi"
            | "AnalyzeNumberSubstitution"
            | "AnalyzeLineBreakpoints"
            | "GetGlyphs"
            | "GetGlyphPlacements"
            | "GetGdiCompatibleGlyphPlacements"
            | "GetScriptProperties"
            | "GetTextComplexity"
    )
}

/// A block of OTW's in the process's memory, freed when dropped... by hand:
/// `free` after the calls that use it.
fn scratch(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size.max(16)).unwrap_or(0)
}

fn free(ctx: &ApiContext, block: u32) {
    if block != 0 {
        ctx.shared.borrow_mut().heap.free(block);
    }
}

fn read_u16s(memory: &mut dyn GuestMemory, at: u64, count: u32) -> Vec<u16> {
    if at == 0 || count == 0 {
        return vec![0; count as usize];
    }
    let bytes = memory.read_bytes_at(at, count as usize * 2).unwrap_or_default();
    let mut out: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    out.resize(count as usize, 0);
    out
}

fn write_u16s(memory: &mut dyn GuestMemory, at: u64, values: &[u16]) {
    if at != 0 && !values.is_empty() {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes_at(at, &bytes);
    }
}

fn write_u32_at(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

/// `length` code units of the program's IDWriteTextAnalysisSource from
/// `position` on (fewer if it has fewer): GetTextAtPosition as many times
/// as it takes, each giving a pointer to its text and how many units are
/// there.
fn source_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32, length: u32) -> Vec<u16> {
    let out = scratch(ctx, 16);
    if out == 0 {
        return Vec::new();
    }
    let length = length.min(1 << 24);
    let mut text = Vec::new();
    while (text.len() as u32) < length {
        let at = position + text.len() as u32;
        let _ = memory.write_bytes(out, &[0; 16]);
        if !super::succeeded(program_call(memory, source, GET_TEXT_AT_POSITION, &[u64::from(at), u64::from(out), u64::from(out) + 8])) {
            break;
        }
        let (va, count) = (memory.read_ptr(out).unwrap_or(0), memory.read_u32(out + 8).unwrap_or(0));
        let count = count.min(length - text.len() as u32);
        if va == 0 || count == 0 {
            break;
        }
        let units = read_u16s(memory, va, count);
        text.extend(units);
    }
    free(ctx, out);
    text
}

/// Whether the source has text at `position` (after the part analysed).
fn has_text_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32) -> bool {
    !source_text(ctx, memory, source, position, 1).is_empty()
}

/// The face, its fonts' data and its instance's coordinates, of a font
/// face the program hands over (one of OTW's).
fn face_of(ctx: &ApiContext, object: u64) -> Option<(std::sync::Arc<crate::win32::fonts::FaceData>, Vec<f32>)> {
    let (Object::Face(face, _), set) = object_in(ctx, object)? else { return None };
    let db = db_of(ctx, set);
    let data = face_data(ctx, &db, face);
    let coords = coords_of(ctx, object as u32, &data);
    Some((data, coords))
}

/// A FLOAT argument at `index` (`this` is 0), `s` its S register in ARM64
/// code: in XMM`index` for the first four of x64 code, else in its stack
/// slot's low half (as 32-bit code has it).
fn float_at(memory: &mut dyn GuestMemory, a: &[u64], index: usize, s: usize) -> f32 {
    if memory.ptr_size() == 4 || (!memory.is_arm64() && index >= 4) {
        f32::from_bits(a.get(index).copied().unwrap_or(0) as u32)
    } else {
        float_arg(memory, a, index, s)
    }
}

/// An analyzer method: its HRESULT.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "AnalyzeScript" | "AnalyzeBidi" | "AnalyzeNumberSubstitution" | "AnalyzeLineBreakpoints" => {
            // (source, position, length, sink)
            let (source, position, length, sink) = (arg(1), arg(2) as u32, arg(3) as u32, arg(4));
            if source == 0 || sink == 0 {
                return E_INVALIDARG;
            }
            if length == 0 {
                return S_OK;
            }
            let result = match method {
                "AnalyzeScript" => analyze_script(ctx, memory, source, position, length, sink),
                "AnalyzeBidi" => analyze_bidi(ctx, memory, source, position, length, sink),
                "AnalyzeNumberSubstitution" => analyze_numbers(ctx, memory, source, position, length, sink),
                _ => analyze_breakpoints(ctx, memory, source, position, length, sink),
            };
            u64::from(result)
        }
        "GetGlyphs" => get_glyphs(ctx, memory, a),
        "GetGlyphPlacements" | "GetGdiCompatibleGlyphPlacements" => placements(ctx, memory, a, method == "GetGdiCompatibleGlyphPlacements"),
        "GetScriptProperties" => {
            // (DWRITE_SCRIPT_ANALYSIS by value, &properties)
            let (code, number, lookahead, justification, flags) = script_properties(arg(1) as u16);
            let mut bytes = Vec::with_capacity(20);
            bytes.extend_from_slice(code);
            for value in [number, lookahead, justification, flags] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            if arg(2) == 0 {
                return E_INVALIDARG;
            }
            let _ = memory.write_bytes_at(arg(2), &bytes);
            S_OK
        }
        "GetTextComplexity" => {
            // (text, length, face, &simple, &length read, &glyphs)
            let Some((data, _)) = face_of(ctx, arg(3)) else { return E_INVALIDARG };
            let text = read_u16s(memory, arg(1), (arg(2) as u32).min(1 << 24));
            let (simple, read, glyphs) = text_complexity(&text, |c| data.glyph_index(c));
            write_u32_at(memory, arg(4), u32::from(simple));
            write_u32_at(memory, arg(5), read);
            write_u16s(memory, arg(6), &glyphs);
            S_OK
        }
        _ => super::E_NOTIMPL,
    }
}

/// The HRESULT of a call into the program's sink: a failure ends the
/// analysis with it.
fn sink_failed(result: Option<u32>) -> Option<u32> {
    result.filter(|hr| hr & 0x8000_0000 != 0)
}

fn analyze_script(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32, length: u32, sink: u64) -> u32 {
    let text = source_text(ctx, memory, source, position, length);
    let block = scratch(ctx, 8);
    let mut result = S_OK as u32;
    for (start, units, script, shapes) in script_runs(&text) {
        let mut bytes = [0u8; 8];
        bytes[..2].copy_from_slice(&script.to_le_bytes());
        bytes[4..].copy_from_slice(&shapes.to_le_bytes());
        let _ = memory.write_bytes(block, &bytes);
        if trace() {
            eprintln!("[dwrite] SetScriptAnalysis {} {units} script {script} shapes {shapes}", position + start);
        }
        if let Some(hr) = sink_failed(program_call(memory, sink, SET_SCRIPT_ANALYSIS, &[u64::from(position + start), u64::from(units), u64::from(block)])) {
            result = hr;
            break;
        }
    }
    free(ctx, block);
    result
}

fn analyze_bidi(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32, length: u32, sink: u64) -> u32 {
    // DWRITE_READING_DIRECTION_RIGHT_TO_LEFT is 1.
    let rtl = program_call(memory, source, GET_PARAGRAPH_READING_DIRECTION, &[]) == Some(1);
    // The part alone: Windows never asks for the text before it, and a
    // part that starts inside an embedding or after an Arabic letter is
    // resolved as a text of its own (#834, run 50469593390). It asks the
    // source for the direction, the text and the locale's name, in that
    // order.
    let text = source_text(ctx, memory, source, position, length);
    let block = scratch(ctx, 16);
    if block != 0 {
        let _ = memory.write_bytes(block, &[0; 16]);
        let _ = program_call(memory, source, GET_LOCALE_NAME, &[u64::from(position), u64::from(block), u64::from(block) + 8]);
        free(ctx, block);
    }
    // A run per explicit and resolved level (Wine's AnalyzeBidi; its
    // tests, which pass on Windows, split "a LRE PDF b" in three).
    let resolved = bidi_resolve(&text, rtl, false);
    let (levels, explicit) = (resolved.levels, resolved.explicit);
    let mut start = 0;
    while start < levels.len() {
        let mut end = start + 1;
        while end < levels.len() && levels[end] == levels[start] && explicit[end] == explicit[start] {
            end += 1;
        }
        let args = [u64::from(position) + start as u64, (end - start) as u64, u64::from(explicit[start]), u64::from(levels[start])];
        if let Some(hr) = sink_failed(program_call(memory, sink, SET_BIDI_LEVEL, &args)) {
            return hr;
        }
        start = end;
    }
    S_OK as u32
}

/// DWRITE_NUMBER_SUBSTITUTION_METHOD's CONTEXTUAL, NATIONAL and
/// TRADITIONAL: the ones that put other digits in place of European ones
/// whatever the locale. FROM_CULTURE (of the locales OTW has, whose digits
/// are European) and NONE leave them, and Windows tells the sink nothing.
fn substitutes(ctx: &ApiContext, substitution: u64) -> bool {
    match object_in(ctx, substitution) {
        Some((Object::NumberSubstitution { method }, _)) => matches!(method, 1 | 3 | 4),
        _ => true,
    }
}

fn analyze_numbers(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32, length: u32, sink: u64) -> u32 {
    let block = scratch(ctx, 16);
    if block == 0 {
        return super::E_FAIL as u32;
    }
    let end = position.saturating_add(length);
    let mut at = position;
    let mut result = S_OK as u32;
    while at < end {
        let _ = memory.write_bytes(block, &[0; 16]);
        let called = program_call(memory, source, GET_NUMBER_SUBSTITUTION, &[u64::from(at), u64::from(block), u64::from(block) + 8]);
        let (count, substitution) = (memory.read_u32(block).unwrap_or(0), memory.read_ptr(block + 8).unwrap_or(0));
        if !super::succeeded(called) || count == 0 {
            break;
        }
        let count = count.min(end - at);
        if substitution != 0 {
            if substitutes(ctx, substitution) {
                if let Some(hr) = sink_failed(program_call(memory, sink, SET_NUMBER_SUBSTITUTION, &[u64::from(at), u64::from(count), substitution])) {
                    result = hr;
                }
            }
            // The source handed over a reference.
            release(ctx, memory, substitution);
        }
        if result != S_OK as u32 {
            break;
        }
        at += count;
    }
    free(ctx, block);
    result
}

fn analyze_breakpoints(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, position: u32, length: u32, sink: u64) -> u32 {
    let text = source_text(ctx, memory, source, position, length);
    if text.is_empty() {
        return S_OK as u32;
    }
    let at_end = !has_text_at(ctx, memory, source, position + text.len() as u32);
    let breakpoints = line_breakpoints(&text, position == 0, at_end);
    let block = scratch(ctx, breakpoints.len() as u32);
    if block == 0 {
        return super::E_FAIL as u32;
    }
    let _ = memory.write_bytes(block, &breakpoints);
    let result = sink_failed(program_call(memory, sink, SET_LINE_BREAKPOINTS, &[u64::from(position), breakpoints.len() as u64, u64::from(block)]));
    free(ctx, block);
    result.unwrap_or(S_OK as u32)
}

fn get_glyphs(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    // (text, length, face, sideways, right to left, &script analysis,
    // locale, number substitution, features, feature range lengths,
    // feature ranges, most glyphs, &cluster map, &text properties,
    // &glyphs, &glyph properties, &glyph count)
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let length = (arg(2) as u32).min(1 << 24);
    let (rtl, most) = (arg(5) as u32 != 0, arg(12) as u32);
    let (clusters, text_props, glyphs, glyph_props, count) = (arg(13), arg(14), arg(15), arg(16), arg(17));
    let Some((data, _)) = face_of(ctx, arg(3)) else { return E_INVALIDARG };
    if arg(1) == 0 || count == 0 {
        return E_INVALIDARG;
    }
    let text = read_u16s(memory, arg(1), length);
    let shaped = match shape_open_type(&data, &text, rtl) {
        Some((shaped, ..)) => shaped,
        None => shape(&text, rtl, |c| data.glyph_index(c)),
    };
    if trace() {
        eprintln!("[dwrite] GetGlyphs {} units -> {} glyphs (room for {most})", text.len(), shaped.glyphs.len());
    }
    if shaped.glyphs.len() as u32 > most {
        return E_NOT_SUFFICIENT_BUFFER;
    }
    write_u16s(memory, clusters, &shaped.clusters);
    write_u16s(memory, text_props, &shaped.text_props);
    write_u16s(memory, glyphs, &shaped.glyphs);
    write_u16s(memory, glyph_props, &shaped.glyph_props);
    write_u32_at(memory, count, shaped.glyphs.len() as u32);
    S_OK
}

fn placements(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], gdi: bool) -> u64 {
    // (text, cluster map, text properties, length, glyphs, glyph
    // properties, count, face, em size, [pixels per dip, transform,
    // natural,] sideways, right to left, &script analysis, locale,
    // features, feature range lengths, feature ranges, &advances,
    // &offsets)
    let floats = if gdi { 2 } else { 1 };
    let at = |memory: &mut dyn GuestMemory, position: usize| a.get(int_at(memory, position, floats)).copied().unwrap_or(0);
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let em = float_at(memory, a, 9, 0);
    let (pixels_per_dip, transform) = if gdi { (float_at(memory, a, 10, 1), at(memory, 11)) } else { (1.0, 0) };
    let after = if gdi { 13 } else { 10 };
    let sideways = at(memory, after) as u32 != 0;
    let (advances_out, offsets_out) = (at(memory, after + 7), at(memory, after + 8));
    let count = (arg(7) as u32).min(1 << 24);
    let Some((data, coords)) = face_of(ctx, arg(8)) else { return E_INVALIDARG };
    if count == 0 {
        return S_OK;
    }
    if arg(5) == 0 || advances_out == 0 {
        return E_INVALIDARG;
    }
    let glyphs = read_u16s(memory, arg(5), count);
    let props = read_u16s(memory, arg(6), count);
    let kern = data.table(b"kern").unwrap_or(&[]);
    let metric = if sideways { 4 } else { 1 };
    // A run of a complex script: GPOS (the text, its length, and the
    // run's direction before the em size's arguments).
    let rtl = at(memory, after + 1) as u32 != 0;
    let text = if arg(1) != 0 && !sideways { read_u16s(memory, arg(1), (arg(4) as u32).min(1 << 24)) } else { Vec::new() };
    // The transform's vertical scale (a DWRITE_MATRIX's m21, m22).
    let scale = if transform == 0 {
        1.0
    } else {
        let m = memory.read_bytes_at(transform, 16).unwrap_or_else(|| vec![0; 16]);
        let f = |i: usize| f32::from_le_bytes([m[i * 4], m[i * 4 + 1], m[i * 4 + 2], m[i * 4 + 3]]);
        let s = (f(2) * f(2) + f(3) * f(3)).sqrt();
        if s > 0.0 { s } else { 1.0 }
    };
    let ppd = if pixels_per_dip > 0.0 { pixels_per_dip } else { 1.0 };
    // GDI-compatible: each glyph's advance is GDI's at that size, the
    // one the font's instructions leave (#905).
    let natural = gdi && at(memory, 12) as u32 != 0;
    let fitted = !sideways && coords.iter().all(|&c| c == 0.0);
    let advance = |g: u16| {
        let design = data.glyph_metrics_at(g, &coords)[metric];
        if gdi { super::gdi_advance(&data, g, design, em * ppd * scale, natural, fitted) } else { design }
    };
    let open_type = place_open_type(&data, &text, rtl, &glyphs, &props, advance);
    let (design, design_offsets) = match open_type {
        Some((advances, offsets)) => (advances, offsets),
        None => (design_advances(&glyphs, &props, advance, |l, r| if sideways { 0 } else { kern_adjustment(kern, l, r) }), Vec::new()),
    };
    let advances: Vec<f32> = if gdi {
        design.iter().map(|&d| gdi_advance(d, data.units_per_em, em * ppd * scale, ppd * scale)).collect()
    } else {
        let scale = em / f32::from(data.units_per_em.max(1));
        design.iter().map(|&d| d as f32 * scale).collect()
    };
    let bytes: Vec<u8> = advances.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(advances_out, &bytes);
    if offsets_out != 0 {
        let _ = memory.fill_bytes_at(offsets_out, 0, count as usize * 8);
        if design_offsets.iter().any(|&o| o != (0, 0)) {
            // DWRITE_GLYPH_OFFSET: advanceOffset, ascenderOffset, in DIPs.
            let scale = em / f32::from(data.units_per_em.max(1));
            let bytes: Vec<u8> = design_offsets.iter().flat_map(|&(du, dv)| [(du as f32 * scale).to_le_bytes(), (dv as f32 * scale).to_le_bytes()].concat()).collect();
            let _ = memory.write_bytes_at(offsets_out, &bytes);
        }
    }
    S_OK
}

#[cfg(test)]
mod tests {
    //! The expected values are what Windows 11's DirectWrite answered for
    //! the same strings and LiberationSans (fonts/), recorded by
    //! scripts/windows-oracle/textanalyzer.cpp (run 49656817041; the
    //! AnalyzeBidi lines of #818's strings: run 50305170450).
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn liberation() -> (std::sync::Arc<Vec<u8>>, crate::win32::fonts::FaceData) {
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/LiberationSans-Regular.ttf"));
        let bytes = std::sync::Arc::new(std::fs::read(path).unwrap());
        (bytes.clone(), crate::win32::fonts::FaceData::parse(bytes, 0))
    }

    #[test]
    fn scripts_are_windows_numbers_and_neutrals_join_the_run_before() {
        assert_eq!(script_runs(&units("Hello from WPF")), [(0, 14, 49, 0)]);
        // Controls are runs of their own, NO_VISUAL.
        assert_eq!(script_runs(&units("a b\r\nc\td")), [(0, 3, 49, 0), (3, 2, 1, 1), (5, 1, 49, 0), (6, 1, 1, 1), (7, 1, 49, 0)]);
        // The space and digits stay Latin; "!" after Hebrew is Hebrew.
        assert_eq!(script_runs(&units("abc 123 \u{5E9}\u{5DC}\u{5D5}\u{5DD}!")), [(0, 8, 49, 0), (8, 5, 36, 0)]);
        assert_eq!(script_runs(&units("\u{65E5}\u{672C}\u{8A9E}\u{30C6}\u{30AD}\u{30B9}\u{30C8}.")), [(0, 3, 33, 0), (3, 5, 44, 0)]);
        assert_eq!(script_runs(&units("\u{391}\u{3B2}\u{3B3} \u{416}\u{436} \u{627}\u{644}")), [(0, 4, 30, 0), (4, 3, 22, 0), (7, 2, 3, 0)]);
        // Spaces between controls: no script (0); a control does not
        // pass a script on.
        assert_eq!(script_runs(&units("\u{AD}\u{200B}\u{A0} \u{2028}z")), [(0, 2, 1, 1), (2, 2, 0, 0), (4, 1, 1, 1), (5, 1, 49, 0)]);
        // A part of the text with no letters: a mark, spaces, an emoji.
        assert_eq!(script_runs(&units("\u{301} \u{1F600} ")), [(0, 5, 0, 0)]);
        assert_eq!(script_runs(&units("e\u{301} \u{1F600} A")), [(0, 7, 49, 0)]);
    }

    #[test]
    fn script_properties_are_windows() {
        assert_eq!(script_properties(script::LATIN), (b"Latn", 215, 1, 0x20, 2 | 4));
        assert_eq!(script_properties(script::GREEK), (b"Grek", 200, 1, 0x20, 2 | 4));
        assert_eq!(script_properties(script::HAN), (b"Hani", 500, 8, 0x20, 4 | 8));
        assert_eq!(script_properties(script::COMMON), (b"Zyyy", 998, 1, 0x20, 2 | 4));
    }

    /// Bidi runs: (first unit, units, level).
    fn bidi_runs(text: &str, rtl: bool) -> Vec<(usize, usize, u8)> {
        let levels = bidi_resolve(&units(text), rtl, false).levels;
        let mut runs: Vec<(usize, usize, u8)> = Vec::new();
        for (i, &level) in levels.iter().enumerate() {
            match runs.last_mut() {
                Some(run) if run.2 == level => run.1 += 1,
                _ => runs.push((i, 1, level)),
            }
        }
        runs
    }

    #[test]
    fn bidi_levels_are_windows() {
        assert_eq!(bidi_runs("Hello from WPF", false), [(0, 14, 0)]);
        assert_eq!(bidi_runs("Hello from WPF", true), [(0, 14, 2)]);
        // Separators are at the paragraph's level.
        assert_eq!(bidi_runs("a b\r\nc\td", true), [(0, 3, 2), (3, 2, 1), (5, 1, 2), (6, 1, 1), (7, 1, 2)]);
        let hebrew = "abc 123 \u{5E9}\u{5DC}\u{5D5}\u{5DD}!";
        assert_eq!(bidi_runs(hebrew, false), [(0, 8, 0), (8, 4, 1), (12, 1, 0)]);
        assert_eq!(bidi_runs(hebrew, true), [(0, 7, 2), (7, 6, 1)]);
        assert_eq!(bidi_runs("\u{65E5}\u{672C}\u{8A9E}\u{30C6}\u{30AD}\u{30B9}\u{30C8}.", true), [(0, 7, 2), (7, 1, 1)]);
        assert_eq!(bidi_runs("\u{391}\u{3B2}\u{3B3} \u{416}\u{436} \u{627}\u{644}", false), [(0, 7, 0), (7, 2, 1)]);
        assert_eq!(bidi_runs("\u{391}\u{3B2}\u{3B3} \u{416}\u{436} \u{627}\u{644}", true), [(0, 6, 2), (6, 3, 1)]);
        assert_eq!(bidi_runs("\u{AD}\u{200B}\u{A0} \u{2028}z", true), [(0, 5, 1), (5, 1, 2)]);
        assert_eq!(bidi_runs("e\u{301} \u{1F600} A", true), [(0, 7, 2)]);
    }

    /// AnalyzeBidi's runs as the oracle prints them: (first unit, units,
    /// explicit level, resolved level), a run per pair of levels.
    fn bidi_level_runs(text: &str, rtl: bool) -> Vec<(usize, usize, u8, u8)> {
        let resolved = bidi_resolve(&units(text), rtl, false);
        let mut runs: Vec<(usize, usize, u8, u8)> = Vec::new();
        for (i, (&level, &explicit)) in resolved.levels.iter().zip(&resolved.explicit).enumerate() {
            match runs.last_mut() {
                Some(run) if (run.2, run.3) == (explicit, level) => run.1 += 1,
                _ => runs.push((i, 1, explicit, level)),
            }
        }
        runs
    }

    /// Windows-oracle data (#818): every `bidi START LENGTH explicit=E
    /// resolved=R` line scripts/windows-oracle/textanalyzer.cpp printed
    /// on Windows Server 2025 (10.0.26100.34034), run 50305170450 of
    /// 2026-12-18 (https://github.com/bkielbasa/otw/actions/runs/50305170450),
    /// per text and paragraph direction. It settles what Wine's tests
    /// left open: LRO and RLO report the level they start, like LRE and
    /// RLE, and resolve to the level before them; LRM, RLM and ALM are
    /// strong; the isolates are neutrals; and DirectWrite does pair
    /// brackets (rule N0: without it "a (b HEBREW) HEBREW" would end
    /// 1 1 1 left to right, and Windows answers 1 0 0 1).
    #[test]
    fn bidi_runs_with_marks_embeddings_and_brackets_are_windows() {
        type Runs = &'static [(usize, usize, u8, u8)];
        let measured: &[(&str, Runs, Runs)] = &[
            ("Hello from WPF", &[(0, 14, 0, 0)], &[(0, 14, 1, 2)]),
            ("Clicks: 0", &[(0, 9, 0, 0)], &[(0, 9, 1, 2)]),
            ("a b\r\nc\td", &[(0, 8, 0, 0)], &[(0, 3, 1, 2), (3, 2, 1, 1), (5, 1, 1, 2), (6, 1, 1, 1), (7, 1, 1, 2)]),
            ("abc 123 \u{5E9}\u{5DC}\u{5D5}\u{5DD}!", &[(0, 8, 0, 0), (8, 4, 0, 1), (12, 1, 0, 0)], &[(0, 7, 1, 2), (7, 6, 1, 1)]),
            ("\u{65E5}\u{672C}\u{8A9E}\u{30C6}\u{30AD}\u{30B9}\u{30C8}.", &[(0, 8, 0, 0)], &[(0, 7, 1, 2), (7, 1, 1, 1)]),
            ("x-y (z) \"q\", 3.5%", &[(0, 17, 0, 0)], &[(0, 17, 1, 2)]),
            ("e\u{301} \u{1F600} A", &[(0, 7, 0, 0)], &[(0, 7, 1, 2)]),
            ("\u{391}\u{3B2}\u{3B3} \u{416}\u{436} \u{627}\u{644}", &[(0, 7, 0, 0), (7, 2, 0, 1)], &[(0, 6, 1, 2), (6, 3, 1, 1)]),
            ("\u{AD}\u{200B}\u{A0} \u{2028}z", &[(0, 6, 0, 0)], &[(0, 5, 1, 1), (5, 1, 1, 2)]),
            // HEBREW ! RLM; abc ! LRM; ALM 1 2.
            ("\u{5D0}\u{5D1}\u{5D2}!\u{200F}", &[(0, 5, 0, 1)], &[(0, 5, 1, 1)]),
            ("abc!\u{200E}", &[(0, 5, 0, 0)], &[(0, 5, 1, 2)]),
            ("\u{61C}12", &[(0, 1, 0, 1), (1, 2, 0, 2)], &[(0, 1, 1, 1), (1, 2, 1, 2)]),
            // a RLE b c PDF d.
            ("a\u{202B}b c\u{202C}d", &[(0, 1, 0, 0), (1, 1, 1, 0), (2, 4, 1, 2), (6, 1, 0, 0)], &[(0, 1, 1, 2), (1, 1, 3, 2), (2, 4, 3, 4), (6, 1, 1, 2)]),
            // x RLO abc PDF y.
            ("x\u{202E}abc\u{202C}y", &[(0, 1, 0, 0), (1, 1, 1, 0), (2, 4, 1, 1), (6, 1, 0, 0)], &[(0, 1, 1, 2), (1, 1, 3, 2), (2, 4, 3, 3), (6, 1, 1, 2)]),
            // HEBREW LRE HEBREW 1 PDF: the PDF at the end keeps its level.
            ("\u{5D0}\u{202A}\u{5D1} 1\u{202C}", &[(0, 1, 0, 1), (1, 1, 2, 1), (2, 2, 2, 3), (4, 2, 2, 4)], &[(0, 1, 1, 1), (1, 1, 2, 1), (2, 2, 2, 3), (4, 2, 2, 4)]),
            // a RLI b PDI c: one neutral run.
            ("a \u{2067}b\u{2069} c", &[(0, 7, 0, 0)], &[(0, 7, 1, 2)]),
            // Paired brackets (N0).
            ("a (b \u{5D0}) \u{5D1}", &[(0, 5, 0, 0), (5, 1, 0, 1), (6, 2, 0, 0), (8, 1, 0, 1)], &[(0, 1, 1, 2), (1, 2, 1, 1), (3, 1, 1, 2), (4, 5, 1, 1)]),
            ("\u{5D0}\u{5D1}(\u{5D2}\u{5D3}[&ef]!)gh", &[(0, 2, 0, 1), (2, 1, 0, 0), (3, 2, 0, 1), (5, 9, 0, 0)], &[(0, 7, 1, 1), (7, 2, 1, 2), (9, 3, 1, 1), (12, 2, 1, 2)]),
            ("\u{627}\u{644} book(s)", &[(0, 2, 0, 1), (2, 8, 0, 0)], &[(0, 3, 1, 1), (3, 7, 1, 2)]),
            ("", &[], &[]),
        ];
        let mut wrong = Vec::new();
        for &(text, ltr, rtl) in measured {
            for (direction, want) in [(false, ltr), (true, rtl)] {
                let got = bidi_level_runs(text, direction);
                if got != want {
                    wrong.push(format!("{:04x?} rtl {direction}: OTW {got:?}, Windows {want:?}", units(text)));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// One text of `testdata/analyzebidi-windows.txt`: its name, code
    /// units, the part AnalyzeBidi was given (all of it when none is
    /// named), and the sink's calls (position, length, explicit level,
    /// resolved level) for a left-to-right and a right-to-left paragraph.
    struct Measured {
        name: &'static str,
        text: Vec<u16>,
        part: (usize, usize),
        whole: bool,
        runs: [Vec<(usize, usize, u8, u8)>; 2],
    }

    /// Windows' AnalyzeBidi lines (#834, run 50469593390; the file's
    /// header says how they are condensed).
    fn measured_bidi() -> Vec<Measured> {
        let mut all: Vec<Measured> = Vec::new();
        for line in include_str!("testdata/analyzebidi-windows.txt").lines() {
            if let Some(name) = line.strip_prefix("# ") {
                // (The header's lines are no names: no text follows them.)
                all.retain(|case| !case.text.is_empty());
                all.push(Measured { name, text: Vec::new(), part: (0, 0), whole: true, runs: [Vec::new(), Vec::new()] });
                continue;
            }
            let Some(case) = all.last_mut() else { continue };
            let (key, rest) = line.trim_start().split_once(' ').unwrap_or((line.trim(), ""));
            match key {
                "text" => {
                    for unit in rest.split_whitespace() {
                        let (code, count) = unit.split_once('*').map_or((unit, 1), |(code, count)| (code, count.parse().unwrap()));
                        case.text.extend(core::iter::repeat_n(u16::from_str_radix(code, 16).unwrap(), count));
                    }
                    case.part = (0, case.text.len());
                }
                "part" => {
                    let mut numbers = rest.split_whitespace().map(|n| n.parse::<usize>().unwrap());
                    case.part = (numbers.next().unwrap(), numbers.next().unwrap());
                    case.whole = false;
                }
                "ltr" | "rtl" => {
                    let runs = &mut case.runs[usize::from(key == "rtl")];
                    for run in rest.split_whitespace() {
                        let (place, levels) = run.split_once(':').unwrap();
                        let (start, length) = place.split_once('+').unwrap();
                        let (explicit, resolved) = levels.split_once('/').unwrap();
                        runs.push((start.parse().unwrap(), length.parse().unwrap(), explicit.parse().unwrap(), resolved.parse().unwrap()));
                    }
                }
                // What a part's source was asked, in Windows' order.
                "asked" => assert_eq!(rest, format!("GetParagraphReadingDirection; GetTextAtPosition {0}; GetLocaleName {0}", case.part.0), "{}", case.name),
                _ => {}
            }
        }
        all.retain(|case| !case.text.is_empty());
        all
    }

    /// #834: every text Windows' AnalyzeBidi was asked about gets the
    /// explicit and resolved levels Windows gave it, in both paragraph
    /// directions: LRO, the isolates (matched, unmatched, holding the
    /// other direction), PDFs with nothing to close, embeddings past the
    /// depth of 61, nested embeddings and overrides, and a bracket pair
    /// with every kind of text before, inside and after it, across
    /// embeddings, nested, crossing, under overrides and 600 deep.
    #[test]
    fn analyze_bidi_is_windows_for_every_measured_text() {
        let cases = measured_bidi();
        assert!(cases.len() > 700, "{} texts", cases.len());
        let mut wrong = Vec::new();
        for case in cases.iter().filter(|case| case.whole) {
            let text = String::from_utf16(&case.text).unwrap();
            for (rtl, want) in [(false, &case.runs[0]), (true, &case.runs[1])] {
                let got = bidi_level_runs(&text, rtl);
                if &got != want {
                    wrong.push(format!("{} rtl {rtl}: OTW {got:?}, Windows {want:?}", case.name));
                }
            }
        }
        assert!(wrong.is_empty(), "{} of {} wrong: {:#?}", wrong.len(), cases.len() * 2, &wrong[..wrong.len().min(12)]);
    }

    /// #834: a part of a text (AnalyzeBidi with a position): resolved
    /// alone, whatever is before it (inside an embedding or an override,
    /// after an Arabic letter, inside a bracket pair, a second
    /// paragraph), the sink told positions in the whole text; and the
    /// source asked what Windows asks it, in its order: the direction,
    /// the text at the position, the locale's name there, and never the
    /// text before the position. In 32- and 64-bit programs.
    #[test]
    fn analyze_bidi_is_windows_for_a_part_of_a_text() {
        let ctx = ApiContext::default();
        let cases = measured_bidi();
        let parts: Vec<&Measured> = cases.iter().filter(|case| !case.whole).collect();
        assert_eq!(parts.len(), 15);
        for ptr_size in [4, 8] {
            for case in &parts {
                for (rtl, want) in [(false, &case.runs[0]), (true, &case.runs[1])] {
                    let mut m = Program::new(ptr_size, &String::from_utf16(&case.text).unwrap());
                    m.rtl = rtl;
                    let analyzer = analyzer(&ctx, &mut m);
                    m.source_calls.clear();
                    let (position, length) = (case.part.0 as u64, case.part.1 as u64);
                    assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeBidi", &[analyzer, u64::from(SOURCE), position, length, u64::from(SINK)]), S_OK, "{}", case.name);
                    let got: Vec<(usize, usize, u8, u8)> = m.heard.iter().map(|heard| match *heard {
                        Heard::Bidi(at, length, explicit, resolved) => (at as usize, length as usize, explicit as u8, resolved as u8),
                        ref other => panic!("{}: {other:?}", case.name),
                    }).collect();
                    assert_eq!(&got, want, "{ptr_size}: {} rtl {rtl}", case.name);
                    assert_eq!(m.source_calls, [(5, m.source_calls[0].1), (3, position), (6, position)], "{ptr_size}: {} rtl {rtl}", case.name);
                }
            }
        }
    }

    /// #834, by name: what the measurements settled, each on the line
    /// that shows it (all of them are in the file the tests above replay).
    #[test]
    fn direct_writes_bidi_differs_from_unicodes_where_windows_does() {
        let levels = |text: &str, rtl: bool| bidi_resolve(&units(text), rtl, false).levels;
        let explicit = |text: &str, rtl: bool| bidi_resolve(&units(text), rtl, false).explicit;
        let (lre, rle, pdf, lro, rlo, lri, rli, fsi, pdi) = ("\u{202a}", "\u{202b}", "\u{202c}", "\u{202d}", "\u{202e}", "\u{2066}", "\u{2067}", "\u{2068}", "\u{2069}");
        let h = "\u{5d0}";
        // LRO: Hebrew at the override's level, the code itself at the
        // level before it, reporting the one it starts.
        assert_eq!(levels(&format!("a{lro}{h}{h}{pdf}b"), false), [0, 0, 2, 2, 2, 0]);
        assert_eq!(explicit(&format!("a{lro}{h}{h}{pdf}b"), false), [0, 2, 2, 2, 2, 0]);
        // An isolate code takes the level before it: the PDI after
        // Hebrew is at 1 (a neutral would be at 0), one at the end too.
        for start in [lri, rli, fsi] {
            assert_eq!(levels(&format!("a {start}{h}{h}{pdi} b"), false), [0, 0, 0, 1, 1, 1, 0, 0], "{start:?}");
            assert_eq!(explicit(&format!("a {start}{h}{h}{pdi} b"), false), [0; 8]);
        }
        assert_eq!(levels(&format!("a{rli}"), true), [2, 2]);
        assert_eq!(levels(&format!("a{pdi}{h}"), true), [2, 2, 1]);
        // A PDF with nothing to close is at the level before it.
        assert_eq!(levels(&format!("a{pdf}{h}"), true), [2, 2, 1]);
        assert_eq!(explicit(&format!("a{pdf}{pdf}b"), false), [0; 4]);
        // The deepest embedding is 61: 31 RLEs reach it, the 32nd starts
        // nothing and reports the level it is in.
        let nested = |n: usize| format!("x{}a{}y", rle.repeat(n), pdf.repeat(n));
        assert_eq!(explicit(&nested(31), false)[30..33], [59, 61, 61]);
        assert_eq!(explicit(&nested(32), false)[30..35], [59, 61, 61, 61, 61]);
        assert_eq!(levels(&nested(32), false)[33], 62, "the letter");
        // An embedding inside an override is not overridden.
        assert_eq!(levels(&format!("{rlo}a{lre}b{pdf}c{pdf}d"), false), [0, 1, 1, 2, 2, 1, 1, 0]);
        // The run after an embedding starts from the embedding's
        // direction, not from the level its text was resolved to: the
        // space after "RLE b PDF" in a right-to-left paragraph is at 1.
        assert_eq!(levels(&format!("a {rle}b{pdf} c"), true), [2, 1, 1, 4, 4, 1, 2]);
        // Brackets: with Hebrew inside and after the pair, the pair is
        // right to left though Latin is before it (Unicode's N0 looks
        // before only).
        assert_eq!(levels(&format!("a({h}){h}"), false), [0, 1, 1, 1, 1]);
        assert_eq!(levels(&format!("a({h})b"), false), [0, 0, 1, 0, 0]);
        // A pair with no strong text inside is right to left only
        // between right-to-left text; a European digit is no strong
        // text, an Arabic one is right to left.
        assert_eq!(levels(&format!("{h}(){h}"), false), [1, 1, 1, 1]);
        assert_eq!(levels(&format!("{h}()1"), false), [1, 0, 0, 2]);
        assert_eq!(levels(&format!("{h}(1)a"), false), [1, 0, 2, 0, 0]);
        assert_eq!(levels(&format!("{h}(\u{661})a"), false), [1, 1, 2, 1, 0]);
        // A pair round an embedding: the embedded text counts as strong
        // text of the embedding's direction, whatever is in it.
        assert_eq!(levels(&format!("a({rle}a{pdf}){h}"), false), [0, 1, 1, 2, 2, 1, 1]);
        assert_eq!(levels(&format!("a({lre}{h}{pdf}){h}"), false), [0, 0, 0, 3, 3, 0, 1]);
        // U+2329 and U+3009 are no pair (Unicode's canonical equivalents).
        assert_eq!(levels(&format!("a \u{2329}b {h}\u{3009} {h}"), false), [0, 0, 0, 0, 0, 1, 1, 1, 1]);
        assert_eq!(levels(&format!("a \u{2329}b {h}\u{232a} {h}"), false), [0, 0, 0, 0, 0, 1, 0, 0, 1]);
        // 600 brackets deep still pair.
        let deep = format!("a {}b {h}{} {h}", "(".repeat(600), ")".repeat(600));
        assert_eq!(levels(&deep, false)[605..], [[0; 601].as_slice(), &[1]].concat());
    }

    #[test]
    fn directional_marks_are_strong() {
        // #808: "HEBREW! RLM" in a left-to-right paragraph: the mark holds
        // the "!" right to left (it was a neutral, and "!" went with the
        // paragraph).
        let levels = |text: &str, rtl: bool| bidi_resolve(&units(text), rtl, false).levels;
        assert_eq!(levels("\u{5d0}\u{5d1}!\u{200f}", false), [1, 1, 1, 1]);
        assert_eq!(levels("\u{5d0}\u{5d1}!", false), [1, 1, 0]);
        // LRM in a right-to-left paragraph holds "!" with the Latin.
        assert_eq!(levels("ab!\u{200e}", true), [2, 2, 2, 2]);
        assert_eq!(levels("ab!", true), [2, 2, 1]);
        // ALM: Arabic, so the digits after it are Arabic numbers (W2).
        assert_eq!(levels("\u{61c}12", false), [1, 2, 2]);
        // The marks themselves are strong.
        assert_eq!(bidi_resolve(&units("\u{200e}\u{200f}\u{61c}"), false, false).strengths, [2, 2, 2]);
    }

    #[test]
    fn embeddings_and_overrides_take_their_levels() {
        // #808: a RLE b c PDF d: b and c in an embedding at level 1 (Latin
        // there at 2); the codes take the level before them.
        let r = bidi_resolve(&units("a\u{202b}b c\u{202c}d"), false, false);
        assert_eq!(r.levels, [0, 0, 2, 2, 2, 2, 0]);
        assert_eq!(r.explicit, [0, 1, 1, 1, 1, 1, 0]);
        // RLO: Latin letters right to left; the PDF at the end keeps its
        // level (Windows: "LRE a b PDF" is 0 2 2 2).
        let r = bidi_resolve(&units("\u{202e}abc\u{202c}"), false, false);
        assert_eq!(r.levels, [0, 1, 1, 1, 1]);
        assert_eq!(r.explicit, [1, 1, 1, 1, 1]);
        // LRO in a right-to-left paragraph: Hebrew at 2.
        assert_eq!(bidi_resolve(&units("\u{202d}\u{5d0}\u{5d1}\u{202c}"), true, false).levels, [1, 2, 2, 2]);
        // Isolates are neutrals in DirectWrite (Windows: "RLI a b PDI"
        // is all at 0, explicit levels too).
        let r = bidi_resolve(&units("a \u{2067}b\u{2069} c"), false, false);
        assert_eq!(r.levels, [0; 7]);
        assert_eq!(r.explicit, [0; 7]);
    }

    #[test]
    fn bracket_pairs_take_the_direction_of_what_they_hold() {
        // #813 (UAX #9's N0 examples): "a (b HEBREW) HEBREW" left to
        // right: the pair holds Latin, so ")" is left to right, not taken
        // by the Hebrew round it.
        let levels = |text: &str, rtl: bool| bidi_resolve(&units(text), rtl, false).levels;
        assert_eq!(levels("a (b \u{5d0}) \u{5d1}", false), [0, 0, 0, 0, 0, 1, 0, 0, 1]);
        // "AB(CD[&ef]!)gh" right to left (capitals Hebrew): both pairs
        // right to left, ef and gh left to right.
        let text = "\u{5d0}\u{5d1}(\u{5d2}\u{5d3}[&ef]!)gh";
        assert_eq!(levels(text, true), [1, 1, 1, 1, 1, 1, 1, 2, 2, 1, 1, 1, 2, 2]);
        // "ARABIC book(s)" right to left: the pair holds Latin after
        // Latin, so it is left to right ("(book(s" before N0).
        assert_eq!(levels("\u{627}\u{644} book(s)", true), [1, 1, 1, 2, 2, 2, 2, 2, 2, 2]);
        // Without brackets nothing changes: N1 and N2 as before.
        assert_eq!(levels("a b \u{5d0}! \u{5d1}", false), [0, 0, 0, 0, 1, 1, 1, 1]);
    }

    /// Breakpoints as the oracle prints them: before, after, w, s.
    fn printed(breakpoints: &[u8]) -> String {
        breakpoints
            .iter()
            .map(|b| format!("{}{}{}{}", b & 3, b >> 2 & 3, if b & 16 != 0 { 'w' } else { '-' }, if b & 32 != 0 { 's' } else { '-' }))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn line_breakpoints_are_windows() {
        let whole = |text: &str| printed(&line_breakpoints(&units(text), true, true));
        assert_eq!(whole("Hello from WPF"), "22-- 22-- 22-- 22-- 22-- 21w- 12-- 22-- 22-- 22-- 21w- 12-- 22-- 21--");
        assert_eq!(whole("Clicks: 0"), "22-- 22-- 22-- 22-- 22-- 22-- 22-- 21w- 11--");
        assert_eq!(whole("a b\r\nc\td"), "22-- 21w- 12-- 22w- 23w- 32-- 21w- 11--");
        assert_eq!(whole("\u{65E5}\u{672C}\u{8A9E}\u{30C6}\u{30AD}\u{30B9}\u{30C8}."), "21-- 11-- 11-- 11-- 11-- 11-- 12-- 21--");
        assert_eq!(whole("x-y (z) \"q\", 3.5%"), "22-- 21-- 12-- 21w- 12-- 22-- 22-- 21w- 12-- 22-- 22-- 22-- 21w- 12-- 22-- 22-- 21--");
        assert_eq!(whole("e\u{301} \u{1F600} A"), "22-- 22-- 21w- 12-- 22-- 21w- 11--");
        assert_eq!(whole("\u{AD}\u{200B}\u{A0} \u{2028}z"), "22-s 21-- 12w- 22w- 23w- 31--");
        assert_eq!(whole("abc 123 \u{5E9}\u{5DC}\u{5D5}\u{5DD}!"), "22-- 22-- 22-- 21w- 12-- 22-- 22-- 21w- 12-- 22-- 22-- 22-- 21--");
        // A part of a text: neutral at both edges.
        let part = printed(&line_breakpoints(&units("Hello from WPF")[1..13], false, false));
        assert_eq!(part, "02-- 22-- 22-- 22-- 21w- 12-- 22-- 22-- 22-- 21w- 12-- 20--");
        let part = printed(&line_breakpoints(&units("a b\r\nc\td")[1..7], false, false));
        assert_eq!(part, "01w- 12-- 22w- 23w- 32-- 20w-");
    }

    #[test]
    fn glyphs_are_a_glyph_per_character_with_windows_properties() {
        let (_, data) = liberation();
        let shaped = |text: &str, rtl: bool| shape(&units(text), rtl, |c| data.glyph_index(c));
        let hello = shaped("Hello from WPF", false);
        assert_eq!(hello.glyphs, [43, 72, 79, 79, 82, 3, 73, 85, 82, 80, 3, 58, 51, 41]);
        assert_eq!(hello.clusters, (0..14).collect::<Vec<u16>>());
        assert_eq!(hello.text_props, [4, 4, 4, 4, 4, 5, 4, 4, 4, 4, 5, 4, 4, 4]);
        assert_eq!(hello.glyph_props, [0x112, 0x112, 0x112, 0x112, 0x112, 0x114, 0x112, 0x112, 0x112, 0x112, 0x114, 0x112, 0x112, 0x112]);
        assert_eq!(shaped("Hello from WPF", true), hello, "right to left: the same glyphs in the text's order");
        // Controls are blanks with the font's missing glyph.
        let controls = shaped("a b\r\nc\td", false);
        assert_eq!(controls.glyphs, [68, 3, 69, 0, 0, 70, 0, 71]);
        assert_eq!(controls.glyph_props, [0x112, 0x114, 0x112, 0x114, 0x114, 0x112, 0x114, 0x112]);
        // The soft hyphen is drawn; the zero-width space is the space's
        // glyph, of no width; a no-break space is a blank.
        let spaces = shaped("\u{AD}\u{200B}\u{A0} \u{2028}z", false);
        assert_eq!(spaces.glyphs, [111, 3, 98, 3, 0, 93]);
        assert_eq!(spaces.glyph_props, [0x112, 0x150, 0x114, 0x114, 0x114, 0x112]);
        assert_eq!(spaces.text_props, [4, 4, 4, 5, 4, 4]);
        // Right to left, brackets are mirrored.
        assert_eq!(shaped("x-y (z) \"q\", 3.5%", false).glyphs[4..7], [11, 93, 12]);
        assert_eq!(shaped("x-y (z) \"q\", 3.5%", true).glyphs[4..7], [12, 93, 11]);
        // A surrogate pair is one cluster; its first unit cannot end a
        // shaping run. (Windows makes "e" and its accent one glyph, é,
        // from the font's GSUB; OTW keeps the accent a glyph of the
        // cluster.)
        let emoji = shaped("e\u{301} \u{1F600} A", false);
        assert_eq!(emoji.clusters, [0, 0, 2, 3, 3, 4, 5]);
        assert_eq!(emoji.text_props, [0, 4, 5, 0, 4, 5, 4]);
        assert_eq!(emoji.glyphs[2..], [3, 0, 3, 36]);
        assert_eq!(emoji.glyph_props[0], 0x112);
        assert_eq!(emoji.glyph_props[1], 0x120, "the accent: a diacritic, not a cluster's start");
    }

    fn dejavu() -> crate::win32::fonts::FaceData {
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/DejaVuSans.ttf"));
        crate::win32::fonts::FaceData::parse(std::sync::Arc::new(std::fs::read(path).unwrap()), 0)
    }

    /// GetGlyphs of Arabic shapes it (#798): salam in DejaVu Sans is
    /// seen's initial form, lam-alef one ligature (lam and alef its
    /// cluster), meem, in the text's order.
    #[test]
    fn arabic_runs_take_their_joining_forms_and_ligatures() {
        let data = dejavu();
        let (shaped, _, script) = shape_open_type(&data, &units("سلام"), true).expect("shaped");
        assert_eq!(script, crate::win32::usp10::script::ARABIC);
        assert_eq!(shaped.glyphs, [5293, 5366, 1390]);
        assert_eq!(shaped.clusters, [0, 1, 1, 2]);
        assert!(shaped.glyph_props.iter().all(|&p| p & CLUSTER_START != 0 && p & MAPPED != 0));
        // Lam may not end a shaping run inside the ligature; alef may.
        assert_eq!(shaped.text_props[1] & CAN_BREAK_SHAPING_AFTER, 0);
        assert_eq!(shaped.text_props[2] & CAN_BREAK_SHAPING_AFTER, CAN_BREAK_SHAPING_AFTER);
        // The simple shaping's a glyph per letter.
        assert_eq!(shape(&units("سلام"), true, |c| data.glyph_index(c)).glyphs.len(), 4);
        // Latin needs none: GetGlyphs keeps a glyph per character.
        assert!(shape_open_type(&data, &units("office"), false).is_none());
    }

    /// GetGlyphPlacements puts a combining acute on its base by GPOS: no
    /// advance, an offset back and up; the glyphs a program made itself
    /// keep the plain advances.
    #[test]
    fn a_combining_mark_is_placed_on_its_base() {
        let data = dejavu();
        let text = units("a\u{301}");
        let (shaped, ..) = shape_open_type(&data, &text, false).expect("shaped");
        assert_eq!(shaped.glyphs, [68, 690]);
        let advance = |g: u16| data.glyph_metrics(g)[1];
        let (advances, offsets) = place_open_type(&data, &text, false, &shaped.glyphs, &shaped.glyph_props, advance).expect("placed");
        assert_eq!(advances, [advance(68), 0]);
        // The mark's anchor (-512, 1147) on the base's (586, 1147).
        assert_eq!(offsets, [(0, 0), (586 + 512 - advance(68), 0)]);
        assert!(place_open_type(&data, &text, false, &[68, 68], &shaped.glyph_props, advance).is_none());
    }

    fn advances_at(data: &crate::win32::fonts::FaceData, text: &str, em: f32) -> Vec<f32> {
        let shaped = shape(&units(text), false, |c| data.glyph_index(c));
        let kern = data.table(b"kern").unwrap_or(&[]);
        let design = design_advances(&shaped.glyphs, &shaped.glyph_props, |g| data.glyph_metrics(g)[1], |l, r| super::super::kern_adjustment(kern, l, r));
        design.iter().map(|&d| d as f32 * em / f32::from(data.units_per_em)).collect()
    }

    fn close(got: &[f32], want: &[f32]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 0.001, "{got:?} is not {want:?}");
        }
    }

    #[test]
    fn placements_are_the_fonts_advances_with_its_kerning() {
        let (_, data) = liberation();
        close(&advances_at(&data, "Hello from WPF", 24.0), &[17.3320, 13.3477, 5.3320, 5.3320, 13.3477, 6.6680, 6.6680, 7.9922, 13.3477, 19.9922, 6.6680, 22.6523, 16.0078, 14.6602]);
        close(&advances_at(&data, "x-y (z) \"q\", 3.5%", 24.0), &[12.0, 7.9922, 12.0, 6.6680, 7.9922, 12.0, 7.9922, 6.6680, 8.5195, 13.3477, 8.5195, 6.6680, 6.6680, 13.3477, 6.6680, 13.3477, 21.3398]);
        // The space before "A" is kerned (the font's kern table), the
        // zero-width space takes no room.
        let kerned = advances_at(&data, " A", 24.0);
        close(&kerned[..1], &[5.3438]);
        close(&advances_at(&data, "\u{AD}\u{200B}\u{A0}", 24.0), &[7.9922, 0.0, 6.6680]);
    }

    #[test]
    fn gdi_compatible_advances_are_whole_pixels_at_whole_pixels_per_em() {
        let (_, data) = liberation();
        // 13 DIPs at 1.25 pixels per DIP: 16 pixels per em; Windows'
        // GDI-natural advances ("Hello from WPF").
        let shaped = shape(&units("Hello from WPF"), false, |c| data.glyph_index(c));
        let got: Vec<f32> = shaped.glyphs.iter().map(|&g| gdi_advance(data.glyph_metrics(g)[1], data.units_per_em, 13.0 * 1.25, 1.25)).collect();
        close(&got, &[9.6, 7.2, 3.2, 3.2, 7.2, 3.2, 3.2, 4.0, 7.2, 10.4, 3.2, 12.0, 8.8, 8.0]);
    }

    #[test]
    fn simple_text_is_counted_from_its_start() {
        let (_, data) = liberation();
        let (simple, read, glyphs) = text_complexity(&units("Hello"), |c| data.glyph_index(c));
        assert_eq!((simple, read), (true, 5));
        assert_eq!(glyphs, [43, 72, 79, 79, 82]);
        let (simple, read, _) = text_complexity(&units("\u{5E9}\u{5DC}ab"), |c| data.glyph_index(c));
        assert_eq!((simple, read), (false, 2));
        assert_eq!(text_complexity(&[], |_| 0), (true, 0, Vec::new()));
    }

    // ── Through the COM interface, with a program's source and sink ──

    /// What the program's sink heard.
    #[derive(Debug, PartialEq)]
    enum Heard {
        Script(u64, u64, u16, u32),
        Breakpoints(u64, Vec<u8>),
        Bidi(u64, u64, u64, u64),
        Numbers(u64, u64, u64),
    }

    /// A program with an IDWriteTextAnalysisSource over `text` (handed out
    /// `piece` units at a time) and an IDWriteTextAnalysisSink.
    struct Program {
        memory: Sparse,
        text: Vec<u16>,
        piece: usize,
        rtl: bool,
        substitution: u64,
        heard: Vec<Heard>,
        asked: Vec<(u64, u64)>,
        /// Every call of the source's own methods: (slot, first argument).
        source_calls: Vec<(u64, u64)>,
    }

    const SOURCE: u32 = 0x1000;
    const SINK: u32 = 0x1100;
    const TABLES: u32 = 0x1200;
    const TEXT: u32 = 0x2000;
    const SOURCE_METHODS: u64 = 0x7000_0000;
    const SINK_METHODS: u64 = 0x7100_0000;

    impl Program {
        fn new(ptr_size: u32, text: &str) -> Self {
            let mut program = Program { memory: Sparse::new(ptr_size), text: units(text), piece: usize::MAX, rtl: false, substitution: 0, heard: Vec::new(), asked: Vec::new(), source_calls: Vec::new() };
            for slot in 0..8u32 {
                let _ = program.memory.write_ptr(TABLES + slot * ptr_size, SOURCE_METHODS + u64::from(slot));
                let _ = program.memory.write_ptr(TABLES + 0x80 + slot * ptr_size, SINK_METHODS + u64::from(slot));
            }
            let _ = program.memory.write_ptr(SOURCE, u64::from(TABLES));
            let _ = program.memory.write_ptr(SINK, u64::from(TABLES + 0x80));
            let bytes: Vec<u8> = program.text.iter().flat_map(|u| u.to_le_bytes()).collect();
            let _ = program.memory.write_bytes(TEXT, &bytes);
            program
        }
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let arg = |i: usize| args.get(i).copied().unwrap_or(0);
            if func >= SINK_METHODS {
                assert_eq!(arg(0), u64::from(SINK));
                let heard = match func - SINK_METHODS {
                    3 => {
                        let bytes = self.memory.read_bytes(arg(3) as u32, 8).unwrap();
                        Heard::Script(arg(1), arg(2), u16::from_le_bytes([bytes[0], bytes[1]]), u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]))
                    }
                    4 => Heard::Breakpoints(arg(1), self.memory.read_bytes(arg(3) as u32, arg(2) as usize).unwrap()),
                    5 => Heard::Bidi(arg(1), arg(2), arg(3), arg(4)),
                    6 => Heard::Numbers(arg(1), arg(2), arg(3)),
                    _ => return Some(1),
                };
                self.heard.push(heard);
                return Some(0);
            }
            assert_eq!(arg(0), u64::from(SOURCE));
            self.source_calls.push((func - SOURCE_METHODS, arg(1)));
            match func - SOURCE_METHODS {
                // GetTextAtPosition(position, &text, &count)
                3 => {
                    let at = arg(1) as usize;
                    self.asked.push((3, arg(1)));
                    let count = self.text.len().saturating_sub(at).min(self.piece);
                    let text = if count == 0 { 0 } else { u64::from(TEXT) + at as u64 * 2 };
                    let _ = self.memory.write_ptr(arg(2) as u32, text);
                    let _ = self.memory.write_u32(arg(3) as u32, count as u32);
                    Some(0)
                }
                5 => Some(u64::from(self.rtl)),
                // GetLocaleName(position, &length, &name)
                6 => {
                    let _ = self.memory.write_u32(arg(2) as u32, (self.text.len().saturating_sub(arg(1) as usize)) as u32);
                    let _ = self.memory.write_ptr(arg(3) as u32, 0);
                    Some(0)
                }
                // GetNumberSubstitution(position, &length, &substitution)
                7 => {
                    let _ = self.memory.write_u32(arg(2) as u32, (self.text.len() - arg(1) as usize) as u32);
                    let _ = self.memory.write_ptr(arg(3) as u32, self.substitution);
                    Some(0)
                }
                _ => Some(1),
            }
        }
    }

    fn dw(ctx: &ApiContext, m: &mut Program, name: &str, args: &[u64]) -> u64 {
        let outcome = super::super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
        if m.ptr_size() == 4 { u64::from(outcome.value) } else { outcome.wide.unwrap() }
    }

    fn analyzer(ctx: &ApiContext, m: &mut Program) -> u64 {
        let mut factory_out = 0x500;
        let _ = super::super::call(ctx, m, "DWriteCreateFactory", &[0, 0, factory_out]);
        let factory = m.read_ptr(factory_out as u32).unwrap();
        factory_out += 0x10;
        assert_eq!(dw(ctx, m, "DW_Factory_CreateTextAnalyzer", &[factory, factory_out]), S_OK);
        m.read_ptr(factory_out as u32).unwrap()
    }

    #[test]
    fn the_factory_makes_a_text_analyzer_that_is_also_an_idwritetextanalyzer1() {
        let ctx = ApiContext::default();
        let mut m = Program::new(8, "");
        let analyzer = analyzer(&ctx, &mut m);
        assert_ne!(analyzer, 0);
        for iid in ["b7e6163e-7f46-43b4-84b3-e4e6249c365d", "80dad800-e21f-4e83-96ce-bfcce500db7c"] {
            let _ = m.write_bytes(0x600, &super::super::guid_bytes(iid));
            assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_QueryInterface", &[analyzer, 0x600, 0x700]), S_OK, "{iid}");
            assert_eq!(m.read_ptr(0x700), Some(analyzer));
        }
        // The vtable has IDWriteTextAnalyzer1's methods in their slots.
        let table = m.read_ptr(analyzer as u32).unwrap() as u32;
        let slot = |m: &mut Program, i: u32| m.read_ptr(table + i * 8).unwrap() as u32;
        assert_eq!(slot(&mut m, 7), ctx.builtin_proc("DW_Analyzer_GetGlyphs"));
        assert_eq!(slot(&mut m, 9), ctx.builtin_proc("DW_Analyzer_GetGdiCompatibleGlyphPlacements"));
        assert_eq!(slot(&mut m, 14), ctx.builtin_proc("DW_Analyzer_GetScriptProperties"));
        assert_eq!(slot(&mut m, 15), ctx.builtin_proc("DW_Analyzer_GetTextComplexity"));
    }

    #[test]
    fn analyses_read_the_programs_source_and_tell_its_sink() {
        let ctx = ApiContext::default();
        let mut m = Program::new(8, "a b\r\nc\td");
        // The source hands out three units at a time (WPF's hands out
        // what it has).
        m.piece = 3;
        let analyzer = analyzer(&ctx, &mut m);
        let (source, sink) = (u64::from(SOURCE), u64::from(SINK));
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeScript", &[analyzer, source, 0, 8, sink]), S_OK);
        assert_eq!(m.heard, [Heard::Script(0, 3, 49, 0), Heard::Script(3, 2, 1, 1), Heard::Script(5, 1, 49, 0), Heard::Script(6, 1, 1, 1), Heard::Script(7, 1, 49, 0)]);
        m.heard.clear();
        // A part: its positions are the text's, its edges neutral.
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeLineBreakpoints", &[analyzer, source, 1, 6, sink]), S_OK);
        assert_eq!(m.heard, [Heard::Breakpoints(1, line_breakpoints(&units(" b\r\nc\t"), false, false))]);
        m.heard.clear();
        m.rtl = true;
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeBidi", &[analyzer, source, 0, 8, sink]), S_OK);
        assert_eq!(m.heard, [Heard::Bidi(0, 3, 1, 2), Heard::Bidi(3, 2, 1, 1), Heard::Bidi(5, 1, 1, 2), Heard::Bidi(6, 1, 1, 1), Heard::Bidi(7, 1, 1, 2)]);
        // No source or sink: E_INVALIDARG; nothing to analyse: S_OK.
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeScript", &[analyzer, 0, 0, 8, sink]), E_INVALIDARG);
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeScript", &[analyzer, source, 0, 0, sink]), S_OK);
    }

    /// Wine's test_AnalyzeBidi (dlls/dwrite/tests/analyzer.c), which
    /// passes on Windows: (text, right to left, explicit levels, resolved
    /// levels) per code unit, through AnalyzeBidi's sink calls.
    #[test]
    fn analyze_bidi_tells_explicit_and_resolved_levels_as_windows() {
        let (lre, rle, pdf, lri, rli, pdi) = ("\u{202a}", "\u{202b}", "\u{202c}", "\u{2066}", "\u{2067}", "\u{2069}");
        let arabic = "\u{645}\u{6cc}\u{200c}\u{6a9}\u{646}\u{645}";
        let zwnj_first = "\u{200c}\u{645}\u{6cc}\u{6a9}\u{646}\u{645}";
        let cases: Vec<(String, bool, Vec<u8>, Vec<u8>)> = vec![
            (arabic.into(), true, vec![1; 6], vec![1; 6]),
            (arabic.into(), false, vec![0; 6], vec![1; 6]),
            (zwnj_first.into(), true, vec![1; 6], vec![1; 6]),
            (zwnj_first.into(), false, vec![0; 6], vec![0, 1, 1, 1, 1, 1]),
            ("A\u{200c}B".into(), true, vec![1; 3], vec![2; 3]),
            ("A\u{200c}B".into(), false, vec![0; 3], vec![0; 3]),
            (format!("{lre}{pdf}ab"), false, vec![2, 2, 0, 0], vec![0; 4]),
            (format!("a{lre}{pdf}b"), false, vec![0, 2, 2, 0], vec![0; 4]),
            (format!("{rle}{pdf}ab"), false, vec![1, 1, 0, 0], vec![0; 4]),
            (format!("a{rle}{pdf}b"), false, vec![0, 1, 1, 0], vec![0; 4]),
            (format!("a{rle}{pdf}b"), true, vec![1, 3, 3, 1], vec![2; 4]),
            (format!("{lre}{pdf}ab"), true, vec![2, 2, 1, 1], vec![1, 1, 2, 2]),
            (format!("{pdf}ab"), false, vec![0; 3], vec![0; 3]),
            (format!("{lre}ab{pdf}"), false, vec![2; 4], vec![0, 2, 2, 2]),
            (format!("{lri}ab{pdi}"), false, vec![0; 4], vec![0; 4]),
            (format!("{rli}ab{pdi}"), false, vec![0; 4], vec![0; 4]),
        ];
        let ctx = ApiContext::default();
        for (text, rtl, explicit, resolved) in cases {
            let mut m = Program::new(8, &text);
            m.rtl = rtl;
            let analyzer = analyzer(&ctx, &mut m);
            let n = m.text.len() as u64;
            assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeBidi", &[analyzer, u64::from(SOURCE), 0, n, u64::from(SINK)]), S_OK);
            let (mut got_explicit, mut got_resolved) = (Vec::new(), Vec::new());
            for heard in &m.heard {
                let Heard::Bidi(at, length, e, r) = *heard else { panic!("{heard:?}") };
                assert_eq!(at as usize, got_explicit.len(), "{text:?}: runs in order");
                // A run per explicit and resolved level.
                assert!(got_explicit.last().is_none_or(|&last| (last, *got_resolved.last().unwrap()) != (e as u8, r as u8)), "{text:?}: {:?}", m.heard);
                got_explicit.extend(core::iter::repeat_n(e as u8, length as usize));
                got_resolved.extend(core::iter::repeat_n(r as u8, length as usize));
            }
            assert_eq!((got_explicit, got_resolved), (explicit, resolved), "{text:?} rtl {rtl}");
        }
    }

    /// The lines of DWBIDI.EXE and DWBIDI32.EXE (scripts/guests/dwbidi.c;
    /// #808, #813): name, text, right to left, and every code unit's
    /// explicit and resolved level as digits. Windows' answers (run
    /// 50305170450 for the strings asked there, Wine's test_AnalyzeBidi
    /// for the rest). The last field: the guest also drew the line in
    /// AnalyzeBidi's order beside GDI's ExtTextOutW of the logical text
    /// (`usp10::gdi_tests::analyze_bidis_order_draws_as_gdi_draws_the_logical_text`).
    const DWBIDI_LINES: [(&str, &str, bool, &str, &str, bool); 16] = [
        // #808: RLM after "!" holds it with the Hebrew before it.
        ("Hebrew ! RLM ltr", "\u{5d0}\u{5d1}\u{5d2}!\u{200f}", false, "00000", "11111", true),
        ("Hebrew ! ltr", "\u{5d0}\u{5d1}\u{5d2}!", false, "0000", "1110", true),
        // LRM after "!" holds it with the Latin before it.
        ("abc ! LRM rtl", "abc!\u{200e}", true, "11111", "22222", true),
        ("abc ! rtl", "abc!", true, "1111", "2221", false),
        // ALM: Arabic, so the digits after it are Arabic numbers.
        ("ALM 12 ltr", "\u{61c}12", false, "000", "122", false),
        // Embeddings and overrides (X1-X8).
        ("a RLE b c PDF d ltr", "a\u{202b}b c\u{202c}d", false, "0111110", "0022220", true),
        ("x RLO abc PDF y ltr", "x\u{202e}abc\u{202c}y", false, "0111110", "0011110", true),
        ("Hebrew LRE Hebrew 1 PDF rtl", "\u{5d0}\u{202a}\u{5d1} 1\u{202c}", true, "122222", "113344", true),
        // Wine's test_AnalyzeBidi, as Windows answers it.
        ("LRE a b PDF ltr", "\u{202a}ab\u{202c}", false, "2222", "0222", true),
        ("a RLE PDF b rtl", "a\u{202b}\u{202c}b", true, "1331", "2222", true),
        ("RLI a b PDI ltr", "\u{2067}ab\u{2069}", false, "0000", "0000", false),
        ("a RLI b PDI c ltr", "a \u{2067}b\u{2069} c", false, "0000000", "0000000", false),
        // #813: paired brackets take the direction of what they hold.
        ("a (b Hebrew) Hebrew ltr", "a (b \u{5d0}) \u{5d1}", false, "000000000", "000001001", true),
        ("AB(CD[&ef]!)gh rtl", "\u{5d0}\u{5d1}(\u{5d2}\u{5d3}[&ef]!)gh", true, "11111111111111", "11111112211122", true),
        ("Arabic book(s) rtl", "\u{627}\u{644} book(s)", true, "1111111111", "1112222222", false),
        ("Hebrew (Hebrew) abc ltr", "\u{5d0} (\u{5d1}) abc", false, "000000000", "111110000", true),
    ];

    /// What DWBIDI.EXE (64-bit) and DWBIDI32.EXE checked of AnalyzeBidi:
    /// each of its lines analysed whole through a program's source and
    /// sink succeeds, and the SetBidiLevel calls give every code unit the
    /// explicit and resolved level Windows gives it; "a RLE PDF b" right
    /// to left is told as the three runs the old test looked for.
    #[test]
    fn dwbidi_lines_get_windows_levels_in_32_and_64_bit_programs() {
        let ctx = ApiContext::default();
        for ptr_size in [4, 8] {
            for (name, text, rtl, explicit, resolved, _) in DWBIDI_LINES {
                let mut m = Program::new(ptr_size, text);
                m.rtl = rtl;
                let analyzer = analyzer(&ctx, &mut m);
                let n = m.text.len();
                assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeBidi", &[analyzer, u64::from(SOURCE), 0, n as u64, u64::from(SINK)]), S_OK, "{ptr_size}: {name}");
                let (mut got_explicit, mut got_resolved) = (vec![b'?'; n], vec![b'?'; n]);
                for heard in &m.heard {
                    let Heard::Bidi(at, length, e, r) = *heard else { panic!("{name}: {heard:?}") };
                    assert!((at + length) as usize <= n, "{name}: {heard:?}");
                    got_explicit[at as usize..(at + length) as usize].fill(b'0' + e as u8);
                    got_resolved[at as usize..(at + length) as usize].fill(b'0' + r as u8);
                }
                assert_eq!(String::from_utf8(got_explicit).unwrap(), explicit, "{ptr_size}: {name}: explicit levels");
                assert_eq!(String::from_utf8(got_resolved).unwrap(), resolved, "{ptr_size}: {name}: resolved levels");
                if name == "a RLE PDF b rtl" {
                    assert_eq!(m.heard, [Heard::Bidi(0, 1, 1, 2), Heard::Bidi(1, 2, 3, 2), Heard::Bidi(3, 1, 1, 2)], "{ptr_size}");
                }
            }
        }
    }

    #[test]
    fn number_substitution_tells_the_sink_only_of_substituting_methods() {
        let ctx = ApiContext::default();
        let mut m = Program::new(8, "abc 123");
        let analyzer = analyzer(&ctx, &mut m);
        let factory = m.read_ptr(0x500).unwrap();
        let _ = m.write_bytes(0x800, &[b'e', 0, b'n', 0, 0, 0]);
        // FROM_CULTURE (0) for en-us: Windows tells the sink nothing.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateNumberSubstitution", &[factory, 0, 0x800, 0, 0x810]), S_OK);
        m.substitution = m.read_ptr(0x810).unwrap();
        assert_ne!(m.substitution, 0);
        let (source, sink) = (u64::from(SOURCE), u64::from(SINK));
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeNumberSubstitution", &[analyzer, source, 0, 7, sink]), S_OK);
        assert_eq!(m.heard, []);
        // NATIONAL (3): the run with its substitution.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateNumberSubstitution", &[factory, 3, 0x800, 0, 0x810]), S_OK);
        m.substitution = m.read_ptr(0x810).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_AnalyzeNumberSubstitution", &[analyzer, source, 0, 7, sink]), S_OK);
        assert_eq!(m.heard, [Heard::Numbers(0, 7, m.substitution)]);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateNumberSubstitution", &[factory, 9, 0x800, 0, 0x810]), E_INVALIDARG);
    }

    /// A face of LiberationSans for the program.
    fn liberation_face(ctx: &ApiContext, m: &mut Program) -> u64 {
        let (bytes, _) = liberation();
        let set = super::super::add_set(ctx, vec![("LIBERATIONSANS-REGULAR.TTF".into(), bytes, super::super::Origin::Local)]);
        u64::from(super::super::face_object(ctx, m, set, 0, 0))
    }

    #[test]
    fn get_glyphs_then_placements_as_a_64_bit_program_calls_them() {
        let ctx = ApiContext::default();
        let mut m = Program::new(8, "Hello from WPF");
        let analyzer = analyzer(&ctx, &mut m);
        let face = liberation_face(&ctx, &mut m);
        let _ = m.write_bytes(0x900, &[49, 0, 0, 0, 0, 0, 0, 0]);
        let text = u64::from(TEXT);
        // (text, length, face, sideways, rtl, &analysis, locale, numbers,
        // features, lengths, ranges, most, &clusters, &text props,
        // &glyphs, &glyph props, &count)
        let mut args = vec![analyzer, text, 14, face, 0, 0, 0x900, 0, 0, 0, 0, 0, 13, 0x3000, 0x3100, 0x3200, 0x3300, 0x3400];
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGlyphs", &args), E_NOT_SUFFICIENT_BUFFER, "room for 13 glyphs of 14");
        args[12] = 20;
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGlyphs", &args), S_OK);
        assert_eq!(m.read_u32(0x3400), Some(14));
        let glyphs = read_u16s(&mut m, 0x3200, 14);
        assert_eq!(glyphs, [43, 72, 79, 79, 82, 3, 73, 85, 82, 80, 3, 58, 51, 41]);
        assert_eq!(read_u16s(&mut m, 0x3000, 14), (0..14).collect::<Vec<u16>>());
        assert_eq!(read_u16s(&mut m, 0x3300, 2), [0x112, 0x112]);
        // GetGlyphPlacements: the em size in its stack slot (the tenth
        // argument).
        let em = u64::from(24.0f32.to_bits());
        let args = [analyzer, text, 0x3000, 0x3100, 14, 0x3200, 0x3300, 14, face, em, 0, 0, 0x900, 0, 0, 0, 0, 0x4000, 0x4100];
        let _ = m.write_bytes(0x4100, &[0xFF; 14 * 8]);
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGlyphPlacements", &args), S_OK);
        let advances: Vec<f32> = (0..14).map(|i| f32::from_bits(m.read_u32(0x4000 + i * 4).unwrap())).collect();
        close(&advances, &[17.3320, 13.3477, 5.3320, 5.3320, 13.3477, 6.6680, 6.6680, 7.9922, 13.3477, 19.9922, 6.6680, 22.6523, 16.0078, 14.6602]);
        assert_eq!(m.read_bytes(0x4100, 14 * 8), Some(vec![0; 14 * 8]), "no offsets");
        // GetGdiCompatibleGlyphPlacements: em size and pixels per DIP in
        // the tenth and eleventh slots, no transform, GDI natural.
        let ppd = u64::from(1.25f32.to_bits());
        let em = u64::from(13.0f32.to_bits());
        let args = [analyzer, text, 0x3000, 0x3100, 14, 0x3200, 0x3300, 14, face, em, ppd, 0, 1, 0, 0, 0x900, 0, 0, 0, 0, 0x4000, 0x4100];
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGdiCompatibleGlyphPlacements", &args), S_OK);
        let advances: Vec<f32> = (0..14).map(|i| f32::from_bits(m.read_u32(0x4000 + i * 4).unwrap())).collect();
        close(&advances, &[9.6, 7.2, 3.2, 3.2, 7.2, 3.2, 3.2, 4.0, 7.2, 10.4, 3.2, 12.0, 8.8, 8.0]);
        // GDI classic: the widths the font's instructions leave at 16
        // pixels per em, H 11 and l 3 for the 12 and 4 of the design
        // widths (Windows': dwgdi-windows.txt, #905).
        let mut classic = args;
        classic[12] = 0;
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGdiCompatibleGlyphPlacements", &classic), S_OK);
        let advances: Vec<f32> = (0..14).map(|i| f32::from_bits(m.read_u32(0x4000 + i * 4).unwrap())).collect();
        close(&advances, &[8.8, 7.2, 2.4, 2.4, 7.2, 3.2, 3.2, 4.0, 7.2, 10.4, 3.2, 12.0, 8.8, 8.0]);
        // A face that is not one of OTW's.
        let mut bad = args;
        bad[8] = 0x1234;
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGdiCompatibleGlyphPlacements", &bad), E_INVALIDARG);
    }

    #[test]
    fn a_32_bit_program_passes_floats_and_the_script_analysis_in_stack_slots() {
        let ctx = ApiContext::default();
        let mut m = Program::new(4, "Hi");
        let analyzer = analyzer(&ctx, &mut m);
        let face = liberation_face(&ctx, &mut m);
        // Each method removes its slots: this and its arguments, the
        // script analysis by value taking two.
        assert_eq!(super::super::arg_count32("DW_Analyzer_GetGlyphs"), Some(18));
        assert_eq!(super::super::arg_count32("DW_Analyzer_GetGlyphPlacements"), Some(19));
        assert_eq!(super::super::arg_count32("DW_Analyzer_GetGdiCompatibleGlyphPlacements"), Some(22));
        assert_eq!(super::super::arg_count32("DW_Analyzer_GetScriptProperties"), Some(4));
        assert_eq!(super::super::arg_count32("DW_Analyzer_AnalyzeScript"), Some(5));
        let slots = super::super::widen32("DW_Analyzer_GetScriptProperties", &[analyzer as u32, 33, 0, 0x900]);
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetScriptProperties", &slots), S_OK);
        assert_eq!(m.read_bytes(0x900, 8), Some(b"Hani\xF4\x01\0\0".to_vec()));
        let text = u64::from(TEXT);
        let args = [analyzer, text, 2, face, 0, 0, 0x900, 0, 0, 0, 0, 0, 8, 0x3000, 0x3100, 0x3200, 0x3300, 0x3400];
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGlyphs", &args), S_OK);
        let em = u64::from(24.0f32.to_bits());
        let args = [analyzer, text, 0x3000, 0x3100, 2, 0x3200, 0x3300, 2, face, em, 0, 0, 0x900, 0, 0, 0, 0, 0x4000, 0x4100];
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetGlyphPlacements", &args), S_OK);
        assert_eq!(f32::from_bits(m.read_u32(0x4000).unwrap()), 1479.0 * 24.0 / 2048.0, "H at 24 DIPs");
    }

    #[test]
    fn analysis_methods_answer_e_notimpl_for_what_otw_lacks() {
        let ctx = ApiContext::default();
        let mut m = Program::new(8, "");
        let analyzer = analyzer(&ctx, &mut m);
        assert_eq!(dw(&ctx, &mut m, "DW_Analyzer_GetJustifiedGlyphs", &[analyzer]), super::super::E_NOTIMPL);
    }
}
