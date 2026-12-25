//! NTDLL's IP address text functions (ip2string.h): RtlIpv4AddressToString
//! and RtlIpv6AddressToString (Ex), and RtlIpv4StringToAddress and
//! RtlIpv6StringToAddress (Ex), A and W alike. The .NET runtime formats
//! addresses with them (IPAddress.ToString, #1614).
//!
//! Each form and each answer is as measured on Windows (`iphlp1614.c`,
//! runs 51314872899 and 51315936867, #1614): IPv6 text is lowercase
//! hexadecimal without leading zeros, the first longest run of two or
//! more zero groups made `::`, the last 32 bits dotted for an
//! IPv4-compatible (`::1.2.3.4`), mapped (`::ffff:1.2.3.4`) or translated
//! (`::ffff:0:1.2.3.4`) address whose seventh group is not 0, and for an
//! ISATAP one (`fe80::5efe:1.2.3.4`, `::200:5efe:` too) whatever its
//! IPv4 part; a scope id is `%5`, a port makes `[...]:80` (IPv4's
//! `1.2.3.4:80`). The Ex forms want a buffer of the text's length and its
//! zero, say that length in every answer they give one (also when the
//! buffer is too small, STATUS_INVALID_PARAMETER) and write nothing on a
//! failure.
//!
//! Parsing: IPv4 takes one to four parts, each decimal, octal (`010`) or
//! hexadecimal (`0x7f`), the last filling the bytes left (`1.2.65535`);
//! strict, exactly four decimal parts. The terminator is the first
//! character that is not part of the address, and it may be anything
//! there (`1.2.3.4:80`, `1.2.3.4 `) but another dot. IPv6 takes up to
//! eight groups of up to four hex digits, one `::`, a dotted IPv4 tail
//! where two groups are left, and stops where eight groups are full.
//! The Ex forms take the whole string: IPv4 an optional `:port`, IPv6
//! `%scope` and, in brackets, `[...]:port`; a port is decimal, octal or
//! hexadecimal, in network order (an IPv4 port needs a digit after its
//! prefix: `:0` is refused where `[::1]:0` is not).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{GuestMemory, GuestMemoryAt};

pub const STATUS_SUCCESS: u64 = 0;
pub const STATUS_INVALID_PARAMETER: u64 = 0xC000_000D;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlIpv4AddressToStringA" | "RtlIpv4AddressToStringW" | "RtlIpv6AddressToStringA" | "RtlIpv6AddressToStringW" => 2,
        "RtlIpv6StringToAddressA" | "RtlIpv6StringToAddressW" => 3,
        "RtlIpv4AddressToStringExA" | "RtlIpv4AddressToStringExW" | "RtlIpv4StringToAddressA" | "RtlIpv4StringToAddressW"
        | "RtlIpv4StringToAddressExA" | "RtlIpv4StringToAddressExW" | "RtlIpv6StringToAddressExA" | "RtlIpv6StringToAddressExW" => 4,
        "RtlIpv6AddressToStringExA" | "RtlIpv6AddressToStringExW" => 5,
        _ => return None,
    })
}

/// An IPv4 address as text.
pub fn ipv4_text(a: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])
}

/// Whether Windows writes an IPv6 address's last 32 bits dotted.
fn dotted_tail(g: &[u16; 8]) -> bool {
    let zero = |range: core::ops::Range<usize>| g[range].iter().all(|&x| x == 0);
    let isatap = (g[4] == 0 || g[4] == 0x0200) && g[5] == 0x5EFE;
    let compatible = zero(0..6);
    let mapped = zero(0..5) && g[5] == 0xFFFF;
    let translated = zero(0..4) && g[4] == 0xFFFF && g[5] == 0;
    isatap || (g[6] != 0 && (compatible || mapped || translated))
}

/// An IPv6 address as text.
pub fn ipv6_text(a: [u8; 16]) -> String {
    let g: [u16; 8] = core::array::from_fn(|i| u16::from_be_bytes([a[2 * i], a[2 * i + 1]]));
    let dotted = dotted_tail(&g);
    let hex = if dotted { 6 } else { 8 };
    // The first longest run of zero groups, two or more long.
    let (mut best, mut best_len, mut i) = (0, 0, 0);
    while i < hex {
        if g[i] == 0 {
            let start = i;
            while i < hex && g[i] == 0 {
                i += 1;
            }
            if i - start > best_len {
                (best, best_len) = (start, i - start);
            }
        } else {
            i += 1;
        }
    }
    let join = |groups: &[u16]| groups.iter().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(":");
    let mut text = if best_len >= 2 {
        format!("{}::{}", join(&g[..best]), join(&g[best + best_len..hex]))
    } else {
        join(&g[..hex])
    };
    if dotted {
        if !text.ends_with(':') {
            text.push(':');
        }
        text += &ipv4_text([a[12], a[13], a[14], a[15]]);
    }
    text
}

/// RtlIpv4AddressToStringEx's text: the port (in host order) after a
/// colon when it is not 0.
pub fn ipv4_text_ex(a: [u8; 4], port: u16) -> String {
    let text = ipv4_text(a);
    if port == 0 { text } else { format!("{text}:{port}") }
}

/// RtlIpv6AddressToStringEx's text: `%scope` when the scope id is not
/// 0, in brackets with `:port` when the port is not.
pub fn ipv6_text_ex(a: [u8; 16], scope: u32, port: u16) -> String {
    let mut text = ipv6_text(a);
    if scope != 0 {
        text += &format!("%{scope}");
    }
    if port == 0 { text } else { format!("[{text}]:{port}") }
}

/// What a parse gives: success, where it stopped (`None` where Windows
/// writes no terminator), and the address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed<const N: usize> {
    pub ok: bool,
    pub term: Option<usize>,
    pub address: Option<[u8; N]>,
}

impl<const N: usize> Parsed<N> {
    fn fail(term: Option<usize>) -> Self {
        Parsed { ok: false, term, address: None }
    }
}

fn at(s: &[u16], i: usize) -> u16 {
    s.get(i).copied().unwrap_or(0)
}

fn digit(c: u16, base: u32) -> Option<u32> {
    char::from_u32(u32::from(c)).and_then(|c| c.to_digit(base))
}

/// RtlIpv4StringToAddress over the characters of `s` (to its zero).
pub fn parse_ipv4(s: &[u16], strict: bool) -> Parsed<4> {
    let mut parts: Vec<u32> = Vec::new();
    let mut pos = 0;
    loop {
        // A part's base, by its prefix.
        let mut base = 10;
        if at(s, pos) == u16::from(b'0') {
            let next = at(s, pos + 1);
            if next == u16::from(b'x') || next == u16::from(b'X') {
                base = 16;
                pos += 2;
            } else if digit(next, 10).is_some() {
                base = 8;
                pos += 1;
            }
            if base != 10 && strict {
                return Parsed::fail(Some(pos));
            }
        }
        let mut value: u32 = 0;
        let mut digits = 0;
        loop {
            let c = at(s, pos);
            if let Some(d) = digit(c, base) {
                let Some(v) = value.checked_mul(base).and_then(|v| v.checked_add(d)) else {
                    return Parsed::fail(Some(pos));
                };
                value = v;
                digits += 1;
                pos += 1;
            } else if base == 8 && digit(c, 10).is_some() {
                return Parsed::fail(Some(pos));
            } else {
                break;
            }
        }
        if at(s, pos) == u16::from(b'.') {
            if parts.len() == 3 {
                return Parsed::fail(Some(pos));
            }
            pos += 1;
            if digits == 0 {
                return Parsed::fail(Some(pos));
            }
            parts.push(value);
            continue;
        }
        if digits == 0 {
            return Parsed::fail(Some(pos));
        }
        parts.push(value);
        break;
    }
    if strict && parts.len() != 4 {
        return Parsed::fail(Some(pos));
    }
    let last = parts.len() - 1;
    let room = 8 * (4 - last as u32);
    if parts[..last].iter().any(|&p| p > 255) || (room < 32 && parts[last] >> room != 0) {
        return Parsed::fail(Some(pos));
    }
    let mut value = parts[last];
    for (i, &part) in parts[..last].iter().enumerate() {
        value |= part << (24 - 8 * i);
    }
    Parsed { ok: true, term: Some(pos), address: Some(value.to_be_bytes()) }
}

/// A port: decimal, octal after `0` or hexadecimal after `0x`, up to
/// 65535, to the string's end. IPv4's needs a digit after its prefix;
/// IPv6's may be empty (0).
fn parse_port(s: &[u16], mut pos: usize, digit_needed: bool) -> Option<u16> {
    let mut base = 10;
    if at(s, pos) == u16::from(b'0') {
        let next = at(s, pos + 1);
        if next == u16::from(b'x') || next == u16::from(b'X') {
            base = 16;
            pos += 2;
        } else {
            base = 8;
            pos += 1;
        }
    }
    let mut value: u64 = 0;
    let mut digits = 0;
    while let Some(d) = digit(at(s, pos), base) {
        value = (value * u64::from(base) + u64::from(d)).min(1 << 20);
        digits += 1;
        pos += 1;
    }
    if (digit_needed && digits == 0) || value > 0xFFFF || at(s, pos) != 0 {
        return None;
    }
    Some(value as u16)
}

/// RtlIpv4StringToAddressEx: the address (written even when the port
/// then fails) and the port.
pub fn parse_ipv4_ex(s: &[u16], strict: bool) -> (bool, Option<[u8; 4]>, Option<u16>) {
    let parsed = parse_ipv4(s, strict);
    let (Some(address), Some(term)) = (parsed.address, parsed.term) else {
        return (false, None, None);
    };
    let port = match at(s, term) {
        0 => Some(0),
        c if c == u16::from(b':') => parse_port(s, term + 1, true),
        _ => None,
    };
    (port.is_some(), Some(address), port)
}

/// RtlIpv6StringToAddress over the characters of `s`.
pub fn parse_ipv6(s: &[u16]) -> Parsed<16> {
    let colon = u16::from(b':');
    let mut groups: Vec<u16> = Vec::new();
    let mut gap: Option<usize> = None;
    let mut pos = 0;
    let mut after_gap = false;
    if at(s, 0) == colon {
        if at(s, 1) != colon {
            return Parsed::fail(Some(0));
        }
        gap = Some(0);
        pos = 2;
        after_gap = true;
    }
    let used = |groups: &Vec<u16>, gap: Option<usize>| groups.len() + usize::from(gap.is_some());
    loop {
        if used(&groups, gap) >= 8 {
            break;
        }
        let n = (pos..).take_while(|&i| digit(at(s, i), 16).is_some()).count();
        if n == 0 {
            if after_gap {
                break;
            }
            return Parsed::fail(Some(pos));
        }
        let decimal = (pos..pos + n).all(|i| digit(at(s, i), 10).is_some());
        if at(s, pos + n) == u16::from(b'.') && decimal && used(&groups, gap) <= 6 {
            // The last 32 bits, dotted: four decimal octets.
            let mut octets = [0u8; 4];
            for (k, octet) in octets.iter_mut().enumerate() {
                let start = pos;
                let mut value: u32 = 0;
                while let Some(d) = digit(at(s, pos), 10) {
                    value = (value * 10 + d).min(1 << 16);
                    pos += 1;
                }
                if pos == start {
                    return Parsed::fail(Some(pos));
                }
                if value > 255 {
                    return Parsed::fail(if k == 0 { None } else { Some(pos) });
                }
                *octet = value as u8;
                if k < 3 {
                    if at(s, pos) != u16::from(b'.') {
                        return Parsed::fail(Some(pos));
                    }
                    pos += 1;
                }
            }
            groups.push(u16::from_be_bytes([octets[0], octets[1]]));
            groups.push(u16::from_be_bytes([octets[2], octets[3]]));
            break;
        }
        if n > 4 {
            return Parsed::fail(if pos == 0 { None } else { Some(pos + n) });
        }
        // The group's value as a C library reads hexadecimal: after a
        // `0x` the digits beyond it count (`::0x12` is ::12, stopping
        // at the x).
        let mut value_at = pos;
        if at(s, pos) == u16::from(b'0') && matches!(at(s, pos + 1), 0x78 | 0x58) && digit(at(s, pos + 2), 16).is_some() {
            value_at = pos + 2;
        }
        let value = (value_at..).map_while(|i| digit(at(s, i), 16)).fold(0u32, |v, d| v.wrapping_shl(4) | d);
        groups.push(value as u16);
        pos += n;
        after_gap = false;
        if used(&groups, gap) >= 8 {
            break;
        }
        if at(s, pos) != colon {
            break;
        }
        if at(s, pos + 1) == colon {
            if gap.is_some() {
                break;
            }
            gap = Some(groups.len());
            pos += 2;
            after_gap = true;
        } else {
            pos += 1;
        }
    }
    let Some(gap) = gap.or((groups.len() == 8).then_some(8)) else {
        return Parsed::fail(Some(pos));
    };
    let mut all = [0u16; 8];
    let tail = groups.len() - gap.min(groups.len());
    all[..gap.min(groups.len())].copy_from_slice(&groups[..gap.min(groups.len())]);
    all[8 - tail..].copy_from_slice(&groups[groups.len() - tail..]);
    let mut address = [0u8; 16];
    for (i, g) in all.iter().enumerate() {
        address[2 * i..2 * i + 2].copy_from_slice(&g.to_be_bytes());
    }
    Parsed { ok: true, term: Some(pos), address: Some(address) }
}

/// RtlIpv6StringToAddressEx: success, the address (written whenever the
/// address itself parsed), its scope id and port.
pub fn parse_ipv6_ex(s: &[u16]) -> (bool, Option<[u8; 16]>, u32, u16) {
    let bracket = at(s, 0) == u16::from(b'[');
    let start = usize::from(bracket);
    let parsed = parse_ipv6(&s[start.min(s.len())..]);
    let (Some(address), Some(term)) = (parsed.address, parsed.term) else {
        return (false, None, 0, 0);
    };
    let fail = (false, Some(address), 0, 0);
    let mut pos = start + term;
    let mut scope = 0u32;
    if at(s, pos) == u16::from(b'%') {
        pos += 1;
        let digits = (pos..).take_while(|&i| digit(at(s, i), 10).is_some()).count();
        if digits == 0 {
            return fail;
        }
        let mut value: u64 = 0;
        for i in pos..pos + digits {
            value = (value * 10 + u64::from(digit(at(s, i), 10).unwrap_or(0))).min(1 << 33);
        }
        if value > u64::from(u32::MAX) {
            return fail;
        }
        scope = value as u32;
        pos += digits;
    }
    if bracket {
        if at(s, pos) != u16::from(b']') {
            return fail;
        }
        pos += 1;
        if at(s, pos) == u16::from(b':') {
            let Some(value) = parse_port(s, pos + 1, false) else {
                return fail;
            };
            return (true, Some(address), scope, value);
        }
    }
    if at(s, pos) != 0 {
        return fail;
    }
    (true, Some(address), scope, 0)
}

/// The characters of the string at `va` (to its zero), as units. Every
/// address here is whole: a 64-bit program's may be above 4 GiB (#2028).
fn units(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if va == 0 {
        return Vec::new();
    }
    if wide {
        crate::win32::unicode::read_wstr_at(memory, va)
    } else {
        crate::win32::read_cstr_at(memory, va).into_iter().map(u16::from).collect()
    }
}

fn write_text(memory: &mut dyn GuestMemory, va: u64, text: &str, wide: bool) {
    let mut bytes: Vec<u8> = if wide { text.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { text.as_bytes().to_vec() };
    bytes.extend(core::iter::repeat_n(0, if wide { 2 } else { 1 }));
    let _ = memory.write_bytes_at(va, &bytes);
}

/// An Ex form's answer: `text` and its zero into a buffer of `*len`
/// characters.
fn give(memory: &mut dyn GuestMemory, buffer: u64, len: u64, text: &str, wide: bool) -> u64 {
    let needed = text.len() as u32 + 1;
    let room = memory.read_u32_at(len).unwrap_or(0);
    if room < needed {
        let _ = memory.write_u32_at(len, needed);
        return STATUS_INVALID_PARAMETER;
    }
    if buffer == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    write_text(memory, buffer, text, wide);
    let _ = memory.write_u32_at(len, needed);
    STATUS_SUCCESS
}

fn read<const N: usize>(memory: &mut dyn GuestMemory, va: u64) -> [u8; N] {
    let bytes = memory.read_bytes_at(va, N).unwrap_or_default();
    core::array::from_fn(|i| bytes.get(i).copied().unwrap_or(0))
}

/// A port argument (network order) in host order.
fn host_port(arg: u64) -> u16 {
    (arg as u16).swap_bytes()
}

pub fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let w = |i: usize| a[i];
    let wide = name.ends_with('W');
    let unit = if wide { 2 } else { 1 };
    Some(match name {
        // (address, buffer): the end of the text written (its zero).
        "RtlIpv4AddressToStringA" | "RtlIpv4AddressToStringW" | "RtlIpv6AddressToStringA" | "RtlIpv6AddressToStringW" => {
            let text = if name.starts_with("RtlIpv4") { ipv4_text(read(memory, w(0))) } else { ipv6_text(read(memory, w(0))) };
            write_text(memory, w(1), &text, wide);
            a[1] + (text.len() * unit) as u64
        }
        // (address, port, buffer, &length)
        "RtlIpv4AddressToStringExA" | "RtlIpv4AddressToStringExW" => {
            if w(0) == 0 || w(3) == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let text = ipv4_text_ex(read(memory, w(0)), host_port(a[1]));
            give(memory, w(2), w(3), &text, wide)
        }
        // (address, scope id, port, buffer, &length)
        "RtlIpv6AddressToStringExA" | "RtlIpv6AddressToStringExW" => {
            if w(0) == 0 || w(4) == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let text = ipv6_text_ex(read(memory, w(0)), p(1), host_port(a[2]));
            give(memory, w(3), w(4), &text, wide)
        }
        // (string, strict, &terminator, &address)
        "RtlIpv4StringToAddressA" | "RtlIpv4StringToAddressW" => {
            let parsed = parse_ipv4(&units(memory, w(0), wide), p(1) & 0xFF != 0);
            finish(memory, &parsed, a[0], unit, w(2), w(3))
        }
        // (string, &terminator, &address)
        "RtlIpv6StringToAddressA" | "RtlIpv6StringToAddressW" => {
            let parsed = parse_ipv6(&units(memory, w(0), wide));
            finish(memory, &parsed, a[0], unit, w(1), w(2))
        }
        // (string, strict, &address, &port)
        "RtlIpv4StringToAddressExA" | "RtlIpv4StringToAddressExW" => {
            if w(0) == 0 || w(2) == 0 || w(3) == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let (ok, address, port) = parse_ipv4_ex(&units(memory, w(0), wide), p(1) & 0xFF != 0);
            if let Some(address) = address {
                let _ = memory.write_bytes_at(w(2), &address);
            }
            match (ok, port) {
                (true, Some(port)) => {
                    let _ = memory.write_bytes_at(w(3), &port.to_be_bytes());
                    STATUS_SUCCESS
                }
                _ => STATUS_INVALID_PARAMETER,
            }
        }
        // (string, &address, &scope id, &port)
        "RtlIpv6StringToAddressExA" | "RtlIpv6StringToAddressExW" => {
            if w(0) == 0 || w(1) == 0 || w(2) == 0 || w(3) == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let (ok, address, scope, port) = parse_ipv6_ex(&units(memory, w(0), wide));
            if let Some(address) = address {
                let _ = memory.write_bytes_at(w(1), &address);
            }
            if !ok {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let _ = memory.write_u32_at(w(2), scope);
            let _ = memory.write_bytes_at(w(3), &port.to_be_bytes());
            STATUS_SUCCESS
        }
        _ => return None,
    })
}

/// A parse's terminator (a pointer into the string) and address.
fn finish<const N: usize>(memory: &mut dyn GuestMemory, parsed: &Parsed<N>, string: u64, unit: usize, term: u64, address: u64) -> u64 {
    if let (Some(at), true) = (parsed.term, term != 0) {
        let _ = memory.write_ptr_at(term, string + (at * unit) as u64);
    }
    match parsed.address {
        Some(bytes) if parsed.ok && address != 0 => {
            let _ = memory.write_bytes_at(address, &bytes);
            STATUS_SUCCESS
        }
        _ => STATUS_INVALID_PARAMETER,
    }
}

#[cfg(test)]
#[path = "ipaddr_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ipaddr_high_tests.rs"]
mod high_tests;
