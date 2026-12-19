//! DPAPI (#1053): CryptProtectData's blobs and CryptProtectMemory's
//! blocks, over keys only the kernel holds.
//!
//! # What protects what
//!
//! Each user has a master key of 32 random bytes, kept in their profile
//! as Windows keeps theirs (`AppData\Roaming\Microsoft\Protect\<SID>`).
//! On Windows the user's logon password protects it. OTW cannot do
//! that: a user may have no password, the Linux runner's user never types
//! one, and a password changed by an administrator would lose every
//! secret. So OTW wraps the master key (AES-256-GCM) under a key made
//! from a system secret and the user's SID; the system secret is kept in
//! `C:\WINDOWS\system32\config\DPAPI`, a folder the file layer refuses to
//! every program, elevated or not (`access`, as the account store). With
//! it the machine's master key, for CRYPTPROTECT_LOCAL_MACHINE.
//!
//! What that gives, plainly:
//! - a program reads only what its own user protected: the kernel picks
//!   the master key by the calling token's SID, and another user's blob
//!   names a key that user does not have (NTE_BAD_KEY_STATE, as Windows
//!   says it);
//! - a copy of the profile (the wrapped master key, the blobs) is
//!   useless without the system secret, which no program can read;
//! - it does NOT hold against someone who reads drive C: directly (the
//!   disk taken out, another OS booted): the system secret is there in
//!   the clear, so every user's secrets are open to them. Windows' DPAPI
//!   holds there for a user with a good password; OTW's does not. Nothing
//!   is protected by a password the user types.
//!
//! Deleting the profile's key file makes a new master key; what was
//! protected under the old one cannot be read again (Windows likewise
//! loses it without the Protect folder).
//!
//! # The blob
//!
//! OTW's own format behind Windows' header, which tools look at to know a
//! DPAPI blob (measured, `scripts/windows-oracle/cred1053.c`, runs
//! 50532726110 and 50533706534, Windows Server 2025):
//!
//! ```text
//! 0   u32  1                     (Windows': a change is ERROR_INVALID_DATA)
//! 4   [16] DPAPI's provider GUID (Windows': not checked)
//! 20  u32  1                     (the master key's version)
//! 24  [16] the master key's id   (a key the caller lacks: NTE_BAD_KEY_STATE)
//! 40  u32  the flags             (CRYPTPROTECT_LOCAL_MACHINE kept)
//! 44  u32  the description's bytes, its UTF-16 with the terminator
//! 48  ...  the description
//!     [16] salt
//!     [12] nonce
//!     u32  the ciphertext's length
//!     ...  AES-256-GCM of the data, with its 16-byte tag
//! ```
//!
//! The key is HKDF-SHA-256 of the master key and the salt; the tag covers
//! everything before the ciphertext but the provider GUID, and the
//! optional entropy. Bytes after the blob are ignored, as Windows does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::{Mutex, PoisonError};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::aes::Aes256;
use aes_gcm::{Aes256Gcm, Nonce};

use super::profile::Folders;
use super::token::Token;
use crate::win32::crt;

/// Error codes, as Windows answers.
pub const ERROR_INVALID_DATA: u32 = 13;
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_NOACCESS: u32 = 998;
/// ERROR_PASSWORD_RESTRICTION: a prompt asked for with UI forbidden.
pub const ERROR_PASSWORD_RESTRICTION: u32 = 1325;
pub const NTE_BAD_KEY_STATE: u32 = 0x8009_000B;

/// CryptProtectData's flags.
pub const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
pub const CRYPTPROTECT_LOCAL_MACHINE: u32 = 0x4;

/// CryptProtectMemory's flags and block.
pub const SAME_PROCESS: u32 = 0;
pub const CROSS_PROCESS: u32 = 1;
pub const SAME_LOGON: u32 = 2;
pub const BLOCK: usize = 16;

/// The kernel's secrets, on drive C:, refused to every program.
pub const SECRETS: &str = "C:\\WINDOWS\\system32\\config\\DPAPI";
const SECRETS_HEAD: &str = "OTW DPAPI 1";

/// DPAPI's provider GUID as a blob holds it (Windows' first bytes).
pub const PROVIDER: [u8; 16] = [0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00, 0xc0, 0x4f, 0xc2, 0x97, 0xeb];
/// The shortest blob Windows reads at all: shorter is ERROR_INVALID_PARAMETER.
const HEAD: usize = 48;
const SALT: usize = 16;
const NONCE: usize = 12;
const TAG: usize = 16;

/// A key: its id and its 32 bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    pub id: [u8; 16],
    pub bytes: [u8; 32],
}

impl core::fmt::Debug for Key {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Key({})", super::sha256::hex(&self.id))
    }
}

impl Key {
    fn random() -> Self {
        let bytes = super::store::random(48);
        Self { id: bytes[..16].try_into().expect("16 bytes"), bytes: bytes[16..].try_into().expect("32 bytes") }
    }
}

/// The kernel's secrets: the one that wraps users' master keys, and the
/// machine's master key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Secrets {
    pub system: Key,
    pub machine: Key,
}

impl Secrets {
    fn serialize(&self) -> String {
        let hex = super::sha256::hex;
        format!(
            "{SECRETS_HEAD}\nsystem {} {}\nmachine {} {}\n",
            hex(&self.system.id),
            hex(&self.system.bytes),
            hex(&self.machine.id),
            hex(&self.machine.bytes)
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != SECRETS_HEAD {
            return None;
        }
        let mut key = |name: &str| -> Option<Key> {
            let mut parts = lines.next()?.split(' ');
            if parts.next()? != name {
                return None;
            }
            let id = super::sha256::unhex(parts.next()?)?;
            let bytes = super::sha256::unhex(parts.next()?)?;
            Some(Key { id: id.try_into().ok()?, bytes: bytes.try_into().ok()? })
        };
        let system = key("system")?;
        let machine = key("machine")?;
        Some(Self { system, machine })
    }
}

/// The secrets of the drive at `root` once read (a test's drive is its own).
pub(super) static SECRETS_READ: Mutex<Option<(std::path::PathBuf, Secrets)>> = Mutex::new(None);

/// The kernel's secrets: read from drive C:, made the first time.
pub fn secrets() -> Secrets {
    let root = crt::drive_root();
    let mut read = SECRETS_READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, secrets)) = read.as_ref() {
        if *at == root {
            return secrets.clone();
        }
    }
    let kept = crt::host_path(SECRETS.as_bytes()).and_then(|path| std::fs::read_to_string(path).ok()).and_then(|text| Secrets::parse(&text));
    let secrets = match kept {
        Some(secrets) => secrets,
        None => {
            let secrets = Secrets { system: Key::random(), machine: Key::random() };
            if let Err(error) = write_whole(SECRETS, secrets.serialize().as_bytes()) {
                eprintln!("OTW: DPAPI's secrets not kept: {error}");
            }
            secrets
        }
    };
    *read = Some((root, secrets.clone()));
    secrets
}

/// Write `bytes` to the guest file `path` whole or not at all: to a new
/// file first, renamed over the old one.
pub fn write_whole(path: &str, bytes: &[u8]) -> Result<(), String> {
    let host = crt::host_path_to_write(path.as_bytes()).ok_or("no drive C:")?;
    let new = host.with_extension("new");
    if let Some(parent) = host.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&new, bytes).map_err(|e| e.to_string())?;
    if std::fs::rename(&new, &host).is_err() {
        let _ = std::fs::remove_file(&host);
        std::fs::rename(&new, &host).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn hkdf(secret: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), secret).expand(info, &mut out).expect("32 bytes is a valid HKDF length");
    out
}

/// Where a user's master key is kept (their roaming profile).
pub fn master_key_path(token: &Token) -> String {
    format!("{}\\Microsoft\\Protect\\{}\\OTW-MasterKey", Folders::of(token).roaming, token.user.sid)
}

const WRAPPED_HEAD: &[u8; 8] = b"OTWMK1\0\0";

/// The master key wrapped under the system secret for the user `sid`.
fn wrap(system: &Key, sid: &str, key: &Key) -> Vec<u8> {
    let wrapping = hkdf(&system.bytes, &key.id, format!("OTW DPAPI master key {sid}").as_bytes());
    let nonce = super::store::random(NONCE);
    let mut aad = WRAPPED_HEAD.to_vec();
    aad.extend_from_slice(&key.id);
    let sealed = Aes256Gcm::new(&wrapping.into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: &key.bytes, aad: &aad })
        .expect("AES-GCM seals any length");
    let mut out = aad;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    out
}

fn unwrap(system: &Key, sid: &str, bytes: &[u8]) -> Option<Key> {
    if bytes.len() != 8 + 16 + NONCE + 32 + TAG || &bytes[..8] != WRAPPED_HEAD {
        return None;
    }
    let id: [u8; 16] = bytes[8..24].try_into().ok()?;
    let wrapping = hkdf(&system.bytes, &id, format!("OTW DPAPI master key {sid}").as_bytes());
    let plain = Aes256Gcm::new(&wrapping.into()).decrypt(Nonce::from_slice(&bytes[24..24 + NONCE]), Payload { msg: &bytes[24 + NONCE..], aad: &bytes[..24] }).ok()?;
    Some(Key { id, bytes: plain.try_into().ok()? })
}

/// The user's master key: read from their profile, made the first time
/// (and again when the file is not one the system secret opens: the old
/// one is kept beside it, `.unreadable`).
pub fn user_key(token: &Token) -> Key {
    let secrets = secrets();
    let sid = token.user.sid.to_string();
    let path = master_key_path(token);
    let kept = crt::host_path(path.as_bytes()).and_then(|host| std::fs::read(host).ok());
    if let Some(bytes) = &kept {
        if let Some(key) = unwrap(&secrets.system, &sid, bytes) {
            return key;
        }
        let _ = write_whole(&format!("{path}.unreadable"), bytes);
    }
    let key = Key::random();
    if let Err(error) = write_whole(&path, &wrap(&secrets.system, &sid, &key)) {
        eprintln!("OTW: {sid}'s master key not kept: {error}");
    }
    key
}

fn description_bytes(description: &str) -> Vec<u8> {
    description.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// What the tag covers: the head but the provider GUID, then the entropy.
fn covered(head: &[u8], entropy: &[u8]) -> Vec<u8> {
    let mut aad = head[..4].to_vec();
    aad.extend_from_slice(&head[20..]);
    aad.extend_from_slice(entropy);
    aad
}

/// CryptProtectData under `key`.
pub fn seal(key: &Key, data: &[u8], description: &str, entropy: &[u8], flags: u32) -> Vec<u8> {
    let mut head = Vec::new();
    head.extend_from_slice(&1u32.to_le_bytes());
    head.extend_from_slice(&PROVIDER);
    head.extend_from_slice(&1u32.to_le_bytes());
    head.extend_from_slice(&key.id);
    head.extend_from_slice(&(flags & CRYPTPROTECT_LOCAL_MACHINE).to_le_bytes());
    let text = description_bytes(description);
    head.extend_from_slice(&(text.len() as u32).to_le_bytes());
    head.extend_from_slice(&text);
    let salt = super::store::random(SALT);
    let nonce = super::store::random(NONCE);
    head.extend_from_slice(&salt);
    head.extend_from_slice(&nonce);
    let sealed = Aes256Gcm::new(&hkdf(&key.bytes, &salt, b"OTW DPAPI blob").into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad: &covered(&head, entropy) })
        .expect("AES-GCM seals any length");
    head.extend_from_slice(&(sealed.len() as u32).to_le_bytes());
    head.extend_from_slice(&sealed);
    head
}

/// A blob's parts.
struct Parsed<'a> {
    key_id: [u8; 16],
    description: String,
    salt: &'a [u8],
    nonce: &'a [u8],
    sealed: &'a [u8],
    /// Everything before the ciphertext's length.
    head: &'a [u8],
}

fn parse(blob: &[u8]) -> Result<Parsed<'_>, u32> {
    if blob.len() < HEAD {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let u32_at = |at: usize| blob.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")));
    if u32_at(0) != Some(1) || u32_at(20) != Some(1) {
        return Err(ERROR_INVALID_DATA);
    }
    let text_len = u32_at(44).ok_or(ERROR_INVALID_DATA)? as usize;
    let text_end = HEAD.checked_add(text_len).filter(|&end| text_len % 2 == 0 && end <= blob.len()).ok_or(ERROR_INVALID_DATA)?;
    let units: Vec<u16> = blob[HEAD..text_end].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let description = String::from_utf16_lossy(units.strip_suffix(&[0]).unwrap_or(&units));
    let salt_end = text_end + SALT;
    let nonce_end = salt_end + NONCE;
    let sealed_len = u32_at(nonce_end).ok_or(ERROR_INVALID_DATA)? as usize;
    let sealed = blob.get(nonce_end + 4..).and_then(|rest| rest.get(..sealed_len)).filter(|s| s.len() >= TAG).ok_or(ERROR_INVALID_DATA)?;
    Ok(Parsed {
        key_id: blob[24..40].try_into().expect("16 bytes"),
        description,
        salt: &blob[text_end..salt_end],
        nonce: &blob[salt_end..nonce_end],
        sealed,
        head: &blob[..nonce_end],
    })
}

/// The master key a blob names, if it is one of `keys`.
pub fn key_id(blob: &[u8]) -> Option<[u8; 16]> {
    blob.get(24..40).and_then(|id| id.try_into().ok())
}

/// CryptUnprotectData with `keys` (the caller's and the machine's): the
/// data and the description, or Windows' error.
pub fn open(keys: &[&Key], blob: &[u8], entropy: &[u8]) -> Result<(Vec<u8>, String), u32> {
    let parsed = parse(blob)?;
    let key = keys.iter().find(|k| k.id == parsed.key_id).ok_or(NTE_BAD_KEY_STATE)?;
    let aad = covered(parsed.head, entropy);
    let data = Aes256Gcm::new(&hkdf(&key.bytes, parsed.salt, b"OTW DPAPI blob").into())
        .decrypt(Nonce::from_slice(parsed.nonce), Payload { msg: parsed.sealed, aad: &aad })
        .map_err(|_| ERROR_INVALID_DATA)?;
    Ok((data, parsed.description))
}

/// CryptProtectData for the user of `token`: their master key, or the
/// machine's with CRYPTPROTECT_LOCAL_MACHINE.
pub fn protect(token: &Token, data: &[u8], description: &str, entropy: &[u8], flags: u32) -> Vec<u8> {
    let key = if flags & CRYPTPROTECT_LOCAL_MACHINE != 0 { secrets().machine } else { user_key(token) };
    seal(&key, data, description, entropy, flags)
}

/// CryptUnprotectData for the user of `token`.
pub fn unprotect(token: &Token, blob: &[u8], entropy: &[u8]) -> Result<(Vec<u8>, String), u32> {
    let machine = secrets().machine;
    if key_id(blob) == Some(machine.id) {
        return open(&[&machine], blob, entropy);
    }
    let user = user_key(token);
    open(&[&user, &machine], blob, entropy)
}

/// The key of a CryptProtectMemory scope: this boot's, made of a secret
/// that lives in memory only, and the process (SAME_PROCESS) or the
/// user's logon (SAME_LOGON).
fn boot_secret() -> [u8; 32] {
    static BOOT: Mutex<Option<[u8; 32]>> = Mutex::new(None);
    let mut boot = BOOT.lock().unwrap_or_else(PoisonError::into_inner);
    *boot.get_or_insert_with(|| super::store::random(32).try_into().expect("32 bytes"))
}

/// The scope a memory block is protected in: the process id for
/// SAME_PROCESS, the user's SID for SAME_LOGON.
pub fn memory_key(flags: u32, pid: u32, sid: &str) -> [u8; 32] {
    let info = match flags {
        SAME_PROCESS => format!("process {pid}"),
        SAME_LOGON => format!("logon {sid}"),
        _ => "machine".to_string(),
    };
    hkdf(&boot_secret(), b"OTW CryptProtectMemory", info.as_bytes())
}

/// Whether CryptProtectMemory takes `size` bytes and `flags`: a whole
/// number of 16-byte blocks, at least one, and a known scope
/// (ERROR_INVALID_PARAMETER otherwise, measured).
pub fn memory_args(size: usize, flags: u32) -> Result<(), u32> {
    if size == 0 || size % BLOCK != 0 || flags > SAME_LOGON {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(())
}

/// CryptProtectMemory's change in place: AES-256 in CBC with a zero IV,
/// as Windows' measured behaviour shows (the same input gives the same
/// output, equal blocks differ, the first block is the same alone). The
/// block cipher is RustCrypto's; CBC is the chaining below. It hides the
/// bytes; it does not authenticate them (a block keeps its size), as on
/// Windows: unprotected with the wrong scope, it gives other bytes.
pub fn protect_memory(key: &[u8; 32], data: &mut [u8]) {
    let cipher = Aes256::new(key.into());
    let mut chain = [0u8; BLOCK];
    for block in data.chunks_exact_mut(BLOCK) {
        for (b, c) in block.iter_mut().zip(chain) {
            *b ^= c;
        }
        cipher.encrypt_block(block.into());
        chain.copy_from_slice(block);
    }
}

pub fn unprotect_memory(key: &[u8; 32], data: &mut [u8]) {
    let cipher = Aes256::new(key.into());
    let mut chain = [0u8; BLOCK];
    for block in data.chunks_exact_mut(BLOCK) {
        let mut next = [0u8; BLOCK];
        next.copy_from_slice(block);
        cipher.decrypt_block(block.into());
        for (b, c) in block.iter_mut().zip(chain) {
            *b ^= c;
        }
        chain = next;
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "dpapi_tests.rs"]
mod tests;
