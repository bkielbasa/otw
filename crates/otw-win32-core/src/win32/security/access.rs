//! Access decisions: may a process with this token do this to this file
//! or registry key? Allow, deny, or redirect it to the user's virtual
//! store. Everything here is pure; the file layer (`crt::resolve`) and the
//! registry ask it, in the kernel, so programs cannot go around it.
//!
//! Files on drive C::
//! - `C:\WINDOWS\system32\config` (the account store, the Bluetooth link
//!   keys) and the registry's own file are the kernel's: nobody may open
//!   them, elevated or not.
//! - `C:\WINDOWS`, `C:\Program Files` and `C:\Program Files (x86)`: anyone
//!   may read; only an elevated process may create, change, rename or
//!   delete. Likewise the top-level folders themselves (and `C:\Users`).
//! - `C:\Users\<other>`: only elevated processes may even read.
//! - `C:\Users\Public`: everyone may do anything.
//! - `C:\ProgramData`, as Windows' own access list on it
//!   (`(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICIIO;GA;;;CO)
//!   (A;OICI;0x1200a9;;;BU)(A;CI;WDAD;;;BU)`, #537): everyone may read
//!   and make new files and folders anywhere in it, and owns what they
//!   make; only its owner (or an elevated process) may change, rename or
//!   delete it. OTW records the owner of what is made there, and keeps it
//!   across restarts (#536); what it knows no owner of (made before it
//!   kept them) is everyone's, as before.
//! - `C:\ProgramData\OTW`, OTW's own machine-wide settings (the root
//!   certificates every program trusts, #531), and the all-users Start
//!   Menu `C:\ProgramData\Microsoft\Windows\Start Menu` with its
//!   Startup folder, whose programs run at every user's logon (#537):
//!   anyone may read; only an elevated process may change anything there,
//!   as only an administrator may add a root to Windows' machine store
//!   (`HKLM\…\SystemCertificates`) or a shortcut to its all-users Start
//!   Menu.
//! - The root of drive C: itself, as on Windows: anyone may make a folder
//!   there and change what is there, but only an elevated process may put
//!   a new file there.
//! - Anywhere else: allowed.
//!
//! On top of that, the access lists programs set on files and folders
//! (SetFileSecurity, SetNamedSecurityInfo, SetSecurityInfo, the
//! SECURITY_ATTRIBUTES a folder or file is made with), and what folders
//! hand down to what is inside them, hold every token (#530), elevated
//! ones too, as Windows' access check does: see [`file`]. Only an owner,
//! an elevated administrator, or a token the object grants WRITE_DAC may
//! change them ([`may_change_security`]).
//!
//! The registry: `HKEY_LOCAL_MACHINE` is read-only unless elevated (the
//! firewall policy under it with it); a process may read and write its
//! own `HKEY_USERS\<SID>` and not another user's. The access lists
//! programs set on keys (RegSetKeySecurity, SetNamedSecurityInfo,
//! RegCreateKeyEx's SECURITY_ATTRIBUTES), and what keys hand down, hold
//! every token as files' do (#538): see [`registry`].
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
    /// Inside `C:\Users\Public`.
    Shared,
    /// Inside `C:\ProgramData` (but `Machine`): anyone may make new files
    /// and folders; what is there is its creator's to change (#537).
    Data,
    /// `C:\ProgramData\OTW` and what is in it: OTW's machine-wide
    /// settings, the trusted root certificates among them (#531); the
    /// all-users Start Menu and its Startup folder (#537).
    Machine,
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
        "PROGRAMDATA" if parts[1] == "OTW" => Area::Machine,
        "PROGRAMDATA" if parts.len() >= 4 && parts[1] == "MICROSOFT" && parts[2] == "WINDOWS" && parts[3] == "START MENU" => Area::Machine,
        "PROGRAMDATA" => Area::Data,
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
/// must also pass [`sandbox_allows`]; any other token, the access lists
/// kept on the file and above it ([`held_to_kept`], #530).
pub fn file(token: &Token, op: FileOp, path: &str, virtual_exists: &dyn Fn(&str) -> bool) -> Decision {
    let decision = file_unlimited(token, op, path, virtual_exists);
    if !token.is_limited() {
        return held_to_kept(token, op, op.rights(), path, virtual_exists, decision);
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

/// DELETE, WRITE_DAC: standard rights.
const DELETE: u32 = 0x1_0000;
const WRITE_DAC: u32 = 0x4_0000;

/// What the access lists kept on a file or folder, and handed down to it
/// by the folders above it, add to the place's own rules for a token in
/// no sandbox (#530). Windows checks every token against an object's
/// DACL, so a folder an elevated program made for administrators only
/// (`D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`, say under `C:\ProgramData`)
/// is shut to a standard user's Medium token, elevated or not.
///
/// The DACL's entries come first, in order, as in Windows' canonical
/// order: a right an entry denies before one grants it is denied; the
/// rights a protected DACL (or one a file was made with) does not grant
/// are denied, since nothing is inherited into it. Where the entries say
/// nothing, what the place grants decides: the place's own rules stand
/// for its inherited entries, as they have for files nothing was set on.
///
/// Entries that grant what the place refuses add to it ([`kept_grants`],
/// #452): programs are given the place's real DACL now, so one they
/// build from it and set back is what they mean. An elevated token is held to them as on Windows (its backup and
/// restore privileges, which skip the check, are not used by ordinary
/// opens); it may always change them ([`may_change_security`]).
///
/// Making a new file or folder asks its folder, as Windows does: the
/// folder's DACL (and what is handed down to it, as a folder's) must not
/// deny FILE_ADD_FILE or FILE_ADD_SUBDIRECTORY. Anything else asks the
/// file or folder itself, which inherits by its kind (#536: OBJECT_INHERIT
/// entries to files, CONTAINER_INHERIT ones to folders).
///
/// Deleting a folder: a folder may not be deleted from over a file or
/// folder whose DACL denies the token deleting it (an elevated
/// administrator may). (A rename moves what is kept with it, #536.)
fn held_to_kept(token: &Token, op: FileOp, rights: u32, path: &str, exists: &dyn Fn(&str) -> bool, decision: Decision) -> Decision {
    use super::object_acl::{self, Kind, Object};
    if !object_acl::any_file_security() {
        return decision;
    }
    if decision != Decision::Allow && kept_grants(token, op, rights, path, exists) {
        trace_kept(token, "its access list grants what the place refuses: allowed", path);
        return Decision::Allow;
    }
    let target = match &decision {
        Decision::Deny => return Decision::Deny,
        Decision::Redirect(store) => store.as_str(),
        Decision::Allow => path,
    };
    let Some(object) = object_acl::file(target) else {
        return decision;
    };
    let making = matches!(op, FileOp::Write | FileOp::CreateFolder) && !exists(target);
    let verdict = match &object {
        Object::File(parts) if making && parts.len() > 1 => object_acl::dacl_verdict_as(token, &Object::File(parts[..parts.len() - 1].to_vec()), Kind::Folder, rights, object_acl::FILE_MAPPING),
        _ => object_acl::dacl_verdict(token, &object, rights, object_acl::FILE_MAPPING),
    };
    if verdict == Some(false) {
        trace_kept(token, "its access list", target);
        return Decision::Deny;
    }
    if op == FileOp::Delete && !token.is_admin() {
        for below in object_acl::kept_below(&object) {
            if object_acl::dacl_verdict(token, &below, DELETE, object_acl::FILE_MAPPING) == Some(false) {
                trace_kept(token, "an access list below it", target);
                return Decision::Deny;
            }
        }
    }
    decision
}

/// Whether the DACLs kept on `path` and above it grant `token` (in no
/// sandbox) the `rights` that `op` needs where the place's own rules
/// refuse them or send them to the virtual store (#452): an installer
/// that grants Users its folder under `C:\Program Files`, a key under
/// `HKEY_LOCAL_MACHINE`, opens it to them, as on Windows. Programs build
/// such a DACL from the one GetNamedSecurityInfo gives, which is the
/// place's own now, so a grant there is meant. A NULL DACL does not count
/// (OTW handed one out before it gave the real ones), nor do the kernel's
/// own files, nor reads the virtual store holds a copy for.
fn kept_grants(token: &Token, op: FileOp, rights: u32, path: &str, exists: &dyn Fn(&str) -> bool) -> bool {
    use super::object_acl::{self, Kind, Object};
    if token.is_limited() || components(path).is_some_and(|p| classify(token, &p) == Area::KernelOnly) || !op.writes() {
        return false;
    }
    let Some(object) = object_acl::file(path) else {
        return false;
    };
    let making = matches!(op, FileOp::Write | FileOp::CreateFolder) && !exists(path);
    let (target, kind) = match &object {
        Object::File(parts) if making && parts.len() > 1 => (Object::File(parts[..parts.len() - 1].to_vec()), Kind::Folder),
        _ => (object.clone(), Kind::Find),
    };
    object_acl::dacl(&target) != Some(None) && object_acl::dacl_verdict_as(token, &target, kind, rights, object_acl::FILE_MAPPING) == Some(true)
}

fn trace_kept(token: &Token, why: &str, what: &str) {
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] {why} denies {} (integrity {:#x}) {what}", token.user.name, token.integrity_rid());
    }
}

/// Whether `token` owns `object`: OTW knows its owner and it is the
/// token's user or one of its enabled groups.
fn owns(token: &Token, object: &super::object_acl::Object) -> bool {
    super::object_acl::owner(object).is_some_and(|owner| token.granting_sids().contains(&owner))
}

/// Whether `token` may change `object`'s access list (WRITE_DAC), as
/// SetFileSecurity, SetNamedSecurityInfo, SetSecurityInfo and
/// RegSetKeySecurity need (#530):
/// - its owner may, whatever its DACL says (Windows grants the owner
///   READ_CONTROL and WRITE_DAC implicitly);
/// - an elevated administrator may (SeTakeOwnershipPrivilege and
///   SeRestorePrivilege let it make itself the owner first);
/// - anyone else needs the place to let it write there (not into the
///   virtual store) and the access lists kept on it, and above it, not to
///   deny it WRITE_DAC; a sandbox's token, also its own checks for it.
/// Nobody may change the kernel's own files'. Kernel objects are not
/// checked here.
pub fn may_change_security(token: &Token, object: &super::object_acl::Object) -> bool {
    use super::object_acl::{self, Object};
    let unlimited = !token.is_limited();
    match object {
        Object::File(parts) => {
            let path = format!("{}\\{}", parts[0], parts[1..].join("\\"));
            if components(&path).is_some_and(|p| classify(token, &p) == Area::KernelOnly) {
                return false;
            }
            if unlimited && (owns(token, object) || token.is_admin()) {
                return true;
            }
            let there = |_: &str| true;
            if file_unlimited(token, FileOp::Write, &path, &there) != Decision::Allow {
                return false;
            }
            // Another's in C:\ProgramData: only a DACL that grants it
            // WRITE_DAC lets it (#537).
            if !token.elevated && components(&path).is_some_and(|p| classify(token, &p) == Area::Data) && !may_change_data(token, WRITE_DAC, &path, &there) {
                return false;
            }
            if unlimited {
                object_acl::dacl_verdict(token, object, WRITE_DAC, object_acl::FILE_MAPPING) != Some(false)
            } else {
                sandbox_allows_rights(token, FileOp::Write, WRITE_DAC, &path)
            }
        }
        Object::Key(path) => {
            if unlimited && (owns(token, object) || token.is_admin()) {
                return true;
            }
            registry(token, RegOp::Write, path) == Decision::Allow && object_acl::dacl_verdict(token, object, WRITE_DAC, object_acl::KEY_MAPPING) != Some(false)
        }
        Object::Kernel(_) => true,
    }
}

/// NT SERVICE\TrustedInstaller: the owner of Windows' own folders.
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// The descriptor Windows gives the place `object` (a file, folder or
/// key) is in, as GetNamedSecurityInfo shows it (#452): the folder or
/// key at its top and the DACL there, which what is below it inherits.
/// None for a kernel object. They are the lists OTW's own rules here
/// stand for (`file_grants`, `registry`):
/// - `C:\`: Administrators and SYSTEM all, Users read, Authenticated
///   Users may make folders and change what they make;
/// - `C:\WINDOWS`, `C:\Program Files (x86)`: TrustedInstaller's,
///   administrators and SYSTEM may change what is in them, users and
///   AppContainers read;
/// - `C:\Users`: everyone reads; a profile its user's, SYSTEM's and
///   Administrators' alone; an AppContainer's profile folder its
///   package's too, labelled Low; `AppData\LocalLow` labelled Low;
///   `C:\Users\Public` everyone's;
/// - `C:\ProgramData` (#537), and in it OTW's settings and the all-users
///   Start Menu, which only administrators change;
/// - `HKEY_LOCAL_MACHINE`: users and AppContainers read (a less
///   privileged one with `registryRead`), administrators change; a
///   user's `HKEY_USERS\<SID>` theirs (as the windows-latest runner
///   showed: its entries are handed down unmarked).
pub fn place(token: &Token, object: &super::object_acl::Object) -> Option<super::object_acl::Place> {
    use super::object_acl::{Label, Object, Place, NO_WRITE_UP};
    let sid_of = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
    let make = |root: Vec<String>, key: bool, sddl: &str, root_owner: Sid, owner: Sid| {
        let (dacl, control) = super::descriptor::dacl_from_sddl(sddl).expect("the places' DACLs parse");
        Place { root: if key { Object::Key(root) } else { Object::File(root) }, dacl, control, root_owner, owner, label: None }
    };
    let user = token.user.sid.clone();
    let owner = super::object_acl::default_owner(token);
    let admins = sid_of(sid::ADMINISTRATORS);
    let system = sid_of(sid::LOCAL_SYSTEM);
    let take = |parts: &[String], n: usize| parts[..n.min(parts.len())].to_vec();
    match object {
        Object::Kernel(_) => None,
        Object::File(parts) => {
            if parts.first().map(String::as_str) != Some("C:") {
                return Some(make(take(parts, 1), false, "PAI(A;OICI;FA;;;WD)", admins.clone(), owner));
            }
            let rest = &parts[1..];
            let top = rest.first().map(String::as_str);
            // An AppContainer's profile folder (CreateAppContainerProfile).
            if let Some(package) = super::app_container::package_of_folder(token, rest) {
                let depth = (1..=rest.len()).find(|&n| super::app_container::package_of_folder(token, &rest[..n]).is_some()).unwrap_or(rest.len());
                let mut place = make(take(parts, depth + 1), false, &format!("PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{user})(A;OICI;FA;;;{package})"), user.clone(), user.clone());
                place.label = Some(Label { rid: token::LOW, policy: NO_WRITE_UP | 0x0300_0000 });
                return Some(place);
            }
            Some(match top {
                None => make(take(parts, 1), false, "PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)(A;OICIIO;SDGXGWGR;;;AU)(A;;LC;;;AU)", system.clone(), owner),
                Some(top) if SYSTEM_TOPS.contains(&top) => make(
                    take(parts, 2),
                    false,
                    &format!(
                        "PAI(A;;FA;;;{TRUSTED_INSTALLER})(A;CIIO;GA;;;{TRUSTED_INSTALLER})(A;;0x1301bf;;;SY)(A;OICIIO;GA;;;SY)(A;;0x1301bf;;;BA)(A;OICIIO;GA;;;BA)(A;;0x1200a9;;;BU)(A;OICIIO;GXGR;;;BU)(A;OICIIO;GA;;;CO)(A;;0x1200a9;;;AC)(A;OICIIO;GXGR;;;AC)(A;;0x1200a9;;;S-1-15-2-2)(A;OICIIO;GXGR;;;S-1-15-2-2)"
                    ),
                    sid_of(TRUSTED_INSTALLER),
                    admins.clone(),
                ),
                Some("PROGRAMDATA") => {
                    let machine = rest.len() >= 2 && (rest[1] == "OTW" || (rest.len() >= 4 && rest[1] == "MICROSOFT" && rest[2] == "WINDOWS" && rest[3] == "START MENU"));
                    if machine {
                        let depth = if rest[1] == "OTW" { 2 } else { 4 };
                        make(take(parts, depth + 1), false, "PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)", system.clone(), admins.clone())
                    } else {
                        make(take(parts, 2), false, "PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICIIO;GA;;;CO)(A;OICI;0x1200a9;;;BU)(A;CI;0x116;;;BU)", system.clone(), owner)
                    }
                }
                Some("USERS") => match rest.get(1).map(String::as_str) {
                    None => make(take(parts, 2), false, "PAI(A;;FA;;;SY)(A;OICIIO;GA;;;SY)(A;;FA;;;BA)(A;OICIIO;GA;;;BA)(A;;0x1200a9;;;BU)(A;OICIIO;GXGR;;;BU)(A;;0x1200a9;;;WD)(A;OICIIO;GXGR;;;WD)", system.clone(), system.clone()),
                    Some("PUBLIC") => make(take(parts, 3), false, "PAI(A;OICIIO;SDGXGWGR;;;IU)(A;OICIIO;SDGXGWGR;;;SU)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1301bf;;;IU)(A;;0x1301bf;;;SU)", system.clone(), owner),
                    Some(name) => {
                        let mut place = if own_profile(token).as_deref() == Some(name) {
                            make(take(parts, 3), false, &format!("PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{user})"), user.clone(), user.clone())
                        } else {
                            make(take(parts, 3), false, "PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)", system.clone(), system.clone())
                        };
                        // `AppData\LocalLow`: Low, handed down.
                        if rest.len() >= 4 && rest[2] == "APPDATA" && rest[3] == "LOCALLOW" {
                            place.label = Some(Label { rid: token::LOW, policy: NO_WRITE_UP | 0x0300_0000 });
                        }
                        place
                    }
                },
                Some(_) => make(take(parts, 1), false, "PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)(A;OICIIO;SDGXGWGR;;;AU)(A;;LC;;;AU)", system.clone(), owner),
            })
        }
        Object::Key(parts) => {
            let root = parts.first().map(String::as_str).unwrap_or("");
            if root == "HKEY_USERS" {
                let Some(hive) = parts.get(1) else {
                    return Some(make(take(parts, 1), true, "PAI(A;CI;KR;;;WD)(A;CI;KA;;;BA)(A;CI;KA;;;SY)", system.clone(), system.clone()));
                };
                let own = token.hkcu()[1].to_ascii_uppercase();
                return Some(if *hive == own || *hive == format!("{own}_CLASSES") {
                    make(take(parts, 2), true, &format!("P(A;OICI;KA;;;{user})(A;OICI;KA;;;SY)(A;OICI;KA;;;BA)(A;OICI;KR;;;RC)"), user.clone(), user)
                } else {
                    make(take(parts, 2), true, "P(A;OICI;KA;;;SY)(A;OICI;KA;;;BA)(A;OICI;KR;;;RC)", system.clone(), system)
                });
            }
            let read = sid::capability(REGISTRY_READ).0;
            Some(make(take(parts, 1), true, &format!("PAI(A;CIIO;GA;;;CO)(A;CI;KR;;;BU)(A;CI;KA;;;BA)(A;CI;KA;;;SY)(A;CI;KR;;;AC)(A;CI;KR;;;{read})(A;CI;KR;;;RC)"), system, admins))
        }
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
        Area::System | Area::TopLevel | Area::PublicRoot | Area::Machine if writes => sids(&[sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        // Reading the system's and the programs' folders: AppContainers
        // too (Windows grants them all application packages).
        Area::System | Area::TopLevel => sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM, sid::ALL_APP_PACKAGES, sid::ALL_RESTRICTED_APP_PACKAGES]),
        Area::PublicRoot | Area::Machine => sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
        Area::Shared | Area::Data => sids(&[sid::USERS, sid::AUTHENTICATED_USERS, sid::ADMINISTRATORS, sid::LOCAL_SYSTEM]),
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
    sandbox_allows_rights(token, op, op.rights(), path)
}

/// [`sandbox_allows`], with the rights the access lists set on the file
/// must grant (WRITE_DAC, to change them).
fn sandbox_allows_rights(token: &Token, op: FileOp, rights: u32, path: &str) -> bool {
    let parts = components(path);
    let grants = file_grants(token, parts.as_deref(), op);
    // What a program set on the file or above it, for an AppContainer
    // (#421, #449); else the place's own lists.
    let object = super::object_acl::file(path);
    let set = |verdict: fn(&Token, &super::object_acl::Object, u32, super::object_acl::Mapping) -> Option<bool>| {
        object.as_ref().and_then(|object| verdict(token, object, rights, super::object_acl::FILE_MAPPING))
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
        Area::Data if !op.writes() || may_change_data(token, op.rights(), path, virtual_exists) => Decision::Allow,
        Area::Data => Decision::Deny,
        // A new file in the root (not a folder, not one already there).
        Area::Root if op == FileOp::Write && !virtual_exists(path) => Decision::Deny,
        Area::Root => Decision::Allow,
        Area::OtherProfile => Decision::Deny,
        Area::TopLevel | Area::PublicRoot | Area::Machine => {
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

/// Whether `token` may make or change `path` inside `C:\ProgramData`,
/// as Windows' access list on it lets users (#537):
/// - a new file or folder, anywhere: `(A;CI;WDAD;;;BU)`, handed down to
///   every folder in it;
/// - one that is there: its owner may (`(A;OICIIO;GA;;;CO)`), and so may
///   anyone where OTW knows no owner of it (made before OTW kept owners:
///   as before; they are kept across restarts, #536);
/// - another's: only what a DACL a program kept on it, or on a folder
///   above it, grants (an application's folder made for Users to change,
///   say). Such a grant counts only for a token in no sandbox, and not a
///   NULL DACL on the object itself (OTW handed programs one before #452).
fn may_change_data(token: &Token, rights: u32, path: &str, exists: &dyn Fn(&str) -> bool) -> bool {
    use super::object_acl;
    if !exists(path) {
        return true;
    }
    let Some(object) = object_acl::file(path) else {
        return true;
    };
    if object_acl::owner(&object).is_none() || owns(token, &object) {
        return true;
    }
    let granted = !token.is_limited() && object_acl::dacl(&object) != Some(None) && object_acl::dacl_verdict(token, &object, rights, object_acl::FILE_MAPPING) == Some(true);
    if !granted {
        trace_kept(token, "another's file in C:\\ProgramData", path);
    }
    granted
}

/// Whether what `token` makes at `path` is recorded as its own: inside
/// `C:\ProgramData`, where what is there is its creator's to change
/// (#537). The file layer records it ([`object_acl::set_owner`]) when it
/// makes a file or folder there.
pub fn records_creator(path: &str) -> bool {
    components(path).is_some_and(|parts| parts.len() >= 2 && parts[0] == "PROGRAMDATA" && classify(&Token::legacy(), &parts) == Area::Data)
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
    if !token.is_limited() {
        return key_held_to_kept(token, op, path, decision);
    }
    if decision == Decision::Deny {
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

/// What the access lists kept on a registry key, and handed down to it by
/// the keys above it, add to the hive's own rules for a token in no
/// sandbox (#538), as [`held_to_kept`] does for files (#530): a right an
/// entry denies before one grants it, or one a protected DACL (or one a
/// key was made with) does not grant, is denied; where they say nothing,
/// the hive's rules decide. A grant opens what the hive's rules shut, as
/// for files (#452). Elevated tokens are held too, as on Windows. A key's own rights:
/// KEY_QUERY_VALUE to read, KEY_SET_VALUE to write.
fn key_held_to_kept(token: &Token, op: RegOp, path: &[String], decision: Decision) -> Decision {
    use super::object_acl;
    if !object_acl::any_key_security() {
        return decision;
    }
    // A grant kept on the key, or above it, opens what the hive's rules
    // refuse (#452), as for files ([`kept_grants`]).
    if decision != Decision::Allow && op == RegOp::Write {
        let rights = 0x2;
        let own = object_acl::key(path);
        if object_acl::dacl(&own) != Some(None) && object_acl::dacl_verdict(token, &own, rights, object_acl::KEY_MAPPING) == Some(true) {
            trace_kept(token, "its access list grants what the hive refuses: allowed", &path.join("\\"));
            return Decision::Allow;
        }
    }
    let target: Vec<String> = match &decision {
        Decision::Deny => return Decision::Deny,
        Decision::Redirect(store) => store.split('\\').map(String::from).collect(),
        Decision::Allow => path.to_vec(),
    };
    let rights = if op == RegOp::Read { 0x1 } else { 0x2 };
    if object_acl::dacl_verdict(token, &object_acl::key(&target), rights, object_acl::KEY_MAPPING) == Some(false) {
        trace_kept(token, "its access list", &target.join("\\"));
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
        // The user's own token is held to it too (#530): Everyone is denied.
        assert_eq!(check(&alice(), Read, &format!("{program}\\xul.dll")), Decision::Deny);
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
    fn the_bluetooth_link_keys_are_nobodys() {
        // The kernel's Bluetooth host keeps the paired devices' keys here
        // (baremetal/src/bluetooth/keys.rs, `PATH`); on Windows they are
        // under HKLM\SYSTEM\…\BTHPORT\Parameters\Keys, SYSTEM's alone (#539).
        let keys = r"C:\WINDOWS\system32\config\BTHPORT";
        let elevated = user("Root", 1, true, true);
        assert!(elevated.elevated);
        for token in [alice(), elevated] {
            for op in [Read, List, Write, Delete] {
                assert_eq!(check(&token, op, keys), Decision::Deny, "{op:?}");
            }
        }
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

    // ── Access lists kept on files and folders, for every token (#530) ──

    fn sid_of(text: &str) -> Sid {
        Sid::parse(text).unwrap()
    }

    /// `D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`, and more entries after.
    fn admins_only(more: &[super::super::acl::Ace]) -> Vec<u8> {
        use super::super::acl::{build, Ace, ACCESS_ALLOWED};
        let mut aces = vec![Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, sid_of(sid::LOCAL_SYSTEM)), Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, sid_of(sid::ADMINISTRATORS))];
        aces.extend(more.iter().cloned());
        build(&aces)
    }

    fn standard(name: &str, rid: u32) -> Token {
        user(name, rid, false, false)
    }

    #[test]
    fn an_administrators_only_folder_under_programdata_is_shut_to_a_medium_token() {
        // #530's test: an elevated program makes a folder under
        // C:\ProgramData with a protected DACL for SYSTEM and
        // Administrators. A standard user's token, and an administrator's
        // unelevated one, may neither make nor overwrite a file in it, nor
        // read, list, delete or rename what is there; elevated, they may.
        use super::super::object_acl;
        let folder = r"C:\ProgramData\Otw530Helper";
        let file_in = format!(r"{folder}\checked.exe");
        let object = object_acl::file(folder).unwrap();
        object_acl::set(object.clone(), Some(&admins_only(&[])), true).unwrap();
        let elevated = user("Alice", 1000, true, true);
        let there = |p: &str| p.eq_ignore_ascii_case(&file_in);
        for token in [alice(), standard("Bob", 1001), virtualized(standard("Carol", 1002))] {
            for op in [Write, Read, Delete] {
                assert_eq!(file(&token, op, &file_in, &none), Decision::Deny, "{} {op:?} a new file", token.user.name);
                assert_eq!(file(&token, op, &file_in, &there), Decision::Deny, "{} {op:?} the file there", token.user.name);
            }
            assert_eq!(check(&token, CreateFolder, &format!(r"{folder}\sub")), Decision::Deny);
            assert_eq!(check(&token, List, folder), Decision::Deny);
            assert_eq!(check(&token, Delete, folder), Decision::Deny, "nor delete or rename the folder");
            assert!(!may_change_security(&token, &object), "nor change its DACL");
            assert!(!may_change_security(&token, &object_acl::file(&file_in).unwrap()));
            // Its parent is the place's as before.
            assert_eq!(check(&token, Write, r"C:\ProgramData\Otw530Other\settings.ini"), Decision::Allow);
        }
        for token in [elevated.clone(), Token::legacy()] {
            for op in [Write, Read, Delete] {
                assert_eq!(file(&token, op, &file_in, &there), Decision::Allow, "{} {op:?}", token.user.name);
            }
            assert_eq!(check(&token, CreateFolder, &format!(r"{folder}\sub")), Decision::Allow);
            assert!(may_change_security(&token, &object));
        }
        // A folder above it may not be renamed away from under it but by an
        // administrator (what is kept, is kept by path).
        let parent = r"C:\ProgramData\Otw530Vendor";
        let inner = object_acl::file(&format!(r"{parent}\Secure")).unwrap();
        object_acl::set(inner.clone(), Some(&admins_only(&[])), true).unwrap();
        assert_eq!(check(&standard("Bob", 1001), Delete, parent), Decision::Deny);
        assert_eq!(check(&standard("Bob", 1001), Write, &format!(r"{parent}\readme.txt")), Decision::Allow, "beside it: the place's");
        assert_eq!(check(&elevated, Delete, parent), Decision::Allow);
        object_acl::forget(&inner);
        object_acl::forget(&object);
        assert_eq!(check(&standard("Bob", 1001), Write, &file_in), Decision::Allow, "nothing kept: the place's rules");
    }

    #[test]
    fn what_a_folder_hands_down_and_what_it_does_not() {
        // Inheritance: entries for objects (OI) and folders (CI) apply
        // below; one without either, only to the folder; inherit-only, only
        // below; no-propagate, one level down. A protected DACL further
        // down stops what comes from above.
        use super::super::acl::{build, Ace, ACCESS_DENIED};
        use super::super::object_acl;
        let bob = standard("Bob", 1001);
        let users = sid_of(sid::USERS);
        let root = r"C:\Otw530Data\Tree";
        let deep = format!(r"{root}\a\b\c.txt");
        // The folder itself is there: writing to it asks its own DACL (a
        // new file or folder asks its folder's).
        let there = |p: &str| p.eq_ignore_ascii_case(root);
        let set = |path: &str, aces: &[Ace], protected: bool| object_acl::set(object_acl::file(path).unwrap(), Some(&build(aces)), protected).unwrap();
        // Users denied writing, inherited by everything below.
        set(root, &[Ace::new(ACCESS_DENIED, 3, 0x2, users.clone())], false);
        assert_eq!(check(&bob, Write, &deep), Decision::Deny);
        assert_eq!(check(&bob, Read, &deep), Decision::Allow, "only writing is denied; the place grants reading");
        assert_eq!(file(&bob, Write, root, &there), Decision::Deny);
        // Not inheritable: the folder only.
        set(root, &[Ace::new(ACCESS_DENIED, 0, 0x2, users.clone())], false);
        assert_eq!(file(&bob, Write, root, &there), Decision::Deny);
        assert_eq!(check(&bob, Write, &deep), Decision::Allow);
        // Inherit-only: below, not the folder.
        set(root, &[Ace::new(ACCESS_DENIED, 0x0B, 0x2, users.clone())], false);
        assert_eq!(file(&bob, Write, root, &there), Decision::Allow);
        assert_eq!(check(&bob, Write, &deep), Decision::Deny);
        // No-propagate: one level down only.
        set(root, &[Ace::new(ACCESS_DENIED, 0x07, 0x2, users.clone())], false);
        assert_eq!(check(&bob, Write, &format!(r"{root}\one.txt")), Decision::Deny);
        assert_eq!(check(&bob, Write, &deep), Decision::Allow);
        // A protected DACL below that grants Users stops the denial above.
        set(root, &[Ace::new(ACCESS_DENIED, 3, 0x2, users.clone())], false);
        set(&format!(r"{root}\a"), &[Ace::new(super::super::acl::ACCESS_ALLOWED, 3, 0x1F_01FF, users.clone())], true);
        assert_eq!(check(&bob, Write, &deep), Decision::Allow);
        // A grant adds to the place's rules (#452): a game whose installer
        // gives Users its folder under the system's lets Bob keep his
        // scores there (not in his virtual store), as on Windows; its
        // neighbours stay shut, and the kernel's files whatever is set.
        set(r"C:\Program Files\Otw530Game", &[Ace::new(super::super::acl::ACCESS_ALLOWED, 3, 0x1F_01FF, users.clone())], true);
        assert_eq!(check(&bob, Write, r"C:\Program Files\Otw530Game\scores.dat"), Decision::Allow);
        assert_eq!(check(&virtualized(standard("Bob", 1001)), Write, r"C:\Program Files\Otw530Game\scores.dat"), Decision::Allow);
        assert_eq!(check(&bob, Write, r"C:\Program Files\Otw530Other\scores.dat"), Decision::Deny);
        set(r"C:\WINDOWS\system32\config", &[Ace::new(super::super::acl::ACCESS_ALLOWED, 3, 0x1F_01FF, users.clone())], true);
        assert_eq!(check(&bob, Write, r"C:\WINDOWS\system32\config\SAM"), Decision::Deny);
        object_acl::forget_tree(&object_acl::file(r"C:\WINDOWS\system32\config").unwrap());
        // A grant for a package only (a broker's, not protected) leaves the
        // user's own access as it was.
        let package = crate::win32::security::sid::app_container("otw530.broker");
        set(r"C:\Users\Bob\Otw530Profile", &[Ace::new(super::super::acl::ACCESS_ALLOWED, 3, 0xA000_0000, package)], false);
        assert_eq!(check(&bob, Write, r"C:\Users\Bob\Otw530Profile\prefs.js"), Decision::Allow);
        for path in [root.to_string(), format!(r"{root}\a"), r"C:\Program Files\Otw530Game".into(), r"C:\Users\Bob\Otw530Profile".into()] {
            object_acl::forget(&object_acl::file(&path).unwrap());
        }
    }

    #[test]
    fn an_owner_may_change_the_dacl_and_creator_owner_is_the_creators() {
        // The owner is granted WRITE_DAC whatever the DACL says; an
        // inherited CREATOR OWNER entry is the owner's of what inherits it.
        use super::super::acl::{build, Ace, ACCESS_ALLOWED};
        use super::super::object_acl;
        let (bob, carol) = (standard("Bob", 1001), standard("Carol", 1002));
        // Bob's folder, made with a descriptor for SYSTEM only.
        let mine = object_acl::file(r"C:\ProgramData\Otw530Bobs").unwrap();
        object_acl::set(mine.clone(), Some(&build(&[Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, sid_of(sid::LOCAL_SYSTEM))])), true).unwrap();
        object_acl::set_owner(mine.clone(), bob.user.sid.clone());
        assert_eq!(check(&bob, Write, r"C:\ProgramData\Otw530Bobs\x"), Decision::Deny);
        assert!(may_change_security(&bob, &mine), "his own");
        assert!(!may_change_security(&carol, &mine));
        // SYSTEM and Administrators all; Users may make files and folders;
        // their creator all of them.
        let shared = r"C:\ProgramData\Otw530Drop";
        let folder = object_acl::file(shared).unwrap();
        let co = sid_of("S-1-3-0");
        object_acl::set(folder.clone(), Some(&admins_only(&[Ace::new(ACCESS_ALLOWED, 2, 0x6, sid_of(sid::USERS)), Ace::new(ACCESS_ALLOWED, 0x0B, 0x1000_0000, co)])), true).unwrap();
        let bobs = format!(r"{shared}\bob.txt");
        assert_eq!(check(&bob, Write, &bobs), Decision::Allow, "a new file");
        object_acl::created(object_acl::file(&bobs).unwrap(), object_acl::default_owner(&bob));
        assert_eq!(object_acl::owner(&object_acl::file(&bobs).unwrap()), Some(bob.user.sid.clone()));
        assert_eq!(check(&bob, Read, &bobs), Decision::Allow, "CREATOR OWNER: his");
        assert_eq!(check(&carol, Read, &bobs), Decision::Deny, "not hers");
        assert_eq!(check(&carol, Delete, &bobs), Decision::Deny);
        assert!(may_change_security(&bob, &object_acl::file(&bobs).unwrap()));
        assert!(!may_change_security(&carol, &object_acl::file(&bobs).unwrap()));
        // An elevated administrator owns what it makes as the group.
        assert_eq!(object_acl::default_owner(&user("Alice", 1000, true, true)).to_string(), sid::ADMINISTRATORS);
        // Gone and made again: what was kept for the old one is forgotten.
        object_acl::forget_tree(&folder);
        assert_eq!(object_acl::owner(&object_acl::file(&bobs).unwrap()), None);
        assert_eq!(object_acl::dacl(&folder), None);
        object_acl::forget(&mine);
    }

    #[test]
    fn sandboxed_tokens_keep_their_own_checks() {
        // A sandbox's token is decided as before (#421, #449): a package's
        // grant on a folder of the user's still opens it to the
        // AppContainer; the user's own token is not opened anything more.
        use super::super::acl::{build, Ace, ACCESS_ALLOWED};
        use super::super::object_acl;
        use crate::win32::security::token::AppContainer;
        let package = crate::win32::security::sid::app_container("otw530.sandbox");
        let cdm = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let data = r"C:\Users\Alice\Otw530Cdm";
        assert_eq!(check(&cdm, Read, &format!(r"{data}\a")), Decision::Deny);
        object_acl::set(object_acl::file(data).unwrap(), Some(&build(&[Ace::new(ACCESS_ALLOWED, 3, 0x8000_0000, package.clone())])), false).unwrap();
        assert_eq!(check(&cdm, Read, &format!(r"{data}\a")), Decision::Allow);
        assert_eq!(check(&cdm, Write, &format!(r"{data}\a")), Decision::Deny);
        assert_eq!(check(&alice(), Write, &format!(r"{data}\a")), Decision::Allow);
        // It may not change the DACL of its user's files (to grant itself
        // more), nor of what it was granted only reading.
        assert!(!may_change_security(&cdm, &object_acl::file(r"C:\Users\Alice\Documents").unwrap()));
        assert!(!may_change_security(&cdm, &object_acl::file(data).unwrap()));
        assert!(may_change_security(&alice(), &object_acl::file(data).unwrap()));
        object_acl::forget(&object_acl::file(data).unwrap());
    }

    #[test]
    fn who_may_change_a_dacl_where_nothing_is_kept() {
        // Nothing kept: where the place lets a token write (and not into
        // its virtual store), it may; the system's folders and other
        // profiles are an administrator's; the kernel's files nobody's.
        use super::super::object_acl::{file as object, key};
        let (bob, elevated) = (standard("Bob", 1001), user("Alice", 1000, true, true));
        for path in [r"C:\Users\Bob\Documents\a.txt", r"C:\ProgramData\Otw530App", r"C:\Otw530Data"] {
            assert!(may_change_security(&bob, &object(path).unwrap()), "{path}");
        }
        for path in [r"C:\WINDOWS\system32\x.dll", r"C:\Program Files\App", r"C:\Users\Alice\a.txt", r"C:\ProgramData\OTW\ca-certificates.crt"] {
            assert!(!may_change_security(&bob, &object(path).unwrap()), "{path}");
            assert!(!may_change_security(&virtualized(standard("Bob", 1001)), &object(path).unwrap()), "{path}");
            assert!(may_change_security(&elevated, &object(path).unwrap()), "{path}");
        }
        assert!(!may_change_security(&elevated, &object(r"C:\WINDOWS\system32\config\SAM").unwrap()));
        let path = |p: &str| p.split('\\').map(String::from).collect::<Vec<_>>();
        assert!(may_change_security(&bob, &key(&path("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Software\\App"))));
        assert!(!may_change_security(&bob, &key(&path("HKEY_LOCAL_MACHINE\\SOFTWARE\\App"))));
        assert!(!may_change_security(&bob, &key(&path("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software"))));
        assert!(may_change_security(&elevated, &key(&path("HKEY_LOCAL_MACHINE\\SOFTWARE\\App"))));
    }

    #[test]
    fn the_trusted_roots_are_for_administrators_to_change() {
        // #531: C:\ProgramData\OTW holds the root certificates WinINet and
        // code signing trust for every program and user. Anyone may read
        // them; only an elevated process may add one, replace the file, or
        // make, rename or delete the folder.
        let elevated = user("Alice", 1000, true, true);
        let files = [r"C:\ProgramData\OTW\ca-certificates.crt", r"C:\ProgramData\OTW\code-signing-roots.crt", r"c:\programdata\otw\Updates\manifest", r"C:\ProgramData\Otw.\x.crt"];
        for token in [alice(), standard("Bob", 1001), virtualized(standard("Bob", 1001))] {
            for path in files {
                assert_eq!(check(&token, Read, path), Decision::Allow, "{path}");
                for op in [Write, Delete, CreateFolder] {
                    assert_eq!(check(&token, op, path), Decision::Deny, "{} {op:?} {path}", token.user.name);
                }
            }
            for op in [CreateFolder, Delete, Write] {
                assert_eq!(check(&token, op, r"C:\ProgramData\OTW"), Decision::Deny, "{op:?} the folder");
            }
            assert_eq!(check(&token, List, r"C:\ProgramData\OTW"), Decision::Allow);
            // The rest of C:\ProgramData is as it was.
            assert_eq!(check(&token, Write, r"C:\ProgramData\OTWX\a.crt"), Decision::Allow);
        }
        for token in [elevated, Token::legacy()] {
            for path in files {
                assert_eq!(check(&token, Write, path), Decision::Allow, "{path}");
            }
        }
    }

    // ── C:\ProgramData's own rules (#537) ──

    /// Whether a file is there, for [`file`]: the ones named.
    fn these(paths: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |p: &str| paths.iter().any(|q| q.eq_ignore_ascii_case(p))
    }

    #[test]
    fn what_another_user_made_in_programdata_is_theirs_to_change() {
        // As Windows' (A;OICIIO;GA;;;CO)(A;OICI;0x1200a9;;;BU)(A;CI;WDAD;;;BU)
        // on C:\ProgramData: Bob's settings there are his; Carol may read
        // them and put her own beside them (and in his folder), but not
        // change, replace, rename or delete his.
        use super::super::object_acl;
        let (bob, carol, elevated) = (standard("Bob", 1001), standard("Carol", 1002), user("Alice", 1000, true, true));
        let folder = r"C:\ProgramData\Otw537Bob";
        let settings = r"C:\ProgramData\Otw537Bob\settings.ini";
        let there = these(&[r"C:\ProgramData\Otw537Bob", r"C:\ProgramData\Otw537Bob\settings.ini"]);
        for path in [folder, settings] {
            object_acl::set_owner(object_acl::file(path).unwrap(), object_acl::default_owner(&bob));
        }
        for op in [Write, Delete] {
            assert_eq!(file(&bob, op, settings, &there), Decision::Allow, "his own: {op:?}");
            assert_eq!(file(&carol, op, settings, &there), Decision::Deny, "not hers: {op:?}");
            assert_eq!(file(&virtualized(standard("Carol", 1002)), op, settings, &there), Decision::Deny, "nor in a virtual store: {op:?}");
            assert_eq!(file(&elevated, op, settings, &there), Decision::Allow, "an administrator's: {op:?}");
        }
        assert_eq!(file(&carol, Read, settings, &there), Decision::Allow, "users read it");
        assert_eq!(file(&carol, List, folder, &there), Decision::Allow);
        assert_eq!(file(&carol, Delete, folder, &there), Decision::Deny, "nor rename his folder");
        assert_eq!(file(&carol, Write, r"C:\ProgramData\Otw537Bob\carol.ini", &there), Decision::Allow, "a new file in his folder");
        assert_eq!(file(&carol, CreateFolder, r"C:\ProgramData\Otw537Bob\Carol", &there), Decision::Allow, "and a new folder");
        assert!(!may_change_security(&carol, &object_acl::file(settings).unwrap()), "nor its DACL");
        assert!(may_change_security(&bob, &object_acl::file(settings).unwrap()));
        // An unelevated administrator is not the Administrators group that
        // owns what she made elevated.
        let admins = r"C:\ProgramData\Otw537Admins\machine.dat";
        object_acl::set_owner(object_acl::file(admins).unwrap(), object_acl::default_owner(&elevated));
        let there_admins = these(&[r"C:\ProgramData\Otw537Admins\machine.dat"]);
        assert_eq!(file(&alice(), Write, admins, &there_admins), Decision::Deny);
        assert_eq!(file(&elevated, Write, admins, &there_admins), Decision::Allow);
        // What OTW knows no owner of is everyone's, as before.
        let old = these(&[r"C:\ProgramData\Otw537Old\a.txt"]);
        assert_eq!(file(&carol, Write, r"C:\ProgramData\Otw537Old\a.txt", &old), Decision::Allow);
        assert_eq!(file(&carol, Delete, r"C:\ProgramData\Otw537Old\a.txt", &old), Decision::Allow);
        // C:\Users\Public is as it was.
        assert_eq!(file(&carol, Write, r"C:\Users\Public\Documents\x.txt", &|_| true), Decision::Allow);
        object_acl::forget_tree(&object_acl::file(folder).unwrap());
        object_acl::forget_tree(&object_acl::file(r"C:\ProgramData\Otw537Admins").unwrap());
    }

    #[test]
    fn a_dacl_that_grants_users_opens_another_users_file_in_programdata() {
        // An elevated installer makes C:\ProgramData\Vendor, grants Users
        // full control on it (SetEntriesInAcl + SetNamedSecurityInfo, not
        // protected) and puts its files there: as on Windows, every user's
        // programs may change them. A NULL DACL on a file opens nothing
        // more (OTW hands programs one, #452); a sandbox is not opened.
        use super::super::acl::{build, Ace, ACCESS_ALLOWED};
        use super::super::object_acl;
        let (carol, elevated) = (standard("Carol", 1002), user("Alice", 1000, true, true));
        let vendor = r"C:\ProgramData\Otw537Vendor";
        let data = r"C:\ProgramData\Otw537Vendor\shared.db";
        let there = these(&[r"C:\ProgramData\Otw537Vendor", r"C:\ProgramData\Otw537Vendor\shared.db", r"C:\ProgramData\Otw537Vendor\null.db"]);
        for path in [vendor, data, r"C:\ProgramData\Otw537Vendor\null.db"] {
            object_acl::set_owner(object_acl::file(path).unwrap(), object_acl::default_owner(&elevated));
        }
        assert_eq!(file(&carol, Write, data, &there), Decision::Deny, "the administrators' until they grant it");
        object_acl::set(object_acl::file(vendor).unwrap(), Some(&build(&[Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, sid_of(sid::USERS))])), false).unwrap();
        assert_eq!(file(&carol, Write, data, &there), Decision::Allow);
        assert_eq!(file(&carol, Delete, data, &there), Decision::Allow);
        assert!(may_change_security(&carol, &object_acl::file(data).unwrap()), "full control: WRITE_DAC too");
        let low = {
            let mut low = standard("Carol", 1002);
            assert!(low.set_integrity(token::LOW));
            low
        };
        assert_eq!(file(&low, Write, data, &there), Decision::Deny, "a sandbox is not opened");
        // Modify, not full control: no WRITE_DAC.
        object_acl::set(object_acl::file(vendor).unwrap(), Some(&build(&[Ace::new(ACCESS_ALLOWED, 3, 0x1_01BF, sid_of(sid::USERS))])), false).unwrap();
        assert_eq!(file(&carol, Write, data, &there), Decision::Allow);
        assert!(!may_change_security(&carol, &object_acl::file(data).unwrap()));
        // A NULL DACL on the file itself does not open it.
        object_acl::forget(&object_acl::file(vendor).unwrap());
        let null = object_acl::file(r"C:\ProgramData\Otw537Vendor\null.db").unwrap();
        object_acl::set(null.clone(), None, false).unwrap();
        assert_eq!(file(&carol, Write, r"C:\ProgramData\Otw537Vendor\null.db", &there), Decision::Deny);
        object_acl::forget_tree(&object_acl::file(vendor).unwrap());
    }

    #[test]
    fn what_is_made_in_programdata_records_its_creator() {
        // The file layer records the owner of what is made in
        // C:\ProgramData (records_creator), and only there.
        for path in [r"C:\ProgramData\App\x.ini", r"c:\programdata\app", r"C:\ProgramData\Microsoft\Windows\Templates\a.dot"] {
            assert!(records_creator(path), "{path}");
        }
        for path in [r"C:\ProgramData", r"C:\ProgramData\OTW\x", r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\a.lnk", r"C:\Users\Public\a", r"C:\Users\Bob\a", r"D:\ProgramData\a"] {
            assert!(!records_creator(path), "{path}");
        }
    }

    #[test]
    fn the_all_users_start_menu_and_startup_are_for_administrators() {
        // What is in the all-users Startup folder runs at every user's
        // logon, administrators' included: as on Windows (users read
        // `ProgramData\Microsoft\Windows\Start Menu`), only an elevated
        // process may put, change, rename or delete anything there.
        let startup = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup";
        let paths = [format!(r"{startup}\evil.lnk"), format!(r"{startup}\evil.exe"), r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\App\App.lnk".into(), r"c:\programdata\microsoft\windows\start menu.\x.lnk".into()];
        for token in [alice(), standard("Bob", 1001), virtualized(standard("Bob", 1001))] {
            for path in &paths {
                assert_eq!(check(&token, Read, path), Decision::Allow, "{path}");
                for op in [Write, Delete, CreateFolder] {
                    assert_eq!(check(&token, op, path), Decision::Deny, "{} {op:?} {path}", token.user.name);
                    assert_eq!(file(&token, op, path, &|_| true), Decision::Deny, "{} {op:?} {path} (there)", token.user.name);
                }
            }
            assert_eq!(check(&token, List, startup), Decision::Allow);
            for op in [Delete, Write] {
                assert_eq!(check(&token, op, startup), Decision::Deny, "{op:?} the folder");
                assert_eq!(check(&token, op, r"C:\ProgramData\Microsoft\Windows\Start Menu"), Decision::Deny);
            }
            // Their own Startup folder is theirs.
            let own = format!(r"{}\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\mine.lnk", token.user.profile.clone().unwrap());
            assert_eq!(check(&token, Write, &own), Decision::Allow);
            // Beside it, ProgramData's own rules.
            assert_eq!(check(&token, Write, r"C:\ProgramData\Microsoft\Windows\Otw537\a.dat"), Decision::Allow);
        }
        for token in [user("Alice", 1000, true, true), Token::legacy()] {
            for path in &paths {
                assert_eq!(check(&token, Write, path), Decision::Allow, "{path}");
                assert_eq!(check(&token, Delete, path), Decision::Allow, "{path}");
            }
        }
        assert!(!may_change_security(&standard("Bob", 1001), &super::super::object_acl::file(startup).unwrap()));
        assert!(may_change_security(&user("Alice", 1000, true, true), &super::super::object_acl::file(startup).unwrap()));
    }

    // ── Access lists kept on registry keys, for every token (#538) ──

    #[test]
    fn a_key_for_administrators_only_is_shut_to_a_medium_token() {
        // RegSetKeySecurity with D:P(A;CI;KA;;;SY)(A;CI;KA;;;BA) on a key
        // of the machine's and on one of Bob's own: his Medium token (and
        // an administrator's unelevated one) may neither read nor write
        // them or what is under them; elevated, they may. Keys beside
        // them, with nothing kept, are as before.
        use super::super::acl::{build, Ace, ACCESS_ALLOWED};
        use super::super::object_acl;
        let all = |text: &str| Ace::new(ACCESS_ALLOWED, 2, 0xF_003F, sid_of(text));
        let dacl = build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)]);
        let bob = standard("Bob", 1001);
        let machine = key(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw538\Secure");
        let own = key(r"HKEY_USERS\S-1-5-21-1-2-3-1001\Software\Otw538\Secure");
        for path in [&machine, &own] {
            object_acl::set(object_acl::key(path), Some(&dacl), true).unwrap();
        }
        let under = |p: &[String]| [p.to_vec(), vec!["Sub".to_string()]].concat();
        let elevated = user("Alice", 1000, true, true);
        for token in [bob.clone(), alice()] {
            for path in [machine.clone(), under(&machine), own.clone(), under(&own)] {
                assert_eq!(registry(&token, RegOp::Read, &path), Decision::Deny, "{} reads {path:?}", token.user.name);
                assert_eq!(registry(&token, RegOp::Write, &path), Decision::Deny, "{} writes {path:?}", token.user.name);
            }
        }
        for token in [elevated.clone(), Token::legacy()] {
            for path in [machine.clone(), under(&machine), own.clone()] {
                assert_eq!(registry(&token, RegOp::Read, &path), Decision::Allow, "{path:?}");
                assert_eq!(registry(&token, RegOp::Write, &path), Decision::Allow, "{path:?}");
            }
        }
        // Nothing kept beside them: as before.
        assert_eq!(registry(&bob, RegOp::Write, &key(r"HKEY_USERS\S-1-5-21-1-2-3-1001\Software\Otw538\Open")), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Read, &key(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw538\Open")), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Write, &key(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw538\Open")), Decision::Deny);
        // A virtualized program's write to the machine's key goes to its
        // store, which nothing holds.
        assert!(matches!(registry(&virtualized(standard("Bob", 1001)), RegOp::Write, &key(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw538\Open")), Decision::Redirect(_)));
        // Who may change them: not Bob, an elevated administrator may.
        assert!(!may_change_security(&bob, &object_acl::key(&own)));
        assert!(may_change_security(&elevated, &object_acl::key(&own)));
        // Its owner may (he shut it himself), whatever the DACL says.
        object_acl::set_owner(object_acl::key(&own), bob.user.sid.clone());
        assert!(may_change_security(&bob, &object_acl::key(&own)));
        for path in [&machine, &own] {
            object_acl::forget_tree(&object_acl::key(path));
        }
        assert_eq!(registry(&bob, RegOp::Write, &own), Decision::Allow, "nothing kept: the hive's rules");
    }

    #[test]
    fn a_key_dacl_grants_and_denies_in_order() {
        // A grant adds to the hive's rules, as on Windows (#452: Users
        // full control on a machine key lets Bob write there, as an
        // installer that grants it means); a denial of writing alone
        // leaves reading; one not protected leaves the rest to the hive's
        // rules; a sandbox's checks are its own as before.
        use super::super::acl::{build, Ace, ACCESS_ALLOWED, ACCESS_DENIED};
        use super::super::object_acl;
        let bob = standard("Bob", 1001);
        let users = sid_of(sid::USERS);
        let machine = key(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw538Grant");
        object_acl::set(object_acl::key(&machine), Some(&build(&[Ace::new(ACCESS_ALLOWED, 2, 0xF_003F, users.clone())])), true).unwrap();
        assert_eq!(registry(&bob, RegOp::Write, &machine), Decision::Allow);
        assert_eq!(registry(&bob, RegOp::Read, &machine), Decision::Allow);
        // A virtualized program writes there too, not to its store.
        assert_eq!(registry(&virtualized(standard("Bob", 1001)), RegOp::Write, &machine), Decision::Allow);
        // A NULL DACL opens nothing the hive shuts (OTW handed those out
        // before it gave the real DACL).
        let null = key(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw452Null");
        object_acl::set(object_acl::key(&null), None, false).unwrap();
        assert_eq!(registry(&bob, RegOp::Write, &null), Decision::Deny);
        object_acl::forget_tree(&object_acl::key(&null));
        let own = key(r"HKEY_USERS\S-1-5-21-1-2-3-1001\Software\Otw538Deny");
        object_acl::set(object_acl::key(&own), Some(&build(&[Ace::new(ACCESS_DENIED, 2, 0x2, users.clone())])), false).unwrap();
        assert_eq!(registry(&bob, RegOp::Write, &own), Decision::Deny);
        assert_eq!(registry(&bob, RegOp::Read, &own), Decision::Allow, "only writing is denied");
        assert_eq!(registry(&bob, RegOp::Write, &[own.clone(), vec!["Sub".into()]].concat()), Decision::Deny, "handed down");
        // A low-integrity token of Bob's: refused writing as before, and
        // reading as the DACL says.
        let mut low = bob.clone();
        assert!(low.set_integrity(token::LOW));
        assert_eq!(registry(&low, RegOp::Write, &own), Decision::Deny);
        assert_eq!(registry(&low, RegOp::Read, &own), Decision::Allow);
        for path in [&machine, &own] {
            object_acl::forget_tree(&object_acl::key(path));
        }
    }
}
