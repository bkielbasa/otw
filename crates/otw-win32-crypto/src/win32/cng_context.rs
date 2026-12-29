//! BCRYPT's configuration contexts (#1884): BCryptEnumContextFunctions,
//! the functions a context has for an interface (Qt's Schannel backend
//! lists the TLS cipher suites so: the "SSL" context's
//! NCRYPT_SCHANNEL_INTERFACE), and BCryptFreeBuffer of the list it
//! allocated. As Windows answers (`api1884.c` round `bcef-*`):
//!
//! - CRYPT_LOCAL's "Default" context (also NULL) has the functions below
//!   for each BCrypt interface, key storage and Schannel; its "SSL"
//!   context (any case) the Schannel ones (Server 2025's lists; 2022 has
//!   fewer hashes and signatures). Another context, or an interface a
//!   context lacks (Default's Schannel signature one),
//!   STATUS_NOT_FOUND; CRYPT_DOMAIN's contexts too. Another table or an
//!   interface that is none STATUS_INVALID_PARAMETER, no size pointer
//!   too.
//! - The list is a CRYPT_CONTEXT_FUNCTIONS (a count, a pointer to the
//!   names' pointers), the pointers, then the names. Its size is that of
//!   the 64-bit layout, in a 32-bit process too (812 bytes for the 10
//!   Schannel suites in both). With a NULL `*ppBuffer` it is allocated
//!   (freed with BCryptFreeBuffer); in a buffer of the caller's that is
//!   too small STATUS_BUFFER_TOO_SMALL with the size; a NULL ppBuffer
//!   gives STATUS_SUCCESS and the size.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;
const CRYPT_LOCAL: u32 = 1;
const CRYPT_DOMAIN: u32 = 2;
const BCRYPT_CIPHER_INTERFACE: u32 = 1;
const BCRYPT_HASH_INTERFACE: u32 = 2;
const NCRYPT_SCHANNEL_INTERFACE: u32 = 0x0001_0002;
/// The interfaces there are: BCrypt's 1 to 7, NCrypt's key storage,
/// Schannel, Schannel signature and key protection.
const INTERFACES: [u32; 11] = [1, 2, 3, 4, 5, 6, 7, 0x0001_0001, 0x0001_0002, 0x0001_0003, 0x0001_0004];

const CIPHERS: &[&str] = &["AES", "3DES", "3DES_112", "XTS-AES", "DESX", "DES", "RC2", "RC4", "CHACHA20_POLY1305"];
const HASHES: &[&str] = &[
    "SHA256", "SHA384", "SHA512", "SHA3-256", "SHA3-384", "SHA3-512", "CSHAKE128", "CSHAKE256", "KMAC128", "KMAC256", "SHAKE128",
    "SHAKE256", "SHA1", "MD5", "MD4", "MD2", "AES-GMAC", "AES-CMAC",
];
const ASYMMETRIC: &[&str] = &["RSA"];
const AGREEMENT: &[&str] = &["DH", "ECDH_P256", "ECDH_P384", "ECDH_P521", "ECDH"];
const SIGNATURE: &[&str] = &["RSA_SIGN", "ECDSA_P256", "ECDSA_P384", "ECDSA_P521", "ECDSA", "DSA", "ML-DSA", "Composite-ML-DSA"];
pub(crate) const RNG: &[&str] = &["RNG", "FIPS186DSARNG", "DUALECRNG"];
const KDF: &[&str] = &["SP800_108_CTR_HMAC", "SP800_56A_CONCAT", "PBKDF2", "CAPI_KDF", "TLS1_1_KDF", "TLS1_2_KDF", "HKDF"];
const KEY_STORAGE: &[&str] = &["KEY_STORAGE"];
const SCHANNEL: &[&str] = &[
    "TLS_AES_256_GCM_SHA384",
    "TLS_AES_128_GCM_SHA256",
    "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384",
    "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256",
    "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384",
    "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256",
    "TLS_ECDHE_ECDSA_WITH_AES_256_CBC_SHA384",
    "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA256",
    "TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA384",
    "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA256",
];

pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "BCryptEnumContextFunctions" => Some(5),
        "BCryptFreeBuffer" => Some(1),
        _ => None,
    }
}

/// The functions context `context` (None: NULL) of table `table` has for
/// interface `interface`, or the status that says why there are none.
pub fn functions(table: u32, context: Option<&str>, interface: u32) -> Result<&'static [&'static str], u32> {
    if !matches!(table, CRYPT_LOCAL | CRYPT_DOMAIN) || !INTERFACES.contains(&interface) {
        return Err(STATUS_INVALID_PARAMETER);
    }
    if table == CRYPT_DOMAIN {
        return Err(STATUS_NOT_FOUND);
    }
    let context = context.map(str::to_ascii_lowercase);
    match (context.as_deref().unwrap_or("default"), interface) {
        ("default", BCRYPT_CIPHER_INTERFACE) => Ok(CIPHERS),
        ("default", BCRYPT_HASH_INTERFACE) => Ok(HASHES),
        ("default", 3) => Ok(ASYMMETRIC),
        ("default", 4) => Ok(AGREEMENT),
        ("default", 5) => Ok(SIGNATURE),
        ("default", 6) => Ok(RNG),
        ("default", 7) => Ok(KDF),
        ("default", 0x0001_0001) => Ok(KEY_STORAGE),
        ("default" | "ssl", NCRYPT_SCHANNEL_INTERFACE) => Ok(SCHANNEL),
        _ => Err(STATUS_NOT_FOUND),
    }
}

/// The size Windows gives for a list of `names` (its 64-bit layout).
pub fn list_size(names: &[&str]) -> u32 {
    let strings: usize = names.iter().map(|name| (name.len() + 1) * 2).sum();
    (16 + 8 * names.len() + strings) as u32
}

/// The list laid out at `at` (a 64-bit program's buffer whole, #2157) for
/// a process with `ptr`-byte pointers.
fn list_bytes(names: &[&str], at: u64, ptr: u32) -> Vec<u8> {
    let header = 2 * u64::from(ptr);
    let pointers = at + header;
    let mut text_at = pointers + u64::from(ptr) * names.len() as u64;
    let mut bytes = Vec::new();
    let push_ptr = |bytes: &mut Vec<u8>, value: u64| {
        if ptr == 8 {
            bytes.extend_from_slice(&value.to_le_bytes());
        } else {
            bytes.extend_from_slice(&(value as u32).to_le_bytes());
        }
    };
    bytes.extend_from_slice(&(names.len() as u32).to_le_bytes());
    if ptr == 8 {
        bytes.extend_from_slice(&[0; 4]);
    }
    push_ptr(&mut bytes, pointers);
    let mut texts = Vec::new();
    for name in names {
        push_ptr(&mut bytes, text_at);
        let units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        text_at += units.len() as u64;
        texts.extend(units);
    }
    bytes.extend(texts);
    bytes
}

/// A function of this module's: its NTSTATUS (BCryptFreeBuffer's none).
/// A 64-bit program's context name, size, buffer pointer and buffer are
/// whole (#2157).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    Some(match name {
        // (table, context, interface, &size, &buffer)
        "BCryptEnumContextFunctions" => {
            let (context_at, size_at, buffer_at) = (w(1), w(3), w(4));
            let context = (context_at != 0).then(|| String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, context_at)));
            let names = match functions(args[0], context.as_deref(), args[2]) {
                Ok(names) => names,
                Err(status) => {
                    // (STATUS_NOT_FOUND says a size of 384, whatever was
                    // asked: `bcef nope`, `domain`, `ssl-cipher`.)
                    if status == STATUS_NOT_FOUND && size_at != 0 {
                        let _ = memory.write_u32_at(size_at, 384);
                    }
                    return Some(status);
                }
            };
            if size_at == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let size = list_size(names);
            let given = memory.read_u32_at(size_at).unwrap_or(0);
            let _ = memory.write_u32_at(size_at, size);
            if buffer_at == 0 {
                return Some(STATUS_SUCCESS);
            }
            let ptr = memory.ptr_size();
            let mut at = memory.read_ptr_at(buffer_at).unwrap_or(0);
            if at == 0 {
                let Some(block) = ctx.shared.borrow_mut().heap.alloc(size) else { return Some(0xC000_0017) }; // STATUS_NO_MEMORY
                at = u64::from(block);
                let _ = memory.write_ptr_at(buffer_at, at);
            } else if given < size {
                return Some(STATUS_BUFFER_TOO_SMALL);
            }
            let _ = memory.write_bytes_at(at, &list_bytes(names, at, ptr));
            STATUS_SUCCESS
        }
        // (buffer): what BCRYPT allocated (below 4 GiB), freed; a block
        // above is none of its.
        "BCryptFreeBuffer" => {
            if let Ok(block) = u32::try_from(w(0)) {
                if block != 0 {
                    ctx.shared.borrow_mut().heap.free(block);
                }
            }
            STATUS_SUCCESS
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "cng_context_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "cng_context_high_tests.rs"]
mod high_tests;
