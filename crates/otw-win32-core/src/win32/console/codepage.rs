//! The code pages a console reads and writes text in (GetConsoleCP,
//! SetConsoleOutputCP): 437 (the OEM one, the default), 850, 852, 866,
//! 1252 (the ANSI one), 20127 (ASCII), 65001 (UTF-8, also across
//! writes that split a character) and the double-byte ones 932, 936, 949
//! and 950 (#934), where a character is one byte or two, also across
//! writes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::screen::{Cell, COMMON_LVB_LEADING_BYTE, COMMON_LVB_TRAILING_BYTE, LVB_HALVES};
use crate::win32::unicode::dbcs;

pub const OEM: u32 = crate::win32::unicode::OEMCP;
pub const UTF8: u32 = 65001;

/// Whether a console can use code page `cp`. (The double-byte ones too
/// on an English Windows: "D 932 set 1 ... now 932 valid 1",
/// console-cells-windows.txt.)
pub fn supported(cp: u32) -> bool {
    matches!(cp, 437 | 850 | 852 | 866 | 932 | 936 | 949 | 950 | 1252 | 20127 | 28591 | 65001)
}

/// Whether `cp` is an OEM code page, whose tables are unicode.rs's
/// (#787).
fn oem(cp: u32) -> bool {
    matches!(cp, 437 | 850 | 852 | 866)
}

/// One byte of code page `cp` (not UTF-8). In a double-byte code page a
/// lead byte alone is the code page's default character (U+30FB in 932,
/// '?' in the others), as MultiByteToWideChar gives it.
pub fn decode_byte(cp: u32, byte: u8) -> u16 {
    if let Some(table) = dbcs(cp) {
        return table.single[usize::from(byte)];
    }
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
    if let Some(table) = dbcs(cp) {
        // (One byte for the character: a character of two has none.)
        return table.bytes_of(unit, false).filter(|&bytes| bytes <= 0xFF).map_or(b'?', |bytes| bytes as u8);
    }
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
/// end waits in `pending` for the rest; so does a double-byte code
/// page's lead byte (`decode_written`).
pub fn decode(cp: u32, bytes: &[u8], pending: &mut Vec<u8>) -> Vec<u16> {
    decode_written(cp, bytes, pending).0
}

/// WriteConsoleA's bytes in code page `cp` as UTF-16, and what it says
/// it wrote: the bytes given, but in a double-byte code page, where
/// (console-cells-windows.txt's D and K lines, windows-oracle run
/// 50482772179, Windows Server 2025; #934):
/// - a lead byte takes the byte after it, whatever it is; the two are a
///   character or the code page's default character ("wca-lone-lead":
///   82 41 42 is U+30FB and B in 932; "wca-newline": the lead byte takes
///   the carriage return);
/// - a lead byte that ends the call waits in `pending` for the next
///   call's first byte ("wca-split 1 cursor 0 then 2 cursor 3"), also
///   across a WriteConsoleW between them ("wca-lead-w"). When that byte
///   is a control character the lead byte is dropped and the control
///   character acts ("wca-split-tab", "wca-lead-newline"); any other
///   byte is its second byte ("wca-split-space", "wca-split-letters");
/// - the count is the bytes the written characters have in the code
///   page, one for a lead byte kept and one less for a kept one used:
///   "A d6 0d 0a B" in 936 is A ? and a new line and B, and "4", and a
///   kept d6 then " X" is ? X and "1".
pub fn decode_written(cp: u32, bytes: &[u8], pending: &mut Vec<u8>) -> (Vec<u16>, usize) {
    if let Some(table) = dbcs(cp) {
        if bytes.is_empty() {
            return (Vec::new(), 0);
        }
        let mut data = Vec::with_capacity(bytes.len() + 1);
        let mut written = 0usize;
        let kept = pending.pop().filter(|_| bytes[0] >= 0x20);
        pending.clear();
        data.extend(kept);
        data.extend_from_slice(bytes);
        let mut units = Vec::with_capacity(data.len());
        let mut at = 0;
        while at < data.len() {
            if at + 1 == data.len() && table.is_lead(data[at]) {
                pending.push(data[at]);
                written += 1;
                break;
            }
            let next = table.next(&data[at..]);
            units.push(next.unit);
            written += table.len_of(next.unit);
            at += next.bytes;
        }
        return (units, written.saturating_sub(usize::from(kept.is_some())));
    }
    if cp != UTF8 {
        return (bytes.iter().map(|&b| decode_byte(cp, b)).collect(), bytes.len());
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
    (String::from_utf8_lossy(&data[..end]).encode_utf16().collect(), bytes.len())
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

/// One row of WriteConsoleOutputA's cells (each a byte and its
/// attributes) in code page `cp`: a cell each (`decode_rect_cell`), but
/// in a double-byte code page, where a lead byte and the cell after it
/// are one character in the two cells, whatever attributes they came
/// with and whether the character is a double-width one ("D 932 3042
/// wouta-plain ... row 3042:0107 3042:0207", "K 932 narrow-de wouta ...
/// row 0414:0107 0414:0207"); two bytes that are no character are the
/// default character ("wouta-lead-letter"), and a lead byte in the row's
/// last cell is a space ("wouta-lead-last", "wouta-rows").
/// console-cells-windows.txt, windows-oracle run 50482772179; #934.
pub fn decode_rect_row(cp: u32, row: &[(u8, u16)]) -> Vec<Cell> {
    let Some(table) = dbcs(cp) else {
        return row.iter().map(|&(byte, attr)| Cell::new(decode_rect_cell(cp, byte), attr)).collect();
    };
    let mut cells = Vec::with_capacity(row.len());
    let mut at = 0;
    while at < row.len() {
        let (byte, attr) = row[at];
        if !table.is_lead(byte) {
            cells.push(Cell::new(table.single[usize::from(byte)], attr));
            at += 1;
        } else if let Some(&(trail, trail_attr)) = row.get(at + 1) {
            let unit = table.pair(byte, trail).unwrap_or(table.default_unit);
            cells.push(Cell::new(unit, (attr & !LVB_HALVES) | COMMON_LVB_LEADING_BYTE));
            cells.push(Cell::new(unit, (trail_attr & !LVB_HALVES) | COMMON_LVB_TRAILING_BYTE));
            at += 2;
        } else {
            cells.push(Cell::new(u16::from(b' '), attr & !LVB_HALVES));
            at += 1;
        }
    }
    cells
}

/// The character of ScrollConsoleScreenBufferA's fill byte in code page
/// `cp`: the byte alone (`decode_cell`; a double-byte code page's lead
/// byte: its default character, "K 932 scrolla-82 ... row 30fb:0107
/// 30fb:0207", "K 936 scrolla-d6 ... 003f", #934), and a control byte
/// the character it is drawn as in whatever code page ("L scrolla 437
/// 01 ... 263a", "L scrolla 1252 01 ... 263a", "L scrolla 65001 7f ...
/// 2302", "L scrolla 932 7f ... 2302"; "L scrolla 65001 e9 ... fffd"),
/// measured for 01 and 7F on Windows Server 2025 (windows-oracle run
/// 50482772179), #935.
pub fn decode_fill(cp: u32, byte: u8) -> u16 {
    match byte {
        0x01..=0x1F | 0x7F => crate::win32::unicode::cp_glyph_unit(OEM, byte),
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
///
/// In a double-byte code page a lead byte takes the byte after it, and
/// each character counts for the bytes it has in the code page: the
/// default character too, which a lead byte with no second byte is: "A
/// B 82" in 932 is A B U+30FB and "4 written", in 936 "A B d6" is A B ?
/// and "3"; the Cyrillic De, two bytes in one cell, counts for 2
/// (console-cells-windows.txt's "K ... woca-lead-last", "woca-lead-space",
/// "narrow-de woca 5", run 50482772179; #934).
pub fn decode_counted(cp: u32, bytes: &[u8]) -> Vec<(u32, usize)> {
    if let Some(table) = dbcs(cp) {
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            let next = table.next(&bytes[at..]);
            out.push((u32::from(next.unit), table.len_of(next.unit)));
            at += next.bytes;
        }
        return out;
    }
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

/// One row of ReadConsoleOutputA's cells in code page `cp`: each cell's
/// byte and attributes. Measured on Windows Server 2025 (windows-oracle
/// run 50482772179, console-cells-windows.txt), #934, #935:
/// - a character in one cell is its byte (`encode_cell`), or 0 when it
///   has two in a double-byte code page ("K 932 narrow-de read ... roa
///   ... : 00 00 41 2e");
/// - a double-width character is its two bytes in its two cells ("D 932
///   3042 rca ... roa ... 82:0107 a0:0207"), or its one byte and 0 ("D
///   932 ac00 ... roa ... 3f:0107 00:0207", and so in every code page
///   that is not double-byte, #827);
/// - half a character at the row's edge, its other half outside: a
///   first half is a space and no half ("K 932 read ... roa@0 ...
///   82:0107 a0:0207 20:0007"), a second half is the low byte of the
///   character's UTF-16 unit ("roa@1 ... 42:0207 92:0107 86:0207" for
///   U+3042; "L read-cut" has the same in code page 437).
pub fn encode_rect_row(cp: u32, row: &[Cell]) -> Vec<(u8, u16)> {
    let table = dbcs(cp);
    // The character's bytes: (first, second or none).
    let bytes = |unit: u16| -> (u8, Option<u8>) {
        match table {
            Some(table) => match table.bytes_of(unit, false) {
                Some(bytes) if bytes > 0xFF => ((bytes >> 8) as u8, Some(bytes as u8)),
                Some(bytes) => (bytes as u8, None),
                None => (b'?', None),
            },
            None => (encode_cell(cp, unit), None),
        }
    };
    let mut out = Vec::with_capacity(row.len());
    let mut at = 0;
    while at < row.len() {
        let cell = row[at];
        if cell.trailing() {
            out.push((cell.unit() as u8, cell.attr));
        } else if !cell.leading() {
            let (first, second) = bytes(cell.unit());
            out.push((if second.is_some() { 0 } else { first }, cell.attr));
        } else if let Some(next) = row.get(at + 1).filter(|next| next.trailing()) {
            let (first, second) = bytes(cell.unit());
            out.push((first, cell.attr));
            out.push((second.unwrap_or(0), next.attr));
            at += 1;
        } else {
            out.push((b' ', cell.attr & !LVB_HALVES));
        }
        at += 1;
    }
    out
}

/// What ReadConsoleOutputCharacterA gives for the characters of `cells`
/// cells read together in code page `cp`: the characters' bytes when
/// there are no more of them than cells, else nothing at all, 0
/// characters, and no error. So a byte each in a single-byte code page;
/// nothing in UTF-8 with any character outside ASCII among them (ASCII
/// alone reads as usual; half a double-width character is a space, so
/// it does too); and in a double-byte code page a double-width
/// character's two bytes for its two cells, but nothing when a
/// character of two bytes in one cell is among them, unless a
/// double-width one of one byte makes up for it. Measured on Windows
/// Server 2025 (windows-oracle runs 50307884638, 50470889578 and
/// 50482772179, console-cells-windows.txt's "rca 0 :", "A 65001
/// read-narrow 0+2 2 : 41 42 | 0+3 0 : | ... 3+2 2 : 43 44", "D 932 3042
/// rca 6 : 82 a0 41 42 2e 2e", "K 932 narrow-de read 0+1 0 : | ... | 2+3
/// 3 : 41 2e 2e", "K 932 narrow-fits"), #836, #934.
pub fn encode_cells(cp: u32, units: &[u16], cells: usize) -> Vec<u8> {
    let bytes = match dbcs(cp) {
        Some(table) => table.from_wide(units, b'?'),
        None if cp == UTF8 => String::from_utf16_lossy(units).into_bytes(),
        None => units.iter().map(|&u| encode_unit(cp, u)).collect(),
    };
    if bytes.len() > cells { Vec::new() } else { bytes }
}

/// UTF-16 as bytes in code page `cp`.
pub fn encode(cp: u32, units: &[u16]) -> Vec<u8> {
    if cp == UTF8 {
        return String::from_utf16_lossy(units).into_bytes();
    }
    if let Some(table) = dbcs(cp) {
        return table.from_wide(units, b'?');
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
        assert!(supported(65001) && supported(932) && !supported(1361));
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
        assert_eq!(encode_cells(UTF8, &[0x41, 0x42], 2), b"AB");
        assert_eq!(encode_cells(UTF8, &[0x41, 0xE9, 0x42], 3), b"");
        assert_eq!(encode_cells(UTF8, &[0x41, 0x263A], 2), b"");
        // (A double-width character's two cells are not room enough for
        // its three bytes either: "P 65001 4e2d ... rca 0 :".)
        assert_eq!(encode_cells(UTF8, &[0x4E2D], 2), b"");
        assert_eq!(encode_cells(437, &[0x41, 0xE9, 0x263A, 0x4E2D], 5), b"A\x82\x01?");
        // ReadConsoleOutputA: "roa ... 41:0007 42:0007 00:0007".
        assert_eq!((encode_cell(UTF8, 0x41), encode_cell(UTF8, 0xE9), encode_cell(UTF8, 0xFFFD)), (0x41, 0, 0));
        assert_eq!((encode_cell(437, 0xE9), encode_cell(437, 0x4E2D)), (0x82, b'?'));
    }

    fn cells(given: &[(u16, u16)]) -> Vec<Cell> {
        given.iter().map(|&(ch, attr)| Cell::new(ch, attr)).collect()
    }

    /// #934: the double-byte code pages (console-cells-windows.txt's D
    /// and K lines, windows-oracle run 50482772179; replayed whole by
    /// screen.rs's `windows_console_measurements`).
    #[test]
    fn a_double_byte_code_pages_bytes() {
        for cp in [932, 936, 949, 950] {
            assert!(supported(cp), "{cp}");
        }
        // A byte alone: "filla-b1 ... ff71", "filla-80 ... 0080", "filla-a0
        // ... f8f0"; a lead byte: the default character, "D 932 3042
        // filla 3 | rcw 3 : 30fb 30fb 30fb", "K 936 filla-d0 ... 003f".
        assert_eq!((decode_cell(932, 0xB1), decode_cell(932, 0x80), decode_cell(932, 0xA0), decode_cell(932, 0x82)), (0xFF71, 0x80, 0xF8F0, 0x30FB));
        assert_eq!((decode_cell(936, 0xD0), decode_cell(936, 0x80), decode_cell(936, 0xFF), decode_cell(949, 0x41)), (0x3F, 0x20AC, 0xF8F5, 0x41));
        assert_eq!((decode_fill(932, 0x82), decode_fill(936, 0xD6), decode_fill(932, 0xB1)), (0x30FB, 0x3F, 0xFF71));
        // #935: ScrollConsoleScreenBufferA's fill byte ("L scrolla").
        assert_eq!((decode_fill(UTF8, 0xE9), decode_fill(UTF8, 0x41), decode_fill(UTF8, 0x01), decode_fill(UTF8, 0x7F)), (0xFFFD, 0x41, 0x263A, 0x2302));
        assert_eq!((decode_fill(437, 0x82), decode_fill(437, 0x01), decode_fill(437, 0x7F), decode_fill(1252, 0xE9), decode_fill(1252, 0x01)), (0xE9, 0x263A, 0x2302, 0xE9, 0x263A));
        assert_eq!((decode_fill(932, 0x01), decode_fill(932, 0x7F)), (0x263A, 0x2302));
        // WriteConsoleOutputCharacterA: "woca 4", "woca-lead 3 | rcw 5 :
        // 30fb 0042", "woca-lead-last 4" (932) and "3" (936),
        // "woca-lead-space 7" and "6", "narrow-de woca 5".
        assert_eq!(decode_counted(932, b"\x82\xa0AB"), [(0x3042, 2), (0x41, 1), (0x42, 1)]);
        assert_eq!(decode_counted(932, b"\x82AB"), [(0x30FB, 2), (0x42, 1)]);
        assert_eq!(decode_counted(932, b"\x92AB"), [(0x4F46, 2), (0x42, 1)]);
        assert_eq!(decode_counted(932, b"AB\x82"), [(0x41, 1), (0x42, 1), (0x30FB, 2)]);
        assert_eq!(decode_counted(936, b"AB\xd6"), [(0x41, 1), (0x42, 1), (0x3F, 1)]);
        assert_eq!(decode_counted(936, b"\xd6\xd0\xd6 A"), [(0x4E2D, 2), (0x3F, 1), (0x41, 1)]);
        assert_eq!(decode_counted(932, b"\x84\x44\x84\x44A"), [(0x414, 2), (0x414, 2), (0x41, 1)]);
        assert_eq!(decode_counted(932, b"\xb1?A"), [(0xFF71, 1), (0x3F, 1), (0x41, 1)]);
        // ReadConsoleOutputCharacterA: "rca 6 : 82 a0 41 42 2e 2e" of 6
        // cells, "rca2 2 : 82 a0", "D 932 ac00 rca 5 : 3f 41 42 2e 2e",
        // "D 932 00e9 rca ... 65"; "narrow-de read 0+1 0 :", "0+6 0 :",
        // "narrow-fits read 0+3 3 : 84 44 3f | ... | 0+1 0 :".
        assert_eq!(encode_cells(932, &[0x3042, 0x41, 0x42, 0x2E, 0x2E], 6), b"\x82\xa0AB..");
        assert_eq!(encode_cells(932, &[0x3042], 2), b"\x82\xa0");
        assert_eq!(encode_cells(932, &[0xAC00, 0x41, 0x42, 0x2E, 0x2E], 6), b"?AB..");
        assert_eq!(encode_cells(932, &[0xE9, 0xFF71], 2), b"e\xb1");
        assert_eq!(encode_cells(932, &[0x414], 1), b"");
        assert_eq!(encode_cells(932, &[0x414, 0x414, 0x41, 0x2E, 0x2E, 0x2E], 6), b"");
        assert_eq!(encode_cells(932, &[0x414, 0xFFFD], 3), b"\x84\x44?");
        assert_eq!(encode_cells(936, &[0x4E2D, 0x20], 3), b"\xd6\xd0 ");
        // ReadConsoleOutputA: "roa ... 82:0107 a0:0207 41:0007", "3f:0107
        // 00:0207" (a character the code page lacks), "narrow-de ... roa
        // ... : 00 00 41 2e", "narrow-de wouta ... roa ... 84:0107
        // 44:0207", and half a character at the row's edges: "roa@1 ...
        // 42:0207 92:0107 86:0207 41:0007", "roa@0 ... 82:0107 a0:0207
        // 20:0007"; in 437 "L read-cut roa@0 ... 3f:0107 00:0207 20:0007 |
        // roa@1 ... 2d:0207 3f:0107 00:0207 41:0007".
        let row = cells(&[(0x3042, 0x107), (0x3042, 0x207), (0x4E2D, 0x107), (0x4E2D, 0x207), (0x41, 7)]);
        assert_eq!(encode_rect_row(932, &row), [(0x82, 0x107), (0xA0, 0x207), (0x92, 0x107), (0x86, 0x207), (0x41, 7)]);
        assert_eq!(encode_rect_row(932, &row[1..]), [(0x42, 0x207), (0x92, 0x107), (0x86, 0x207), (0x41, 7)]);
        assert_eq!(encode_rect_row(932, &row[..3]), [(0x82, 0x107), (0xA0, 0x207), (0x20, 7)]);
        assert_eq!(encode_rect_row(437, &row[..3]), [(0x3F, 0x107), (0, 0x207), (0x20, 7)]);
        assert_eq!(encode_rect_row(437, &row[1..]), [(0x42, 0x207), (0x3F, 0x107), (0, 0x207), (0x41, 7)]);
        assert_eq!(encode_rect_row(UTF8, &cells(&[(0x41, 7), (0xE9, 7), (0x4E2D, 0x107), (0x4E2D, 0x207)])), [(0x41, 7), (0, 7), (0, 0x107), (0, 0x207)]);
        let lacking = cells(&[(0x414, 7), (0xAC00, 0x107), (0xAC00, 0x207), (0xE9, 7), (0x414, 0x107), (0x414, 0x207)]);
        assert_eq!(encode_rect_row(932, &lacking), [(0, 7), (0x3F, 0x107), (0, 0x207), (0x65, 7), (0x84, 0x107), (0x44, 0x207)]);
        // WriteConsoleOutputA: "wouta-plain ... row 3042:0107 3042:0207
        // 0041:0007", "wouta-lead-letter ... 30fb:0107 30fb:0207 0042",
        // "wouta-lead-last ... 0041:0007 0020:0007", "wouta-trail-first
        // ... f8f0 0041 0042", "wouta-lead-lead-trail ... ff42:0107
        // ff42:0207 f8f0:0007 0041", "narrow-de wouta ... 0414:0107
        // 0414:0207"; any other code page: a cell each.
        assert_eq!(decode_rect_row(932, &[(0x82, 7), (0xA0, 7), (0x41, 7)]), cells(&[(0x3042, 0x107), (0x3042, 0x207), (0x41, 7)]));
        assert_eq!(decode_rect_row(932, &[(0x82, 0x207), (0xA0, 0x10E), (0x41, 7)]), cells(&[(0x3042, 0x107), (0x3042, 0x20E), (0x41, 7)]));
        assert_eq!(decode_rect_row(932, &[(0x82, 7), (0x41, 7), (0x42, 7)]), cells(&[(0x30FB, 0x107), (0x30FB, 0x207), (0x42, 7)]));
        assert_eq!(decode_rect_row(932, &[(0x41, 7), (0x82, 7)]), cells(&[(0x41, 7), (0x20, 7)]));
        assert_eq!(decode_rect_row(932, &[(0xA0, 7), (0x41, 7)]), cells(&[(0xF8F0, 7), (0x41, 7)]));
        assert_eq!(decode_rect_row(932, &[(0x82, 7), (0x82, 7), (0xA0, 7), (0x41, 7)]), cells(&[(0xFF42, 0x107), (0xFF42, 0x207), (0xF8F0, 7), (0x41, 7)]));
        assert_eq!(decode_rect_row(932, &[(0x84, 7), (0x44, 7)]), cells(&[(0x414, 0x107), (0x414, 0x207)]));
        assert_eq!(decode_rect_row(437, &[(0x82, 7), (0x01, 7)]), cells(&[(0xE9, 7), (0x263A, 7)]));
        // Input and titles: a character's one or two bytes.
        assert_eq!(encode(932, &[0x3042, 0x41, 0xE9, 0xAC00]), b"\x82\xa0Ae?");
        assert_eq!((encode_unit(932, 0xFF71), encode_unit(932, 0x3042), encode_unit(932, 0xE9), decode_byte(932, 0xB1), decode_byte(932, 0x82)), (0xB1, b'?', b'e', 0xFF71, 0x30FB));
    }

    /// #934: WriteConsoleA's bytes in a double-byte code page, a
    /// character in two calls, and the count it gives
    /// (console-cells-windows.txt's "K ... wca-" lines).
    #[test]
    fn a_double_byte_code_pages_writes() {
        let mut pending = Vec::new();
        // "D 932 3042 wca 3", "wca-lone-lead 3 ... 30fb 0042".
        assert_eq!(decode_written(932, b"\x82\xa0A", &mut pending), (vec![0x3042, 0x41], 3));
        assert_eq!(decode_written(932, b"\x82AB", &mut pending), (vec![0x30FB, 0x42], 3));
        assert!(pending.is_empty());
        // "wca-split 1 cursor 0,21 then 2 cursor 3,21".
        assert_eq!(decode_written(932, b"\x82", &mut pending), (vec![], 1));
        assert_eq!(pending, [0x82]);
        assert_eq!(decode_written(932, b"\xa0A", &mut pending), (vec![0x3042, 0x41], 2));
        assert!(pending.is_empty());
        // "wca-lead-newline 2 cursor 1 then 3": the lead byte is dropped
        // before a control character; "wca-split-tab 1 then 2".
        assert_eq!(decode_written(932, b"A\x82", &mut pending), (vec![0x41], 2));
        assert_eq!(decode_written(932, b"\r\nB", &mut pending), (vec![0x0D, 0x0A, 0x42], 3));
        assert_eq!(decode_written(936, b"\xd6", &mut pending), (vec![], 1));
        assert_eq!(decode_written(936, b"\tX", &mut pending), (vec![0x09, 0x58], 2));
        // "wca-split-letters 1 then 2" (30fb B; in 936 8ae5 B),
        // "wca-split-space 1 then 2" in 932 (30fb X) and "1 then 1" in
        // 936 (? X), "wca-split-lead 1 then 3" (ff42 f8f0 A).
        for (cp, second, units, written) in [
            (932, &b"AB"[..], vec![0x30FB, 0x42], 2), (936, b"AB", vec![0x8AE5, 0x42], 2), (932, b" X", vec![0x30FB, 0x58], 2),
            (936, b" X", vec![0x3F, 0x58], 1), (932, b"\x82\xa0A", vec![0xFF42, 0xF8F0, 0x41], 3), (936, b"\xd6\xd0A", vec![0x79CD, 0x8825], 3),
        ] {
            let lead = if cp == 932 { 0x82 } else { 0xD6 };
            assert_eq!(decode_written(cp, &[lead], &mut pending), (vec![], 1));
            assert_eq!(decode_written(cp, second, &mut pending), (units, written), "{cp} {second:x?}");
            assert!(pending.is_empty());
        }
        // "wca-newline 5" in 932 (A 30fb, new line, B) and "4" in 936 (A ?).
        assert_eq!(decode_written(932, b"A\x82\r\nB", &mut pending), (vec![0x41, 0x30FB, 0x0A, 0x42], 5));
        assert_eq!(decode_written(936, b"A\xd6\r\nB", &mut pending), (vec![0x41, 0x3F, 0x0A, 0x42], 4));
        // "narrow-de wca 3 cursor 2".
        assert_eq!(decode_written(932, b"\x84\x44A", &mut pending), (vec![0x414, 0x41], 3));
        // Nothing written keeps the lead byte; other code pages count
        // the bytes given.
        assert_eq!(decode_written(932, b"\x82", &mut pending), (vec![], 1));
        assert_eq!(decode_written(932, b"", &mut pending), (vec![], 0));
        assert_eq!(decode_written(932, b"\xa0", &mut pending), (vec![0x3042], 1));
        assert_eq!(decode_written(437, b"\x82A", &mut pending), (vec![0xE9, 0x41], 2));
        assert_eq!(decode_written(UTF8, b"A\xc3", &mut pending), (vec![0x41], 2));
        assert_eq!(decode_written(UTF8, b"\xa9", &mut pending), (vec![0xE9], 1));
    }
}
