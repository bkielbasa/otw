//! Just enough DER to take PKCS#7 and X.509 apart: tag, length, value,
//! the element's own bytes (signatures and digests are over those), and
//! object identifiers and times.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub const BOOLEAN: u8 = 0x01;
pub const INTEGER: u8 = 0x02;
pub const BIT_STRING: u8 = 0x03;
pub const OCTET_STRING: u8 = 0x04;
pub const NULL: u8 = 0x05;
pub const OID: u8 = 0x06;
pub const UTF8_STRING: u8 = 0x0C;
pub const PRINTABLE_STRING: u8 = 0x13;
pub const T61_STRING: u8 = 0x14;
pub const IA5_STRING: u8 = 0x16;
pub const UTC_TIME: u8 = 0x17;
pub const GENERALIZED_TIME: u8 = 0x18;
pub const BMP_STRING: u8 = 0x1E;
pub const UNIVERSAL_STRING: u8 = 0x1C;
pub const SEQUENCE: u8 = 0x30;
pub const SET: u8 = 0x31;
/// `[n]` constructed, context-specific.
pub const fn context(n: u8) -> u8 {
    0xA0 | n
}

/// One element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tlv<'a> {
    pub tag: u8,
    /// The contents.
    pub value: &'a [u8],
    /// The whole element: tag, length and contents.
    pub raw: &'a [u8],
}

impl<'a> Tlv<'a> {
    /// The elements inside a constructed one.
    pub fn children(&self) -> Reader<'a> {
        Reader::new(self.value)
    }
}

/// Elements one after another.
#[derive(Clone, Copy, Debug)]
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// The next element (single-byte tags and definite lengths only, as
    /// DER has them).
    pub fn next_any(&mut self) -> Option<Tlv<'a>> {
        let bytes = self.rest;
        let tag = *bytes.first()?;
        if tag & 0x1F == 0x1F {
            return None;
        }
        let first = *bytes.get(1)?;
        let (length, header) = if first < 0x80 {
            (first as usize, 2)
        } else {
            let count = (first & 0x7F) as usize;
            if count == 0 || count > 4 {
                return None;
            }
            let mut length = 0usize;
            for i in 0..count {
                length = length << 8 | *bytes.get(2 + i)? as usize;
            }
            (length, 2 + count)
        };
        let end = header.checked_add(length)?;
        if end > bytes.len() {
            return None;
        }
        self.rest = &bytes[end..];
        Some(Tlv { tag, value: &bytes[header..end], raw: &bytes[..end] })
    }

    /// The next element, which must have `tag`.
    pub fn next(&mut self, tag: u8) -> Option<Tlv<'a>> {
        let saved = self.rest;
        match self.next_any() {
            Some(tlv) if tlv.tag == tag => Some(tlv),
            _ => {
                self.rest = saved;
                None
            }
        }
    }

    /// The next element if it has `tag`, else nothing taken.
    pub fn optional(&mut self, tag: u8) -> Option<Tlv<'a>> {
        self.next(tag)
    }

    /// The tag of the next element.
    pub fn peek_tag(&self) -> Option<u8> {
        self.rest.first().copied()
    }
}

/// The one element `bytes` hold.
pub fn parse(bytes: &[u8]) -> Option<Tlv<'_>> {
    Reader::new(bytes).next_any()
}

/// An OID's dotted text (`1.2.840.113549.1.7.2`).
pub fn oid_text(value: &[u8]) -> String {
    let mut parts: Vec<u64> = Vec::new();
    let mut current = 0u64;
    for &byte in value {
        current = current << 7 | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            if parts.is_empty() {
                let first = (current / 40).min(2);
                parts.push(first);
                parts.push(current - first * 40);
            } else {
                parts.push(current);
            }
            current = 0;
        }
    }
    parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(".")
}

/// An OID's contents from its dotted text.
pub fn oid_bytes(text: &str) -> Option<Vec<u8>> {
    let parts: Vec<u64> = text.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    if parts.len() < 2 {
        return None;
    }
    let mut out = Vec::new();
    let mut push = |mut n: u64| {
        let mut bytes = vec![(n & 0x7F) as u8];
        n >>= 7;
        while n > 0 {
            bytes.push((n & 0x7F) as u8 | 0x80);
            n >>= 7;
        }
        bytes.reverse();
        out.extend(bytes);
    };
    push(parts[0] * 40 + parts[1]);
    for &part in &parts[2..] {
        push(part);
    }
    Some(out)
}

/// Days from 1970-01-01 to a date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A UTCTime or GeneralizedTime, in seconds since 1970 (UTC; `Z` only).
pub fn time(tlv: &Tlv<'_>) -> Option<i64> {
    let text = core::str::from_utf8(tlv.value).ok()?;
    let text = text.strip_suffix('Z')?;
    let (year, rest) = match tlv.tag {
        UTC_TIME => {
            let yy: i64 = text.get(..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, text.get(2..)?)
        }
        GENERALIZED_TIME => (text.get(..4)?.parse().ok()?, text.get(4..)?),
        _ => return None,
    };
    // Fractions of a second do not count.
    let rest = rest.split('.').next()?;
    let field = |i: usize| -> Option<i64> { rest.get(i..i + 2)?.parse().ok() };
    let (month, day, hour, minute) = (field(0)?, field(2)?, field(4)?, field(6)?);
    let second = if rest.len() >= 10 { field(8)? } else { 0 };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The text of a directory string (PrintableString, UTF8String, BMPString, ...).
pub fn string(tlv: &Tlv<'_>) -> Option<String> {
    match tlv.tag {
        UTF8_STRING | PRINTABLE_STRING | IA5_STRING | 0x12 | 0x1A => Some(String::from_utf8_lossy(tlv.value).into_owned()),
        // T61String: Latin-1 in practice.
        T61_STRING => Some(tlv.value.iter().map(|&b| b as char).collect()),
        BMP_STRING => {
            let units: Vec<u16> = tlv.value.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            Some(String::from_utf16_lossy(&units))
        }
        UNIVERSAL_STRING => Some(tlv.value.chunks_exact(4).filter_map(|c| char::from_u32(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))).collect()),
        _ => None,
    }
}

/// An element: `tag`, DER's shortest length, `contents`.
pub fn encode(tag: u8, contents: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = contents.len();
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let bytes: Vec<u8> = n.to_be_bytes().iter().copied().skip_while(|&b| b == 0).collect();
        out.push(0x80 | bytes.len() as u8);
        out.extend(bytes);
    }
    out.extend_from_slice(contents);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn elements_short_and_long_lengths() {
        let mut long = vec![0x04, 0x81, 0x80];
        long.extend([7u8; 0x80]);
        let bytes = [&[0x30, 0x03, 0x02, 0x01, 0x05][..], &long].concat();
        let mut reader = Reader::new(&bytes);
        let sequence = reader.next(SEQUENCE).unwrap();
        assert_eq!(sequence.raw.len(), 5);
        assert_eq!(sequence.children().next(INTEGER).unwrap().value, &[5]);
        assert!(reader.next(SEQUENCE).is_none(), "a wrong tag takes nothing");
        assert_eq!(reader.next(OCTET_STRING).unwrap().value.len(), 0x80);
        assert!(reader.is_empty());
        assert!(parse(&[0x30, 0x05, 0x01]).is_none(), "longer than the input");
    }

    #[test]
    fn object_identifiers() {
        let signed_data = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
        assert_eq!(oid_text(&signed_data), "1.2.840.113549.1.7.2");
        assert_eq!(oid_bytes("1.2.840.113549.1.7.2").unwrap(), signed_data);
        assert_eq!(oid_bytes("1.3.6.1.5.5.7.3.3").unwrap(), [0x2B, 6, 1, 5, 5, 7, 3, 3]);
    }

    #[test]
    fn times() {
        let utc = Tlv { tag: UTC_TIME, value: b"250108000000Z", raw: &[] };
        assert_eq!(time(&utc), Some(1_736_294_400));
        let generalized = Tlv { tag: GENERALIZED_TIME, value: b"20250108000000.123Z", raw: &[] };
        assert_eq!(time(&generalized), Some(1_736_294_400));
        let old = Tlv { tag: UTC_TIME, value: b"991231235959Z", raw: &[] };
        assert_eq!(time(&old), Some(946_684_799));
        assert_eq!(time(&Tlv { tag: UTC_TIME, value: b"2501080000+0100", raw: &[] }), None);
    }
}
