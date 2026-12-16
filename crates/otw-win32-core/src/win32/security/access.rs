//! Access decisions: may a process with this token do this to this file
//! or registry key? Allow, deny, or redirect it to the user's virtual
//! store. Everything here is pure; the file layer (`crt::resolve`) and the
//! registry ask it, in the kernel, so programs cannot go around it.
//!
//! Files on drive C::
//! - `C:\WINDOWS\system32\config` (the account store) and the registry's
//!   own file are the kernel's: nobody may open them, elevated or not.
//! - `C:\WINDOWS`, `C:\Program Files` and `C:\Program Files (x86)`: anyone
//!   may read; only an elevated process may create, change, rename or
//!   delete. Likewise the top-level folders themselves (and `C:\Users`).
//! - `C:\Users\<other>`: only elevated processes may even read.
//! - `C:\Users\Public` and `C:\ProgramData`: everyone may do anything.
//! - The root of drive C: itself, as on Windows: anyone may make a folder
//!   there and change what is there, but only an elevated process may put
//!   a new file there.
//! - Anywhere else: allowed.
//!
//! The registry: `HKEY_LOCAL_MACHINE` is read-only unless elevated (the
//! firewall policy under it with it); a process may read and write its
//! own `HKEY_USERS\<SID>` and not another user's.
//!
//! UAC virtualization, for old programs that expect to write where only
//! administrators may (a 32-bit program, unelevated, with no manifest
//! naming an execution level): file writes to the protected folders go to
//! `C:\Users\<name>\AppData\Local\VirtualStore\<path>` (executables
//! excepted, as on Windows) and reads prefer what is there; writes under
//! `HKEY_LOCAL_MACHINE\SOFTWARE` go to
//! `HKEY_CURRENT_USER\Software\Classes\VirtualStore\MACHINE\SOFTWARE`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::{self, Sid};
use super::token::{self, Token};

pub const ACCESS_DENIED: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOp {
    /// Open for reading, ask about (attributes, times, existence).
    Read,
    /// List a directory's contents.
    List,
    /// Create, open for writing, change attributes, be a rename's or a
    /// copy's destination.
    Write,
    /// Make a directory (allowed in places where files may not be made:
    /// the root of drive C:).
    CreateFolder,
    /// Delete, remove a directory, be a rename's source.
    Delete,
}

impl FileOp {
    fn writes(self) -> bool {
        matches!(self, Self::Write | Self::CreateFolder | Self::Delete)
    }

    /// The right on the file or folder an access list must grant for it:
    /// FILE_READ_DATA (FILE_LIST_DIRECTORY), FILE_WRITE_DATA
    /// (FILE_ADD_FILE), FILE_ADD_SUBDIRECTORY, DELETE.
    fn rights(self) -> u32 {
        match self {
            Self::Read | Self::List => 0x1,
            Self::Write => 0x2,
            Self::CreateFolder => 0x4,
            Self::Delete => 0x1_0000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    /// Do it here instead (a guest path, or a registry key path).
    Redirect(String),
}

/// What a path on drive C: is, for access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area {
    /// The account store and the registry file.
    KernelOnly,
    /// One of the top-level folders itself (`C:\WINDOWS`, `C:\Users`, …).
    TopLevel,
    /// Inside `C:\WINDOWS` or the program files folders.
    System,
    /// The token's own profile, or inside it.
    OwnProfile,
    /// `C:\Users\Public` itself.
    PublicRoot,
    /// Inside `C:\Users\Public`, or inside `C:\ProgramData`.
    Shared,
    /// Another profile (or anything else under `C:\Users`).
    OtherProfile,
    /// A file or folder in the root of drive C: (not one of `TOPS`).
    Root,
    Other,
}

const SYSTEM_TOPS: &[&str] = &["WINDOWS", "PROGRAM FILES", "PROGRAM FILES (X86)"];
const TOPS: &[&str] = &["WINDOWS", "PROGRAM FILES", "PROGRAM FILES (X86)", "USERS", "PROGRAMDATA"];
/// Not virtualized (Windows refuses executables rather than redirect them).
const EXECUTABLES: &[&str] = &["EXE", "DLL", "SYS", "COM", "OCX", "CPL", "SCR", "DRV", "VXD", "MSI", "BAT", "CMD"];

/// A path's components on drive C: (upper case, with what Windows ignores
/// at the end of a name — dots and spaces — dropped, `.` and `..`
/// resolved), or `None` for another drive.
fn components(path: &str) -> Option<Vec<String>> {
    let text = path.replace('/', "\\");
    let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
    let rest = match text.as_bytes() {
        [drive, b':', ..] if drive.eq_ignore_ascii_case(&b'C') => &text[2..],
        [_, b':', ..] => return None,
        _ => text,
    };
    let mut resolved: Vec<String> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                resolved.pop();
            }
            part => {
                let trimmed = part.trim_end_matches(['.', ' ']);
                if !trimmed.is_empty() {
                    resolved.push(trimmed.to_ascii_uppercase());
                }
            }
        }
    }
    Some(resolved)
}

fn own_profile(token: &Token) -> Option<String> {
    let profile = token.user.profile.as_deref()?;
    let parts = components(profile)?;
    (parts.len() == 2 && parts[0] == "USERS").then(|| parts[1].clone())
}

fn classify(token: &Token, parts: &[String]) -> Area {
    let Some(top) = parts.first() else {
        return Area::Other;
    };
    if top == "WINDOWS" && (parts.get(1).is_some_and(|p| p == "REGISTRY.REG") && parts.len() == 2 || (parts.len() >= 3 && parts[1] == "SYSTEM32" && parts[2] == "CONFIG")) {
        return Area::KernelOnly;
    }
    if parts.len() == 1 {
        return if TOPS.contains(&top.as_str()) { Area::TopLevel } else { Area::Root };
    }
    if SYSTEM_TOPS.contains(&top.as_str()) {
        return Area::System;
    }
    match top.as_str() {
        "PROGRAMDATA" => Area::Shared,
        "USERS" => {
            let name = &parts[1];
            if name == "PUBLIC" {
                if parts.len() == 2 {
                    Area::PublicRoot
                } else {
                    Area::Shared
                }
            } else if own_profile(token).as_deref() == Some(name.as_str()) {
                Area::OwnProfile
            } else {
                Area::OtherProfile
            }
        }
        _ => Area::Other,
    }
}

fn is_executable(parts: &[String]) -> bool {
    let name = parts.last().map(String::as_str).unwrap_or("");
    name.rsplit_once('.').is_some_and(|(_, ext)| EXECUTABLES.contains(&ext))
}

/// Where a virtualized process's writes to `path` go, if they are
/// redirected at all.
pub fn virtual_store_path(token: &Token, path: &str) -> Option<String> {
    if !token.virtualized || token.elevated {
        return None;
    }
    let profile = token.user.profile.as_deref()?;
    let parts = components(path)?;
    if classify(token, &parts) != Area::System || is_executable(&parts) {
        return None;
    }
    // The stored spelling of the rest of the path is kept.
    let text = path.replace('/', "\\");
    let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
    let rest = text.get(2..).filter(|_| text.as_bytes().get(1) == Some(&b':')).unwrap_or(text);
    Some(format!("{}\\AppData\\Local\\VirtualStore\\{}", profile.trim_end_matches('\\'), rest.trim_start_matches('\\')))
}

/// May `token` do `op` to the file or folder at `path` (a full guest
/// path)? `virtual_exists` says whether a path exists (one in the virtual
/// store: reads prefer it; one in the root of C:: it may be changed).
/// A sandbox's token (restricted, deny-only SIDs, a low integrity level)
/// must also pass [`sandbox_allows`].
pub fn file(token: &Token, op: FileOp, path: &str, virtual_exists: &dyn Fn(&str) -> bool) -> Decision {
    let decision = file_unlimited(token, op, path, virtual_exists);
    if !token.is_limited() {
        return decision;
    }
    let target = match &decision {
        Decision::Deny => return Decision::Deny,
        Decision::Redirect(store) => store.as_str(),
        Decision::Allow => path,
    };
    if sandbox_allows(token, op, target) {
        decision
    } else {
        Decision::Deny
    }
}

/// Who a place on the drives grants access to, as the access lists
/// Windows puts on them do: reading, and writing.
fn file_grants(token: &Token, parts: Option<&[String]>, op: FileOp) -> Vec<Sid> {
    let sids = |list: &[&str]| -> Vec<Sid> { list.iter().filter_map(|s| Sid::parse(s)).collect() };
    let writes = op.writes();
    let Some(parts) = parts else {
        // Other drives: everyone.
        return sids(&[sid::EVERYONE, sid::AUTHENTICATED_USERS, sid::USERS, sid::ADMINISTRATORS]);
    };
    // An AppContainer's profile folder (`…\Packages\<moniker>`): its
    // package and its user, fully, as CreateAppContainerProfile sets its
    // access list (#396).
    if let Some(package) = super::app_container::package_of_folder(token, parts) {
        let mut list = sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]);
        list.push(token.user.sid.clone());
        list.push(package);
        return list;
    }
    match classify(token, parts) {
        Area::KernelOnly => Vec::new(),
        Area::System | Area::TopLevel | Area::PublicRoot if writes => sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        // Reading the system's and the programs' folders: AppContainers
        // too (Windows grants them all application packages).
        Area::System | Area::TopLevel => sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM, sid::ALL_APP_PACKAGES, sid::ALL_RESTRICTED_APP_PACKAGES]),
        Area::PublicRoot => sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        Area::Shared => sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        Area::OwnProfile => {
            let mut list = sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]);
            list.push(token.user.sid.clone());
            list
        }
        Area::OtherProfile => sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        Area::Root => sids(&[sid::AUTHENTICATED_USERS, sid::USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        Area::Other => sids(&[sid::EVERYONE, sid::AUTHENTICATED_USERS, sid::USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
    }
}

/// A file's integrity label: low for the places made for low-integrity
/// programs (`AppData\LocalLow`, a `Temp\Low` folder, an AppContainer's
/// profile folder `AppData\Local\Packages\<moniker>`), medium (the
/// default for what has none) elsewhere.
pub fn file_label(path: &str) -> u32 {
    let Some(parts) = components(path) else {
        return token::MEDIUM;
    };
    let low = parts.windows(2).any(|pair| (pair[0] == "APPDATA" && pair[1] == "LOCALLOW") || (pair[0] == "TEMP" && pair[1] == "LOW"))
        || parts.windows(4).any(|w| w[0] == "APPDATA" && w[1] == "LOCAL" && w[2] == "PACKAGES" && !w[3].is_empty());
    if low {
        token::LOW
    } else {
        token::MEDIUM
    }
}

/// The checks a sandbox's token is held to besides the user's: the place
/// must grant `op` to one of its granting SIDs and (a restricted token)
/// to one of its restricting SIDs, and a write must not go up in
/// integrity (no write up: a low process does not write a medium file).
pub fn sandbox_allows(token: &Token, op: FileOp, path: &str) -> bool {
    let parts = components(path);
    let grants = file_grants(token, parts.as_deref(), op);
    // What a program set on the file or above it, for an AppContainer
    // (#421, #449); else the place's own lists.
    let object = super::object_acl::file(path);
    let set = |verdict: fn(&Token, &super::object_acl::Object, u32, super::object_acl::Mapping) -> Option<bool>| {
        object.as_ref().and_then(|object| verdict(token, object, op.rights(), super::object_acl::FILE_MAPPING))
    };
    let user = || set(super::object_acl::user_verdict).unwrap_or_else(|| token.user_granted_by(&grants));
    let package = || set(super::object_acl::package_verdict).unwrap_or_else(|| token.package_granted(&grants));
    if !user() || !package() {
        trace_denial(token, "grants", path);
        return false;
    }
    // Its label: one set on it, else the place's (Low or Medium,
    // no-write-up).
    let label = object.as_ref().and_then(super::object_acl::label).unwrap_or(super::object_acl::Label { rid: file_label(path), policy: super::object_acl::NO_WRITE_UP });
    let held = if op.writes() { label.policy & super::object_acl::NO_WRITE_UP != 0 } else { label.policy & super::object_acl::NO_READ_UP != 0 };
    if held && super::object_acl::label_integrity(token) < label.rid {
        trace_denial(token, "integrity", path);
        return false;
    }
    true
}

fn trace_denial(token: &Token, why: &str, what: &str) {
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        let container = token.limits.app_container.as_ref().map_or(String::new(), |ac| format!(" in AppContainer {}", ac.package));
        eprintln!("[access] sandbox ({why}, integrity {:#x}{container}) denies {what}", token.integrity_rid());
    }
}

fn file_unlimited(token: &Token, op: FileOp, path: &str, virtual_exists: &dyn Fn(&str) -> bool) -> Decision {
    let Some(parts) = components(path) else {
        // Other drives (a CD's folder) are not protected.
        return Decision::Allow;
    };
    let area = classify(token, &parts);
    if area == Area::KernelOnly {
        return Decision::Deny;
    }
    if token.elevated {
        return Decision::Allow;
    }
    match area {
        Area::KernelOnly => Decision::Deny,
        Area::Other | Area::OwnProfile | Area::Shared => Decision::Allow,
        // A new file in the root (not a folder, not one already there).
        Area::Root if op == FileOp::Write && !virtual_exists(path) => Decision::Deny,
        Area::Root => Decision::Allow,
        Area::OtherProfile => Decision::Deny,
        Area::TopLevel | Area::PublicRoot => {
            if op.writes() {
                Decision::Deny
            } else {
                Decision::Allow
            }
        }
        Area::System => {
            let store = virtual_store_path(token, path);
            match (op, store) {
                // A listing shows the folder; the store's entries are
                // added to it (`crt::virtual_dir`).
                (FileOp::Read, Some(store)) if virtual_exists(&store) => Decision::Redirect(store),
                (FileOp::Read | FileOp::List, _) => Decision::Allow,
                (FileOp::Write | FileOp::CreateFolder, Some(store)) => Decision::Redirect(store),
                // Only what the program put in the store can it delete.
                (FileOp::Delete, Some(store)) if virtual_exists(&store) => Decision::Redirect(store),
                (FileOp::Write | FileOp::CreateFolder | FileOp::Delete, _) => Decision::Deny,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegOp {
    Read,
    Write,
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Where a virtualized process's writes to the registry key `path` go, if
/// redirected: `HKEY_LOCAL_MACHINE\SOFTWARE\X` becomes
/// `HKEY_USERS\<SID>\Software\Classes\VirtualStore\MACHINE\SOFTWARE\X`.
pub fn registry_virtual_path(token: &Token, path: &[String]) -> Option<Vec<String>> {
    if !token.virtualized || token.elevated || token.is_legacy() {
        return None;
    }
    if path.len() < 2 || !eq(&path[0], "HKEY_LOCAL_MACHINE") || !eq(&path[1], "SOFTWARE") {
        return None;
    }
    let mut out = token.hkcu();
    out.extend(["Software", "Classes", "VirtualStore", "MACHINE", "SOFTWARE"].map(String::from));
    out.extend(path[2..].iter().cloned());
    Some(out)
}

/// May `token` read or write the registry key at `path` (its root spelled
/// out: `HKEY_LOCAL_MACHINE`, `HKEY_USERS`, `HKEY_DYN_DATA`)?
/// Machine keys that programs open for writing but only read: such an
/// open by a process that may not write there still succeeds, as a read
/// (writes through it are refused one by one). Internet Explorer 3's
/// WinInet opens its cache settings with KEY_SET_VALUE and
/// KEY_CREATE_SUB_KEY when it starts, in every process that loads it, and
/// gives up on the cache when that open fails.
const READ_WHEN_OPENED_FOR_WRITING: &[&str] = &["HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache"];

/// Whether an open for writing of `path` that may not write is a read
/// instead (see `READ_WHEN_OPENED_FOR_WRITING`).
pub fn opens_for_reading_instead(path: &[String]) -> bool {
    // A 32-bit program's (in the 32-bit view, `HKLM\SOFTWARE\WOW6432Node`).
    let native: Vec<String>;
    let path = if path.len() > 2 && eq(&path[0], "HKEY_LOCAL_MACHINE") && eq(&path[1], "SOFTWARE") && eq(&path[2], "WOW6432Node") {
        native = path[..2].iter().chain(&path[3..]).cloned().collect();
        &native[..]
    } else {
        path
    };
    READ_WHEN_OPENED_FOR_WRITING.iter().any(|key| {
        let key: Vec<&str> = key.split('\\').collect();
        path.len() >= key.len() && path.iter().zip(&key).all(|(a, b)| eq(a, b))
    })
}

/// The capability Windows' machine keys grant reading to: what lets a
/// less privileged AppContainer (not one of ALL APPLICATION PACKAGES)
/// read them.
pub const REGISTRY_READ: &str = "registryRead";

/// May `token` read or write the registry key at `path`? A sandbox's
/// token is also held to who the key grants access to (the machine's
/// keys: reading to users and restricted code, writing to
/// administrators; a user's own: that user, restricted code reading) and
/// to no writing up in integrity (keys are medium).
pub fn registry(token: &Token, op: RegOp, path: &[String]) -> Decision {
    let decision = registry_unlimited(token, op, path);
    if !token.is_limited() || decision == Decision::Deny {
        return decision;
    }
    let sids = |list: &[&str]| -> Vec<Sid> { list.iter().filter_map(|s| Sid::parse(s)).collect() };
    let own = path.first().is_some_and(|root| eq(root, "HKEY_USERS"))
        && path.get(1).is_some_and(|user| {
            let hkcu = token.hkcu()[1].clone();
            eq(user, &hkcu) || eq(user, &format!("{hkcu}_Classes"))
        });
    let mut granted = match (own, op) {
        (true, RegOp::Read) => sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM, sid::RESTRICTED]),
        (true, RegOp::Write) => sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        // The machine's keys: AppContainers read them, a less privileged
        // one only with the `registryRead` capability, as Windows' keys
        // grant it (#396).
        (false, RegOp::Read) => {
            let mut list = sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::EVERYONE, sid::RESTRICTED, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM, sid::ALL_APP_PACKAGES]);
            if token.limits.app_container.is_some() {
                list.push(sid::capability(REGISTRY_READ).0);
            }
            list
        }
        (false, RegOp::Write) => sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
    };
    if own {
        granted.push(token.user.sid.clone());
    }
    // KEY_QUERY_VALUE, KEY_SET_VALUE: what a program's access list on
    // the key, or above it, grants its package or capabilities (#421).
    let rights = if op == RegOp::Read { 0x1 } else { 0x2 };
    let object = super::object_acl::key(path);
    let package = super::object_acl::package_verdict(token, &object, rights, super::object_acl::KEY_MAPPING).unwrap_or_else(|| token.package_granted(&granted));
    let user = super::object_acl::user_verdict(token, &object, rights, super::object_acl::KEY_MAPPING).unwrap_or_else(|| token.user_granted_by(&granted));
    if !user || !package {
        trace_denial(token, "grants", &path.join("\\"));
        return Decision::Deny;
    }
    // A key with no label is Medium, which holds a Low token but not an
    // AppContainer's (#449).
    let label = super::object_acl::label(&object).unwrap_or(super::object_acl::Label { rid: token::MEDIUM, policy: super::object_acl::NO_WRITE_UP });
    let held = if op == RegOp::Write { label.policy & super::object_acl::NO_WRITE_UP != 0 } else { label.policy & super::object_acl::NO_READ_UP != 0 };
    if held && super::object_acl::label_integrity(token) < label.rid {
        trace_denial(token, "integrity", &path.join("\\"));
        return Decision::Deny;
    }
    decision
}

fn registry_unlimited(token: &Token, op: RegOp, path: &[String]) -> Decision {
    if token.elevated {
        return Decision::Allow;
    }
    let Some(root) = path.first() else {
        return Decision::Allow;
    };
    if eq(root, "HKEY_USERS") {
        let Some(user) = path.get(1) else {
            // The list of loaded hives.
            return if op == RegOp::Read { Decision::Allow } else { Decision::Deny };
        };
        let own = token.hkcu()[1].clone();
        let classes = format!("{own}_Classes");
        if eq(user, &own) || eq(user, &classes) {
            return Decision::Allow;
        }
        return if eq(user, ".DEFAULT") && op == RegOp::Read { Decision::Allow } else { Decision::Deny };
    }
    // HKEY_LOCAL_MACHINE (and HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG within
    // it), HKEY_DYN_DATA: the machine's.
    match op {
        RegOp::Read => Decision::Allow,
        RegOp::Write => match registry_virtual_path(token, path) {
            Some(store) => Decision::Redirect(store.join("\\")),
            None => Decision::Deny,
        },
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::sid::Sid;
    use FileOp::*;

    fn user(name: &str, rid: u32, admin: bool, elevated: bool) -> Token {
        Token::user(name, Sid::new(5, &[21, 1, 2, 3, rid]), admin, &format!("C:\\Users\\{name}"), elevated)
    }

    fn alice() -> Token {
        user("Alice", 1000, true, false)
    }

    fn virtualized(mut token: Token) -> Token {
        token.virtualized = true;
        token
    }

    fn none(_: &str) -> bool {
        false
    }

    fn check(token: &Token, op: FileOp, path: &str) -> Decision {
        file(token, op, path, &none)
    }

    #[test]
    fn an_app_container_reads_the_system_and_the_programs_but_not_the_users_files() {
        // #76: a lowbox token (Firefox's media-engine CDM) is held to what
        // objects grant its package, its capabilities or all application
        // packages: the system's and the programs' folders and the
        // machine's keys, read-only; not the user's own files and keys.
        use crate::win32::security::token::AppContainer;
        let package = crate::win32::security::sid::app_container("fx.sb.cdm.Test");
        for lpac in [false, true] {
            let lowbox = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac });
            assert!(lowbox.is_limited());
            assert_eq!(check(&lowbox, Read, r"C:\Program Files\Mozilla Firefox\xul.dll"), Decision::Allow);
            assert_eq!(check(&lowbox, Read, r"C:\WINDOWS\SYSTEM32\mfplat.dll"), Decision::Allow);
            assert_eq!(check(&lowbox, Write, r"C:\Program Files\Mozilla Firefox\x.dll"), Decision::Deny);
            assert_eq!(check(&lowbox, Read, r"C:\Users\Alice\Documents\diary.txt"), Decision::Deny);
            assert_eq!(check(&lowbox, Write, r"C:\Users\Alice\AppData\LocalLow\x"), Decision::Deny);
            let key = |path: &str| path.split('\\').map(String::from).collect::<Vec<_>>();
            assert_eq!(registry(&lowbox, RegOp::Read, &key("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software")), Decision::Deny);
        }
        // The machine's keys: every AppContainer but a less privileged
        // one, which needs the registryRead capability (#396).
        let key = |path: &str| path.split('\\').map(String::from).collect::<Vec<_>>();
        let classes = key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes");
        let ac = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: false });
        assert_eq!(registry(&ac, RegOp::Read, &classes), Decision::Allow);
        assert_eq!(registry(&ac, RegOp::Write, &classes), Decision::Deny);
        let lpac = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        assert_eq!(registry(&lpac, RegOp::Read, &classes), Decision::Deny);
        let (registry_read, _) = crate::win32::security::sid::capability(REGISTRY_READ);
        assert_eq!(registry_read.to_string(), "S-1-15-3-1024-1065365936-1281604716-3511738428-1654721687-432734479-3232135806-4053264122-3456934681", "Windows' registryRead");
        let lpac = alice().lowbox(AppContainer { package: package.clone(), capabilities: vec![registry_read], lpac: true });
        assert_eq!(registry(&lpac, RegOp::Read, &classes), Decision::Allow);
        assert_eq!(registry(&lpac, RegOp::Write, &classes), Decision::Deny);
        // The user's own token reads them all.
        assert_eq!(check(&alice(), Read, r"C:\Users\Alice\Documents\diary.txt"), Decision::Allow);
    }

    #[test]
    fn an_app_container_needs_both_its_users_grant_and_its_packages() {
        // #421: what a broker grants a package or a capability on a file,
        // a folder (inherited) or a key opens it to the AppContainer only
        // where its user may go too; a denial for the package wins; the
        // integrity label still keeps a low process from writing up.
        use super::super::acl::{build, Ace, ACCESS_ALLOWED, ACCESS_DENIED};
        use super::super::object_acl;
        use crate::win32::security::token::AppContainer;
        let package = crate::win32::security::sid::app_container("fx.sb.cdm.otw421access");
        let (media, _) = crate::win32::security::sid::capability("lpacMedia");
        let cdm = alice().lowbox(AppContainer { package: package.clone(), capabilities: vec![media.clone()], lpac: true });
        let set = |path: &str, aces: &[Ace]| object_acl::set(object_acl::file(path).unwrap(), Some(&build(aces)), false).unwrap();
        // A folder of the drive's (Everyone may read it): nothing for an
        // AppContainer until its package is granted, inheritably.
        let data = r"C:\Otw421Data\Widevine";
        assert_eq!(check(&cdm, Read, &format!("{data}\\manifest.json")), Decision::Deny);
        set(data, &[Ace::new(ACCESS_ALLOWED, 3, 0xA000_0000, package.clone())]);
        assert_eq!(check(&cdm, Read, &format!("{data}\\manifest.json")), Decision::Allow);
        assert_eq!(check(&cdm, List, data), Decision::Allow);
        // Read and execute only: no writing; a full grant lets it write:
        // an AppContainer is held to labels as if Medium (#449), so the
        // file's implicit Medium label does not stop it.
        assert_eq!(check(&cdm, Write, &format!("{data}\\x.bin")), Decision::Deny);
        set(data, &[Ace::new(ACCESS_ALLOWED, 3, 0x1000_0000, package.clone())]);
        assert_eq!(check(&cdm, Write, &format!("{data}\\x.bin")), Decision::Allow);
        // A High label set on it does.
        object_acl::set_label(object_acl::file(&format!("{data}\\x.bin")).unwrap(), object_acl::Label { rid: token::HIGH, policy: object_acl::NO_WRITE_UP });
        assert_eq!(check(&cdm, Write, &format!("{data}\\x.bin")), Decision::Deny, "no write up to High");
        assert_eq!(check(&cdm, Read, &format!("{data}\\x.bin")), Decision::Allow, "no-write-up only");
        let mut low = alice();
        assert!(low.set_integrity(token::LOW));
        assert_eq!(sandbox_allows(&low, Write, r"C:\Users\Alice\x.bin"), false, "a Low token in no AppContainer: no write up");
        // A capability's grant is the package's, for those that hold it.
        let codecs = r"C:\Otw421Data\Codecs";
        set(codecs, &[Ace::new(ACCESS_ALLOWED, 3, 0x8000_0000, media.clone())]);
        assert_eq!(check(&cdm, Read, &format!("{codecs}\\h264.dll")), Decision::Allow);
        let without = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        assert_eq!(check(&without, Read, &format!("{codecs}\\h264.dll")), Decision::Deny);
        // The user's own folder: the user's grant and the package's.
        let documents = r"C:\Users\Alice\Documents\Otw421";
        assert_eq!(check(&cdm, Read, &format!("{documents}\\a.txt")), Decision::Deny);
        set(documents, &[Ace::new(ACCESS_ALLOWED, 3, 0x8000_0000, package.clone())]);
        assert_eq!(check(&cdm, Read, &format!("{documents}\\a.txt")), Decision::Allow);
        // Another user's: the package's grant is not enough.
        let bobs = r"C:\Users\Bob\Otw421";
        set(bobs, &[Ace::new(ACCESS_ALLOWED, 3, 0x1000_0000, package.clone())]);
        assert_eq!(check(&cdm, Read, &format!("{bobs}\\a.txt")), Decision::Deny);
        // A denial for the package takes nothing (#447, #449): the
        // programs' folder grants ALL RESTRICTED APPLICATION PACKAGES.
        // One for Everyone does, in the first pass.
        let program = r"C:\Program Files\Otw421";
        assert_eq!(check(&cdm, Read, &format!("{program}\\xul.dll")), Decision::Allow);
        set(program, &[Ace::new(ACCESS_DENIED, 3, 0x1, package.clone())]);
        assert_eq!(check(&cdm, Read, &format!("{program}\\xul.dll")), Decision::Allow);
        set(program, &[Ace::new(ACCESS_DENIED, 3, 0x1, Sid::parse(sid::EVERYONE).unwrap())]);
        assert_eq!(check(&cdm, Read, &format!("{program}\\xul.dll")), Decision::Deny);
        // The user's own token is not held to any of it.
        assert_eq!(check(&alice(), Read, &format!("{program}\\xul.dll")), Decision::Allow);
        object_acl::forget(&object_acl::file(&format!("{data}\\x.bin")).unwrap());
        for path in [data, codecs, documents, bobs, program] {
            object_acl::forget(&object_acl::file(path).unwrap());
        }

        // Keys: the user's own, granted to the package; the machine's,
        // denied to it despite registryRead.
        let key = |path: &str| path.split('\\').map(String::from).collect::<Vec<_>>();
        let (registry_read, _) = crate::win32::security::sid::capability(REGISTRY_READ);
        let cdm = alice().lowbox(AppContainer { package: package.clone(), capabilities: vec![registry_read], lpac: true });
        let own = key("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Otw421");
        assert_eq!(registry(&cdm, RegOp::Read, &own), Decision::Deny);
        object_acl::set(object_acl::key(&own), Some(&build(&[Ace::new(ACCESS_ALLOWED, 2, 0x2_0019, package.clone())])), false).unwrap();
        assert_eq!(registry(&cdm, RegOp::Read, &key("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Otw421\\Cdm")), Decision::Allow);
        assert_eq!(registry(&cdm, RegOp::Write, &own), Decision::Deny, "KEY_READ only");
        let machine = key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Otw421");
        assert_eq!(registry(&cdm, RegOp::Read, &machine), Decision::Allow);
        object_acl::set(object_acl::key(&machine), Some(&build(&[Ace::new(ACCESS_DENIED, 2, 0x1, package.clone())])), false).unwrap();
        assert_eq!(registry(&cdm, RegOp::Read, &machine), Decision::Allow, "a denial for the package takes nothing");
        object_acl::set(object_acl::key(&machine), None, false).unwrap();
        assert_eq!(registry(&cdm, RegOp::Read, &machine), Decision::Deny, "a NULL DACL grants an AppContainer nothing");
        assert_eq!(registry(&alice(), RegOp::Read, &machine), Decision::Allow);
        for path in [own, machine] {
            object_acl::forget(&object_acl::key(&path));
        }
    }

    #[test]
    fn an_app_container_has_its_own_profile_folder() {
        // #396: `%LOCALAPPDATA%\Packages\<moniker>` grants its package
        // (and its user) everything and is labelled low, so the
        // AppContainer's process — low integrity, LPAC or not — makes its
        // temporary files in `AC\Temp`. Another package's folder grants it
        // nothing.
        use crate::win32::security::token::AppContainer;
        let moniker = "fx.sb.cdmaead3483b5e3a557227b77554c4d4739fd53e90f";
        let package = crate::win32::security::sid::app_container(moniker);
        let own = format!(r"C:\Users\Alice\AppData\Local\Packages\{moniker}\AC\Temp\mozilla-temp-1");
        let theirs = r"C:\Users\Alice\AppData\Local\Packages\Microsoft.WindowsCalculator_8wekyb3d8bbwe\AC\Temp\x";
        for lpac in [false, true] {
            let lowbox = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac });
            for op in [Read, List, Write, CreateFolder, Delete] {
                assert_eq!(check(&lowbox, op, &own), Decision::Allow, "{op:?}");
                assert_eq!(check(&lowbox, op, &own.to_uppercase()), Decision::Allow, "{op:?} (any case)");
                assert_eq!(check(&lowbox, op, theirs), Decision::Deny, "{op:?} in another package's folder");
            }
            assert_eq!(check(&lowbox, Write, r"C:\Users\Alice\AppData\Local\Packages\x.txt"), Decision::Deny, "the Packages folder itself");
            assert_eq!(check(&lowbox, Write, r"C:\Users\Alice\AppData\Local\Temp\x"), Decision::Deny, "the user's TEMP");
        }
        assert_eq!(file_label(&own), token::LOW);
        assert_eq!(file_label(r"C:\Users\Alice\AppData\Local\Temp\x"), token::MEDIUM);
        // Its user reaches it too.
        assert_eq!(check(&alice(), Write, &own), Decision::Allow);
    }

    #[test]
    fn the_account_store_is_nobodys() {
        for token in [alice(), user("Root", 1, true, true), Token::legacy()] {
            for op in [Read, List, Write, Delete] {
                for path in [
                    "C:\\WINDOWS\\system32\\config\\SAM",
                    "c:\\windows\\SYSTEM32\\CONFIG",
                    "C:\\WINDOWS\\system32\\config\\SAM.tmp",
                    "C:/Windows/System32/Config/sam",
                    "\\\\?\\C:\\WINDOWS\\system32\\config\\SAM",
                    "C:\\WINDOWS\\SYSTEM\\..\\system32\\config\\SAM",
                    "C:\\WINDOWS.\\system32 \\config.\\SAM",
                    "\\WINDOWS\\system32\\config\\SAM",
                    "C:\\WINDOWS\\REGISTRY.REG",
                ] {
                    assert_eq!(check(&token, op, path), Decision::Deny, "{op:?} {path}");
                }
            }
        }
        // The folder above is the system's like the rest.
        assert_eq!(check(&alice(), List, "C:\\WINDOWS\\system32"), Decision::Allow);
    }

    #[test]
    fn unelevated_programs_may_read_but_not_change_the_system() {
        let alice = alice();
        for path in ["C:\\WINDOWS\\WIN.INI", "C:\\Program Files\\App\\app.exe", "C:\\program files (x86)\\x.dll", "C:\\WINDOWS\\SYSTEM"] {
            assert_eq!(check(&alice, Read, path), Decision::Allow, "{path}");
            assert_eq!(check(&alice, Write, path), Decision::Deny, "{path}");
            assert_eq!(check(&alice, Delete, path), Decision::Deny, "{path}");
        }
        for top in ["C:\\WINDOWS", "C:\\Program Files", "C:\\Users", "C:\\ProgramData", "C:\\Users\\Public"] {
            assert_eq!(check(&alice, List, top), Decision::Allow, "{top}");
            assert_eq!(check(&alice, Delete, top), Decision::Deny, "{top}");
            assert_eq!(check(&alice, Write, top), Decision::Deny, "{top}");
        }
        // Elevated, everything (but the store).
        let elevated = user("Alice", 1000, true, true);
        assert_eq!(check(&elevated, Write, "C:\\WINDOWS\\WIN.INI"), Decision::Allow);
        assert_eq!(check(&elevated, Delete, "C:\\Program Files"), Decision::Allow);
        assert_eq!(check(&Token::legacy(), Write, "C:\\WINDOWS\\SYSTEM\\X.DLL"), Decision::Allow);
    }

    #[test]
    fn profiles_are_their_owners_and_public_is_everyones() {
        let (alice, bob) = (alice(), user("Bob", 1001, false, false));
        for op in [Read, List, Write, Delete] {
            assert_eq!(check(&alice, op, "C:\\Users\\Alice\\Documents\\letter.txt"), Decision::Allow);
            assert_eq!(check(&bob, op, "C:\\Users\\Alice\\Documents\\letter.txt"), Decision::Deny, "{op:?}");
            assert_eq!(check(&bob, op, "C:\\USERS\\ALICE"), Decision::Deny, "{op:?}");
            assert_eq!(check(&bob, op, "C:\\Users\\Bob\\..\\Alice\\x"), Decision::Deny, "{op:?}");
            assert_eq!(check(&bob, op, "C:\\Users\\Public\\Documents\\shared.txt"), Decision::Allow);
            assert_eq!(check(&bob, op, "C:\\ProgramData\\App\\settings.ini"), Decision::Allow);
            assert_eq!(check(&bob, op, "C:\\Games\\save.dat"), Decision::Allow);
            assert_eq!(check(&bob, op, "D:\\SETUP.EXE"), Decision::Allow);
        }
        // No new profiles without elevation; listing C:\Users is fine.
        assert_eq!(check(&bob, Write, "C:\\Users\\Mallory"), Decision::Deny);
        assert_eq!(check(&bob, List, "C:\\Users"), Decision::Allow);
        // An elevated administrator may look into other profiles.
        assert_eq!(check(&user("Alice", 1000, true, true), Read, "C:\\Users\\Bob\\Desktop\\x"), Decision::Allow);
    }

    #[test]
    fn the_root_of_c_takes_new_folders_but_not_new_files() {
        // As Windows' ACL on C:\ has it: Authenticated Users may make
        // folders there and change what is there, not add files.
        let bob = user("Bob", 1001, false, false);
        assert_eq!(check(&bob, Write, "C:\\evil.txt"), Decision::Deny);
        assert_eq!(check(&bob, Write, "C:\\Games\\..\\evil.txt"), Decision::Deny);
        assert_eq!(check(&bob, CreateFolder, "C:\\Games"), Decision::Allow);
        assert_eq!(check(&bob, Write, "C:\\Games\\save.dat"), Decision::Allow);
        let there = |path: &str| path.eq_ignore_ascii_case("C:\\notes.txt");
        assert_eq!(file(&bob, Write, "C:\\notes.txt", &there), Decision::Allow, "one already there");
        assert_eq!(check(&bob, Read, "C:\\boot.ini"), Decision::Allow);
        assert_eq!(check(&bob, Delete, "C:\\Games"), Decision::Allow);
        // The system's own folders are no place for a new folder either.
        assert_eq!(check(&bob, CreateFolder, "C:\\WINDOWS\\EvilDir"), Decision::Deny);
        assert_eq!(check(&bob, CreateFolder, "C:\\Users\\Mallory"), Decision::Deny);
        assert_eq!(check(&bob, CreateFolder, "C:\\Users\\Bob\\Projects"), Decision::Allow);
        // Elevated: anything.
        assert_eq!(check(&user("Alice", 1000, true, true), Write, "C:\\evil.txt"), Decision::Allow);
        assert_eq!(check(&Token::legacy(), Write, "C:\\AUTOEXEC.BAT"), Decision::Allow);
    }

    #[test]
    fn virtualized_writes_go_to_the_virtual_store() {
        let alice = virtualized(alice());
        assert_eq!(
            check(&alice, Write, "C:\\WINDOWS\\WIN.INI"),
            Decision::Redirect("C:\\Users\\Alice\\AppData\\Local\\VirtualStore\\WINDOWS\\WIN.INI".into())
        );
        assert_eq!(
            check(&alice, Write, "C:\\Program Files\\Game\\scores.dat"),
            Decision::Redirect("C:\\Users\\Alice\\AppData\\Local\\VirtualStore\\Program Files\\Game\\scores.dat".into())
        );
        // Reads prefer the store's copy when there is one.
        let store = "C:\\Users\\Alice\\AppData\\Local\\VirtualStore\\WINDOWS\\WIN.INI";
        let exists = |p: &str| p == store;
        assert_eq!(file(&alice, Read, "C:\\WINDOWS\\WIN.INI", &exists), Decision::Redirect(store.into()));
        assert_eq!(file(&alice, Read, "C:\\WINDOWS\\SYSTEM.INI", &exists), Decision::Allow);
        // Deleting: what is in the store, not the original.
        assert_eq!(file(&alice, Delete, "C:\\WINDOWS\\WIN.INI", &exists), Decision::Redirect(store.into()));
        assert_eq!(file(&alice, Delete, "C:\\WINDOWS\\SYSTEM.INI", &exists), Decision::Deny);
        // Executables are refused, not redirected.
        assert_eq!(check(&alice, Write, "C:\\WINDOWS\\SYSTEM\\NEW.DLL"), Decision::Deny);
        assert_eq!(check(&alice, Write, "C:\\Program Files\\Game\\GAME.EXE"), Decision::Deny);
        // The kernel's files and other profiles stay out of reach.
        assert_eq!(check(&alice, Write, "C:\\WINDOWS\\system32\\config\\SAM"), Decision::Deny);
        assert_eq!(check(&alice, Write, "C:\\Users\\Bob\\x.ini"), Decision::Deny);
        // Elevated or not virtualized: no store.
        assert_eq!(virtual_store_path(&user("Alice", 1000, true, true), "C:\\WINDOWS\\WIN.INI"), None);
        assert_eq!(virtual_store_path(&self::alice(), "C:\\WINDOWS\\WIN.INI"), None);
        assert_eq!(virtual_store_path(&alice, "C:\\Users\\Alice\\x.ini"), None);
    }

    fn key(path: &str) -> Vec<String> {
        path.split('\\').map(String::from).collect()
    }

    #[test]
    fn the_machines_keys_are_read_only_without_elevation() {
        let alice = alice();
        let firewall = key("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy");
        assert_eq!(registry(&alice, RegOp::Read, &firewall), Decision::Allow);
        assert_eq!(registry(&alice, RegOp::Write, &firewall), Decision::Deny);
        assert_eq!(registry(&alice, RegOp::Write, &key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor")), Decision::Deny);
        assert_eq!(registry(&user("Alice", 1000, true, true), RegOp::Write, &firewall), Decision::Allow);
        assert_eq!(registry(&Token::legacy(), RegOp::Write, &firewall), Decision::Allow);
    }

    #[test]
    fn users_keep_to_their_own_hive() {
        let (alice, bob) = (alice(), user("Bob", 1001, false, false));
        let alices = key("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\App");
        assert_eq!(registry(&alice, RegOp::Write, &alices), Decision::Allow);
        assert_eq!(registry(&alice, RegOp::Read, &alices), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Read, &alices), Decision::Deny);
        assert_eq!(registry(&bob, RegOp::Write, &alices), Decision::Deny);
        assert_eq!(registry(&bob, RegOp::Write, &key("HKEY_USERS\\S-1-5-21-1-2-3-1001_Classes\\x")), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Read, &key("HKEY_USERS")), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Read, &key("HKEY_USERS\\.DEFAULT\\Software")), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Write, &key("HKEY_USERS\\.DEFAULT\\Software")), Decision::Deny);
    }

    #[test]
    fn virtualized_registry_writes_go_to_the_users_store() {
        let alice = virtualized(alice());
        assert_eq!(
            registry(&alice, RegOp::Write, &key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor\\App")),
            Decision::Redirect("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Classes\\VirtualStore\\MACHINE\\SOFTWARE\\Vendor\\App".into())
        );
        // Only SOFTWARE is virtualized.
        assert_eq!(registry(&alice, RegOp::Write, &key("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet")), Decision::Deny);
        assert_eq!(registry_virtual_path(&self::alice(), &key("HKEY_LOCAL_MACHINE\\SOFTWARE\\X")), None);
    }

    #[test]
    fn paths_are_normalized_before_deciding() {
        assert_eq!(components("C:\\a\\.\\b\\..\\c"), Some(vec!["A".to_string(), "C".to_string()]));
        assert_eq!(components("c:/x/y. "), Some(vec!["X".to_string(), "Y".to_string()]));
        assert_eq!(components("C:\\..\\..\\WINDOWS"), Some(vec!["WINDOWS".to_string()]));
        assert_eq!(components("D:\\x"), None);
        assert_eq!(components("\\x"), Some(vec!["X".to_string()]));
    }

    #[test]
    fn ie3s_cache_settings_open_for_writing_as_a_read() {
        let path = |p: &str| p.split('\\').map(String::from).collect::<Vec<_>>();
        let cache = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache";
        assert!(opens_for_reading_instead(&path(cache)));
        assert!(opens_for_reading_instead(&path(&format!("{cache}\\Paths\\path1"))));
        // Only that key: the rest of the machine's stays refused.
        assert!(!opens_for_reading_instead(&path("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")));
        assert!(!opens_for_reading_instead(&path("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache2")));
        // Writing there itself is still refused to a standard user.
        let bob = user("Bob", 1001, false, false);
        assert_eq!(registry(&bob, RegOp::Write, &path(cache)), Decision::Deny);
    }


    // ── A sandbox's tokens (Chromium's token levels, as Firefox uses them) ──

    fn sids(list: &[&str]) -> Vec<Sid> {
        list.iter().map(|s| Sid::parse(s).unwrap()).collect()
    }

    /// Every group of `token` made deny-only but `keep`.
    fn deny_groups_but(token: &Token, keep: &[&str]) -> Vec<Sid> {
        let keep = sids(keep);
        token.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16 && !keep.contains(sid)).collect()
    }

    /// USER_LIMITED with restricting SIDs, at low integrity (levels 3–7).
    fn limited(token: &Token) -> Token {
        let deny = deny_groups_but(token, &[sid::USERS, sid::EVERYONE, sid::INTERACTIVE]);
        let mut new = token.restricted(&deny, true, &sids(&[sid::USERS, sid::EVERYONE, sid::RESTRICTED]));
        assert!(new.set_integrity(token::LOW));
        new
    }

    /// USER_LOCKDOWN_WITH_TRAVERSE (level 9): only NULL restricting.
    fn lockdown(token: &Token) -> Token {
        let deny = deny_groups_but(token, &[]);
        let mut new = token.restricted(&deny, true, &sids(&[sid::NULL]));
        assert!(new.set_integrity(token::LOW));
        assert!(new.set_integrity(token::UNTRUSTED));
        new
    }

    #[test]
    fn a_limited_token_reads_the_system_but_not_the_profile_and_writes_nothing_medium() {
        let none = |_: &str| false;
        for token in [alice(), user("Bob", 1001, false, false), Token::legacy()] {
            let sandboxed = limited(&token);
            assert!(sandboxed.is_limited());
            // Program files and Windows: read, not written.
            assert_eq!(file(&sandboxed, Read, "C:\\Program Files\\Mozilla Firefox\\omni.ja", &none), Decision::Allow);
            assert_eq!(file(&sandboxed, List, "C:\\WINDOWS\\FONTS", &none), Decision::Allow);
            assert_eq!(file(&sandboxed, Write, "C:\\Program Files\\Mozilla Firefox\\evil.dll", &none), Decision::Deny);
            // Elsewhere on the drive: readable, but a low process does not
            // write up into medium files.
            assert_eq!(file(&sandboxed, Read, "C:\\data\\notes.txt", &none), Decision::Allow);
            assert_eq!(file(&sandboxed, Write, "C:\\data\\notes.txt", &none), Decision::Deny);
            assert_eq!(file(&token, Write, "C:\\data\\notes.txt", &none), Decision::Allow, "the user's own token still may");
        }
        // The user's own profile grants the user, not Users: a restricting
        // list without the user's SID keeps the profile shut.
        let alice = alice();
        let sandboxed = limited(&alice);
        assert_eq!(file(&alice, Read, "C:\\Users\\Alice\\Documents\\secret.txt", &none), Decision::Allow);
        assert_eq!(file(&sandboxed, Read, "C:\\Users\\Alice\\Documents\\secret.txt", &none), Decision::Deny);
        // Its low-integrity folder takes a low process's writes, if the
        // restricting SIDs are granted there (they are not: the profile).
        assert_eq!(file_label("C:\\Users\\Alice\\AppData\\LocalLow\\Mozilla\\x"), token::LOW);
        assert_eq!(file_label("C:\\Users\\Alice\\AppData\\Local\\Temp\\Low\\x"), token::LOW);
        assert_eq!(file_label("C:\\Users\\Alice\\AppData\\Local\\x"), token::MEDIUM);
    }

    #[test]
    fn a_lockdown_token_opens_nothing_itself() {
        let none = |_: &str| false;
        for token in [alice(), user("Bob", 1001, false, false), Token::legacy()] {
            let sandboxed = lockdown(&token);
            assert_eq!(sandboxed.integrity_rid(), token::UNTRUSTED);
            for path in ["C:\\Program Files\\Mozilla Firefox\\omni.ja", "C:\\WINDOWS\\FONTS\\arial.ttf", "C:\\data\\notes.txt", "D:\\x", "C:\\Users\\Public\\x"] {
                assert_eq!(file(&sandboxed, Read, path, &none), Decision::Deny, "{path}");
                assert_eq!(file(&sandboxed, Write, path, &none), Decision::Deny, "{path}");
            }
        }
    }

    #[test]
    fn a_same_access_restricted_token_keeps_the_users_access_at_low_integrity() {
        // USER_RESTRICTED_SAME_ACCESS: every SID restricting, nothing denied.
        let none = |_: &str| false;
        let alice = alice();
        let mut all: Vec<Sid> = alice.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
        all.push(alice.user.sid.clone());
        let mut same = alice.restricted(&[], false, &all);
        assert_eq!(file(&same, Read, "C:\\Users\\Alice\\Documents\\a.txt", &none), Decision::Allow);
        assert_eq!(file(&same, Write, "C:\\Users\\Alice\\Documents\\a.txt", &none), Decision::Allow);
        // Lowered: no writing up any more, but LocalLow.
        assert!(same.set_integrity(token::LOW));
        assert_eq!(file(&same, Write, "C:\\Users\\Alice\\Documents\\a.txt", &none), Decision::Deny);
        assert_eq!(file(&same, Write, "C:\\Users\\Alice\\AppData\\LocalLow\\a.txt", &none), Decision::Allow);
        assert_eq!(file(&same, Read, "C:\\Users\\Alice\\Documents\\a.txt", &none), Decision::Allow);
    }

    #[test]
    fn an_elevated_users_restricted_token_loses_the_administrators_rights() {
        let none = |_: &str| false;
        let admin = user("Root", 1002, true, true);
        assert_eq!(file(&admin, Write, "C:\\WINDOWS\\system.ini", &none), Decision::Allow);
        let deny = sids(&[sid::ADMINISTRATORS]);
        let restricted = admin.restricted(&deny, true, &[]);
        assert!(!restricted.is_member(&Sid::parse(sid::ADMINISTRATORS).unwrap()));
        assert_eq!(file(&restricted, Write, "C:\\WINDOWS\\system.ini", &none), Decision::Deny);
        assert_eq!(file(&restricted, Read, "C:\\WINDOWS\\system.ini", &none), Decision::Allow);
    }

    #[test]
    fn a_sandboxs_registry_access() {
        let key = |p: &str| p.split('\\').map(String::from).collect::<Vec<_>>();
        let alice = alice();
        let own = format!("HKEY_USERS\\{}\\Software\\Mozilla", alice.user.sid);
        let machine = key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID");
        // USER_RESTRICTED (level 8): the user's own keys grant restricted
        // code reading; the machine's grant the groups, all deny-only now
        // (Firefox has its broker read the few it needs).
        let deny = deny_groups_but(&alice, &[]);
        let mut restricted = alice.restricted(&deny, true, &sids(&[sid::RESTRICTED]));
        assert!(restricted.set_integrity(token::LOW));
        assert_eq!(registry(&restricted, RegOp::Read, &machine), Decision::Deny);
        assert_eq!(registry(&restricted, RegOp::Read, &key(&own)), Decision::Allow);
        assert_eq!(registry(&restricted, RegOp::Write, &key(&own)), Decision::Deny);
        // Lockdown (level 9): nothing.
        let locked = lockdown(&alice);
        assert_eq!(registry(&locked, RegOp::Read, &machine), Decision::Deny);
        assert_eq!(registry(&locked, RegOp::Read, &key(&own)), Decision::Deny);
        // Low integrity alone: reads, no writes.
        let mut low = alice.clone();
        assert!(low.set_integrity(token::LOW));
        assert_eq!(registry(&low, RegOp::Read, &key(&own)), Decision::Allow);
        assert_eq!(registry(&low, RegOp::Write, &key(&own)), Decision::Deny);
        assert_eq!(registry(&alice, RegOp::Write, &key(&own)), Decision::Allow);
    }
}
