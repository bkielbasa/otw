//! WS2_32's WSAStringToAddressW/A and WSAAddressToStringW/A, an address
//! and its text through the provider (#1906: qBittorrent's libtorrent
//! reads its listen addresses with them), and WSAHtonl, WSAHtons,
//! WSANtohl and WSANtohs, the byte order of a socket's provider.
//!
//! As measured on Windows (`api1906.c`, runs 51570078944 and the round 2
//! one in its notes; Server 2025 and 2022, x86 and x64 alike):
//!
//! - WSAStringToAddress (text, family, protocol info, SOCKADDR, &length):
//!   AF_INET text is inet_addr's (one to four parts, hex and octal
//!   parts, `1.2.3` is 1.2.0.3), then `:port`; AF_INET6 text is an
//!   address with `%scope`, in brackets when `]:port` follows. A port
//!   must be 1 to 65535: `:0`, `:` and `:70000` fail. Another family
//!   (AF_UNSPEC too) is WSAEINVAL with nothing written; a length under
//!   the family's SOCKADDR (16, 28) is WSAEFAULT, the length set to it,
//!   nothing written; no SOCKADDR WSAEFAULT. Text that is no address is
//!   WSAEINVAL with the family's SOCKADDR cleared, except the IPv4
//!   address when one stood before what went wrong (`1.2.3.4:0`,
//!   `1.2.3.4 `). A success writes the family's SOCKADDR only (the rest
//!   of a bigger buffer left alone), the length set to its size, the
//!   last error 0.
//! - WSAAddressToString (SOCKADDR, its length, protocol info, buffer,
//!   &length in characters): `1.2.3.4`, `1.2.3.4:80`, `::1`, `fe80::1%5`,
//!   `[::1]:443`, `[fe80::1%5]:80` (no flow label; `::ffff:1.0.0.4`). No
//!   SOCKADDR or another family is WSAEINVAL; a SOCKADDR length under
//!   the family's or no buffer WSAEFAULT, the length left alone; a
//!   buffer too small WSAEFAULT with the length set to the characters
//!   needed, the terminator counted, as it is on a success.
//! - WSAHtonl and its kin (socket, value, &result): 0 and the value in
//!   network order, the last error left alone; no result WSAEFAULT
//!   (before the socket is looked at), a handle that is no open socket
//!   WSAENOTSOCK, nothing written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const SOCKET_ERROR: u32 = u32::MAX;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const WSAENOTSOCK: u32 = 10038;
const WSAEFAULT: u32 = 10014;
const WSAEINVAL: u32 = 10022;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WSAStringToAddressW" | "WSAStringToAddressA" | "WSAAddressToStringW" | "WSAAddressToStringA" => 5,
        "WSAHtonl" | "WSAHtons" | "WSANtohl" | "WSANtohs" => 3,
        _ => return None,
    })
}

/// The size of a family's SOCKADDR.
fn sockaddr_size(family: u32) -> Option<u32> {
    match family {
        AF_INET => Some(16),
        AF_INET6 => Some(28),
        _ => None,
    }
}

/// A SOCKADDR_IN.
fn sockaddr_in(address: [u8; 4], port: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; 16];
    bytes[0..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
    bytes[2..4].copy_from_slice(&port.to_be_bytes());
    bytes[4..8].copy_from_slice(&address);
    bytes
}

/// A SOCKADDR_IN6 (no flow label).
fn sockaddr_in6(address: [u8; 16], port: u16, scope: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 28];
    bytes[0..2].copy_from_slice(&(AF_INET6 as u16).to_le_bytes());
    bytes[2..4].copy_from_slice(&port.to_be_bytes());
    bytes[8..24].copy_from_slice(&address);
    bytes[24..28].copy_from_slice(&scope.to_le_bytes());
    bytes
}

/// One part of inet_addr's text: decimal, hex (`0x`) or octal (a leading
/// 0), and the rest of the text after it.
fn number(text: &str) -> Option<(u64, &str)> {
    let (radix, digits) = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        (16, hex)
    } else if text.starts_with('0') && text.len() > 1 && text.as_bytes()[1].is_ascii_digit() {
        (8, &text[1..])
    } else {
        (10, text)
    };
    let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let value = u64::from_str_radix(&digits[..end], radix).ok()?;
    Some((value, &digits[end..]))
}

/// inet_addr's IPv4 text at the start of `text`: the address and what
/// follows it.
fn ipv4_prefix(text: &str) -> Option<([u8; 4], &str)> {
    let mut parts = Vec::new();
    let mut rest = text;
    loop {
        let (value, after) = number(rest)?;
        parts.push(value);
        rest = after;
        match rest.strip_prefix('.') {
            Some(after) if parts.len() < 4 => rest = after,
            _ => break,
        }
    }
    // The last part fills the bytes the others left.
    let last = *parts.last()?;
    let fixed = parts.len() - 1;
    if parts[..fixed].iter().any(|&p| p > 0xFF) || last >= 1u64 << (8 * (4 - fixed)) {
        return None;
    }
    let mut value: u32 = 0;
    for (index, part) in parts[..fixed].iter().enumerate() {
        value |= (*part as u32) << (24 - 8 * index);
    }
    value |= last as u32;
    Some((value.to_be_bytes(), rest))
}

/// A port in text: 1 to 65535.
fn port(text: &str) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|&p| p != 0)
}

/// The SOCKADDR WSAStringToAddress makes of `text` for `family` (AF_INET,
/// AF_INET6), or what it leaves in the SOCKADDR when the text is no
/// address.
pub fn string_to_address(text: &str, family: u32) -> Result<Vec<u8>, Vec<u8>> {
    if family == AF_INET {
        let Some((address, rest)) = ipv4_prefix(text) else {
            return Err(vec![0; 16]);
        };
        let port = match rest {
            "" => Some(0),
            _ => rest.strip_prefix(':').and_then(port),
        };
        return match port {
            Some(port) => Ok(sockaddr_in(address, port)),
            None => {
                let mut cleared = vec![0; 16];
                cleared[4..8].copy_from_slice(&address);
                Err(cleared)
            }
        };
    }
    let (inner, port) = match text.strip_prefix('[') {
        Some(bracketed) => match bracketed.split_once(']') {
            Some((inner, "")) => (inner, Some(0)),
            Some((inner, rest)) => (inner, rest.strip_prefix(':').and_then(port)),
            None => (bracketed, None),
        },
        None => (text, Some(0)),
    };
    let (address, scope) = match inner.split_once('%') {
        Some((address, scope)) => (address, scope.parse::<u32>().ok().filter(|_| scope.bytes().all(|b| b.is_ascii_digit()))),
        None => (inner, Some(0)),
    };
    match (address.parse::<Ipv6Addr>(), port, scope) {
        (Ok(address), Some(port), Some(scope)) => Ok(sockaddr_in6(address.octets(), port, scope)),
        _ => Err(vec![0; 28]),
    }
}

/// WSAAddressToString's text of a SOCKADDR (as long as the caller said),
/// or the error.
pub fn address_to_string(address: &[u8]) -> Result<String, u32> {
    if address.len() < 2 {
        return Err(WSAEFAULT);
    }
    let family = u32::from(u16::from_le_bytes([address[0], address[1]]));
    let size = sockaddr_size(family).ok_or(WSAEINVAL)? as usize;
    if address.len() < size {
        return Err(WSAEFAULT);
    }
    let port = u16::from_be_bytes([address[2], address[3]]);
    if family == AF_INET {
        let text = Ipv4Addr::new(address[4], address[5], address[6], address[7]).to_string();
        return Ok(if port != 0 { format!("{text}:{port}") } else { text });
    }
    let mut text = super::ipv6_text(&address[8..24]);
    let scope = u32::from_le_bytes([address[24], address[25], address[26], address[27]]);
    if scope != 0 {
        text = format!("{text}%{scope}");
    }
    Ok(if port != 0 { format!("[{text}]:{port}") } else { text })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let set_error = |code: u32| crate::win32::winsock::set_last_error(ctx, code);
    let whole = |index| crate::win32::x64::whole_arg(ctx, args, index);
    let fail = |code: u32| {
        set_error(code);
        Some(ApiOutcome::new(SOCKET_ERROR, count))
    };
    match name {
        // (text, family, protocol info, SOCKADDR, &length)
        "WSAStringToAddressW" | "WSAStringToAddressA" => {
            let Some(size) = sockaddr_size(args[1]) else {
                return fail(WSAEINVAL);
            };
            // (The text, the SOCKADDR and its length whole: a 64-bit
            // program's may be above 4 GiB, #2055.)
            let (text_at, name_at, length_at) = (whole(0), whole(3), whole(4));
            if name_at == 0 || length_at == 0 || text_at == 0 {
                return fail(WSAEFAULT);
            }
            if memory.read_u32_at(length_at).unwrap_or(0) < size {
                let _ = memory.write_u32_at(length_at, size);
                return fail(WSAEFAULT);
            }
            let text = if name.ends_with('W') {
                String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, text_at))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, text_at)).into_owned()
            };
            let _ = memory.write_u32_at(length_at, size);
            match string_to_address(&text, args[1]) {
                Ok(bytes) => {
                    let _ = memory.write_bytes_at(name_at, &bytes);
                    set_error(0);
                    Some(ApiOutcome::new(0, count))
                }
                Err(left) => {
                    let _ = memory.write_bytes_at(name_at, &left);
                    fail(WSAEINVAL)
                }
            }
        }
        // (SOCKADDR, its length, protocol info, buffer, &length)
        "WSAAddressToStringW" | "WSAAddressToStringA" => {
            let (address_at, buffer, length_at) = (whole(0), whole(3), whole(4));
            if address_at == 0 {
                return fail(WSAEINVAL);
            }
            let address = memory.read_bytes_at(address_at, (args[1] as usize).min(128)).unwrap_or_default();
            let text = match address_to_string(&address) {
                Ok(text) => text,
                Err(code) => return fail(code),
            };
            if buffer == 0 || length_at == 0 {
                return fail(WSAEFAULT);
            }
            let wide = name.ends_with('W');
            let needed = text.len() as u32 + 1;
            let room = memory.read_u32_at(length_at).unwrap_or(0);
            let _ = memory.write_u32_at(length_at, needed);
            if room < needed {
                return fail(WSAEFAULT);
            }
            if wide {
                let units: Vec<u16> = text.encode_utf16().collect();
                crate::win32::unicode::write_wide_at(memory, buffer, &units, true);
            } else {
                let _ = memory.write_bytes_at(buffer, &[text.as_bytes(), &[0]].concat());
            }
            set_error(0);
            Some(ApiOutcome::new(0, count))
        }
        // (socket, value, &result): OTW's one provider is big-endian on
        // the wire, as the Internet's byte order is.
        "WSAHtonl" | "WSAHtons" | "WSANtohl" | "WSANtohs" => {
            let result_at = whole(2);
            if result_at == 0 {
                return fail(WSAEFAULT);
            }
            if crate::win32::winsock::socket(ctx, args[0]).is_none() {
                return fail(WSAENOTSOCK);
            }
            if name.ends_with('l') {
                let _ = memory.write_u32_at(result_at, args[1].swap_bytes());
            } else {
                let _ = memory.write_bytes_at(result_at, &(args[1] as u16).swap_bytes().to_le_bytes());
            }
            Some(ApiOutcome::new(0, count))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "addr_text_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "addr_text_calls_tests.rs"]
mod calls_tests;
