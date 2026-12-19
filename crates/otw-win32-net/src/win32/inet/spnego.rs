//! SPNEGO (RFC 4178, MS-SPNG) around NTLM, for HTTP's Negotiate with
//! the logged-on user's credentials (#1006).
//!
//! With a name and password, Windows answers `Negotiate` with raw NTLM
//! messages (#651); with default credentials it sends SPNEGO, measured
//! on Windows Server 2025 (`scripts/windows-oracle/auth651.c` run
//! 50504222517 and `auth1005.cpp`, the same tokens from WinHTTP and
//! WinINet):
//!
//! - first a NegTokenInit offering NTLM, MS-KRB5, KRB5 and NEGOEX, in
//!   that order, with the NTLM NEGOTIATE message as its mechToken and no
//!   other field (no reqFlags, no mechListMIC);
//! - to the server's NegTokenResp (accept-incomplete, NTLM, the
//!   CHALLENGE message), a NegTokenResp: negState accept-incomplete, the
//!   AUTHENTICATE message, and a mechListMIC: NTLM's signature (sequence
//!   number 0) over the DER of the mechTypes list sent first;
//! - a final accept-completed NegTokenResp from the server with no
//!   mechListMIC, or no token at all, is taken: the request goes on;
//!   so is one with a mechListMIC, right (NTLM's server-to-client
//!   signature of the mechTypes) or wrong: WinHTTP gives the program the
//!   200 either way (#1024, `auth1005.cpp` "w86", run 50516904481), and
//!   OTW does not look at it either;
//! - a raw NTLM CHALLENGE answering the NegTokenInit is not: the program
//!   gets the 401.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// SPNEGO's OID 1.3.6.1.5.5.2.
const SPNEGO: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x02];
/// NTLM's OID 1.3.6.1.4.1.311.2.2.10.
pub const NTLM: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x0a];
/// MS-KRB5 1.2.840.48018.1.2.2, KRB5 1.2.840.113554.1.2.2, NEGOEX
/// 1.3.6.1.4.1.311.2.2.30.
const MS_KRB5: &[u8] = &[0x2a, 0x86, 0x48, 0x82, 0xf7, 0x12, 0x01, 0x02, 0x02];
const KRB5: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02];
const NEGOEX: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x1e];

/// negState accept-completed and accept-incomplete.
pub const ACCEPT_COMPLETED: u8 = 0;
pub const ACCEPT_INCOMPLETE: u8 = 1;

/// A DER element: its tag, its length (in the shortest form, as Windows
/// writes them), its content.
fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = content.len();
    if n < 0x80 {
        out.push(n as u8);
    } else if n < 0x100 {
        out.extend_from_slice(&[0x81, n as u8]);
    } else {
        out.extend_from_slice(&[0x82, (n >> 8) as u8, n as u8]);
    }
    out.extend_from_slice(content);
    out
}

/// The mechTypes Windows offers, as DER: what the mechListMIC signs.
pub fn mech_type_list() -> Vec<u8> {
    let oids: Vec<u8> = [NTLM, MS_KRB5, KRB5, NEGOEX].iter().flat_map(|oid| der(0x06, oid)).collect();
    der(0x30, &oids)
}

/// The client's first token: a NegTokenInit carrying `mech_token` (the
/// NTLM NEGOTIATE message), in its GSS-API framing.
pub fn init_token(mech_token: &[u8]) -> Vec<u8> {
    let mut init = der(0xa0, &mech_type_list());
    init.extend(der(0xa2, &der(0x04, mech_token)));
    let mut framed = der(0x06, SPNEGO);
    framed.extend(der(0xa0, &der(0x30, &init)));
    der(0x60, &framed)
}

/// The client's NegTokenResp: accept-incomplete, `token` (the NTLM
/// AUTHENTICATE message) and the mechListMIC.
pub fn response_token(token: &[u8], mic: &[u8]) -> Vec<u8> {
    let mut fields = der(0xa0, &der(0x0a, &[ACCEPT_INCOMPLETE]));
    fields.extend(der(0xa2, &der(0x04, token)));
    fields.extend(der(0xa3, &der(0x04, mic)));
    der(0xa1, &der(0x30, &fields))
}

/// A server's NegTokenResp, taken apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub state: Option<u8>,
    pub mech: Option<Vec<u8>>,
    pub token: Option<Vec<u8>>,
    pub mic: Option<Vec<u8>>,
}

/// One DER element at the start of `data`: (tag, content, the rest).
fn element(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *data.first()?;
    let first = *data.get(1)?;
    let (length, at) = match first {
        0..=0x7f => (first as usize, 2usize),
        0x81 => (*data.get(2)? as usize, 3),
        0x82 => ((*data.get(2)? as usize) << 8 | *data.get(3)? as usize, 4),
        0x83 => ((*data.get(2)? as usize) << 16 | (*data.get(3)? as usize) << 8 | *data.get(4)? as usize, 5),
        _ => return None,
    };
    let end = at.checked_add(length)?;
    Some((tag, data.get(at..end)?, &data[end..]))
}

/// A NegTokenResp ([1] SEQUENCE { [0] negState, [1] supportedMech,
/// [2] responseToken, [3] mechListMIC }); None for anything else (a raw
/// NTLM message, say).
pub fn parse_response(data: &[u8]) -> Option<Response> {
    let (tag, content, _) = element(data)?;
    if tag != 0xa1 {
        return None;
    }
    let (tag, mut fields, _) = element(content)?;
    if tag != 0x30 {
        return None;
    }
    let mut response = Response::default();
    while !fields.is_empty() {
        let (tag, field, rest) = element(fields)?;
        let (inner_tag, value, _) = element(field)?;
        match (tag, inner_tag) {
            (0xa0, 0x0a) => response.state = value.first().copied(),
            (0xa1, 0x06) => response.mech = Some(value.to_vec()),
            (0xa2, 0x04) => response.token = Some(value.to_vec()),
            (0xa3, 0x04) => response.mic = Some(value.to_vec()),
            _ => {}
        }
        fields = rest;
    }
    Some(response)
}

/// A server's NegTokenResp: accept-incomplete, NTLM, the CHALLENGE (the
/// tests' servers answer with it).
#[cfg(test)]
pub(crate) fn response_for_tests(challenge: &[u8]) -> Vec<u8> {
    let mut fields = der(0xa0, &der(0x0a, &[ACCEPT_INCOMPLETE]));
    fields.extend(der(0xa1, &der(0x06, NTLM)));
    fields.extend(der(0xa2, &der(0x04, challenge)));
    der(0xa1, &der(0x30, &fields))
}

#[cfg(test)]
#[path = "spnego_tests.rs"]
mod tests;
