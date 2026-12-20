//! The code pages of languages, charsets and layouts, the OEM conversions and OTW's symbols.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The ANSI code page of a language (a LANGID, or an LCID's low word), as
/// LOCALE_IDEFAULTANSICODEPAGE gives it: 1250 for Central European
/// languages, 1251 for Cyrillic ones, 1252 for the rest OTW knows.
pub fn code_page_of_language(langid: u32) -> u32 {
    match langid & 0x3FF {
        // Czech, Hungarian, Polish, Romanian, Croatian (and Serbian and
        // Bosnian in Latin), Slovak, Albanian, Slovenian.
        0x05 | 0x0E | 0x15 | 0x18 | 0x1A | 0x1B | 0x1C | 0x24 => 1250,
        // Bulgarian, Russian, Ukrainian, Belarusian, Macedonian, Kazakh,
        // Kyrgyz, Tatar, Mongolian.
        0x02 | 0x19 | 0x22 | 0x23 | 0x2F | 0x3F | 0x40 | 0x44 | 0x50 => 1251,
        _ => 1252,
    }
}

/// CharToOemA: ANSI text in the OEM code page, as Windows converts it
/// (through UTF-16, `wide_to_oem`, #787, #781).
pub fn ansi_to_oem(bytes: &[u8]) -> Vec<u8> {
    wide_to_oem(&cp_to_wide(ACP, bytes))
}

/// CharToOemW: UTF-16 text in the OEM code page. As measured on Windows
/// (#781): a character the code page lacks is its best fit, as
/// WideCharToMultiByte's, else '_' (not WideCharToMultiByte's '?': € and
/// 中 are '_').
pub fn wide_to_oem(units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| cp_fit_byte(OEMCP, unit).unwrap_or(b'_')).collect()
}

/// OemToCharA: OEM text in the ANSI code page (a character Windows-1252
/// lacks as its best fit: ╔ as '+'). The control bytes stay themselves,
/// but three whose glyphs Windows-1252 has or nearly has: 0x0F (☼) is ¤,
/// 0x14 is ¶ and 0x15 is §; 0x07 (•) and 0x7F (⌂) stay. Every byte
/// measured on Windows Server 2025 (10.0.26100.34034, windows-oracle run
/// 50305170450, oemfit.py's chartooem.txt; the same on Server 2022), #826.
pub fn oem_to_ansi(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|&byte| match byte {
            0x0F => 0xA4,
            0x14 => 0xB6,
            0x15 => 0xA7,
            _ => cp_fit_byte(ACP, cp_unit(OEMCP, byte)).unwrap_or(b'?'),
        })
        .collect()
}

/// OemToCharW: OEM text in UTF-16, the bytes 0x01-0x1F and 0x7F as the
/// characters they are drawn as (☺ for 0x01, ⌂ for 0x7F), as
/// MultiByteToWideChar with MB_USEGLYPHCHARS and as Windows gives them
/// (`cp_glyph_unit`, #826).
pub fn oem_to_wide(bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|&byte| cp_glyph_unit(OEMCP, byte)).collect()
}

/// The OEM code page of a language (LOCALE_IDEFAULTCODEPAGE): 852 for
/// Central European languages, 866 for Cyrillic ones, 437 for English
/// (United States), 850 for the other Western ones (English (United
/// Kingdom), German, French, ...), as Windows gives them.
pub fn oem_code_page_of_language(langid: u32) -> u32 {
    match code_page_of_language(langid) {
        1250 => 852,
        1251 => 866,
        _ if langid & 0xFFFF == 0x0409 => OEMCP,
        _ => 850,
    }
}

/// The character set (LOGFONT, WM_INPUTLANGCHANGE) of a code page:
/// EASTEUROPE_CHARSET (238) for 1250, RUSSIAN_CHARSET (204) for 1251,
/// ANSI_CHARSET (0) for 1252.
pub fn charset_of_code_page(code_page: u32) -> u32 {
    match code_page {
        1250 => 238,
        1251 => 204,
        _ => 0,
    }
}

/// The code page a MultiByteToWideChar or WideCharToMultiByte call names:
/// CP_OEMCP (1) as the OEM code page (437), CP_ACP (0), CP_THREAD_ACP (3)
/// and code pages OTW lacks as the ANSI one; 1250, 1251, 1252, 1253 and
/// the OEM code pages 437, 850, 852 and 866 as themselves (#787, #915).
/// (The double-byte ones, `dbcs`, are asked for before this.)
pub fn named_code_page(code_page: u32) -> u32 {
    match code_page {
        1250 | 1251 | 1252 | 1253 | 437 | 850 | 852 | 866 => code_page,
        1 => OEMCP,
        _ => ACP,
    }
}

/// The code page of a character set (`charset_of_code_page`'s other way).
pub fn code_page_of_charset(charset: u32) -> u32 {
    match charset {
        238 => 1250,
        204 => 1251,
        _ => ACP,
    }
}

/// The code page a program's typed characters are in: its input
/// language's (the keyboard layout's), as Windows converts WM_CHAR for an
/// ANSI window (Wine's `get_input_codepage`, #696).
pub fn input_code_page(ctx: &ApiContext) -> u32 {
    code_page_of_language(crate::win32::kbdapi::layout(ctx) & 0xFFFF)
}

/// Symbols the shell and programs use as labels (Notepad++'s menu bar
/// buttons, arrows): (character, byte). They are not in the code page
/// (programs get Windows-1252 whole, #695): OTW keeps them, in text it
/// holds as ANSI for itself (a menu's, a title, the shell's), at control
/// bytes no text draws, and the built-in font draws them there.
pub const SYMBOLS: [(u16, u8); 12] = [
    (0x25BC, 0x0E), // ▼
    (0x25B2, 0x0F), // ▲
    (0x2715, 0x10), // ✕
    (0x2716, 0x11), // ✖
    (0x274C, 0x12), // ❌
    (0x2795, 0x13), // ➕
    (0xFF0B, 0x14), // ＋
    (0x25B6, 0x15), // ▶
    (0x25C0, 0x16), // ◀
    (0x25CF, 0x17), // ●
    (0x02C4, 0x18), // ˄
    (0x02C5, 0x19), // ˅
];

/// The first and last byte `SYMBOLS` take.
pub const SYMBOL_BYTES: core::ops::RangeInclusive<u8> = 0x0E..=0x19;
