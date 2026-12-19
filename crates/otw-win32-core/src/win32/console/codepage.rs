//! The code pages a console reads and writes text in (GetConsoleCP,
//! SetConsoleOutputCP): 437 (the OEM one, the default), 850, 852, 866,
//! 1252 (the ANSI one), 20127 (ASCII) and 65001 (UTF-8, also across
//! writes that split a character).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub const OEM: u32 = crate::win32::unicode::OEMCP;
pub const UTF8: u32 = 65001;

/// Whether a console can use code page `cp`.
pub fn supported(cp: u32) -> bool {
    matches!(cp, 437 | 850 | 852 | 866 | 1252 | 20127 | 28591 | 65001)
}

/// Whether `cp` is an OEM code page, whose tables are unicode.rs's
/// (#787).
fn oem(cp: u32) -> bool {
    matches!(cp, 437 | 850 | 852 | 866)
}

/// One byte of code page `cp` (not UTF-8).
pub fn decode_byte(cp: u32, byte: u8) -> u16 {
    if byte < 0x80 {
        return byte as u16;
    }
    match cp {
        _ if oem(cp) => crate::win32::unicode::cp_unit(cp, byte),
        20127 => b'?' as u16,
        28591 => byte as u16,
        _ => crate::win32::unicode::cp_unit(1252, byte),
    }
}

/// One character in code page `cp` (not UTF-8): its byte, else its best
/// fit (Windows-1252 and the OEM code pages, as Windows converts, #707,
/// #777, #781), else `?`.
pub fn encode_unit(cp: u32, unit: u16) -> u8 {
    if unit < 0x80 {
        return unit as u8;
    }
    match cp {
        _ if oem(cp) => crate::win32::unicode::cp_fit_byte(cp, unit).unwrap_or(b'?'),
        28591 if unit <= 0xFF => unit as u8,
        20127 | 28591 => b'?',
        _ => crate::win32::unicode::cp_fit_byte(1252, unit).unwrap_or(b'?'),
    }
}

/// Bytes in code page `cp` as UTF-16. For UTF-8, a character split at the
/// end waits in `pending` for the rest.
pub fn decode(cp: u32, bytes: &[u8], pending: &mut Vec<u8>) -> Vec<u16> {
    if cp != UTF8 {
        return bytes.iter().map(|&b| decode_byte(cp, b)).collect();
    }
    let mut data = std::mem::take(pending);
    data.extend_from_slice(bytes);
    // A sequence cut short at the end waits for the next write.
    let mut end = data.len();
    for back in 1..=3.min(data.len()) {
        let byte = data[data.len() - back];
        if byte & 0xC0 == 0x80 {
            continue;
        }
        let needed = match byte {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        if needed > back {
            end = data.len() - back;
        }
        break;
    }
    *pending = data[end..].to_vec();
    String::from_utf8_lossy(&data[..end]).encode_utf16().collect()
}

/// The character of one byte of code page `cp` given on its own, for a
/// cell (FillConsoleOutputCharacterA, a cell of WriteConsoleOutputA):
/// as `decode_byte`, but in UTF-8 a byte outside ASCII is no character:
/// U+FFFD. Measured on Windows Server 2025 (windows-oracle run
/// 50471533257, console-wide.txt's "A 65001 fill-e9 3 | rcw 3 : fffd
/// fffd fffd" and "A 65001 wouta-utf8"), #836.
pub fn decode_cell(cp: u32, byte: u8) -> u16 {
    if cp == UTF8 && byte >= 0x80 {
        return 0xFFFD;
    }
    decode_byte(cp, byte)
}

/// The character of a cell's byte in WriteConsoleOutputA: as
/// `decode_cell`, but a control byte of an OEM code page is the
/// character it is drawn as (0x01 is U+263A, as MultiByteToWideChar's
/// MB_USEGLYPHCHARS gives it, `cp_glyph_unit`), which the same byte
/// filled with FillConsoleOutputCharacterA is not. Measured for byte 01
/// on Windows Server 2025 (windows-oracle run 50471533257,
/// console-wide.txt's "A 437 wouta-oem ... rcw 6 : 00e9 263a 0042" beside
/// "A 437 fill-01 3 | rcw 6 : 0001 0001 0001"; in code page 65001 it
/// stays U+0001), #836.
pub fn decode_rect_cell(cp: u32, byte: u8) -> u16 {
    match byte {
        0x01..=0x1F | 0x7F if oem(cp) => crate::win32::unicode::cp_glyph_unit(cp, byte),
        _ => decode_cell(cp, byte),
    }
}

/// The characters of `bytes` in code page `cp`, each with what it
/// counts for in what WriteConsoleOutputCharacterA says it wrote: a byte
/// each, but in UTF-8, where the bytes are decoded as UTF-8 text (bytes
/// that are none: U+FFFD) and each character counts for the bytes its
/// UTF-8 form has, U+FFFD's three too: 3 bytes "C3 41 42" are U+FFFD A B
/// and "5 written". Measured on Windows Server 2025 (windows-oracle run
/// 50470889578, console-wide.txt's "A 65001 ... woca" lines), #836.
pub fn decode_counted(cp: u32, bytes: &[u8]) -> Vec<(u32, usize)> {
    if cp != UTF8 {
        return bytes.iter().map(|&b| (u32::from(decode_cell(cp, b)), 1)).collect();
    }
    String::from_utf8_lossy(bytes).chars().map(|c| (u32::from(c), c.len_utf8())).collect()
}

/// The byte ReadConsoleOutputA gives for a cell's character in code page
/// `cp`: as `encode_unit`, but in UTF-8 a character outside ASCII has no
/// byte: 0. Measured on Windows Server 2025 (windows-oracle runs
/// 50307884638 and 50470889578, console-wide.txt's "roa ... 00:0007
/// 41:0007" in code page 65001), #836.
pub fn encode_cell(cp: u32, unit: u16) -> u8 {
    if cp == UTF8 {
        return if unit < 0x80 { unit as u8 } else { 0 };
    }
    encode_unit(cp, unit)
}

/// What ReadConsoleOutputCharacterA gives for the characters of cells
/// read together in code page `cp`: a byte each, but in UTF-8, where a
/// read with any character outside ASCII among them succeeds and gives
/// nothing at all, 0 characters (ASCII alone reads as usual; half a
/// double-width character is a space, so it does too). Measured on
/// Windows Server 2025 (windows-oracle runs 50307884638 and 50470889578,
/// console-wide.txt's "rca 0 :" and "A 65001 read-narrow 0+2 2 : 41 42 |
/// 0+3 0 : | ... 3+2 2 : 43 44"), #836.
pub fn encode_cells(cp: u32, units: &[u16]) -> Vec<u8> {
    if cp == UTF8 {
        return if units.iter().all(|&u| u < 0x80) { units.iter().map(|&u| u as u8).collect() } else { Vec::new() };
    }
    units.iter().map(|&u| encode_unit(cp, u)).collect()
}

/// UTF-16 as bytes in code page `cp`.
pub fn encode(cp: u32, units: &[u16]) -> Vec<u8> {
    if cp == UTF8 {
        return String::from_utf16_lossy(units).into_bytes();
    }
    units.iter().map(|&u| encode_unit(cp, u)).collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn oem_box_drawing() {
        let mut pending = Vec::new();
        assert_eq!(decode(437, &[0xC9, 0xCD, 0xBB, b'a'], &mut pending), [0x2554, 0x2550, 0x2557, 0x61]);
        assert_eq!(encode(437, &[0x2554, 0x00E9, 0x4E00]), [0xC9, 0x82, b'?']);
        // Best fits as Windows' console gives them (#781): ż as 'z', ☺ as
        // 0x01, ∞ as 850's '8'; still '?' for what has none (中, €).
        assert_eq!(encode(437, &[0x017B, 0x00F3, 0x0142, 0x0077]), *b"Z\xA2lw");
        assert_eq!(encode(437, &[0x263A, 0x20AC]), [0x01, b'?']);
        assert_eq!(encode(850, &[0x221E]), *b"8");
        assert_eq!(encode(866, &[0x017C, 0x0440]), [b'z', 0xE0]);
        // 852 and 866, the OEM code pages of Polish and Russian (#787).
        assert!(supported(852) && supported(866));
        assert_eq!(decode(852, &[0xBD, 0xA2, 0x88], &mut pending), [0x017B, 0x00F3, 0x0142]);
        assert_eq!(encode(866, &[0x041F, 0x0440]), [0x8F, 0xE0]);
    }

    #[test]
    fn utf8_split_across_writes() {
        let mut pending = Vec::new();
        let text = "zażółć ✓".as_bytes();
        let (a, b) = text.split_at(3);
        let mut out = decode(UTF8, a, &mut pending);
        assert_eq!(pending.len(), 1, "half of ż waits");
        out.extend(decode(UTF8, b, &mut pending));
        assert!(pending.is_empty());
        assert_eq!(String::from_utf16_lossy(&out), "zażółć ✓");
        assert_eq!(encode(UTF8, &"✓".encode_utf16().collect::<Vec<_>>()), "✓".as_bytes());
    }

    #[test]
    fn ansi_and_latin1() {
        assert_eq!(decode_byte(1252, 0xE9), 0xE9);
        assert_eq!(encode_unit(1252, 0xE9), 0xE9);
        // A program's text: Windows' best fits, '?' for the rest, and no
        // symbol of OTW's (#777).
        assert_eq!(encode(1252, &"Żółw 漢".encode_utf16().collect::<Vec<_>>()), b"Z\xF3lw ?");
        assert_ne!(encode_unit(1252, 0x25BC), 0x0E, "▼ is no control byte");
        assert_eq!(decode_byte(1252, 0x0E), 0x0E, "a control byte is itself");
        assert_eq!(decode_byte(28591, 0xE9), 0xE9);
        assert!(supported(65001) && !supported(932));
    }

    /// #836: the A functions of a screen buffer, byte by byte and cell by
    /// cell (console-wide.txt's "A" lines, windows-oracle run
    /// 50471533257, Windows Server 2025; replayed whole by screen.rs's
    /// `windows_console_measurements`).
    #[test]
    fn the_screen_buffers_a_functions_per_code_page() {
        // WriteConsoleOutputCharacterA: UTF-8 text, each character
        // counting for its UTF-8 bytes; "lone-lead woca 5", "cut-short
        // woca 5", "emoji woca 6", "cp437 woca 7".
        assert_eq!(decode_counted(UTF8, b"\xc3\xa9AB"), [(0xE9, 2), (0x41, 1), (0x42, 1)]);
        assert_eq!(decode_counted(UTF8, b"\xc3AB"), [(0xFFFD, 3), (0x41, 1), (0x42, 1)]);
        assert_eq!(decode_counted(UTF8, b"AB\xe4\xb8"), [(0x41, 1), (0x42, 1), (0xFFFD, 3)]);
        assert_eq!(decode_counted(UTF8, b"\xf0\x9f\x98\x80"), [(0x1F600, 4)]);
        assert_eq!(decode_counted(UTF8, b"\x82\xe9B"), [(0xFFFD, 3), (0xFFFD, 3), (0x42, 1)]);
        assert_eq!(decode_counted(437, b"\x82\xe9B"), [(0xE9, 1), (0x398, 1), (0x42, 1)]);
        // FillConsoleOutputCharacterA's byte: "fill-e9", "fill-01".
        assert_eq!((decode_cell(UTF8, 0xE9), decode_cell(UTF8, 0x41), decode_cell(UTF8, 0x01)), (0xFFFD, 0x41, 0x01));
        assert_eq!((decode_cell(437, 0x82), decode_cell(437, 0x01)), (0xE9, 0x01));
        // WriteConsoleOutputA's: "wouta-oem".
        assert_eq!((decode_rect_cell(437, 0x82), decode_rect_cell(437, 0x01), decode_rect_cell(437, 0x42)), (0xE9, 0x263A, 0x42));
        assert_eq!((decode_rect_cell(UTF8, 0x82), decode_rect_cell(UTF8, 0x01)), (0xFFFD, 0x01));
        assert_eq!(decode_rect_cell(1252, 0x01), 0x01);
        // ReadConsoleOutputCharacterA: "A 65001 read-narrow 0+3 0 :",
        // "A 65001 read-ctl 0+3 0 :" (☺ is no byte in UTF-8), "A 437
        // read-ctl 0+3 3 : 41 42 01".
        assert_eq!(encode_cells(UTF8, &[0x41, 0x42]), b"AB");
        assert_eq!(encode_cells(UTF8, &[0x41, 0xE9, 0x42]), b"");
        assert_eq!(encode_cells(UTF8, &[0x41, 0x263A]), b"");
        assert_eq!(encode_cells(437, &[0x41, 0xE9, 0x263A, 0x4E2D]), b"A\x82\x01?");
        // ReadConsoleOutputA: "roa ... 41:0007 42:0007 00:0007".
        assert_eq!((encode_cell(UTF8, 0x41), encode_cell(UTF8, 0xE9), encode_cell(UTF8, 0xFFFD)), (0x41, 0, 0));
        assert_eq!((encode_cell(437, 0xE9), encode_cell(437, 0x4E2D)), (0x82, b'?'));
    }
}
