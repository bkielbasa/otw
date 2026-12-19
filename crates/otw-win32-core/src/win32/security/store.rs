//! The account store on drive C: (`C:\WINDOWS\system32\config\SAM`), read
//! and written only here, by the kernel: the file layer refuses it to
//! every program (`access`). Also the logged-on session, whose token the
//! programs the shell starts get, and setting up a user's profile.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::{Mutex, PoisonError};

use super::accounts::{Account, Accounts};
use super::profile::{self, Folders};
use super::token::Token;
use crate::win32::crt;

/// Where the accounts are kept.
pub const SAM: &str = "C:\\WINDOWS\\system32\\config\\SAM";

/// Fresh random bytes (salts, the machine id).
pub fn random(length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    crate::win32::nt::fill_random(&mut bytes, 0x5A11);
    bytes
}

/// The accounts on drive C: (none yet: an empty store with a new machine id).
pub fn load() -> Accounts {
    let text = crt::host_path(SAM.as_bytes()).and_then(|path| std::fs::read(path).ok());
    match text.map(|t| Accounts::parse(&String::from_utf8_lossy(&t))) {
        Some(Ok(accounts)) => accounts,
        Some(Err(error)) => {
            eprintln!("OTW: {error}; starting with no accounts");
            fresh()
        }
        None => fresh(),
    }
}

fn fresh() -> Accounts {
    let bytes = random(12);
    let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().expect("four bytes")) & 0x7FFF_FFFF;
    Accounts::new([word(0), word(4), word(8)])
}

pub fn save(accounts: &Accounts) -> Result<(), String> {
    let path = crt::host_path(SAM.as_bytes()).ok_or("no drive C:")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, accounts.serialize()).map_err(|e| e.to_string())?;
    *RUNNER.lock().unwrap_or_else(PoisonError::into_inner) = None;
    Ok(())
}

/// An account's token (unelevated unless asked).
pub fn token_for(accounts: &Accounts, account: &Account, elevated: bool) -> Token {
    Token::user(&account.name, accounts.sid(account), account.is_admin(), &profile::profile_path(&account.profile), elevated)
}

/// The logged-on user: the shell's programs run as them.
static SESSION: Mutex<Option<Token>> = Mutex::new(None);
// Unit tests log on in parallel: each thread its own session.
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_SESSION: std::cell::RefCell<Option<Token>> = const { std::cell::RefCell::new(None) };
}
/// The Linux runner's user, by drive C: (see `default_token`).
static RUNNER: Mutex<Option<(String, Token)>> = Mutex::new(None);

fn set_session(token: Option<Token>) {
    // SetCaretBlinkTime lasts until log-off (#655).
    crate::win32::caret::session_changed();
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| *s.borrow_mut() = token);
    }
    *SESSION.lock().unwrap_or_else(PoisonError::into_inner) = token;
}

pub fn session() -> Option<Token> {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| s.borrow().clone());
    }
    SESSION.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn begin_session(token: Token) {
    set_session(Some(token));
}

pub fn end_session() {
    set_session(None);
    set_logon_secret(None);
    // The Credential Manager's CRED_PERSIST_SESSION entries (#1053).
    super::credman::end_logon();
}

/// The logged-on user's NT hash (MD4 of the password in UTF-16), kept in
/// memory for the session as Windows' LSA keeps it: what answers an NTLM
/// challenge with the user's own credentials (WinHTTP's and WinINet's
/// default credentials, #651). Never written anywhere.
static LOGON_SECRET: Mutex<Option<[u8; 16]>> = Mutex::new(None);
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_LOGON_SECRET: std::cell::Cell<Option<[u8; 16]>> = const { std::cell::Cell::new(None) };
}

fn set_logon_secret(secret: Option<[u8; 16]>) {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_LOGON_SECRET.with(|s| s.set(secret));
    }
    *LOGON_SECRET.lock().unwrap_or_else(PoisonError::into_inner) = secret;
}

/// Keep the password the user logged on with (as its NT hash) for the
/// session.
pub fn remember_logon_password(password: &str) {
    let unicode: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
    set_logon_secret(Some(crate::win32::hash::md4(&unicode)));
}

/// The session's NT hash, if someone logged on with a password.
pub fn logon_secret() -> Option<[u8; 16]> {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_LOGON_SECRET.with(|s| s.get());
    }
    *LOGON_SECRET.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The token of a process nobody started (no parent to inherit from): the
/// logged-on user's. With nobody logged on — the Linux test runner — the
/// account named by `OTW_USER`, else the first administrator, elevated;
/// on a drive with no accounts, the legacy user (Windows 95 without
/// profiles), as OTW always ran.
pub fn default_token() -> Token {
    if let Some(token) = session() {
        return token;
    }
    let root = crt::drive_root().to_string_lossy().into_owned();
    let mut cached = RUNNER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, token)) = cached.as_ref() {
        if *at == root {
            return token.clone();
        }
    }
    let accounts = load();
    let wanted = std::env::var("OTW_USER").ok();
    let account = match &wanted {
        Some(name) => accounts.find(name),
        None => accounts.list().iter().find(|a| a.is_admin()),
    };
    // Off Linux nobody runs unattended: without a session, no elevation.
    // OTW_UNELEVATED runs the Linux runner's program as the shell starts
    // programs (unelevated), to see what a standard user meets.
    let elevated = runner_elevated(std::env::var_os("OTW_UNELEVATED").is_some());
    let token = account.map(|a| token_for(&accounts, a, elevated)).unwrap_or_else(Token::legacy);
    // The runner's user is as good as logged on: their profile is made as
    // the shell makes it at log on.
    #[cfg(all(feature = "std", not(test)))]
    prepare_profile(&token);
    *cached = Some((root, token.clone()));
    token
}

/// Make the user's profile (its folders, the shared ones, its registry
/// hive from the defaults) if it is not there yet, and sign their choices
/// of browser (`userchoice`).
pub fn prepare_profile(token: &Token) {
    if token.is_legacy() {
        crate::win32::userchoice::ensure_browser_choices(&token.hkcu().join("\\"));
        return;
    }
    let folders = Folders::of(token);
    for dir in folders.to_create().into_iter().chain(profile::SHARED_FOLDERS.iter().copied()).chain([&folders.local[..], &folders.roaming[..], &folders.cache[..], &folders.cookies[..], &folders.history[..]]) {
        if let Some(host) = crt::host_path(dir.as_bytes()) {
            let _ = std::fs::create_dir_all(host);
        }
    }
    let hkcu = token.hkcu().join("\\");
    crate::win32::registry::ensure_user_hive(&hkcu);
    crate::win32::registry::ensure_shell_folders(&hkcu, &folders);
    crate::win32::registry::ensure_internet_cache_settings();
    crate::win32::userchoice::ensure_browser_choices(&hkcu);
}

/// Whether the runner's own user runs elevated: on Linux (`std`) yes,
/// unless the host's `OTW_UNELEVATED` is set, to whatever value
/// (`unelevated`); on bare metal never.
fn runner_elevated(unelevated: bool) -> bool {
    cfg!(feature = "std") && !unelevated
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `OTW_UNELEVATED` (#910; tests/acl_restart.rs and
    /// tests/libreoffice_setup.rs set it): the runner's administrator
    /// starts as the shell would start a program, not elevated; without
    /// it, elevated, since nobody is there to agree.
    #[test]
    fn the_runners_user_is_elevated_unless_the_host_says_unelevated() {
        assert_eq!(runner_elevated(false), cfg!(feature = "std"));
        assert!(!runner_elevated(true));
    }

    /// #651: the session keeps the logon password's NT hash (MS-NLMP
    /// 4.2.1's "Password": a4f49c40...) until log off.
    #[test]
    fn the_session_keeps_the_logon_passwords_nt_hash_until_log_off() {
        assert_eq!(logon_secret(), None);
        remember_logon_password("Password");
        let expected = [0xa4, 0xf4, 0x9c, 0x40, 0x65, 0x10, 0xbd, 0xca, 0xb6, 0x82, 0x4e, 0xe7, 0xc3, 0x0f, 0xd8, 0x52];
        assert_eq!(logon_secret(), Some(expected));
        end_session();
        assert_eq!(logon_secret(), None);
    }
}
