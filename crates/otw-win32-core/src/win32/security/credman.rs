//! The Credential Manager (#1053): ADVAPI32's CredWrite, CredRead,
//! CredEnumerate and CredDelete over a store of each user's own.
//!
//! Where entries live, by their persistence:
//! - CRED_PERSIST_SESSION: in the kernel's memory, by the user's SID,
//!   until the user logs off (`end_logon`); every process of the user
//!   sees them meanwhile, as every process of a Windows logon session;
//! - CRED_PERSIST_LOCAL_MACHINE: `AppData\Local\Microsoft\Credentials`,
//!   CRED_PERSIST_ENTERPRISE: `AppData\Roaming\Microsoft\Credentials`,
//!   in the user's profile, as Windows keeps them; each file a DPAPI blob
//!   of the user's (`dpapi`), so the names, the user names and the secrets
//!   are read only through the kernel, for that user (see `dpapi` for what
//!   protects its key and what does not).
//!
//! What programs see is Windows'; measured on Windows Server 2025 with
//! `scripts/windows-oracle/cred1053.c` (runs 50532726110, 50533706534 and
//! 50533915774, 32- and 64-bit the same; the answers kept in
//! `testdata/cred1053-windows.txt` and replayed by the tests):
//! - an entry is one per type and target name, the name compared without
//!   case; a write over it replaces all of it (its name's case too) and
//!   may move it to another persistence;
//! - an empty comment, alias or user name is kept as none (read back
//!   NULL); a DOMAIN_PASSWORD entry's secret is never given back (NULL,
//!   size 0);
//! - the target alias is not a name to read by;
//! - CredEnumerate's filter is a name, `prefix*` or `*suffix` (without
//!   case), or `*`; anything else with a star matches nothing. The list
//!   comes session entries first, then the machine's, then the
//!   enterprise's; Windows' order inside each is not one the measurements
//!   explain (neither the order written nor the names'), so OTW sorts each
//!   by name;
//! - another user sees none of them (ERROR_NOT_FOUND).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::{Mutex, PoisonError};

use super::dpapi;
use super::profile::Folders;
use super::token::Token;
use crate::win32::crt;

pub const TYPE_GENERIC: u32 = 1;
pub const TYPE_DOMAIN_PASSWORD: u32 = 2;
pub const TYPE_DOMAIN_CERTIFICATE: u32 = 3;
pub const TYPE_DOMAIN_VISIBLE_PASSWORD: u32 = 4;
pub const TYPE_GENERIC_CERTIFICATE: u32 = 5;
pub const TYPE_DOMAIN_EXTENDED: u32 = 6;
/// CRED_TYPE_MAXIMUM.
pub const TYPE_MAXIMUM: u32 = 7;

pub const PERSIST_NONE: u32 = 0;
pub const PERSIST_SESSION: u32 = 1;
pub const PERSIST_LOCAL_MACHINE: u32 = 2;
pub const PERSIST_ENTERPRISE: u32 = 3;

/// CREDENTIAL's flags programs may set (measured: the others are
/// ERROR_INVALID_PARAMETER).
pub const FLAGS_PASSWORD_FOR_CERT: u32 = 0x1;
pub const FLAGS_PROMPT_NOW: u32 = 0x2;
pub const FLAGS_USERNAME_TARGET: u32 = 0x4;
/// CredWrite's CRED_PRESERVE_CREDENTIAL_BLOB.
pub const PRESERVE_CREDENTIAL_BLOB: u32 = 0x1;
/// CredEnumerate's CRED_ENUMERATE_ALL_CREDENTIALS.
pub const ENUMERATE_ALL_CREDENTIALS: u32 = 0x1;

/// The limits (wincred.h), and what Windows says past them.
pub const MAX_CREDENTIAL_BLOB_SIZE: usize = 5 * 512;
pub const MAX_ATTRIBUTES: usize = 64;
pub const MAX_STRING_LENGTH: usize = 256;
pub const MAX_USERNAME_LENGTH: usize = 513;
pub const MAX_GENERIC_TARGET_NAME_LENGTH: usize = 32767;
pub const MAX_VALUE_SIZE: usize = 256;
/// A DNS name's longest (measured: 253 characters are taken, 254 not)
/// and a label's.
const MAX_DOMAIN_NAME: usize = 253;
const MAX_LABEL: usize = 63;

pub const ERROR_NOT_FOUND: u32 = 1168;
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_INVALID_FLAGS: u32 = 1004;
/// ERROR_BAD_USERNAME: a domain password with no user name.
pub const ERROR_BAD_USERNAME: u32 = 2202;
/// RPC_S_INVALID_BOUND: a string as long as its limit or longer (the
/// limits count the terminator).
pub const RPC_S_INVALID_BOUND: u32 = 1734;
/// RPC_X_BAD_STUB_DATA: a secret, an attribute's value or the list of
/// attributes past its limit.
pub const RPC_X_BAD_STUB_DATA: u32 = 1783;
/// RPC_X_NULL_REF_POINTER: CredGetSessionTypes with no array.
pub const RPC_X_NULL_REF_POINTER: u32 = 1780;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attribute {
    pub keyword: String,
    pub flags: u32,
    pub value: Vec<u8>,
}

/// A CREDENTIAL, its strings as text (None for NULL).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credential {
    pub flags: u32,
    pub kind: u32,
    pub target: String,
    pub comment: Option<String>,
    /// FILETIME.
    pub last_written: u64,
    pub blob: Vec<u8>,
    pub persist: u32,
    pub attributes: Vec<Attribute>,
    pub alias: Option<String>,
    pub user: Option<String>,
}

impl Credential {
    /// A generic entry with a user name and a secret.
    pub fn generic(target: &str, user: &str, blob: &[u8], persist: u32) -> Self {
        Self { kind: TYPE_GENERIC, target: target.into(), user: Some(user.into()), blob: blob.to_vec(), persist, ..Self::default() }
    }

    fn is(&self, kind: u32, target: &str) -> bool {
        self.kind == kind && same_name(&self.target, target)
    }
}

/// Names compare without case (Windows' upper-case comparison).
pub fn same_name(a: &str, b: &str) -> bool {
    a.chars().flat_map(char::to_uppercase).eq(b.chars().flat_map(char::to_uppercase))
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Whether `name` is a DOMAIN_PASSWORD target: `Domain:target=` before
/// it or not, `*`, or a host's name (`*.` before it for its domain), as
/// measured: letters, digits and `_ - . : @ \ %`, not `/`, a space,
/// `,`, `;` or `=`, no other star, labels of 63 characters at most and
/// 253 in all.
pub fn domain_target_ok(name: &str) -> bool {
    let name = match name.get(..14) {
        Some(head) if head.eq_ignore_ascii_case("Domain:target=") => &name[14..],
        _ => name,
    };
    if name == "*" {
        return true;
    }
    let host = name.strip_prefix("*.").unwrap_or(name);
    !host.is_empty()
        && units(host) <= MAX_DOMAIN_NAME
        && !host.contains(|c: char| matches!(c, '*' | '/' | ' ' | ',' | ';' | '='))
        && host.split('.').all(|label| units(label) <= MAX_LABEL)
}

/// Whether `target` names an entry of `kind` CredRead and CredDelete can
/// look for (ERROR_INVALID_PARAMETER otherwise, measured).
pub fn lookup_ok(target: &str, kind: u32) -> Result<(), u32> {
    if target.is_empty() || !(TYPE_GENERIC..TYPE_MAXIMUM).contains(&kind) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if kind == TYPE_DOMAIN_PASSWORD && !domain_target_ok(target) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(())
}

/// CredWrite's checks of `credential` (its NULL pointers checked where it
/// was read), with Windows' error for each (measured).
pub fn validate(credential: &Credential, flags: u32) -> Result<(), u32> {
    let c = credential;
    if flags & !PRESERVE_CREDENTIAL_BLOB != 0 || c.target.is_empty() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if !matches!(c.kind, TYPE_GENERIC | TYPE_DOMAIN_PASSWORD | TYPE_DOMAIN_VISIBLE_PASSWORD | TYPE_GENERIC_CERTIFICATE) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if !(PERSIST_SESSION..=PERSIST_ENTERPRISE).contains(&c.persist) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if c.flags & !(FLAGS_PASSWORD_FOR_CERT | FLAGS_PROMPT_NOW | FLAGS_USERNAME_TARGET) != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // USERNAME_TARGET: the target is the user name, for a domain type.
    if c.flags & FLAGS_USERNAME_TARGET != 0 && (c.kind == TYPE_GENERIC || c.user.as_deref().is_none_or(|user| !same_name(user, &c.target))) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let too_long = |text: &Option<String>, limit: usize| text.as_deref().is_some_and(|t| units(t) >= limit);
    if units(&c.target) >= MAX_GENERIC_TARGET_NAME_LENGTH
        || too_long(&c.comment, MAX_STRING_LENGTH)
        || too_long(&c.alias, MAX_STRING_LENGTH)
        || too_long(&c.user, MAX_USERNAME_LENGTH)
    {
        return Err(RPC_S_INVALID_BOUND);
    }
    if c.blob.len() > MAX_CREDENTIAL_BLOB_SIZE || c.attributes.len() > MAX_ATTRIBUTES || c.attributes.iter().any(|a| a.value.len() > MAX_VALUE_SIZE) {
        return Err(RPC_X_BAD_STUB_DATA);
    }
    if c.attributes.iter().any(|a| a.keyword.is_empty() || units(&a.keyword) > MAX_STRING_LENGTH) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if flags & PRESERVE_CREDENTIAL_BLOB != 0 && !c.blob.is_empty() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if c.kind == TYPE_DOMAIN_PASSWORD {
        if c.user.as_deref().is_none_or(str::is_empty) {
            return Err(ERROR_BAD_USERNAME);
        }
        if c.blob.len() % 2 != 0 || !domain_target_ok(&c.target) {
            return Err(ERROR_INVALID_PARAMETER);
        }
    }
    Ok(())
}

/// Whether CredEnumerate's `filter` takes `target` (measured: an exact
/// name, `prefix*`, `*suffix`, `*`; without case).
pub fn filter_matches(filter: &str, target: &str) -> bool {
    if filter == "*" {
        return true;
    }
    let upper = |text: &str| text.chars().flat_map(char::to_uppercase).collect::<String>();
    let (filter, target) = (upper(filter), upper(target));
    match (filter.strip_prefix('*'), filter.strip_suffix('*')) {
        (Some(_), Some(_)) => false,
        (Some(suffix), None) => !suffix.contains('*') && target.ends_with(suffix),
        (None, Some(prefix)) => !prefix.contains('*') && target.starts_with(prefix),
        (None, None) => filter == target,
    }
}

/// CredGetSessionTypes' answer for `count` types: the most a type may be
/// kept, by type (measured: none for type 0, ENTERPRISE for each type
/// up to CRED_TYPE_MAXIMUM, none past it).
pub fn session_types(count: usize) -> Vec<u32> {
    (0..count).map(|i| if (1..TYPE_MAXIMUM as usize).contains(&i) { PERSIST_ENTERPRISE } else { PERSIST_NONE }).collect()
}

/// What a program reads of an entry: a domain password's secret is not
/// given out.
pub fn as_read(mut credential: Credential) -> Credential {
    if credential.kind == TYPE_DOMAIN_PASSWORD {
        credential.blob.clear();
    }
    credential
}

// ── where the entries are ──

/// The session entries, by user SID, until log off.
static SESSION: Mutex<Vec<(String, Vec<Credential>)>> = Mutex::new(Vec::new());
// Unit tests run in parallel: each thread its own logon.
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_SESSION: std::cell::RefCell<Vec<(String, Vec<Credential>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn with_session<R>(f: impl FnOnce(&mut Vec<(String, Vec<Credential>)>) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| f(&mut s.borrow_mut()));
    }
    f(&mut SESSION.lock().unwrap_or_else(PoisonError::into_inner))
}

fn session_of(token: &Token) -> Vec<Credential> {
    let sid = token.user.sid.to_string();
    with_session(|all| all.iter().find(|(s, _)| *s == sid).map(|(_, list)| list.clone()).unwrap_or_default())
}

fn set_session_of(token: &Token, list: Vec<Credential>) {
    let sid = token.user.sid.to_string();
    with_session(|all| {
        all.retain(|(s, _)| *s != sid);
        if !list.is_empty() {
            all.push((sid, list));
        }
    });
}

/// The user logged off: their session entries are gone.
pub fn end_logon() {
    with_session(Vec::clear);
}

/// The file of a persistence's entries.
pub fn file_of(token: &Token, persist: u32) -> String {
    let folders = Folders::of(token);
    let base = if persist == PERSIST_ENTERPRISE { folders.roaming } else { folders.local };
    format!("{base}\\Microsoft\\Credentials\\OTW-Credentials")
}

const HEAD: &[u8; 8] = b"OTWCRED1";
/// The entropy the files are protected with: no other blob of the user's
/// opens as one.
const ENTROPY: &[u8] = b"OTW Credential Manager";

fn load(token: &Token, persist: u32) -> Vec<Credential> {
    let Some(blob) = crt::host_path(file_of(token, persist).as_bytes()).and_then(|host| std::fs::read(host).ok()) else {
        return Vec::new();
    };
    match dpapi::unprotect(token, &blob, ENTROPY).ok().and_then(|(bytes, _)| deserialize(&bytes)) {
        Some(list) => list,
        None => {
            eprintln!("OTW: {}'s credentials ({}) cannot be read; starting with none", token.user.name, file_of(token, persist));
            Vec::new()
        }
    }
}

fn save(token: &Token, persist: u32, list: &[Credential]) -> Result<(), u32> {
    let blob = dpapi::protect(token, &serialize(list), "OTW credentials", ENTROPY, 0);
    dpapi::write_whole(&file_of(token, persist), &blob).map_err(|error| {
        eprintln!("OTW: credentials not kept: {error}");
        // ERROR_WRITE_FAULT.
        29
    })
}

fn list_of(token: &Token, persist: u32) -> Vec<Credential> {
    if persist == PERSIST_SESSION {
        session_of(token)
    } else {
        load(token, persist)
    }
}

fn store_list(token: &Token, persist: u32, list: Vec<Credential>) -> Result<(), u32> {
    if persist == PERSIST_SESSION {
        set_session_of(token, list);
        Ok(())
    } else {
        save(token, persist, &list)
    }
}

const PERSISTS: [u32; 3] = [PERSIST_SESSION, PERSIST_LOCAL_MACHINE, PERSIST_ENTERPRISE];

/// The entry of `kind` named `target`, with its persistence.
fn find(token: &Token, kind: u32, target: &str) -> Option<Credential> {
    PERSISTS.iter().find_map(|&persist| list_of(token, persist).into_iter().find(|c| c.is(kind, target)))
}

fn remove(token: &Token, kind: u32, target: &str) -> Result<bool, u32> {
    for persist in PERSISTS {
        let mut list = list_of(token, persist);
        let before = list.len();
        list.retain(|c| !c.is(kind, target));
        if list.len() != before {
            store_list(token, persist, list)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// CredWrite for the user of `token`.
pub fn write(token: &Token, mut credential: Credential, flags: u32) -> Result<(), u32> {
    validate(&credential, flags)?;
    for text in [&mut credential.comment, &mut credential.alias, &mut credential.user] {
        if text.as_deref() == Some("") {
            *text = None;
        }
    }
    if flags & PRESERVE_CREDENTIAL_BLOB != 0 {
        credential.blob = find(token, credential.kind, &credential.target).ok_or(ERROR_NOT_FOUND)?.blob;
    }
    credential.last_written = crate::win32::clock::now_filetime();
    remove(token, credential.kind, &credential.target)?;
    let mut list = list_of(token, credential.persist);
    let persist = credential.persist;
    list.push(credential);
    store_list(token, persist, list)
}

/// CredRead for the user of `token`: the entry as it is kept (`as_read`
/// gives what a program sees).
pub fn read(token: &Token, target: &str, kind: u32) -> Result<Credential, u32> {
    lookup_ok(target, kind)?;
    find(token, kind, target).ok_or(ERROR_NOT_FOUND)
}

/// CredDelete for the user of `token` (its flags are not looked at).
pub fn delete(token: &Token, target: &str, kind: u32) -> Result<(), u32> {
    lookup_ok(target, kind)?;
    if remove(token, kind, target)? {
        Ok(())
    } else {
        Err(ERROR_NOT_FOUND)
    }
}

/// CredEnumerate for the user of `token`: `filter` None for all.
pub fn enumerate(token: &Token, filter: Option<&str>, flags: u32) -> Result<Vec<Credential>, u32> {
    if flags & !ENUMERATE_ALL_CREDENTIALS != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if flags & ENUMERATE_ALL_CREDENTIALS != 0 && filter.is_some() {
        return Err(ERROR_INVALID_FLAGS);
    }
    let mut found = Vec::new();
    for persist in PERSISTS {
        let mut list: Vec<Credential> = list_of(token, persist).into_iter().filter(|c| filter.is_none_or(|f| filter_matches(f, &c.target))).collect();
        list.sort_by_cached_key(|c| c.target.to_uppercase());
        found.extend(list);
    }
    if found.is_empty() {
        return Err(ERROR_NOT_FOUND);
    }
    if flags & ENUMERATE_ALL_CREDENTIALS != 0 {
        for credential in &mut found {
            credential.target = all_name(credential.kind, &credential.target);
        }
    }
    Ok(found)
}

/// An entry's name as CRED_ENUMERATE_ALL_CREDENTIALS gives it: its type
/// before it. Measured (#1022, `auth1005.cpp`, runs 50516904481 and
/// 50518538358): WinINet's generic entries come as
/// `LegacyGeneric:target=<name>`, the domain password SSPI keeps for a
/// host as `Domain:target=<host>`; other types are left as they are.
pub fn all_name(kind: u32, target: &str) -> String {
    match kind {
        TYPE_GENERIC => format!("LegacyGeneric:target={target}"),
        TYPE_DOMAIN_PASSWORD if !target.get(..14).is_some_and(|h| h.eq_ignore_ascii_case("Domain:target=")) => format!("Domain:target={target}"),
        _ => target.to_string(),
    }
}

// ── the files' contents ──

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn put_text(out: &mut Vec<u8>, text: &Option<String>) {
    match text {
        Some(text) => {
            out.push(1);
            put_bytes(out, text.as_bytes());
        }
        None => out.push(0),
    }
}

pub fn serialize(list: &[Credential]) -> Vec<u8> {
    let mut out = HEAD.to_vec();
    out.extend_from_slice(&(list.len() as u32).to_le_bytes());
    for c in list {
        for value in [c.flags, c.kind, c.persist] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&c.last_written.to_le_bytes());
        put_bytes(&mut out, c.target.as_bytes());
        put_text(&mut out, &c.comment);
        put_text(&mut out, &c.alias);
        put_text(&mut out, &c.user);
        put_bytes(&mut out, &c.blob);
        out.extend_from_slice(&(c.attributes.len() as u32).to_le_bytes());
        for a in &c.attributes {
            put_bytes(&mut out, a.keyword.as_bytes());
            out.extend_from_slice(&a.flags.to_le_bytes());
            put_bytes(&mut out, &a.value);
        }
    }
    out
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(head)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        Some(self.take(n)?.to_vec())
    }
    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?).ok()
    }
    fn optional(&mut self) -> Option<Option<String>> {
        match self.take(1)?[0] {
            0 => Some(None),
            _ => Some(Some(self.text()?)),
        }
    }
}

pub fn deserialize(bytes: &[u8]) -> Option<Vec<Credential>> {
    let mut r = Reader(bytes);
    if r.take(8)? != HEAD {
        return None;
    }
    let count = r.u32()?;
    let mut list = Vec::new();
    for _ in 0..count {
        let (flags, kind, persist) = (r.u32()?, r.u32()?, r.u32()?);
        let last_written = r.u64()?;
        let target = r.text()?;
        let (comment, alias, user) = (r.optional()?, r.optional()?, r.optional()?);
        let blob = r.bytes()?;
        let mut attributes = Vec::new();
        for _ in 0..r.u32()?.min(MAX_ATTRIBUTES as u32) {
            let keyword = r.text()?;
            let flags = r.u32()?;
            attributes.push(Attribute { keyword, flags, value: r.bytes()? });
        }
        list.push(Credential { flags, kind, target, comment, last_written, blob, persist, attributes, alias, user });
    }
    r.0.is_empty().then_some(list)
}

#[cfg(all(test, feature = "std"))]
#[path = "credman_tests.rs"]
mod tests;
