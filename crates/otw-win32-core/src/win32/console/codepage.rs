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
}
