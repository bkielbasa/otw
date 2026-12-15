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
