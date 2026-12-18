//! The code pages a console reads and writes text in (GetConsoleCP,
//! SetConsoleOutputCP): 437 (the OEM one, the default), 850, 1252 (the
//! ANSI one), 20127 (ASCII) and 65001 (UTF-8, also across writes that
//! split a character).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub const OEM: u32 = 437;
pub const UTF8: u32 = 65001;

/// Whether a console can use code page `cp`.
pub fn supported(cp: u32) -> bool {
    matches!(cp, 437 | 850 | 1252 | 20127 | 28591 | 65001)
}

/// Code page 437's characters 0x80-0xFF.
const CP437: [u16; 128] = [
    0x00C7, 0x00FC, 0x00E9, 0x00E2, 0x00E4, 0x00E0, 0x00E5, 0x00E7, 0x00EA, 0x00EB, 0x00E8, 0x00EF, 0x00EE, 0x00EC, 0x00C4, 0x00C5,
    0x00C9, 0x00E6, 0x00C6, 0x00F4, 0x00F6, 0x00F2, 0x00FB, 0x00F9, 0x00FF, 0x00D6, 0x00DC, 0x00A2, 0x00A3, 0x00A5, 0x20A7, 0x0192,
    0x00E1, 0x00ED, 0x00F3, 0x00FA, 0x00F1, 0x00D1, 0x00AA, 0x00BA, 0x00BF, 0x2310, 0x00AC, 0x00BD, 0x00BC, 0x00A1, 0x00AB, 0x00BB,
    0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x2561, 0x2562, 0x2556, 0x2555, 0x2563, 0x2551, 0x2557, 0x255D, 0x255C, 0x255B, 0x2510,
    0x2514, 0x2534, 0x252C, 0x251C, 0x2500, 0x253C, 0x255E, 0x255F, 0x255A, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256C, 0x2567,
    0x2568, 0x2564, 0x2565, 0x2559, 0x2558, 0x2552, 0x2553, 0x256B, 0x256A, 0x2518, 0x250C, 0x2588, 0x2584, 0x258C, 0x2590, 0x2580,
    0x03B1, 0x00DF, 0x0393, 0x03C0, 0x03A3, 0x03C3, 0x00B5, 0x03C4, 0x03A6, 0x0398, 0x03A9, 0x03B4, 0x221E, 0x03C6, 0x03B5, 0x2229,
    0x2261, 0x00B1, 0x2265, 0x2264, 0x2320, 0x2321, 0x00F7, 0x2248, 0x00B0, 0x2219, 0x00B7, 0x221A, 0x207F, 0x00B2, 0x25A0, 0x00A0,
];

/// Code page 850's characters 0x80-0xFF.
const CP850: [u16; 128] = [
    0x00C7, 0x00FC, 0x00E9, 0x00E2, 0x00E4, 0x00E0, 0x00E5, 0x00E7, 0x00EA, 0x00EB, 0x00E8, 0x00EF, 0x00EE, 0x00EC, 0x00C4, 0x00C5,
    0x00C9, 0x00E6, 0x00C6, 0x00F4, 0x00F6, 0x00F2, 0x00FB, 0x00F9, 0x00FF, 0x00D6, 0x00DC, 0x00F8, 0x00A3, 0x00D8, 0x00D7, 0x0192,
    0x00E1, 0x00ED, 0x00F3, 0x00FA, 0x00F1, 0x00D1, 0x00AA, 0x00BA, 0x00BF, 0x00AE, 0x00AC, 0x00BD, 0x00BC, 0x00A1, 0x00AB, 0x00BB,
    0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x00C1, 0x00C2, 0x00C0, 0x00A9, 0x2563, 0x2551, 0x2557, 0x255D, 0x00A2, 0x00A5, 0x2510,
    0x2514, 0x2534, 0x252C, 0x251C, 0x2500, 0x253C, 0x00E3, 0x00C3, 0x255A, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256C, 0x00A4,
    0x00F0, 0x00D0, 0x00CA, 0x00CB, 0x00C8, 0x0131, 0x00CD, 0x00CE, 0x00CF, 0x2518, 0x250C, 0x2588, 0x2584, 0x00A6, 0x00CC, 0x2580,
    0x00D3, 0x00DF, 0x00D4, 0x00D2, 0x00F5, 0x00D5, 0x00B5, 0x00FE, 0x00DE, 0x00DA, 0x00DB, 0x00D9, 0x00FD, 0x00DD, 0x00AF, 0x00B4,
    0x00AD, 0x00B1, 0x2017, 0x00BE, 0x00B6, 0x00A7, 0x00F7, 0x00B8, 0x00B0, 0x00A8, 0x00B7, 0x00B9, 0x00B3, 0x00B2, 0x25A0, 0x00A0,
];

fn table(cp: u32) -> Option<&'static [u16; 128]> {
    match cp {
        437 => Some(&CP437),
        850 => Some(&CP850),
        _ => None,
    }
}

/// One byte of code page `cp` (not UTF-8).
pub fn decode_byte(cp: u32, byte: u8) -> u16 {
    if byte < 0x80 {
        return byte as u16;
    }
    match (cp, table(cp)) {
        (_, Some(table)) => table[byte as usize - 0x80],
        (20127, _) => b'?' as u16,
        (28591, _) => byte as u16,
        _ => crate::win32::unicode::cp_unit(1252, byte),
    }
}

/// One character in code page `cp` (not UTF-8); `?` when it has none
/// (Windows-1252: its best fit first, as Windows converts, #707, #777).
pub fn encode_unit(cp: u32, unit: u16) -> u8 {
    if unit < 0x80 {
        return unit as u8;
    }
    match (cp, table(cp)) {
        (_, Some(table)) => table.iter().position(|&c| c == unit).map_or(b'?', |i| 0x80 + i as u8),
        (28591, _) if unit <= 0xFF => unit as u8,
        (20127 | 28591, _) => b'?',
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
}
