//! The double-byte code pages: 932 (Japanese, Shift-JIS), 936 (Simplified
//! Chinese, GBK), 949 (Korean) and 950 (Traditional Chinese, Big5), #934.
//! A character is one byte, or a lead byte and a second byte. The tables
//! (dbcs_tables.rs, made by scripts/gen-dbcs.py) are what Windows itself
//! gave for every byte, every pair of bytes and every character
//! (windows-oracle, oemfit.py's cpNNN.txt); this is how they are read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dbcs_tables::{CP932, CP936, CP949, CP950};
use std::sync::OnceLock;

/// A double-byte code page.
pub struct Dbcs {
    pub code_page: u32,
    /// The character of bytes that are none (GetCPInfoEx's
    /// UnicodeDefaultChar): U+30FB in 932, '?' in the others.
    pub default_unit: u16,
    /// The lead bytes' ranges (GetCPInfo's LeadByte).
    pub leads: &'static [(u8, u8)],
    /// The second bytes `pairs` has a column for.
    pub trail_first: u8,
    pub trail_last: u8,
    /// Each byte alone, as MultiByteToWideChar gives it with no flags (a
    /// lead byte: `default_unit`).
    pub single: &'static [u16; 256],
    /// The bytes, lead bytes apart, MB_ERR_INVALID_CHARS refuses.
    pub refused: &'static [u8],
    /// For each lead byte in turn, the characters of its second bytes
    /// `trail_first..=trail_last`; 0: no character.
    pub pairs: &'static [u16],
    /// (character, bytes) where the bytes are not the first form in
    /// `single` and `pairs` that gives the character; by character.
    /// Bytes: the byte, or the lead byte << 8 | the second.
    pub exact: &'static [(u16, u16)],
    /// (character, bytes): the best fits, by character.
    pub best_fit: &'static [(u16, u16)],
}

/// The double-byte code page `code_page`, if it is one.
pub fn dbcs(code_page: u32) -> Option<&'static Dbcs> {
    match code_page {
        932 => Some(&CP932),
        936 => Some(&CP936),
        949 => Some(&CP949),
        950 => Some(&CP950),
        _ => None,
    }
}

/// A character at the start of some bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub unit: u16,
    /// How many bytes it took.
    pub bytes: usize,
    /// Whether the bytes are a character of the code page (not so: `unit`
    /// is the default character, and MB_ERR_INVALID_CHARS fails).
    pub valid: bool,
}

impl Dbcs {
    /// Whether `byte` begins a character of two bytes (IsDBCSLeadByteEx).
    pub fn is_lead(&self, byte: u8) -> bool {
        self.leads.iter().any(|&(first, last)| (first..=last).contains(&byte))
    }

    /// The character of a lead byte and a second byte, if they are one.
    pub fn pair(&self, lead: u8, trail: u8) -> Option<u16> {
        if !(self.trail_first..=self.trail_last).contains(&trail) {
            return None;
        }
        let mut row = 0;
        for &(first, last) in self.leads {
            if (first..=last).contains(&lead) {
                let columns = usize::from(self.trail_last - self.trail_first) + 1;
                let unit = self.pairs[(row + usize::from(lead - first)) * columns + usize::from(trail - self.trail_first)];
                return (unit != 0).then_some(unit);
            }
            row += usize::from(last - first) + 1;
        }
        None
    }

    /// The character at the start of `bytes` (not empty), as
    /// MultiByteToWideChar reads it: a byte alone; a lead byte and the
    /// byte after it, which are a character or, both together, the
    /// default character. A lead byte takes a NUL with it no more than
    /// the end of the text: it is the default character alone ("P 82 00
    /// 30fb,0000", "Z 82 ... 0041,30fb" beside "P 82 0d 30fb").
    pub fn next(&self, bytes: &[u8]) -> Decoded {
        let byte = bytes[0];
        if !self.is_lead(byte) {
            return Decoded { unit: self.single[usize::from(byte)], bytes: 1, valid: !self.refused.contains(&byte) };
        }
        match bytes.get(1) {
            None | Some(0) => Decoded { unit: self.default_unit, bytes: 1, valid: false },
            Some(&trail) => match self.pair(byte, trail) {
                Some(unit) => Decoded { unit, bytes: 2, valid: true },
                None => Decoded { unit: self.default_unit, bytes: 2, valid: false },
            },
        }
    }

    /// `bytes` as UTF-16 (MultiByteToWideChar), and whether every one of
    /// them was a character of the code page.
    pub fn to_wide(&self, bytes: &[u8]) -> (Vec<u16>, bool) {
        let mut units = Vec::with_capacity(bytes.len());
        let mut valid = true;
        let mut at = 0;
        while at < bytes.len() {
            let next = self.next(&bytes[at..]);
            units.push(next.unit);
            valid &= next.valid;
            at += next.bytes;
        }
        (units, valid)
    }

    /// How many characters of `bytes` come before the first that is
    /// none of the code page (all of them when each is one).
    pub fn valid_before(&self, bytes: &[u8]) -> usize {
        let (mut at, mut count) = (0, 0);
        while at < bytes.len() {
            let next = self.next(&bytes[at..]);
            if !next.valid {
                break;
            }
            at += next.bytes;
            count += 1;
        }
        count
    }

    /// The bytes of each character the code page has (0: none), by
    /// UTF-16 unit: the first form in the tables, but for `exact`.
    fn reverse(&self) -> &'static [u16] {
        static TABLES: [OnceLock<Vec<u16>>; 4] = [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
        let slot = match self.code_page {
            932 => 0,
            936 => 1,
            949 => 2,
            _ => 3,
        };
        TABLES[slot].get_or_init(|| {
            let mut table = vec![0u16; 0x10000];
            for byte in (1..=0xFFu8).rev() {
                if !self.is_lead(byte) {
                    table[usize::from(self.single[usize::from(byte)])] = u16::from(byte);
                }
            }
            let columns = usize::from(self.trail_last - self.trail_first) + 1;
            let leads: Vec<u8> = self.leads.iter().flat_map(|&(first, last)| first..=last).collect();
            for (index, &unit) in self.pairs.iter().enumerate() {
                if unit != 0 && table[usize::from(unit)] == 0 {
                    table[usize::from(unit)] = u16::from(leads[index / columns]) << 8 | (u16::from(self.trail_first) + (index % columns) as u16);
                }
            }
            for &(unit, bytes) in self.exact {
                table[usize::from(unit)] = bytes;
            }
            table
        })
    }

    /// The bytes of the character `unit` (the byte, or the lead byte << 8
    /// | the second): its own, or without `exact` its best fit as
    /// WideCharToMultiByte gives it without WC_NO_BEST_FIT_CHARS. None:
    /// the default character.
    pub fn bytes_of(&self, unit: u16, exact: bool) -> Option<u16> {
        if unit == 0 {
            return Some(0);
        }
        match self.reverse()[usize::from(unit)] {
            0 if exact => None,
            0 => self.best_fit.binary_search_by_key(&unit, |&(u, _)| u).ok().map(|index| self.best_fit[index].1),
            bytes => Some(bytes),
        }
    }

    /// UTF-16 as bytes, best fits and all; `default` for a character the
    /// code page has none for (each half of a surrogate pair too).
    pub fn from_wide(&self, units: &[u16], default: u8) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(units.len() * 2);
        for &unit in units {
            push(&mut bytes, self.bytes_of(unit, false).unwrap_or(u16::from(default)));
        }
        bytes
    }

    /// How many bytes the character `unit` is (1 for one the code page
    /// has not: the default character).
    pub fn len_of(&self, unit: u16) -> usize {
        match self.bytes_of(unit, false) {
            Some(bytes) if bytes > 0xFF => 2,
            _ => 1,
        }
    }
}

/// Add a character's bytes (`Dbcs::bytes_of`) to `out`.
pub fn push(out: &mut Vec<u8>, bytes: u16) {
    if bytes > 0xFF {
        out.push((bytes >> 8) as u8);
    }
    out.push(bytes as u8);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn wide(cp: u32, bytes: &[u8]) -> (Vec<u16>, bool) {
        dbcs(cp).unwrap().to_wide(bytes)
    }

    /// Lines of the measurement the tables were made of (windows-oracle,
    /// oemfit.py's cpNNN.txt: "I", "M", "P", "Z" and "W").
    #[test]
    fn bytes_to_characters_as_windows_measured() {
        // "I 2 3f00 819fe0fc... 30fb", "I 2 3f00 81fe... 003f".
        let jp = dbcs(932).unwrap();
        assert_eq!((jp.leads, jp.default_unit), (&[(0x81, 0x9F), (0xE0, 0xFC)][..], 0x30FB));
        for cp in [936, 949, 950] {
            let table = dbcs(cp).unwrap();
            assert_eq!((table.leads, table.default_unit), (&[(0x81, 0xFE)][..], 0x3F), "{cp}");
        }
        assert!(dbcs(437).is_none() && dbcs(1252).is_none() && dbcs(65001).is_none());
        assert!(jp.is_lead(0x81) && jp.is_lead(0x9F) && jp.is_lead(0xE0) && jp.is_lead(0xFC));
        assert!(!jp.is_lead(0x80) && !jp.is_lead(0xA0) && !jp.is_lead(0xB1) && !jp.is_lead(0xDF) && !jp.is_lead(0xFD) && !jp.is_lead(0x41));
        // "P 82 a0 3042 3042 3042", "M b1 ff71 ff71 ff71", "M 80 0080".
        assert_eq!(wide(932, b"A\x82\xa0\xb1\x80\x92\x86"), (vec![0x41, 0x3042, 0xFF71, 0x80, 0x4E2D], true));
        assert_eq!(wide(936, b"\xd6\xd0A\x80"), (vec![0x4E2D, 0x41, 0x20AC], true));
        assert_eq!(wide(949, b"\xb0\xa1\xb0\xa2"), (vec![0xAC00, 0xAC01], true));
        assert_eq!(wide(950, b"\xa4\xa4A"), (vec![0x4E2D, 0x41], true));
        // No characters: "P 82 41 30fb !1113", "P 82 0d 30fb", "P 82 00
        // 30fb,0000", "Z 82 30fb,0000 0041,30fb !1113", "M a0 f8f0 f8f0
        // !1113", "M ff f8f3".
        assert_eq!(wide(932, b"\x82AB"), (vec![0x30FB, 0x42], false));
        assert_eq!(wide(932, b"\x82\rB"), (vec![0x30FB, 0x42], false));
        assert_eq!(wide(932, b"\x82\0B"), (vec![0x30FB, 0, 0x42], false));
        assert_eq!(wide(932, b"A\x82"), (vec![0x41, 0x30FB], false));
        assert_eq!(wide(932, b"\xa0\xff"), (vec![0xF8F0, 0xF8F3], false));
        assert_eq!(wide(936, b"\xd6 A\xd6"), (vec![0x3F, 0x41, 0x3F], false));
        assert_eq!(wide(936, b"\xff"), (vec![0xF8F5], false));
        // A lead byte with a lead byte: "wca-split-lead ... ff42 f8f0".
        assert_eq!(wide(932, b"\x82\x82\xa0"), (vec![0xFF42, 0xF8F0], false));
        // 0x7F is no second byte; 949 has none at 5B-60 and 7B-80.
        assert_eq!(jp.pair(0x81, 0x7F), None);
        assert_eq!(jp.pair(0x81, 0x40), Some(0x3000));
        assert_eq!(jp.pair(0xFC, 0x4B), Some(0x9ED1));
        assert_eq!(jp.pair(0x80, 0x40), None);
        assert_eq!(dbcs(949).unwrap().pair(0xB0, 0x5B), None);
    }

    #[test]
    fn characters_to_bytes_as_windows_measured() {
        let jp = dbcs(932).unwrap();
        // "W 3042 82a0 0 82a0 0", "W 30fb 8145", "W ff71 b1", "W 005c 5c".
        assert_eq!(jp.bytes_of(0x3042, true), Some(0x82A0));
        assert_eq!(jp.bytes_of(0x30FB, true), Some(0x8145));
        assert_eq!(jp.bytes_of(0xFF71, true), Some(0xB1));
        assert_eq!(jp.bytes_of(0x5C, true), Some(0x5C));
        assert_eq!(jp.bytes_of(0, true), Some(0));
        // Best fits: "W 00e9 65 0 3f 1", "W 00a5 5c 0 3f 1", "W 00a2
        // 8191 0 3f 1"; none: "W ac00 3f 1 3f 1", "W 203e 3f 1 3f 1".
        assert_eq!((jp.bytes_of(0xE9, false), jp.bytes_of(0xE9, true)), (Some(0x65), None));
        assert_eq!((jp.bytes_of(0xA5, false), jp.bytes_of(0xA5, true)), (Some(0x5C), None));
        assert_eq!((jp.bytes_of(0xA2, false), jp.bytes_of(0xA2, true)), (Some(0x8191), None));
        assert_eq!((jp.bytes_of(0xAC00, false), jp.bytes_of(0x203E, false)), (None, None));
        // The bytes MB_ERR_INVALID_CHARS refuses have characters, which
        // have those bytes: "W f8f0 a0 0 a0 0".
        assert_eq!(jp.bytes_of(0xF8F0, true), Some(0xA0));
        // A character with several forms: Windows' pick ("W 2252 81e0",
        // not 0x8790; "W 222a 81be", "W ffe2 81ca", "W 2170 fa40").
        assert_eq!(jp.pair(0x87, 0x90), Some(0x2252));
        assert_eq!(jp.bytes_of(0x2252, true), Some(0x81E0));
        assert_eq!(jp.bytes_of(0xFFE2, true), Some(0x81CA));
        assert_eq!(jp.bytes_of(0x2170, true), Some(0xFA40));
        // Every character of two bytes comes back from its bytes, in
        // each of the four.
        for cp in [932, 936, 949, 950] {
            let table = dbcs(cp).unwrap();
            let mut characters = 0;
            for unit in 1..=0xFFFFu16 {
                if let Some(bytes) = table.bytes_of(unit, true) {
                    let mut data = Vec::new();
                    push(&mut data, bytes);
                    assert_eq!(table.to_wide(&data).0, [unit], "{cp} U+{unit:04X}");
                    characters += usize::from(bytes > 0xFF);
                }
            }
            // (How many of cpNNN.txt's W lines have two bytes without
            // WC_NO_BEST_FIT_CHARS.)
            assert_eq!(characters, [(932, 9206), (936, 23940), (949, 17236), (950, 19710)].iter().find(|c| c.0 == cp).unwrap().1, "{cp}");
        }
        assert_eq!(dbcs(936).unwrap().from_wide(&[0x4E2D, 0x41, 0xE9, 0xD83D], b'?'), b"\xd6\xd0A\xa8\xa6?");
        assert_eq!(dbcs(949).unwrap().from_wide(&[0xAC00, 0xFF71], b'?'), b"\xb0\xa1?");
        assert_eq!((jp.len_of(0x3042), jp.len_of(0x41), jp.len_of(0xAC00), jp.len_of(0x414)), (2, 1, 1, 2));
    }
}
