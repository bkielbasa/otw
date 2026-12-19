//! DNS messages (RFC 1035) as DNS over HTTPS carries them (RFC 8484's
//! `application/dns-message`): the question a lookup sends and the
//! answer's addresses read back, following the CNAME chain.
//!
//! RFC 8484 4.1: the question's ID is 0 (so that HTTP caches can share
//! answers), recursion desired.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, Ipv6Addr};

pub const TYPE_A: u16 = 1;
pub const TYPE_CNAME: u16 = 5;
pub const TYPE_SOA: u16 = 6;
pub const TYPE_AAAA: u16 = 28;
const CLASS_IN: u16 = 1;

/// The RCODEs a resolver tells apart.
pub const RCODE_SERVFAIL: u8 = 2;
pub const RCODE_NXDOMAIN: u8 = 3;
pub const RCODE_REFUSED: u8 = 5;

/// How many CNAMEs are followed (a loop ends there).
const CHAIN: usize = 16;

/// The question for `name`'s records of `kind` (TYPE_A, TYPE_AAAA), or
/// None when `name` is not one a DNS message can carry (a label longer
/// than 63 bytes, a name longer than 255, an empty label).
pub fn query(name: &str, kind: u16) -> Option<Vec<u8>> {
    let name = name.trim_end_matches('.');
    // ID 0, RD, one question.
    let mut out = vec![0, 0, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
    let mut length = 1;
    if !name.is_empty() {
        for label in name.split('.') {
            if label.is_empty() || label.len() > 63 {
                return None;
            }
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
            length += label.len() + 1;
        }
    }
    if length > 255 {
        return None;
    }
    out.push(0);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    Some(out)
}

/// What an answer says of the name asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub v4: Vec<Ipv4Addr>,
    pub v6: Vec<Ipv6Addr>,
    /// The names the question's name is an alias of, in the chain's order.
    pub aliases: Vec<String>,
    /// How long the answer may be kept (seconds): the least TTL of the
    /// records used (with no address: the SOA's, as RFC 2308 says).
    pub ttl: u32,
}

/// Why an answer gave no addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// NXDOMAIN: there is no such name (and how long that may be kept,
    /// from the SOA, when the answer had one).
    NoSuchName { ttl: Option<u32> },
    /// SERVFAIL: the server could not answer.
    ServerFailure,
    /// REFUSED: the server will not answer.
    Refused,
    /// Another RCODE.
    Code(u8),
    /// TC: cut short (a DoH answer has no reason to be).
    Truncated,
    /// Not an answer to the question asked.
    Malformed,
}

/// A name at `at` (with compression pointers), and where the bytes after
/// it start.
fn read_name(message: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut end = None;
    let mut jumps = 0;
    loop {
        let length = *message.get(at)? as usize;
        match length & 0xC0 {
            0x00 if length == 0 => {
                return Some((name, end.unwrap_or(at + 1)));
            }
            0x00 => {
                let label = message.get(at + 1..at + 1 + length)?;
                if !name.is_empty() {
                    name.push('.');
                }
                name.push_str(&String::from_utf8_lossy(label));
                if name.len() > 255 {
                    return None;
                }
                at += 1 + length;
            }
            0xC0 => {
                let target = ((length & 0x3F) << 8) | *message.get(at + 1)? as usize;
                end.get_or_insert(at + 2);
                jumps += 1;
                if jumps > 64 || target >= message.len() {
                    return None;
                }
                at = target;
            }
            _ => return None,
        }
    }
}

fn u16_at(message: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*message.get(at)?, *message.get(at + 1)?]))
}

fn u32_at(message: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(message.get(at..at + 4)?.try_into().ok()?))
}

/// One resource record.
struct Record {
    name: String,
    kind: u16,
    class: u16,
    ttl: u32,
    /// Where its data starts, and how long it is.
    data: (usize, usize),
}

fn read_record(message: &[u8], at: usize) -> Option<(Record, usize)> {
    let (name, at) = read_name(message, at)?;
    let kind = u16_at(message, at)?;
    let class = u16_at(message, at + 2)?;
    let ttl = u32_at(message, at + 4)?;
    let length = u16_at(message, at + 8)? as usize;
    let start = at + 10;
    message.get(start..start + length)?;
    // RFC 2181 8: a TTL with the top bit set is taken as 0.
    let ttl = if ttl & 0x8000_0000 != 0 { 0 } else { ttl };
    Some((Record { name, kind, class, ttl, data: (start, length) }, start + length))
}

/// The answer `message` gives to the question for `name`'s records of
/// `kind`.
pub fn parse(message: &[u8], name: &str, kind: u16) -> Result<Answer, Failure> {
    let header = message.get(..12).ok_or(Failure::Malformed)?;
    let flags = u16::from_be_bytes([header[2], header[3]]);
    // An answer (QR), to a standard query (opcode 0), with ID 0.
    if header[0..2] != [0, 0] || flags & 0x8000 == 0 || flags & 0x7800 != 0 {
        return Err(Failure::Malformed);
    }
    let count = |i: usize| u16::from_be_bytes([header[i], header[i + 1]]) as usize;
    let (questions, answers, authority) = (count(4), count(6), count(8));
    if questions != 1 {
        return Err(Failure::Malformed);
    }
    let (asked, mut at) = read_name(message, 12).ok_or(Failure::Malformed)?;
    if !asked.eq_ignore_ascii_case(name.trim_end_matches('.')) || u16_at(message, at) != Some(kind) || u16_at(message, at + 2) != Some(CLASS_IN) {
        return Err(Failure::Malformed);
    }
    at += 4;
    if flags & 0x0200 != 0 {
        return Err(Failure::Truncated);
    }
    let mut records = Vec::new();
    for _ in 0..answers + authority {
        let (record, next) = read_record(message, at).ok_or(Failure::Malformed)?;
        records.push(record);
        at = next;
    }
    let (in_answer, in_authority) = records.split_at(answers);
    // The SOA in the authority section: how long "no such name" or "no
    // such record" may be kept (RFC 2308 5: the lesser of its TTL and its
    // MINIMUM).
    let negative = in_authority.iter().filter(|r| r.kind == TYPE_SOA && r.class == CLASS_IN).find_map(|r| {
        let (start, length) = r.data;
        let data = &message[start..start + length];
        let (_, after_mname) = read_name(message, start)?;
        let (_, after_rname) = read_name(message, after_mname)?;
        let minimum = u32_at(message, after_rname + 16).filter(|_| after_rname + 20 <= start + data.len())?;
        Some(r.ttl.min(minimum))
    });
    match (flags & 0x000F) as u8 {
        0 => {}
        RCODE_NXDOMAIN => return Err(Failure::NoSuchName { ttl: negative }),
        RCODE_SERVFAIL => return Err(Failure::ServerFailure),
        RCODE_REFUSED => return Err(Failure::Refused),
        code => return Err(Failure::Code(code)),
    }
    // Follow the chain from the name asked.
    let mut answer = Answer::default();
    let mut ttl = u32::MAX;
    let mut current = asked.clone();
    for _ in 0..CHAIN {
        let alias = in_answer.iter().find(|r| r.kind == TYPE_CNAME && r.class == CLASS_IN && r.name.eq_ignore_ascii_case(&current));
        let Some(alias) = alias else { break };
        let (target, _) = read_name(message, alias.data.0).ok_or(Failure::Malformed)?;
        ttl = ttl.min(alias.ttl);
        answer.aliases.push(target.clone());
        current = target;
    }
    for record in in_answer.iter().filter(|r| r.class == CLASS_IN && r.name.eq_ignore_ascii_case(&current)) {
        let (start, length) = record.data;
        let data = &message[start..start + length];
        match (record.kind, length) {
            (TYPE_A, 4) if kind == TYPE_A => {
                let address = Ipv4Addr::new(data[0], data[1], data[2], data[3]);
                if !answer.v4.contains(&address) {
                    answer.v4.push(address);
                }
                ttl = ttl.min(record.ttl);
            }
            (TYPE_AAAA, 16) if kind == TYPE_AAAA => {
                let address = Ipv6Addr::from(<[u8; 16]>::try_from(data).unwrap_or_default());
                if !answer.v6.contains(&address) {
                    answer.v6.push(address);
                }
                ttl = ttl.min(record.ttl);
            }
            _ => {}
        }
    }
    answer.ttl = if answer.v4.is_empty() && answer.v6.is_empty() { negative.unwrap_or(0) } else { ttl };
    Ok(answer)
}

/// base64url without padding (RFC 4648 5), as the `dns` parameter of a
/// GET carries the question (RFC 8484 6).
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..chunk.len() + 1 {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}
