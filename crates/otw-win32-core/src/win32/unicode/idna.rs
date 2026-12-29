//! The work of IdnToAscii, IdnToUnicode and IdnToNameprepUnicode on a name
//! (#2622), as Windows answered `idn2622.c`: UTS #46's transitional
//! processing (ß is ss, ς is σ, the joiners go) over Windows' own tables
//! ([`idna_tables`]), with none of the bidi or combining mark rules. A name
//! all ASCII is checked and left as it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::idna_tables as tables;
use super::{normalize_into, punycode, Form};

pub const ALLOW_UNASSIGNED: u32 = 1;
pub const USE_STD3_ASCII_RULES: u32 = 2;
pub const EMAIL_ADDRESS: u32 = 4;
pub const RAW_PUNYCODE: u32 = 8;

/// The longest ASCII name: without its last dot, and after an email
/// address's @.
const NAME: usize = 254;
const MAIL_NAME: usize = 255;
const LABEL: usize = 63;
/// What Windows' own buffer holds.
const BUFFER: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Operation {
    Ascii,
    Unicode,
    Nameprep,
}

impl Operation {
    pub fn flags(self) -> u32 {
        let raw = if self == Operation::Unicode { RAW_PUNYCODE } else { 0 };
        ALLOW_UNASSIGNED | USE_STD3_ASCII_RULES | EMAIL_ADDRESS | raw
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// No name (ERROR_INVALID_NAME).
    Name,
    /// Longer than Windows' buffer (ERROR_INSUFFICIENT_BUFFER).
    Long,
}

fn within(ranges: &[(u32, u32)], code: u32) -> bool {
    let after = ranges.partition_point(|&(first, _)| first <= code);
    after > 0 && code <= ranges[after - 1].1
}

/// Unassigned, as NormalizeString with 0x100 has it.
pub(super) fn unassigned(code: u32) -> bool {
    within(tables::UNASSIGNED, code)
}

fn lower(code: u32) -> u32 {
    let after = tables::CASE.partition_point(|&(first, ..)| first <= code);
    let Some(&(first, count, stride, delta)) = after.checked_sub(1).map(|at| &tables::CASE[at]) else {
        return code;
    };
    let along = code - first;
    if along % u32::from(stride) == 0 && along / u32::from(stride) < u32::from(count) {
        code.wrapping_add_signed(delta)
    } else {
        code
    }
}

fn units_of(codes: &[u32]) -> Vec<u16> {
    let mut out = Vec::with_capacity(codes.len());
    for &code in codes {
        let code = char::from_u32(code).unwrap_or('\u{FFFD}');
        out.extend_from_slice(code.encode_utf16(&mut [0; 2]));
    }
    out
}

fn codes_of(units: &[u16]) -> Result<Vec<u32>, Refused> {
    char::decode_utf16(units.iter().copied()).map(|code| code.map(u32::from).map_err(|_| Refused::Name)).collect()
}

/// What one character of a name becomes, at the end of `out`.
fn map_one(code: u32, flags: u32, out: &mut Vec<u16>) -> Result<(), Refused> {
    if within(tables::REFUSED, code) {
        return Err(Refused::Name);
    }
    if unassigned(code) || within(tables::UNASSIGNED_NAMES, code) {
        if flags & ALLOW_UNASSIGNED == 0 {
            return Err(Refused::Name);
        }
        out.extend(units_of(&[code]));
    } else if within(tables::REMOVED, code) {
    } else if let Ok(at) = tables::OTHER.binary_search_by_key(&code, |row| row.0) {
        let (_, start, length) = tables::OTHER[at];
        out.extend_from_slice(&tables::UNITS[usize::from(start)..][..usize::from(length)]);
    } else {
        let kc = Form { compatibility: true, composed: true, strict: false };
        for part in codes_of(&normalize_into(kc, &units_of(&[code]), usize::MAX).0)? {
            out.extend(units_of(&[lower(part)]));
        }
    }
    Ok(())
}

/// Nameprep: each character mapped, the whole composed.
fn map(codes: &[u32], flags: u32) -> Result<Vec<u16>, Refused> {
    let mut out = Vec::new();
    for &code in codes {
        map_one(code, flags, &mut out)?;
    }
    let c = Form { compatibility: false, composed: true, strict: false };
    Ok(normalize_into(c, &out, usize::MAX).0)
}

const DOT: u16 = b'.' as u16;
const AT: u16 = b'@' as u16;

fn control(unit: u16) -> bool {
    unit < 0x20 || unit == 0x7F
}

/// The name's labels; None for an empty one before the last dot, or no
/// label at all.
fn labels(name: &[u16]) -> Option<(Vec<&[u16]>, bool)> {
    let dotted = name.last() == Some(&DOT);
    let labels: Vec<&[u16]> = name[..name.len() - usize::from(dotted)].split(|&unit| unit == DOT).collect();
    labels.iter().all(|label| !label.is_empty()).then_some((labels, dotted))
}

fn prefixed(label: &[u16], prefix: &str) -> bool {
    label.len() >= prefix.len() && label.iter().zip(prefix.bytes()).all(|(&unit, byte)| u8::try_from(unit).is_ok_and(|u| u.eq_ignore_ascii_case(&byte)))
}

/// STD3's characters: of ASCII, letters, digits and the hyphen.
fn std3_characters(label: &[u16]) -> bool {
    label.iter().all(|&unit| unit >= 0x80 || (unit as u8).is_ascii_alphanumeric() || unit == u16::from(b'-'))
}

fn std3(label: &[u16], flags: u32) -> Result<(), Refused> {
    let hyphen = Some(&u16::from(b'-'));
    let bad = !std3_characters(label) || label.first() == hyphen || label.last() == hyphen;
    if flags & USE_STD3_ASCII_RULES != 0 && bad {
        return Err(Refused::Name);
    }
    Ok(())
}

/// `prefix` and the Punycode of a label that is not ASCII; an ASCII one as
/// it is.
fn ace(label: &[u16], prefix: &str) -> Result<Vec<u16>, Refused> {
    if label.iter().all(|&unit| unit < 0x80) {
        return Ok(label.to_vec());
    }
    let encoded = punycode::encode(&codes_of(label)?).ok_or(Refused::Name)?;
    Ok(prefix.bytes().chain(encoded).map(u16::from).collect())
}

/// IdnToAscii and IdnToNameprepUnicode of a name (without what stands
/// before an @), `mapped` when something of the text is not ASCII.
fn forward(operation: Operation, flags: u32, name: &[u16], mapped: bool, longest: usize) -> Result<Vec<u16>, Refused> {
    let prepared = if mapped {
        let prepared = map(&codes_of(name)?, flags)?;
        // (`m1`: what becomes an @ fails alone.)
        if prepared == [AT] {
            return Err(Refused::Name);
        }
        prepared
    } else if name.iter().any(|&unit| control(unit)) {
        return Err(Refused::Name);
    } else {
        name.to_vec()
    };
    if prepared.is_empty() {
        return Err(Refused::Name);
    }
    let dotted = prepared.last() == Some(&DOT);
    let parts: Vec<&[u16]> = prepared[..prepared.len() - usize::from(dotted)].split(|&unit| unit == DOT).collect();
    let mut encoded = Vec::with_capacity(parts.len());
    for part in &parts {
        encoded.push(ace(part, "xn--")?);
    }
    let mut ascii = encoded.join(&DOT);
    if mapped && ascii.len() + usize::from(dotted) > BUFFER {
        return Err(Refused::Long);
    }
    if ascii.len() > longest {
        return Err(Refused::Name);
    }
    for (part, label) in parts.iter().zip(&encoded) {
        // An xn-- label may only be ASCII.
        let wrong = prefixed(part, "xn--") && part.iter().any(|&unit| unit >= 0x80);
        if label.is_empty() || label.len() > LABEL || wrong {
            return Err(Refused::Name);
        }
        std3(part, flags)?;
    }
    if operation == Operation::Nameprep {
        return Ok(prepared);
    }
    if dotted {
        ascii.push(DOT);
    }
    Ok(ascii)
}

/// An xn-- label's characters, held to what IdnToAscii would have made it
/// from unless IDN_RAW_PUNYCODE.
fn decoded(label: &[u16], flags: u32) -> Result<Vec<u16>, Refused> {
    let codes = punycode::decode(&label[4..], true).ok_or(Refused::Name)?;
    let mut text = units_of(&codes);
    if flags & RAW_PUNYCODE == 0 {
        text = map(&codes, flags)?;
        let again = ace(&text, "xn--")?;
        let same = again.len() == label.len()
            && again.iter().zip(label).all(|(&a, &b)| a == b || (a < 0x80 && b < 0x80 && (a as u8).eq_ignore_ascii_case(&(b as u8))));
        if !same || text.contains(&DOT) {
            return Err(Refused::Name);
        }
    }
    if text.is_empty() || (flags & USE_STD3_ASCII_RULES != 0 && !std3_characters(&text)) {
        return Err(Refused::Name);
    }
    Ok(text)
}

/// IdnToUnicode of a name.
fn backward(flags: u32, name: &[u16], longest: usize) -> Result<Vec<u16>, Refused> {
    let (parts, dotted) = labels(name).ok_or(Refused::Name)?;
    if name.len() - usize::from(dotted) > longest || name.iter().any(|&unit| control(unit)) {
        return Err(Refused::Name);
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        if part.len() > LABEL {
            return Err(Refused::Name);
        }
        out.push(if prefixed(part, "xn--") {
            decoded(part, flags)?
        } else {
            std3(part, flags)?;
            part.to_vec()
        });
    }
    let mut out = out.join(&DOT);
    if dotted {
        out.push(DOT);
    }
    Ok(out)
}

/// What stands before an email address's @: any characters, as xl-- and
/// their Punycode, with their case.
fn local(operation: Operation, part: &[u16], mapped: bool) -> Result<Vec<u16>, Refused> {
    let codes = codes_of(part)?;
    if codes.iter().any(|&code| code == 0 || matches!(code, 0xFDD0..=0xFDEF) || code & 0xFFFE == 0xFFFE) {
        return Err(Refused::Name);
    }
    let out = match operation {
        Operation::Nameprep => return Ok(part.to_vec()),
        Operation::Ascii if mapped => ace(part, "xl--")?,
        Operation::Ascii => return Ok(part.to_vec()),
        Operation::Unicode if prefixed(part, "xl--") => units_of(&punycode::decode(&part[4..], false).ok_or(Refused::Name)?),
        Operation::Unicode => part.to_vec(),
    };
    let ascii_long = operation == Operation::Unicode && part.len() > BUFFER;
    let encoded_long = operation == Operation::Ascii && out != part && out.len() > BUFFER;
    if ascii_long || encoded_long {
        return Err(Refused::Name);
    }
    Ok(out)
}

/// `name` (with no NUL, not empty) converted. `flags` are those the
/// operation takes.
pub fn convert(operation: Operation, flags: u32, name: &[u16]) -> Result<Vec<u16>, Refused> {
    let mapped = name.iter().any(|&unit| unit >= 0x80);
    if operation == Operation::Unicode && mapped {
        return Err(Refused::Name);
    }
    let domain = |part: &[u16], longest| match operation {
        Operation::Unicode => backward(flags, part, longest),
        _ => forward(operation, flags, part, mapped, longest),
    };
    if flags & EMAIL_ADDRESS == 0 {
        return domain(name, NAME);
    }
    // With no @ the whole text is a local part.
    let Some(at) = name.iter().rposition(|&unit| unit == AT) else {
        return local(operation, name, mapped);
    };
    if at == 0 || at + 1 == name.len() {
        return Err(Refused::Name);
    }
    let mut out = local(operation, &name[..at], mapped)?;
    out.push(AT);
    out.extend(domain(&name[at + 1..], MAIL_NAME)?);
    Ok(out)
}
