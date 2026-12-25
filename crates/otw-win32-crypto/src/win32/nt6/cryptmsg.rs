//! CRYPT32's messages a program decodes itself (#1628): CryptMsgOpenToDecode
//! and CryptMsgUpdate, as a signature check reads a PE's PKCS #7 (Notepad++'s
//! updater) or a certificates-only one. As measured on Windows
//! (`scripts/windows-oracle/chain1610.c` round r1718, the msg cases): the
//! message is decoded by the update that says it is the last; one that does
//! not fails, nothing kept (CRYPT_E_MSG_ERROR), and so does any after the
//! last; bytes cut short or no DER are CRYPT_E_ASN1_EOD, a SignedData
//! whole where a type was given (its content expected) CRYPT_E_ASN1_BADTAG.
//! Until it is decoded the message answers its type (the one given, 0 for
//! none) and fails the rest. A decoded SignedData answers as the one
//! CryptQueryObject finds (`wintrust`), its CRLs' count and version too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::fail;
use crate::win32::trust::{der, pkcs7::SignedData};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const E_INVALIDARG: u32 = 0x8007_0057;
const ERROR_INVALID_DATA: u32 = 13;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const CRYPT_E_MSG_ERROR: u32 = 0x8009_1001;
const CRYPT_E_INVALID_MSG_TYPE: u32 = 0x8009_1004;
const CRYPT_E_ASN1_EOD: u32 = 0x8009_3102;
const CRYPT_E_ASN1_BADTAG: u32 = 0x8009_310B;
/// What Windows' CryptMsgGetParam answered for the content of a data
/// message that did not decode (an access violation it caught).
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const PKCS_7_ASN_ENCODING: u32 = 0x1_0000;

/// CMSG_DATA and CMSG_SIGNED.
const DATA: u32 = 1;
const SIGNED: u32 = 2;

const TYPE_PARAM: u32 = 1;
const CONTENT_PARAM: u32 = 2;
const CERT_PARAM: u32 = 12;
const CRL_COUNT_PARAM: u32 = 13;
const VERSION_PARAM: u32 = 30;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptMsgOpenToDecode" => 6,
        "CryptMsgUpdate" => 4,
        _ => return None,
    })
}

#[derive(Debug, Default)]
struct Message {
    /// The type given (0: whatever the bytes are).
    kind: u32,
    /// The last update came.
    done: bool,
    /// A data message's content, once decoded.
    data: Option<Vec<u8>>,
    /// A SignedData's ContentInfo, once decoded (also `wintrust`'s).
    signed: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
pub struct State {
    messages: HashMap<u32, Message>,
}

/// A whole DER element: its parse, if `bytes` are one and no more.
fn whole(bytes: &[u8]) -> Result<der::Tlv<'_>, u32> {
    match der::parse(bytes) {
        Some(tlv) if tlv.raw.len() == bytes.len() => Ok(tlv),
        _ => Err(CRYPT_E_ASN1_EOD),
    }
}

/// Decode the bytes of the last update as a message of `kind`: the
/// SignedData's ContentInfo, or a data message's content.
fn decode(kind: u32, bytes: &[u8]) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), u32> {
    const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
    // Another element than the one expected: a bad tag, before its length
    // is looked at (the second half of a message alone, a SignedData given
    // as a data message's content).
    let expected = if kind == DATA { der::OCTET_STRING } else { der::SEQUENCE };
    if bytes.first().is_some_and(|&tag| tag != expected) {
        return Err(CRYPT_E_ASN1_BADTAG);
    }
    let tlv = whole(bytes)?;
    match kind {
        0 => SignedData::parse(bytes).map(|_| (None, Some(bytes.to_vec()))).ok_or(CRYPT_E_ASN1_BADTAG),
        SIGNED => {
            // The SignedData itself, its version first (a ContentInfo, an
            // OID first, is a bad tag): a ContentInfo round it.
            if tlv.children().next_any().is_none_or(|first| first.tag != der::INTEGER) {
                return Err(CRYPT_E_ASN1_BADTAG);
            }
            let mut info = der::encode(der::OID, SIGNED_DATA);
            info.extend(der::encode(der::context(0), tlv.raw));
            let info = der::encode(der::SEQUENCE, &info);
            SignedData::parse(&info).map(|_| ()).ok_or(CRYPT_E_ASN1_BADTAG)?;
            Ok((None, Some(info)))
        }
        _ if tlv.tag == der::OCTET_STRING => Ok((Some(tlv.value.to_vec()), None)),
        _ => Err(CRYPT_E_ASN1_BADTAG),
    }
}

/// A DWORD answered as CryptMsgGetParam answers it.
fn dword(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, size: u64, value: u32) -> u64 {
    bytes(ctx, memory, out, size, &value.to_le_bytes())
}

/// `data` into the program's buffer and its size, at their whole
/// addresses (#2157).
fn bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, size: u64, data: &[u8]) -> u64 {
    if size == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    if out != 0 {
        if (memory.read_u32_at(size).unwrap_or(0) as usize) < data.len() {
            let _ = memory.write_u32_at(size, data.len() as u32);
            return fail(ctx, ERROR_MORE_DATA);
        }
        let _ = memory.write_bytes_at(out, data);
    }
    let _ = memory.write_u32_at(size, data.len() as u32);
    1
}

/// A SignedData's version and its CRLs' count.
fn version_and_crls(info: &[u8]) -> (u32, u32) {
    let Some(signed) = der::parse(info)
        .and_then(|i| {
            let mut parts = i.children();
            parts.next(der::OID)?;
            parts.next(der::context(0))
        })
        .and_then(|c| c.children().next(der::SEQUENCE))
    else {
        return (0, 0);
    };
    let mut parts = signed.children();
    let version = parts.next(der::INTEGER).map_or(0, |v| v.value.iter().fold(0u32, |a, &b| a << 8 | u32::from(b)));
    let crls = core::iter::from_fn(|| parts.next_any()).find(|t| t.tag == 0xA1).map_or(0, |c| core::iter::from_fn({
        let mut items = c.children();
        move || items.next_any()
    })
    .count() as u32);
    (version, crls)
}

/// CryptMsgGetParam(message, parameter, index, data, &size) of one of these
/// messages: None for the others (`wintrust`'s) and for what the decoded
/// SignedData answers there.
pub fn param(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<u64> {
    let (kind, data, signed) = {
        let shared = ctx.shared.borrow();
        let message = shared.ext.get::<State>().messages.get(&super::wintrust::own(a[0]))?;
        (message.kind, message.data.clone(), message.signed.clone())
    };
    let (parameter, index, out, size) = (a[1] as u32, a[2] as u32, a[3], a[4]);
    if let Some(info) = signed {
        let (version, crls) = version_and_crls(&info);
        return match parameter {
            CRL_COUNT_PARAM => Some(dword(ctx, memory, out, size, crls)),
            VERSION_PARAM => Some(dword(ctx, memory, out, size, version)),
            // A certificate it does not have: FALSE, the last error left.
            CERT_PARAM if SignedData::parse(&info).is_some_and(|s| index as usize >= s.certificates.len()) => Some(0),
            _ => None,
        };
    }
    if let Some(content) = data {
        return Some(match parameter {
            TYPE_PARAM => dword(ctx, memory, out, size, DATA),
            CONTENT_PARAM => bytes(ctx, memory, out, size, &content),
            _ => fail(ctx, CRYPT_E_INVALID_MSG_TYPE),
        });
    }
    Some(match (parameter, kind) {
        (TYPE_PARAM, _) => dword(ctx, memory, out, size, kind),
        (_, SIGNED) => fail(ctx, ERROR_INVALID_DATA),
        (CONTENT_PARAM, DATA) => fail(ctx, STATUS_ACCESS_VIOLATION),
        _ => fail(ctx, CRYPT_E_INVALID_MSG_TYPE),
    })
}

/// CryptMsgClose of one of these messages.
pub fn close(ctx: &ApiContext, message: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().messages.remove(&message);
}

/// A 64-bit program's data is read at its whole address (#2157); the
/// message handle is OTW's, below 4 GiB.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    Some(match name {
        // (encoding, flags, type, provider, recipient, stream info)
        "CryptMsgOpenToDecode" => {
            if args[0] as u32 & PKCS_7_ASN_ENCODING == 0 {
                return Some(fail(ctx, E_INVALIDARG));
            }
            let handle = super::alloc(ctx, 16);
            ctx.shared.borrow_mut().ext.get_mut::<State>().messages.insert(handle, Message { kind: args[2] as u32, ..Message::default() });
            u64::from(handle)
        }
        // (message, data, size, final)
        "CryptMsgUpdate" => {
            let (handle, size) = (super::wintrust::own(args[0]), args[2] as u32);
            let known = ctx.shared.borrow().ext.get::<State>().messages.get(&handle).map(|m| (m.kind, m.done));
            let kind = match known {
                Some((kind, false)) => kind,
                Some(_) => return Some(fail(ctx, CRYPT_E_MSG_ERROR)),
                None => return Some(fail(ctx, E_INVALIDARG)),
            };
            if args[3] as u32 == 0 {
                // Without a stream, the bytes come in one last update.
                return Some(fail(ctx, CRYPT_E_MSG_ERROR));
            }
            let data = if size == 0 || size > 0x100_0000 { Vec::new() } else { memory.read_bytes_at(args[1], size as usize).unwrap_or_default() };
            let decoded = decode(kind, &data);
            let mut shared = ctx.shared.borrow_mut();
            let message = shared.ext.get_mut::<State>().messages.get_mut(&handle).expect("there");
            message.done = true;
            match decoded {
                Ok((content, signed)) => {
                    message.data = content;
                    message.signed = signed.clone();
                    drop(shared);
                    if let Some(info) = signed {
                        super::wintrust::add_message(ctx, handle, info);
                    }
                    1
                }
                Err(code) => {
                    drop(shared);
                    fail(ctx, code)
                }
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "cryptmsg_tests.rs"]
mod tests;
