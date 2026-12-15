//! The access lists programs set on objects (SetNamedSecurityInfo,
//! SetSecurityInfo, SetFileSecurity, RegSetKeySecurity, a named object's
//! SECURITY_ATTRIBUTES), kept per object, and what they say to an
//! AppContainer's access check (#421).
//!
//! Windows checks an AppContainer's (lowbox) token twice: once as its
//! user and groups, once as its package and capabilities (and ALL
//! APPLICATION PACKAGES, or for a less privileged one ALL RESTRICTED
//! APPLICATION PACKAGES). Access is granted only when both passes grant
//! every right asked for. A broker that wants its AppContainer to reach a
//! file, a key or an event adds an ACE for the package's SID or for a
//! capability's (Chromium's GrantAppContainerAccess, an installer's
//! `lpacChromeInstallFiles` grant), usually inheritable.
//!
//! What OTW keeps and uses:
//! - The DACL as the program set it, per object: GetNamedSecurityInfo and
//!   GetSecurityInfo give it back.
//! - For the second pass, the ACEs of that DACL whose trustee is a package
//!   or capability SID the token has (or one of the ALL APPLICATION
//!   PACKAGES groups it is one of): on the object itself, and inheritable
//!   ones (OBJECT_INHERIT or CONTAINER_INHERIT) on the folders or keys
//!   above it, nearest first, up to one whose DACL was set protected
//!   (PROTECTED_DACL_SECURITY_INFORMATION). A denying ACE that names an
//!   asked-for right denies; allowing ACEs that together cover what was
//!   asked grant. A NULL DACL set on the object grants everyone
//!   everything, AppContainers too.
//! - The first pass stays OTW's own (`access`): the access lists Windows
//!   puts on its folders and keys, by place. The ACEs a program sets for
//!   users and groups are not used: OTW gives programs a NULL DACL when
//!   they ask for an object's (it keeps none of the default ones), so a
//!   DACL they build from it and set back lacks the defaults and, taken
//!   whole, would lock out the user.
//! - Named kernel objects are the exception (#438): each gets the DACL
//!   Windows gives it when it is made (`named_object_dacl`, or the one
//!   its SECURITY_ATTRIBUTES give), and any token but a sandbox's is held
//!   to it, and to the object's mandatory label (`kernel_access`).
//!
//! Capabilities: a capability gates what grants it. Any capability a
//! program grants on a file, a key or a named object (`lpacMedia`,
//! `lpacCryptoServices`, `mediaFoundationCdmFiles`…) is honoured here.
//! Beyond the access lists, what Windows ties to a capability is the
//! security of a service's RPC endpoint, and OTW runs no services that a
//! process reaches over RPC:
//! - `lpacCom` (COM's activation service, RPCSS): gated where OTW makes
//!   the decision, an out-of-process activation (`com::refused`).
//! - `lpacCryptoServices` (the CNG key isolation service, DPAPI in LSA):
//!   OTW has neither CryptProtectData nor NCrypt's key storage; its
//!   CryptoAPI and BCrypt work in the process, as Windows' do, so there is
//!   no call to gate.
//! - `lpacMedia` (the media services' endpoints): OTW has no protected
//!   media path, PlayReady or Media Foundation service process; its media
//!   and audio work in the process, so there is nothing to gate yet.
//!
//! What OTW does not keep: the DACLs on the drive or in the registry's
//! file. They are in memory, for as long as OTW runs (Windows keeps them
//! with the file and the key); a broker sets them each time it starts its
//! AppContainer (Firefox's, Chromium's), so that is what programs meet.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

use super::acl::{self, Ace, ACCESS_ALLOWED, ACCESS_DENIED};
use super::sid::{self, Sid};
use super::token::Token;

/// An object an access list is set on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Object {
    /// A file or folder: its full path's parts, the drive (`C:`) first,
    /// upper case (see [`file`]).
    File(Vec<String>),
    /// A registry key: its path's parts, the root spelled out
    /// (`HKEY_LOCAL_MACHINE`), upper case (see [`key`]).
    Key(Vec<String>),
    /// A kernel object (an event, a mutex, a semaphore, a section), by
    /// its id in `kobj`.
    Kernel(u64),
}

impl Object {
    /// The object and the folders or keys above it, nearest first (a
    /// kernel object has none: it inherits nothing here).
    fn chain(&self) -> Vec<Object> {
        match self {
            Object::File(parts) => (1..=parts.len()).rev().map(|n| Object::File(parts[..n].to_vec())).collect(),
            Object::Key(parts) => (1..=parts.len()).rev().map(|n| Object::Key(parts[..n].to_vec())).collect(),
            Object::Kernel(_) => vec![self.clone()],
        }
    }
}

/// A file's or folder's object: `path` (a full guest path, `C:\…`, `/`
/// or `\`, with `.` and `..` resolved, what Windows ignores at the end of
/// a name dropped), or None for one that is not on a drive.
pub fn file(path: &str) -> Option<Object> {
    let text = path.replace('/', "\\");
    let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
    let (drive, rest) = match text.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => (format!("{}:", letter.to_ascii_uppercase() as char), &text[2..]),
        // A path from the root of the current drive: C:.
        [b'\\', ..] => ("C:".to_string(), text),
        _ => return None,
    };
    let mut parts = vec![drive];
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > 1 {
                    parts.pop();
                }
            }
            part => {
                let trimmed = part.trim_end_matches(['.', ' ']);
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_ascii_uppercase());
                }
            }
        }
    }
    Some(Object::File(parts))
}

/// A registry key's object: `path`'s parts, the root spelled out.
pub fn key(path: &[String]) -> Object {
    Object::Key(path.iter().filter(|p| !p.is_empty()).map(|p| p.to_ascii_uppercase()).collect())
}

/// A registry key's object from the name SetNamedSecurityInfo takes
/// (SE_REGISTRY_KEY): `MACHINE\…`, `USERS\…`, `CURRENT_USER\…` (the
/// user of `token`), `CLASSES_ROOT\…` (the machine's classes), or a root
/// spelled out (`HKEY_LOCAL_MACHINE\…`).
pub fn named_key(token: &Token, name: &str) -> Option<Object> {
    let parts: Vec<String> = name.split('\\').filter(|p| !p.is_empty()).map(String::from).collect();
    let (root, rest) = parts.split_first()?;
    let mut path: Vec<String> = match root.to_ascii_uppercase().as_str() {
        "MACHINE" | "HKEY_LOCAL_MACHINE" | "HKLM" => vec!["HKEY_LOCAL_MACHINE".into()],
        "USERS" | "HKEY_USERS" | "HKU" => vec!["HKEY_USERS".into()],
        "CURRENT_USER" | "HKEY_CURRENT_USER" | "HKCU" => token.hkcu(),
        "CLASSES_ROOT" | "HKEY_CLASSES_ROOT" | "HKCR" => ["HKEY_LOCAL_MACHINE", "SOFTWARE", "Classes"].map(String::from).to_vec(),
        _ => return None,
    };
    path.extend(rest.iter().cloned());
    Some(key(&path))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stored {
    /// The DACL as set (None: a NULL DACL, open to everyone).
    dacl: Option<Vec<u8>>,
    /// Set with PROTECTED_DACL_SECURITY_INFORMATION: nothing inherited
    /// from above.
    protected: bool,
}

fn stored() -> MutexGuard<'static, HashMap<Object, Stored>> {
    static STORED: OnceLock<Mutex<HashMap<Object, Stored>>> = OnceLock::new();
    STORED.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// ERROR_INVALID_ACL.
const INVALID_ACL: u32 = 1336;

/// Set `object`'s DACL (`None`: a NULL DACL), protected from inheritance
/// or not. Err(ERROR_INVALID_ACL) for one that does not parse.
pub fn set(object: Object, dacl: Option<&[u8]>, protected: bool) -> Result<(), u32> {
    if let Some(dacl) = dacl {
        acl::parse(dacl).map_err(|_| INVALID_ACL)?;
    }
    if trace() {
        let aces = dacl.and_then(|d| acl::parse(d).ok()).unwrap_or_default();
        let entries: Vec<String> = aces
            .iter()
            .map(|a| format!("{}{} {:#x}", if a.kind == ACCESS_DENIED { "deny " } else { "" }, a.sid.as_ref().map_or_else(|| "?".into(), |s| describe(s)), a.mask))
            .collect();
        eprintln!("[access] DACL set on {object:?}{}: {}", if protected { " (protected)" } else { "" }, if dacl.is_none() { "NULL".to_string() } else { entries.join(", ") });
    }
    stored().insert(object, Stored { dacl: dacl.map(<[u8]>::to_vec), protected });
    Ok(())
}

/// The DACL set on `object`: None if none was, Some(None) for a NULL one.
pub fn dacl(object: &Object) -> Option<Option<Vec<u8>>> {
    stored().get(object).map(|s| s.dacl.clone())
}

/// Forget `object`'s DACL (it is gone).
pub fn forget(object: &Object) {
    stored().remove(object);
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_ACCESS").is_some()
}

/// A SID for the trace: a capability by its name when it is one of the
/// well-known ones OTW derives.
fn describe(sid: &Sid) -> String {
    let text = sid.to_string();
    for name in CAPABILITY_NAMES {
        if super::sid::capability(name).0 == *sid {
            return format!("{text} ({name})");
        }
    }
    text
}

/// Capabilities named in traces.
const CAPABILITY_NAMES: &[&str] = &[
    "lpacChromeInstallFiles",
    "lpacFirefoxInstallFiles",
    "lpacDeviceAccess",
    "lpacCom",
    "lpacCryptoServices",
    "lpacMedia",
    "lpacIdentityServices",
    "lpacPnPNotifications",
    "lpacServicesManagement",
    "lpacSessionManagement",
    "lpacAppExperience",
    "lpacInstrumentation",
    "lpacEnterprisePolicyChangeNotifications",
    "mediaFoundationCdmFiles",
    "lpacMediaFoundationCdmData",
    "registryRead",
];

/// How an object's generic rights map to its specific ones
/// (GENERIC_MAPPING): read, write, execute, all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub read: u32,
    pub write: u32,
    pub execute: u32,
    pub all: u32,
}

/// Files and folders (FILE_GENERIC_READ, …, FILE_ALL_ACCESS).
pub const FILE_MAPPING: Mapping = Mapping { read: 0x0012_0089, write: 0x0012_0116, execute: 0x0012_00A0, all: 0x001F_01FF };
/// Registry keys (KEY_READ, KEY_WRITE, KEY_EXECUTE, KEY_ALL_ACCESS).
pub const KEY_MAPPING: Mapping = Mapping { read: 0x0002_0019, write: 0x0002_0006, execute: 0x0002_0019, all: 0x000F_003F };
/// Events, mutexes, semaphores and sections: query, modify, wait, all.
pub const KERNEL_MAPPING: Mapping = Mapping { read: 0x0002_0001, write: 0x0002_0002, execute: 0x0010_0000, all: 0x001F_FFFF };

impl Mapping {
    /// `mask` with its generic rights made specific.
    pub fn map(&self, mask: u32) -> u32 {
        let mut out = mask & 0x0FFF_FFFF;
        for (bit, rights) in [(0x8000_0000, self.read), (0x4000_0000, self.write), (0x2000_0000, self.execute), (0x1000_0000, self.all)] {
            if mask & bit != 0 {
                out |= rights;
            }
        }
        out
    }
}

/// ACE flags.
const OBJECT_INHERIT: u8 = 0x01;
const CONTAINER_INHERIT: u8 = 0x02;
const NO_PROPAGATE_INHERIT: u8 = 0x04;
const INHERIT_ONLY: u8 = 0x08;

/// The SIDs of `token` the second (package) pass looks for: its package,
/// its capabilities, and the ALL APPLICATION PACKAGES groups it is one
/// of. None for a token in no AppContainer.
fn package_sids(token: &Token) -> Option<Vec<Sid>> {
    let app_container = token.limits.app_container.as_ref()?;
    let mut sids = vec![app_container.package.clone()];
    sids.extend(app_container.capabilities.iter().cloned());
    sids.extend(Sid::parse(sid::ALL_RESTRICTED_APP_PACKAGES));
    if !app_container.lpac {
        sids.extend(Sid::parse(sid::ALL_APP_PACKAGES));
    }
    Some(sids)
}

/// What the access lists set on `object` (and inherited from above it)
/// say to `token`'s package pass for `desired` (specific rights, mapped
/// with `mapping`): Some(true) granted, Some(false) denied, None nothing
/// either way (no ACE for its package, its capabilities or its groups
/// covers what was asked: the places' own access lists decide). Always
/// None for a token in no AppContainer.
pub fn package_verdict(token: &Token, object: &Object, desired: u32, mapping: Mapping) -> Option<bool> {
    let ours = package_sids(token)?;
    let store = stored();
    let mut left = desired;
    for (distance, link) in object.chain().iter().enumerate() {
        let Some(entry) = store.get(link) else {
            continue;
        };
        let Some(dacl) = &entry.dacl else {
            // A NULL DACL on the object itself: open to everyone. Above,
            // it hands nothing down.
            if distance == 0 {
                return Some(true);
            }
            if entry.protected {
                break;
            }
            continue;
        };
        for ace in acl::parse(dacl).unwrap_or_default() {
            let applies = if distance == 0 {
                ace.flags & INHERIT_ONLY == 0
            } else {
                ace.flags & (OBJECT_INHERIT | CONTAINER_INHERIT) != 0 && (ace.flags & NO_PROPAGATE_INHERIT == 0 || distance == 1)
            };
            if !applies || !ace.sid.as_ref().is_some_and(|s| ours.contains(s)) {
                continue;
            }
            let mask = mapping.map(ace.mask);
            match ace.kind {
                ACCESS_DENIED if mask & left != 0 => return Some(false),
                ACCESS_ALLOWED => {
                    left &= !mask;
                    if left == 0 {
                        return Some(true);
                    }
                }
                _ => {}
            }
        }
        if entry.protected {
            break;
        }
    }
    None
}

/// The DACL a lowbox token gives what its process makes without a
/// descriptor of its own (its default DACL): its user, the system and its
/// package, fully.
pub fn lowbox_default_dacl(token: &Token) -> Option<Vec<u8>> {
    let package = token.limits.app_container.as_ref()?.package.clone();
    let system = Sid::parse(sid::LOCAL_SYSTEM)?;
    Some(acl::build(&[
        Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, token.user.sid.clone()),
        Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, system),
        Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, package),
    ]))
}

/// Events and waitable timers (EVENT_QUERY_STATE, EVENT_MODIFY_STATE,
/// SYNCHRONIZE, EVENT_ALL_ACCESS; each with the standard rights).
pub const EVENT_MAPPING: Mapping = Mapping { read: 0x0002_0001, write: 0x0002_0002, execute: 0x0012_0000, all: 0x001F_0003 };
/// Mutexes: MUTANT_QUERY_STATE (MUTEX_MODIFY_STATE is the same bit: no
/// write right of their own), SYNCHRONIZE, MUTANT_ALL_ACCESS.
pub const MUTANT_MAPPING: Mapping = Mapping { read: 0x0002_0001, write: 0x0002_0000, execute: 0x0012_0000, all: 0x001F_0001 };
/// Semaphores: as events.
pub const SEMAPHORE_MAPPING: Mapping = EVENT_MAPPING;
/// Sections: SECTION_QUERY and SECTION_MAP_READ, SECTION_MAP_WRITE,
/// SECTION_MAP_EXECUTE, SECTION_ALL_ACCESS (FILE_MAP_* are the same bits).
pub const SECTION_MAPPING: Mapping = Mapping { read: 0x0002_0005, write: 0x0002_0002, execute: 0x0002_0008, all: 0x000F_001F };

/// The logon SID of the session's interactive logon (`S-1-5-5-0-n`): the
/// logged-on user's processes hold it, elevated or not (a UAC split
/// token's two halves share their logon session), and the session's
/// object directory (`\Sessions\<n>\BaseNamedObjects`) grants it full
/// access to everything made there (#438).
pub fn logon_sid() -> Sid {
    Sid::new(5, &[5, 0, 0x0001_0438])
}

/// Whether `token` holds the session's logon SID (enabled).
fn in_logon_session(token: &Token) -> bool {
    !token.separate_logon && !token.limits.deny_only.contains(&logon_sid())
}

/// The owner a new object of `token`'s gets (its TokenOwner on Windows):
/// an elevated administrator's objects are the Administrators group's,
/// LocalSystem's its own, anyone else's the user's.
pub fn default_owner(token: &Token) -> Sid {
    let system = Sid::parse(sid::LOCAL_SYSTEM).expect("well-known SIDs parse");
    if token.user.sid == system {
        system
    } else if token.is_admin() {
        Sid::parse(sid::ADMINISTRATORS).expect("well-known SIDs parse")
    } else {
        token.user.sid.clone()
    }
}

/// The DACL Windows gives a named event, mutex, semaphore, timer or
/// section that `token`'s process makes without a descriptor (`mapping`:
/// the kind's rights). What real Windows (the windows-latest CI runner) gave them (#438,
/// scripts/windows-oracle/namedsec.c):
/// - In the session's namespace (no prefix, `Local\`): what the session's
///   `BaseNamedObjects` directory hands down (`(A;OICIIO;GA;;;SY)
///   (A;OICIIO;GA;;;CO)(A;OICIIO;GA;;;<logon SID>)`), not the token's
///   default DACL: SYSTEM, the creator's owner and the session's logon
///   SID, all access. So the logged-on user's unelevated processes open
///   what their elevated ones made, fully.
/// - In `Global\` (`\BaseNamedObjects` hands nothing down): the token's
///   default DACL, generic rights made the kind's. An elevated
///   administrator's: Administrators and SYSTEM all, the logon SID read
///   and wait (GENERIC_READ|GENERIC_EXECUTE); a standard or filtered
///   token's: its user and SYSTEM all, the logon SID read and wait;
///   LocalSystem's: SYSTEM all, Administrators read and wait. One set
///   with SetTokenInformation(TokenDefaultDacl) is used as set.
pub fn named_object_dacl(token: &Token, global: bool, mapping: Mapping) -> Vec<u8> {
    let parse = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
    let system = parse(sid::LOCAL_SYSTEM);
    let allow = |mask: u32, sid: Sid| Ace::new(ACCESS_ALLOWED, 0, mask, sid);
    if !global {
        return acl::build(&[allow(mapping.all, system), allow(mapping.all, default_owner(token)), allow(mapping.all, logon_sid())]);
    }
    if let Some(aces) = token.limits.default_dacl.as_deref().and_then(|dacl| acl::parse(dacl).ok()) {
        let mapped: Vec<Ace> = aces
            .into_iter()
            .map(|mut ace| {
                if ace.kind <= ACCESS_DENIED {
                    ace.mask = mapping.map(ace.mask);
                }
                ace
            })
            .collect();
        return acl::build(&mapped);
    }
    let read = mapping.read | mapping.execute;
    let owner = default_owner(token);
    if owner == system {
        return acl::build(&[allow(mapping.all, system), allow(read, parse(sid::ADMINISTRATORS))]);
    }
    let first = if token.is_admin() { parse(sid::ADMINISTRATORS) } else { token.user.sid.clone() };
    acl::build(&[allow(mapping.all, first), allow(mapping.all, system), allow(read, logon_sid())])
}

/// A mandatory label: the integrity level's RID and its policy
/// (SYSTEM_MANDATORY_LABEL_NO_WRITE_UP 1, NO_READ_UP 2, NO_EXECUTE_UP 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label {
    pub rid: u32,
    pub policy: u32,
}

/// SYSTEM_MANDATORY_LABEL_ACE_TYPE.
pub const MANDATORY_LABEL: u8 = 0x11;

/// The mandatory label in a SACL, if it has one (its first label ACE:
/// mask the policy, then the `S-1-16-<rid>` SID).
pub fn label_of(sacl: &[u8]) -> Option<Label> {
    acl::parse(sacl).ok()?.into_iter().find_map(|ace| {
        if ace.kind != MANDATORY_LABEL || ace.body.len() < 12 {
            return None;
        }
        let policy = u32::from_le_bytes(ace.body[..4].try_into().ok()?);
        let sid = Sid::from_bytes(&ace.body[4..])?;
        let text = sid.to_string();
        let rid = text.strip_prefix("S-1-16-")?.parse().ok()?;
        Some(Label { rid, policy })
    })
}

fn labels() -> MutexGuard<'static, HashMap<Object, Label>> {
    static LABELS: OnceLock<Mutex<HashMap<Object, Label>>> = OnceLock::new();
    LABELS.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Give `object` a mandatory label (from its creator's descriptor). An
/// object with none is Medium, and Windows gives none to what a process
/// at Medium or above makes without one: an elevated process's objects
/// are not High (#438).
pub fn set_label(object: Object, label: Label) {
    labels().insert(object, label);
}

/// `object`'s mandatory label, if it was given one.
pub fn label(object: &Object) -> Option<Label> {
    labels().get(object).copied()
}

/// MAXIMUM_ALLOWED.
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
/// The standard rights the no-write-up policy takes: DELETE, WRITE_DAC,
/// WRITE_OWNER.
const STANDARD_WRITE: u32 = 0x000D_0000;
/// READ_CONTROL and SYNCHRONIZE: no policy takes them.
const UNLABELLED: u32 = 0x0012_0000;

/// Whether `token` may have `desired` (generic or specific rights,
/// `mapping` the kind's) to the named kernel `object`, as Windows' access
/// check holds a token in no AppContainer and with no restricting SIDs
/// (#438):
/// - the object's mandatory label, if it has one above the token's
///   integrity level, takes the write rights (no-write-up) and the read
///   rights (no-read-up) its policy names;
/// - its DACL: a NULL one grants everything; else its entries in order,
///   a denying one for any of the token's SIDs (deny-only ones too) that
///   names a right still asked for denies, the allowing ones for its
///   enabled SIDs (the user's, its groups', the session's logon SID) must
///   cover every right asked. MAXIMUM_ALLOWED: any right granted.
///
/// An object with no DACL stored here (made before, or not by name) is
/// open to all.
pub fn kernel_access(token: &Token, object: &Object, desired: u32, mapping: Mapping) -> bool {
    let maximum = desired & MAXIMUM_ALLOWED != 0;
    let wanted = mapping.map(desired & !MAXIMUM_ALLOWED);
    if let Some(label) = label(object) {
        if token.integrity_rid() < label.rid {
            let mut taken = 0;
            if label.policy & 1 != 0 {
                taken |= (mapping.write | STANDARD_WRITE) & !UNLABELLED;
            }
            if label.policy & 2 != 0 {
                taken |= mapping.read & !UNLABELLED;
            }
            if wanted & taken != 0 {
                return false;
            }
        }
    }
    let Some(dacl) = stored().get(object).map(|s| s.dacl.clone()) else {
        return true;
    };
    let Some(dacl) = dacl else {
        return true;
    };
    let Ok(aces) = acl::parse(&dacl) else {
        return false;
    };
    let mut granting = token.granting_sids();
    if in_logon_session(token) {
        granting.push(logon_sid());
    }
    let mut denying = granting.clone();
    denying.extend(token.groups().into_iter().filter(|(_, a)| a & super::token::GROUP_USE_FOR_DENY_ONLY != 0).map(|(sid, _)| sid));
    denying.extend(token.limits.deny_only.iter().cloned());
    let mut granted = 0;
    for ace in &aces {
        let Some(sid) = &ace.sid else { continue };
        if ace.flags & INHERIT_ONLY != 0 {
            continue;
        }
        let mask = mapping.map(ace.mask);
        match ace.kind {
            ACCESS_DENIED if denying.contains(sid) => {
                if mask & wanted & !granted != 0 {
                    return false;
                }
            }
            ACCESS_ALLOWED if granting.contains(sid) => {
                granted |= mask;
                if !maximum && wanted & !granted == 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    if maximum {
        return granted != 0 && wanted & !granted == 0;
    }
    wanted & !granted == 0
}

/// Whether `token` holds the capability `name` (an AppContainer's).
pub fn has_capability(token: &Token, name: &str) -> bool {
    token.limits.app_container.as_ref().is_some_and(|ac| ac.capabilities.contains(&super::sid::capability(name).0))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::token::AppContainer;

    fn alice() -> Token {
        Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false)
    }

    fn lowbox(moniker: &str, capabilities: &[&str], lpac: bool) -> Token {
        alice().lowbox(AppContainer {
            package: sid::app_container(moniker),
            capabilities: capabilities.iter().map(|c| sid::capability(c).0).collect(),
            lpac,
        })
    }

    fn grant(kind: u8, flags: u8, mask: u32, sid: Sid) -> Ace {
        Ace::new(kind, flags, mask, sid)
    }

    #[test]
    fn paths_and_keys_name_their_objects() {
        assert_eq!(file("c:/Program Files/./Mozilla Firefox/../X. "), Some(Object::File(vec!["C:".into(), "PROGRAM FILES".into(), "X".into()])));
        assert_eq!(file("\\\\?\\D:\\a"), Some(Object::File(vec!["D:".into(), "A".into()])));
        assert_eq!(file("\\Windows"), file("C:\\WINDOWS"));
        assert_eq!(file("relative\\x"), None);
        let token = alice();
        let split = |p: &str| p.split('\\').map(String::from).collect::<Vec<_>>();
        assert_eq!(named_key(&token, "MACHINE\\Software\\Mozilla"), Some(key(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\MOZILLA"))));
        assert_eq!(named_key(&token, "CURRENT_USER\\Software"), Some(key(&split("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software"))));
        assert_eq!(named_key(&token, "CLASSES_ROOT\\CLSID"), Some(key(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID"))));
        assert_eq!(named_key(&token, "NOWHERE\\x"), None);
    }

    #[test]
    fn generic_rights_map_to_the_objects_own() {
        assert_eq!(FILE_MAPPING.map(0x8000_0000), 0x0012_0089);
        assert_eq!(FILE_MAPPING.map(0xA000_0000), 0x0012_00A9);
        assert_eq!(KEY_MAPPING.map(0x1000_0000), 0x000F_003F);
        assert_eq!(KEY_MAPPING.map(0x1), 0x1);
    }

    #[test]
    fn a_package_grant_on_a_folder_is_inherited_below_it() {
        let cdm = lowbox("otw.421.inherit", &[], true);
        let folder = file("C:\\Data421\\Cdm").unwrap();
        let inside = file("C:\\Data421\\Cdm\\sub\\x.bin").unwrap();
        let package = cdm.limits.app_container.as_ref().unwrap().package.clone();
        // Before: nothing set, nothing said.
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), None);
        // GENERIC_READ|GENERIC_EXECUTE, inherited by folders and files.
        set(folder.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 3, 0xA000_0000, package.clone())])), false).unwrap();
        assert_eq!(package_verdict(&cdm, &folder, 0x1, FILE_MAPPING), Some(true));
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), Some(true));
        // Writing is not granted: nothing said, the place decides.
        assert_eq!(package_verdict(&cdm, &inside, 0x2, FILE_MAPPING), None);
        // Another package's token, or the user's own: nothing.
        assert_eq!(package_verdict(&lowbox("otw.421.other", &[], true), &inside, 0x1, FILE_MAPPING), None);
        assert_eq!(package_verdict(&alice(), &inside, 0x1, FILE_MAPPING), None);
        // Not inheritable: the folder only.
        set(folder.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 0, 0xA000_0000, package.clone())])), false).unwrap();
        assert_eq!(package_verdict(&cdm, &folder, 0x1, FILE_MAPPING), Some(true));
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), None);
        // Inherit-only: below, not the folder itself; no-propagate: one level.
        set(folder.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 0x0B, 0x1, package.clone())])), false).unwrap();
        assert_eq!(package_verdict(&cdm, &folder, 0x1, FILE_MAPPING), None);
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), Some(true));
        set(folder.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 0x07, 0x1, package.clone())])), false).unwrap();
        assert_eq!(package_verdict(&cdm, &file("C:\\Data421\\Cdm\\x.bin").unwrap(), 0x1, FILE_MAPPING), Some(true));
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), None, "two levels down");
        // A protected DACL below stops what comes from above.
        set(folder.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 3, 0x1, package.clone())])), false).unwrap();
        set(file("C:\\Data421\\Cdm\\sub").unwrap(), Some(&acl::build(&[])), true).unwrap();
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), None);
        forget(&file("C:\\Data421\\Cdm\\sub").unwrap());
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), Some(true));
        forget(&folder);
    }

    #[test]
    fn capabilities_and_package_groups_grant_and_denials_win() {
        let key_of = |p: &str| key(&p.split('\\').map(String::from).collect::<Vec<_>>());
        let media = key_of("HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW421\\Media");
        let (lpac_media, _) = sid::capability("lpacMedia");
        set(media.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 2, 0x8000_0000, lpac_media)])), false).unwrap();
        let with = lowbox("otw.421.caps", &["lpacMedia"], true);
        let without = lowbox("otw.421.caps", &["lpacCom"], true);
        let below = key_of("HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW421\\Media\\Codecs");
        assert_eq!(package_verdict(&with, &below, 0x1, KEY_MAPPING), Some(true));
        assert_eq!(package_verdict(&without, &below, 0x1, KEY_MAPPING), None);
        // ALL APPLICATION PACKAGES: every AppContainer but a less privileged one.
        let all = key_of("HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW421\\All");
        set(all.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 0, 0x2_0019, Sid::parse(sid::ALL_APP_PACKAGES).unwrap())])), false).unwrap();
        assert_eq!(package_verdict(&lowbox("otw.421.caps", &[], false), &all, 0x1, KEY_MAPPING), Some(true));
        assert_eq!(package_verdict(&lowbox("otw.421.caps", &[], true), &all, 0x1, KEY_MAPPING), None);
        // A denial for the package names a right asked for: denied, even
        // with a capability's grant after it.
        let package = with.limits.app_container.as_ref().unwrap().package.clone();
        set(
            media.clone(),
            Some(&acl::build(&[grant(ACCESS_DENIED, 2, 0x2, package), grant(ACCESS_ALLOWED, 2, 0x1000_0000, sid::capability("lpacMedia").0)])),
            false,
        )
        .unwrap();
        assert_eq!(package_verdict(&with, &below, 0x2, KEY_MAPPING), Some(false));
        assert_eq!(package_verdict(&with, &below, 0x1, KEY_MAPPING), Some(true));
        // A NULL DACL on the object: open.
        set(all.clone(), None, false).unwrap();
        assert_eq!(package_verdict(&lowbox("otw.421.caps", &[], true), &all, 0x2, KEY_MAPPING), Some(true));
        assert_eq!(dacl(&all), Some(None));
        forget(&all);
        forget(&media);
        assert_eq!(dacl(&all), None);
        // Bad ACLs are refused.
        assert_eq!(set(media, Some(&[9, 0, 8, 0, 0, 0, 0, 0]), false), Err(INVALID_ACL));
    }

    fn admin(elevated: bool) -> Token {
        Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", elevated)
    }

    #[test]
    fn named_objects_get_the_dacls_windows_gives_them() {
        // #438, as the windows-latest runner showed (namedsec.c): the
        // session's namespace hands down SYSTEM, CREATOR OWNER and the
        // logon SID; Global\ takes the creator's default DACL.
        let sddl = |dacl: &[u8]| -> Vec<(u8, u32, String)> {
            acl::parse(dacl).unwrap().into_iter().map(|a| (a.kind, a.mask, a.sid.unwrap().to_string())).collect()
        };
        let logon = logon_sid().to_string();
        let system = "S-1-5-18".to_string();
        let admins = "S-1-5-32-544".to_string();
        let user = "S-1-5-21-1-2-3-1000".to_string();
        assert_eq!(
            sddl(&named_object_dacl(&admin(true), false, EVENT_MAPPING)),
            vec![(0, 0x1F_0003, system.clone()), (0, 0x1F_0003, admins.clone()), (0, 0x1F_0003, logon.clone())]
        );
        assert_eq!(
            sddl(&named_object_dacl(&admin(false), false, SECTION_MAPPING)),
            vec![(0, 0xF_001F, system.clone()), (0, 0xF_001F, user.clone()), (0, 0xF_001F, logon.clone())]
        );
        // Global: (A;;GA;;;BA)(A;;GA;;;SY)(A;;GXGR;;;<logon>), mapped:
        // 0x120001 for an event, CCLCSWRC (0x2000D) for a section.
        assert_eq!(
            sddl(&named_object_dacl(&admin(true), true, EVENT_MAPPING)),
            vec![(0, 0x1F_0003, admins.clone()), (0, 0x1F_0003, system.clone()), (0, 0x12_0001, logon.clone())]
        );
        assert_eq!(
            sddl(&named_object_dacl(&admin(false), true, SECTION_MAPPING)),
            vec![(0, 0xF_001F, user.clone()), (0, 0xF_001F, system.clone()), (0, 0x2_000D, logon.clone())]
        );
        // A default DACL set on the token is used as set, generic rights mapped.
        let mut custom = admin(false);
        custom.limits.default_dacl = Some(acl::build(&[Ace::new(ACCESS_ALLOWED, 0, 0x8000_0000, Sid::parse("S-1-1-0").unwrap())]));
        assert_eq!(sddl(&named_object_dacl(&custom, true, MUTANT_MAPPING)), vec![(0, 0x2_0001, "S-1-1-0".to_string())]);
        assert_eq!(default_owner(&admin(true)).to_string(), admins);
        assert_eq!(default_owner(&admin(false)).to_string(), user);
    }

    #[test]
    fn the_access_check_holds_deny_only_groups_the_logon_sid_and_labels() {
        let object = Object::Kernel(u64::MAX - 438);
        let (high, medium) = (admin(true), admin(false));
        // Nothing stored: open.
        assert!(kernel_access(&medium, &object, 0x1F_0003, EVENT_MAPPING));
        set(object.clone(), Some(&named_object_dacl(&high, true, EVENT_MAPPING)), false).unwrap();
        assert!(kernel_access(&high, &object, 0x1F_0003, EVENT_MAPPING));
        assert!(kernel_access(&medium, &object, 0x10_0000, EVENT_MAPPING), "the logon SID: wait");
        assert!(!kernel_access(&medium, &object, 0x2, EVENT_MAPPING), "Administrators is deny-only");
        assert!(kernel_access(&medium, &object, 0x0200_0000, EVENT_MAPPING), "MAXIMUM_ALLOWED: what is granted");
        let mut elsewhere = medium.clone();
        elsewhere.separate_logon = true;
        assert!(!kernel_access(&elsewhere, &object, 0x10_0000, EVENT_MAPPING), "another logon session");
        // A denial for Administrators denies the unelevated half too.
        let admins = Sid::parse(sid::ADMINISTRATORS).unwrap();
        set(
            object.clone(),
            Some(&acl::build(&[Ace::new(ACCESS_DENIED, 0, 0x2, admins), Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())])),
            false,
        )
        .unwrap();
        assert!(!kernel_access(&medium, &object, 0x2, EVENT_MAPPING));
        assert!(kernel_access(&medium, &object, 0x10_0000, EVENT_MAPPING));
        // A NULL DACL: all; a High no-write-up label still takes writing.
        set(object.clone(), None, false).unwrap();
        assert!(kernel_access(&medium, &object, 0x1F_0003, EVENT_MAPPING));
        set_label(object.clone(), Label { rid: 0x3000, policy: 1 });
        assert!(!kernel_access(&medium, &object, 0x2, EVENT_MAPPING));
        assert!(!kernel_access(&medium, &object, 0x4_0000, EVENT_MAPPING), "WRITE_DAC");
        assert!(kernel_access(&medium, &object, 0x12_0001, EVENT_MAPPING), "query, wait, read control");
        assert!(kernel_access(&high, &object, 0x1F_0003, EVENT_MAPPING));
        labels().remove(&object);
        forget(&object);
    }

    #[test]
    fn what_the_unelevated_get_matches_windows() {
        // The windows-latest runner's answers (scripts/windows-oracle/
        // namedsec.c, testdata/namedsec-windows.txt): for each object the
        // elevated side made, with each descriptor, whether a filtered
        // token of the same logon, one without the logon SID and another
        // logon's could open it for all access, for reading or waiting,
        // for modifying, and CreateX it. OTW must answer the same.
        let windows = include_str!("testdata/namedsec-windows.txt");
        let high = admin(true);
        let same = admin(false);
        let mut no_logon = admin(false);
        no_logon.limits.deny_only.push(logon_sid());
        let mut other = Token::user("Other", Sid::new(5, &[21, 1, 2, 3, 1003]), true, "C:\\Users\\Other", false);
        other.separate_logon = true;
        let everyone = || acl::build(&[Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())]);
        let mut checked = 0;
        for (tag, token) in [("filtered-same-logon", &same), ("filtered-no-logon-sid", &no_logon), ("other-admin-filtered", &other)] {
            let start = windows.find(&format!("the elevated side's objects, as {tag}:")).expect(tag);
            let block = &windows[start..];
            let block = &block[..block.find("its own objects").unwrap()];
            let mut lines = block.lines().skip(1).peekable();
            while let Some(line) = lines.next() {
                let name = line.trim().trim_end_matches(':');
                let rest = name.trim_start_matches("Global\\").strip_prefix("otw438_elev_").unwrap();
                let (kind, variant) = rest.split_once('_').unwrap();
                let (mapping, rights) = match kind {
                    "event" => (EVENT_MAPPING, [0x1F_0003, 0x10_0000, 0x2]),
                    "mutex" => (MUTANT_MAPPING, [0x1F_0001, 0x10_0000, 0x1]),
                    "semaphore" => (SEMAPHORE_MAPPING, [0x1F_0003, 0x10_0000, 0x2]),
                    _ => (SECTION_MAPPING, [0xF_001F, 0x4, 0x2]),
                };
                let object = Object::Kernel(u64::MAX - 4380 - checked);
                let (dacl, label) = match variant {
                    "nosa" => (Some(named_object_dacl(&high, false, mapping)), None),
                    "global-nosa" => (Some(named_object_dacl(&high, true, mapping)), None),
                    "everyone" => (Some(everyone()), None),
                    "nulldacl" => (None, None),
                    "everyone-hi" => (Some(everyone()), Some(Label { rid: 0x3000, policy: 1 })),
                    "everyone-hi-nr" => (Some(everyone()), Some(Label { rid: 0x3000, policy: 3 })),
                    other => panic!("{other}"),
                };
                set(object.clone(), dacl.as_deref(), false).unwrap();
                if let Some(label) = label {
                    set_label(object.clone(), label);
                }
                for desired in [rights[0], rights[1], rights[2], rights[0]] {
                    let answer = lines.next().unwrap();
                    let ok = answer.contains(": ok");
                    assert_eq!(kernel_access(token, &object, desired, mapping), ok, "{tag}: {name}: {answer}");
                }
                labels().remove(&object);
                forget(&object);
                checked += 1;
            }
        }
        assert_eq!(checked, 3 * 6 * 4);
    }

    #[test]
    fn a_label_is_read_from_a_sacl() {
        let mut body = 3u32.to_le_bytes().to_vec();
        body.extend_from_slice(&Sid::new(16, &[0x3000]).to_bytes());
        let sacl = acl::build(&[Ace { kind: MANDATORY_LABEL, flags: 0, mask: 0, sid: None, body }]);
        assert_eq!(label_of(&sacl), Some(Label { rid: 0x3000, policy: 3 }));
        assert_eq!(label_of(&acl::build(&[])), None);
    }

    #[test]
    fn a_lowbox_tokens_own_objects_grant_its_package() {
        let cdm = lowbox("otw.421.default", &[], true);
        let dacl = lowbox_default_dacl(&cdm).unwrap();
        set(Object::Kernel(u64::MAX - 421), Some(&dacl), false).unwrap();
        assert_eq!(package_verdict(&cdm, &Object::Kernel(u64::MAX - 421), 0x1F_0003, KERNEL_MAPPING), Some(true));
        assert_eq!(package_verdict(&lowbox("otw.421.other", &[], true), &Object::Kernel(u64::MAX - 421), 0x10_0000, KERNEL_MAPPING), None);
        forget(&Object::Kernel(u64::MAX - 421));
        assert_eq!(lowbox_default_dacl(&alice()), None);
        assert!(has_capability(&lowbox("x", &["lpacCom"], true), "lpacCom"));
        assert!(!has_capability(&lowbox("x", &["lpacCom"], true), "lpacMedia"));
        assert!(!has_capability(&alice(), "lpacCom"));
    }
}
