//! What the credential dialog's Remember box keeps (#1022): the user's
//! Credential Manager entries (`security::credman`, #1053), as Windows
//! Server 2025 leaves them (`scripts/windows-oracle/auth1005.cpp` "w86",
//! runs 50516904481 and 50518538358; excerpt in
//! `testdata/auth1022-windows.txt`):
//!
//! - a server's Basic or Digest, the box checked: a generic entry
//!   `Microsoft_WinInet_<host>:<port>/<realm>`, persisting for the user
//!   (CRED_PERSIST_ENTERPRISE), no user name, the secret a DPAPI blob
//!   (284 bytes for `Domain\User` and an 8-character password). A later
//!   process sends nothing by itself: its dialog for the server comes
//!   filled in, the name given and the box checked. The box cleared,
//!   nothing is kept;
//! - a proxy's Basic: a generic entry named after the proxy's host (no
//!   port), the user name `Domain\User`, the secret the password in
//!   UTF-16; the box checked (as it is at first) persisting for the user
//!   with the comment `SspiPfc`, cleared for the logon session with no
//!   comment. Either way a later process of the user sends it after the
//!   proxy's 407, without asking;
//! - a server's NTLM, the box checked: a domain password
//!   `Domain:target=<host>` (CRED_ENUMERATE_ALL_CREDENTIALS' name), the
//!   user name typed, comment `SspiPfc`, persisting for the user. A later
//!   process does not send it; its dialog shows the name.
//!
//! What OTW's server blob holds is its own: the name and the password
//! sealed for the user with `security::dpapi`. Windows' blob has
//! DPAPI's head (provider, the user's master key, a description of 12
//! UTF-16 units starting `WININETC`), and what is inside it was not
//! read. Whether Windows fills in the remembered password too could not
//! be read either (UI Automation gives no value for a password box);
//! OTW fills it in, so that OK sends what was remembered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::inet::handshake::Credentials;
use crate::win32::security::credman::{self, Credential, PERSIST_ENTERPRISE, PERSIST_SESSION, TYPE_DOMAIN_PASSWORD, TYPE_GENERIC};
use crate::win32::security::{dpapi, Token};

/// The comment SSPI's prompt leaves on what it keeps.
pub const SSPI_COMMENT: &str = "SspiPfc";

/// The entropy OTW seals a server's entry with.
const ENTROPY: &[u8] = b"OTW WinINet credentials";

/// Who asked: a server (its realm, None for NTLM, Negotiate and the
/// like) or a proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker<'a> {
    Server { host: &'a str, port: u16, realm: Option<&'a str> },
    Proxy { host: &'a str },
}

/// The name of a server's Basic or Digest entry.
pub fn server_target(host: &str, port: u16, realm: &str) -> String {
    format!("Microsoft_WinInet_{host}:{port}/{realm}")
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn from_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// The entry OK with `remember` leaves, None for none.
pub fn entry(token: &Token, asker: &Asker, user: &str, password: &str, remember: bool) -> Option<Credential> {
    let base = Credential { flags: 0, kind: TYPE_GENERIC, target: String::new(), comment: None, last_written: 0, blob: Vec::new(), persist: PERSIST_ENTERPRISE, attributes: Vec::new(), alias: None, user: None };
    match *asker {
        Asker::Server { host, port, realm: Some(realm) } => remember.then(|| {
            let mut secret = utf16(user);
            secret.extend_from_slice(&[0, 0]);
            secret.extend(utf16(password));
            Credential { target: server_target(host, port, realm), blob: dpapi::protect(token, &secret, "", ENTROPY, 0), ..base }
        }),
        Asker::Server { host, realm: None, .. } => remember.then(|| Credential {
            kind: TYPE_DOMAIN_PASSWORD,
            target: host.to_string(),
            comment: Some(SSPI_COMMENT.into()),
            blob: utf16(password),
            user: Some(user.to_string()),
            ..base
        }),
        Asker::Proxy { host } => Some(Credential {
            target: host.to_string(),
            comment: remember.then(|| SSPI_COMMENT.into()),
            blob: utf16(password),
            persist: if remember { PERSIST_ENTERPRISE } else { PERSIST_SESSION },
            user: Some(user.to_string()),
            ..base
        }),
    }
}

/// Keep what OK gave (nothing when there is nothing to keep or the store
/// refuses it: the request goes on either way).
pub fn keep(token: &Token, asker: &Asker, user: &str, password: &str, remember: bool) {
    if user.is_empty() {
        return;
    }
    if let Some(credential) = entry(token, asker, user, password, remember) {
        if let Err(code) = credman::write(token, credential, 0) {
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[wininet] remembering credentials failed: {code}");
            }
        }
    }
}

/// What a later dialog for `asker` is filled in with: the name, the
/// password and whether the box is checked.
pub fn filled_in(token: &Token, asker: &Asker) -> Option<(String, String, bool)> {
    match *asker {
        Asker::Server { host, port, realm: Some(realm) } => {
            let entry = credman::read(token, &server_target(host, port, realm), TYPE_GENERIC).ok()?;
            let (secret, _) = dpapi::unprotect(token, &entry.blob, ENTROPY).ok()?;
            let text = from_utf16(&secret);
            let (user, password) = text.split_once('\0')?;
            Some((user.to_string(), password.to_string(), true))
        }
        Asker::Server { host, realm: None, .. } => {
            let entry = credman::read(token, host, TYPE_DOMAIN_PASSWORD).ok()?;
            Some((entry.user?, String::new(), false))
        }
        Asker::Proxy { .. } => None,
    }
}

/// What a request through the proxy at `host` answers its 407 with when
/// the process has kept nothing for it: the user's entry for the proxy.
pub fn proxy(token: &Token, host: &str) -> Option<Credentials> {
    let entry = credman::read(token, host, TYPE_GENERIC).ok()?;
    let user = entry.user.filter(|u| !u.is_empty())?;
    Some(Credentials { user, password: from_utf16(&entry.blob), scheme: None })
}

#[cfg(all(test, feature = "std"))]
#[path = "remember_tests.rs"]
pub(super) mod tests;
