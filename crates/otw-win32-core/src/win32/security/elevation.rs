//! User Account Control: which programs need an administrator's full
//! rights, how the user is asked, and the token a program gets when they
//! agree.
//!
//! - A program needs elevation when its manifest asks for
//!   `requireAdministrator` (or `highestAvailable`, for an administrator),
//!   or, a 32-bit program that asks for no level, when it looks like an
//!   installer (Windows' installer detection: "setup", "install",
//!   "update" or "patch" in its file name or its version strings).
//! - `CreateProcess` will not start such a program from an unelevated
//!   process (`ERROR_ELEVATION_REQUIRED`); `ShellExecute` and the shell
//!   ask the user first. An administrator is asked to consent; a standard
//!   user types an administrator's name and password (checked by the shell
//!   against the account store: no program sees a hash or the answer).
//! - Declined: `ERROR_CANCELLED`. Agreed: the program runs with an
//!   elevated token, the administrator's own (or the one whose password
//!   was typed), never virtualized; its children inherit it.
//!
//! The decisions are plain functions; [`ask`] is the part that posts the
//! prompt and waits for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::accounts::Accounts;
use super::token::Token;
use crate::kernel::pe::PeImage;
use crate::kernel::resources::ExecutionLevel;

/// The requested operation requires elevation (CreateProcess).
pub const ERROR_ELEVATION_REQUIRED: u32 = 740;
/// The operation was canceled by the user (the prompt declined).
pub const ERROR_CANCELLED: u32 = 1223;
/// ShellExecute's return for a declined prompt (as Windows returns).
pub const SE_ERR_ACCESSDENIED: u32 = 5;
pub const SE_ERR_FNF: u32 = 2;
/// ShellExecute's success (anything above 32).
pub const SHELL_EXECUTE_OK: u32 = 42;

/// What elevation needs to know about a program file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    pub is64: bool,
    pub level: Option<ExecutionLevel>,
    /// Its file name (`SETUP.EXE`).
    pub file_name: String,
    /// Its version resource's strings (name, value).
    pub version: Vec<(String, String)>,
    /// Who signed it, when its Authenticode signature checks out (#141).
    pub signer: Option<String>,
}

impl Program {
    pub fn of(path: &str, image: &PeImage) -> Self {
        Self {
            is64: image.is64,
            level: image.execution_level(),
            file_name: path.rsplit(['\\', '/']).next().unwrap_or(path).to_string(),
            version: image.version_strings(),
            signer: None,
        }
    }

    /// Read the program at host path `host` (`None` if it is not one).
    pub fn read(path: &str, host: &std::path::Path) -> Option<Self> {
        let bytes = std::fs::read(host).ok()?;
        PeImage::parse(bytes).ok().map(|image| Self::of(path, &image))
    }

    /// The program with its signer: the verified publisher, from the
    /// Authenticode signature of `file` (its bytes), when that checks out
    /// (#141). Only for the prompt: it hashes the whole file.
    pub fn signed_by(self, file: &[u8]) -> Self {
        Self { signer: crate::win32::dlls::registry::publisher(file), ..self }
    }

    /// The name to show for it: its description, else its file name.
    pub fn display_name(&self) -> String {
        self.version_string("FileDescription")
            .filter(|d| !d.trim().is_empty())
            .map(|d| d.trim().to_string())
            .unwrap_or_else(|| self.file_name.clone())
    }

    /// Its verified publisher: who signed it, "Unknown" when it is not
    /// signed or its signature does not check out.
    pub fn publisher(&self) -> String {
        self.signer.clone().unwrap_or_else(|| "Unknown".into())
    }

    fn version_string(&self, name: &str) -> Option<&str> {
        self.version.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// Words that make a program look like an installer.
const INSTALLER_WORDS: [&str; 4] = ["install", "setup", "update", "patch"];
/// The version strings installer detection reads.
const INSTALLER_FIELDS: [&str; 6] = ["CompanyName", "FileDescription", "ProductName", "InternalName", "OriginalFilename", "Comments"];

fn has_installer_word(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    INSTALLER_WORDS.iter().any(|word| lower.contains(word))
}

/// Windows' installer detection: a 32-bit program that names no execution
/// level and has an installer's word in its file name or version strings.
pub fn looks_like_installer(program: &Program) -> bool {
    if program.is64 || program.level.is_some() {
        return false;
    }
    has_installer_word(&program.file_name)
        || program.version.iter().any(|(key, value)| INSTALLER_FIELDS.iter().any(|f| key.eq_ignore_ascii_case(f)) && has_installer_word(value))
}

/// Whether `program`, started by a process with `token`, must run elevated.
pub fn needs_elevation(program: &Program, token: &Token) -> bool {
    if token.elevated || token.is_legacy() {
        return false;
    }
    match program.level {
        Some(ExecutionLevel::RequireAdministrator) => true,
        // An administrator gets their full rights; a standard user runs it
        // with theirs, unasked.
        Some(ExecutionLevel::HighestAvailable) => token.user.admin,
        Some(ExecutionLevel::AsInvoker) => false,
        None => looks_like_installer(program),
    }
}

/// How the user behind `token` is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// An administrator: Yes or No.
    Consent,
    /// A standard user: an administrator's name and password.
    Credentials,
}

pub fn ask_for(token: &Token) -> Ask {
    if token.user.admin {
        Ask::Consent
    } else {
        Ask::Credentials
    }
}

/// The user's answer to an elevation prompt, as the shell records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub allowed: bool,
    /// The administrator whose password was typed (credential prompts):
    /// set only by the shell after checking it.
    pub account: Option<String>,
}

impl Answer {
    pub fn declined() -> Self {
        Self { allowed: false, account: None }
    }

    pub fn consent() -> Self {
        Self { allowed: true, account: None }
    }

    pub fn as_account(name: &str) -> Self {
        Self { allowed: true, account: Some(name.into()) }
    }
}

/// The token a program runs with after `answer`: the administrator's own,
/// elevated (consent); the administrator's whose password was typed,
/// elevated (credentials). Elevated tokens are never virtualized.
/// `ERROR_CANCELLED` when declined, or when the answer does not fit the
/// asker (a standard user cannot consent; the account must be an
/// administrator's).
pub fn elevated_token(current: &Token, answer: &Answer, accounts: &Accounts) -> Result<Token, u32> {
    if !answer.allowed {
        return Err(ERROR_CANCELLED);
    }
    let mut token = match &answer.account {
        Some(name) => {
            let account = accounts.find(name).filter(|a| a.is_admin()).ok_or(ERROR_CANCELLED)?;
            let mut token = super::store::token_for(accounts, account, true);
            // A logon of its own (LogonUser with the typed password).
            token.separate_logon = true;
            token
        }
        None if current.user.admin && !current.is_legacy() => {
            let mut token = current.clone();
            token.elevated = true;
            token
        }
        None if current.is_legacy() => current.clone(),
        None => return Err(ERROR_CANCELLED),
    };
    token.virtualized = false;
    Ok(token)
}

/// ShellExecute's return value and last error for how starting went: the
/// SE_ERR_* value Windows gives for the error (file or path not found,
/// access denied, out of memory, a bad program file, a sharing violation,
/// a missing DLL), so that "error 2" means the file was not found rather
/// than any failure at all; the last error is the error itself.
pub fn shell_execute_result(outcome: Result<(), u32>) -> (u32, u32) {
    match outcome {
        Ok(()) => (SHELL_EXECUTE_OK, 0),
        Err(code) => {
            let value = match code {
                2 => SE_ERR_FNF,
                3 => 3,                               // SE_ERR_PNF
                5 | ERROR_CANCELLED => SE_ERR_ACCESSDENIED,
                8 | 14 => 8,                          // SE_ERR_OOM
                11 | 193 | 216 => 11,                 // ERROR_BAD_FORMAT
                32 => 26,                             // SE_ERR_SHARE
                126 | 127 => 32,                      // SE_ERR_DLLNOTFOUND
                1155 => 31,                           // SE_ERR_NOASSOC
                _ => SE_ERR_FNF,
            };
            (value, code)
        }
    }
}

/// Whether ShellExecute's verb asks for elevation ("runas").
pub fn verb_elevates(verb: &str) -> bool {
    verb.trim().eq_ignore_ascii_case("runas")
}

/// The question an elevation prompt asks, and its second line.
pub fn prompt_text(ask: Ask) -> (&'static str, &'static str) {
    match ask {
        Ask::Consent => ("Do you want to allow this app to make changes to your device?", ""),
        Ask::Credentials => ("Do you want to allow this app to make changes to your device?", "To continue, enter an admin user name and password."),
    }
}

/// Whether the Linux runner, with no desktop to ask on, agrees to an
/// elevation by itself: only for an administrator, and only when the host's
/// `OTW_ELEVATE` (`answer`) is exactly `yes` (an installer's pre-release
/// test sets it; nothing else does).
#[cfg(any(feature = "std", test))]
fn runner_agrees(admin: bool, answer: Option<&str>) -> bool {
    admin && answer == Some("yes")
}

/// Ask the user to let the program at `path` (described by `program`)
/// run elevated, for a process with `token`, and wait for the answer
/// (`wait` lets the desktop run a while and says whether the asker still
/// waits: false when it is ending). Returns the elevated token, or
/// `ERROR_CANCELLED`. Without a shell to ask, nobody can agree: cancelled.
pub fn ask(token: &Token, path: &str, program: &Program, mut wait: impl FnMut() -> bool) -> Result<Token, u32> {
    if token.elevated || token.is_legacy() {
        let mut token = token.clone();
        token.virtualized = false;
        return Ok(token);
    }
    if !crate::win32::prompt::host_attached() {
        // The Linux runner's tests stand in for an administrator who
        // agrees (OTW_ELEVATE=yes).
        #[cfg(feature = "std")]
        if runner_agrees(token.user.admin, std::env::var("OTW_ELEVATE").ok().as_deref()) {
            eprintln!("[uac] {path}: agreed (OTW_ELEVATE)");
            return elevated_token(token, &Answer::consent(), &super::store::load());
        }
        eprintln!("[uac] {path}: no desktop to ask on; cancelled");
        return Err(ERROR_CANCELLED);
    }
    // The verified publisher, from the file's signature (#141).
    let file = program.signer.is_none().then(|| crate::win32::crt::host_path(path.as_bytes()).and_then(|host| std::fs::read(host).ok())).flatten();
    let program = match file {
        Some(file) => program.clone().signed_by(&file),
        None => program.clone(),
    };
    let id = crate::win32::prompt::post_elevation(&program.display_name(), path, &program.publisher(), &token.user.name, token.user.admin);
    loop {
        if let Some(answer) = crate::win32::prompt::take_elevation(id) {
            return elevated_token(token, &answer, &super::store::load());
        }
        if !crate::win32::prompt::is_open(id) || !wait() {
            crate::win32::prompt::withdraw(id);
            return Err(ERROR_CANCELLED);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::accounts::AccountType;
    use crate::win32::security::sid::Sid;

    /// `OTW_ELEVATE=yes` (#910; tests/libreoffice_setup.rs runs its
    /// installer so): an administrator's elevation is agreed to with no
    /// desktop to ask on. Any other value, no value, or a standard user
    /// (who would have to name an administrator): cancelled as before.
    #[test]
    fn the_runner_agrees_for_an_administrator_only_when_told_yes() {
        assert!(runner_agrees(true, Some("yes")));
        for answer in [None, Some(""), Some("1"), Some("YES"), Some("no"), Some("yes ")] {
            assert!(!runner_agrees(true, answer), "{answer:?}");
        }
        assert!(!runner_agrees(false, Some("yes")));
    }

    fn admin(elevated: bool) -> Token {
        Token::user("Alice", Sid::parse("S-1-5-21-1-2-3-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
    }

    fn standard() -> Token {
        Token::user("Bob", Sid::parse("S-1-5-21-1-2-3-1001").unwrap(), false, "C:\\Users\\Bob", false)
    }

    fn program(name: &str, is64: bool, level: Option<ExecutionLevel>) -> Program {
        Program { is64, level, file_name: name.into(), version: Vec::new(), signer: None }
    }

    #[test]
    fn manifests_say_who_must_be_asked() {
        let require = program("APP.EXE", false, Some(ExecutionLevel::RequireAdministrator));
        let highest = program("APP.EXE", true, Some(ExecutionLevel::HighestAvailable));
        let invoker = program("SETUP.EXE", false, Some(ExecutionLevel::AsInvoker));
        assert!(needs_elevation(&require, &admin(false)));
        assert!(needs_elevation(&require, &standard()));
        assert!(needs_elevation(&highest, &admin(false)));
        assert!(!needs_elevation(&highest, &standard()), "a standard user runs highestAvailable as themselves");
        assert!(!needs_elevation(&invoker, &admin(false)), "asInvoker turns installer detection off");
        // Already elevated, or the legacy user (no accounts): nothing to ask.
        assert!(!needs_elevation(&require, &admin(true)));
        assert!(!needs_elevation(&require, &Token::legacy()));
    }

    #[test]
    fn installers_are_detected_by_name_and_version_strings() {
        for name in ["SETUP.EXE", "ie5setup.exe", "Install.exe", "npp.Installer.exe", "WinUpdate.exe", "game-patch.exe", "UNINSTALL.EXE"] {
            assert!(looks_like_installer(&program(name, false, None)), "{name}");
            assert!(needs_elevation(&program(name, false, None), &standard()), "{name}");
        }
        for name in ["NOTEPAD.EXE", "i_view32.exe", "firefox.exe"] {
            assert!(!looks_like_installer(&program(name, false, None)), "{name}");
        }
        // 64-bit programs and those with a level are not guessed about.
        assert!(!looks_like_installer(&program("setup.exe", true, None)));
        assert!(!looks_like_installer(&program("setup.exe", false, Some(ExecutionLevel::AsInvoker))));
        let mut described = program("X.EXE", false, None);
        described.version = vec![("FileDescription".into(), "Example Setup Wizard".into())];
        assert!(looks_like_installer(&described));
        assert_eq!(described.display_name(), "Example Setup Wizard");
        // Fields Windows does not read do not count.
        let mut other = program("X.EXE", false, None);
        other.version = vec![("LegalCopyright".into(), "Setup Corp".into())];
        assert!(!looks_like_installer(&other));
        assert_eq!(other.display_name(), "X.EXE");
    }

    fn accounts() -> Accounts {
        let mut accounts = Accounts::new([1, 2, 3]);
        accounts.create("Alice", "a", AccountType::Administrator, b"salt").unwrap();
        accounts.create("Bob", "b", AccountType::Standard, b"salt").unwrap();
        accounts
    }

    #[test]
    fn consent_elevates_the_administrator_and_ends_virtualization() {
        let mut limited = admin(false);
        limited.virtualized = true;
        let token = elevated_token(&limited, &Answer::consent(), &accounts()).unwrap();
        assert!(token.elevated && token.is_admin());
        assert!(!token.virtualized);
        assert_eq!(token.user, limited.user);
        assert_eq!(elevated_token(&limited, &Answer::declined(), &accounts()), Err(ERROR_CANCELLED));
    }

    #[test]
    fn credentials_run_the_program_as_that_administrator() {
        let accounts = accounts();
        let token = elevated_token(&standard(), &Answer::as_account("Alice"), &accounts).unwrap();
        assert_eq!(token.user.name, "Alice");
        assert!(token.elevated && token.is_admin() && !token.virtualized);
        // A standard user cannot consent; a standard account's name is no
        // administrator's; an unknown name neither.
        assert_eq!(elevated_token(&standard(), &Answer::consent(), &accounts), Err(ERROR_CANCELLED));
        assert_eq!(elevated_token(&standard(), &Answer::as_account("Bob"), &accounts), Err(ERROR_CANCELLED));
        assert_eq!(elevated_token(&standard(), &Answer::as_account("Mallory"), &accounts), Err(ERROR_CANCELLED));
        assert_eq!(elevated_token(&standard(), &Answer { allowed: false, account: Some("Alice".into()) }, &accounts), Err(ERROR_CANCELLED));
    }

    #[test]
    fn shell_execute_reports_as_windows_does() {
        assert_eq!(shell_execute_result(Ok(())), (42, 0));
        assert_eq!(shell_execute_result(Err(ERROR_CANCELLED)), (SE_ERR_ACCESSDENIED, ERROR_CANCELLED));
        assert_eq!(shell_execute_result(Err(2)), (SE_ERR_FNF, 2));
        // Not every failure is "file not found": a program file that does
        // not load, memory, a missing DLL, a sharing violation say so.
        assert_eq!(shell_execute_result(Err(193)), (11, 193));
        assert_eq!(shell_execute_result(Err(8)), (8, 8));
        assert_eq!(shell_execute_result(Err(126)), (32, 126));
        assert_eq!(shell_execute_result(Err(32)), (26, 32));
        assert_eq!(shell_execute_result(Err(3)), (3, 3));
        assert!(verb_elevates("runas") && verb_elevates("RunAs") && !verb_elevates("open") && !verb_elevates(""));
        assert_eq!(ask_for(&admin(false)), Ask::Consent);
        assert_eq!(ask_for(&standard()), Ask::Credentials);
    }

    #[test]
    fn without_a_desktop_nobody_can_agree() {
        // No shell attached in unit tests: nothing is posted, cancelled.
        if crate::win32::prompt::host_attached() {
            return;
        }
        let require = program("APP.EXE", false, Some(ExecutionLevel::RequireAdministrator));
        assert_eq!(ask(&admin(false), "C:\\APP.EXE", &require, || true), Err(ERROR_CANCELLED));
        // Already elevated: the same rights, unasked.
        let token = ask(&admin(true), "C:\\APP.EXE", &require, || panic!("not asked")).unwrap();
        assert!(token.elevated);
    }
}
