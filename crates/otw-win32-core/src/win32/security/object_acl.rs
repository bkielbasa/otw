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
//! - The DACL as the program set it, per object, and how Windows shows it
//!   (protected, auto-inherited: [`Stored::control`]). GetNamedSecurity
//!   Info, GetSecurityInfo, GetFileSecurity and RegGetKeySecurity give
//!   what Windows would show (#452, [`view`]): the object's own entries,
//!   then what the folders or keys above it hand down, up to a protected
//!   DACL or the top of its place, whose own DACL (`access::place`) is
//!   the one Windows sets there; its owner; its label.
//! - For the second pass, the ACEs of that DACL whose trustee is a package
//!   or capability SID the token has (or one of the ALL APPLICATION
//!   PACKAGES groups it is one of): on the object itself, and inheritable
//!   ones (OBJECT_INHERIT or CONTAINER_INHERIT) on the folders or keys
//!   above it, nearest first, up to one whose DACL was set protected
//!   (PROTECTED_DACL_SECURITY_INFORMATION). Allowing ACEs that together
//!   cover what was asked grant; denying ones take nothing in this pass
//!   (#447, #449). A NULL DACL set on the object grants an AppContainer
//!   nothing.
//! - The first pass starts from OTW's own rules (`access`): the access
//!   lists Windows puts on its folders and keys, by place, stand for what
//!   a file or key inherits from above. The entries a program sets for
//!   users and groups count in order: they deny, they grant (#452: since
//!   programs are given the place's real DACL, one they build from it is
//!   what they mean, so a grant opens what the place's rules shut, but
//!   not a NULL DACL), and a protected DACL (or one a file was made with)
//!   is the whole story (`dacl_verdict`, #530, #538).
//! - Owners of files and folders (#530): what a process made below a
//!   folder with a DACL kept, or made with a descriptor, or whose DACL it
//!   set first. The owner may always change the DACL; an inherited
//!   CREATOR OWNER entry is its.
//! - Named kernel objects and named pipes are the exception (#438,
//!   #441, #442): each gets the DACL Windows gives it when it is made
//!   (`named_object_dacl`, `named_pipe_dacl`, or the one its
//!   SECURITY_ATTRIBUTES give) and, if a process below Medium made it,
//!   that level as its label (`creator_label`); any token in no
//!   AppContainer is held to them (`kernel_access`), a restricted one a
//!   second time with its restricting SIDs, one below Medium to an
//!   unlabelled object's implicit Medium label. An AppContainer's token
//!   is held to them (#447, #449) as its user and groups and again as its
//!   package and capabilities.
//! - Files and keys, for an AppContainer's token (#449): the second pass
//!   from the entries set on them and above them (`package_verdict`),
//!   the place's own lists where those say nothing; the first pass from
//!   them only where they deny, or are protected (`user_verdict`), else
//!   the place's.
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
//!   OTW has no NCrypt key storage; its CryptoAPI and BCrypt work in the
//!   process, as Windows' do. Its DPAPI (#1053, `dpapi`) is the kernel's
//!   and does not look at the capability yet: an LPAC process without it
//!   is not refused.
//! - `lpacMedia` (the media services' endpoints): OTW has no protected
//!   media path, PlayReady or Media Foundation service process; its media
//!   and audio work in the process, so there is nothing to gate yet.
//!
//! Where they are kept (#536): a file's, a folder's or a key's DACL,
//! label and owner on drive C: (`kept`, `C:\WINDOWS\system32\config\
//! DESCRIPTORS`, read when the drive is first asked about; a change is a
//! line in the journal next to it, written as the call that made it ends,
//! `kept_log`, `kept_writer`, #3047), so a folder an elevated program made for administrators
//! only stays shut after a restart, as Windows keeps them with the file
//! and the key. They are named by path: a move or rename carries them
//! (`moved`, and a file moved within its drive keeps what it inherited
//! where it was, as on Windows), a delete forgets them (`forget_tree`),
//! a copy is a new file that inherits from its folder. What a file or
//! folder inherits follows its kind: entries marked OBJECT_INHERIT reach
//! files, CONTAINER_INHERIT ones folders ([`Kind`]). Named kernel objects'
//! are kept for as long as OTW runs, as on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

use super::acl::{self, Ace, ACCESS_ALLOWED, ACCESS_DENIED};
use super::kept_log::{Kept, Op};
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
    /// A key for sorting [`Object`]s deterministically.
    fn sort_key(&self) -> (u8, &[String], u64) {
        match self {
            Object::File(parts) => (0, parts, 0),
            Object::Key(parts) => (1, parts, 0),
            Object::Kernel(id) => (2, &[], *id),
        }
    }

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
pub struct Stored {
    /// The DACL as set (None: a NULL DACL, open to everyone).
    pub(crate) dacl: Option<Vec<u8>>,
    /// Set with PROTECTED_DACL_SECURITY_INFORMATION, or made with a
    /// descriptor, or set with SetFileSecurity: nothing inherited from
    /// above.
    pub(crate) protected: bool,
    /// The DACL's flags as Windows shows them (#452): SE_DACL_PROTECTED,
    /// SE_DACL_AUTO_INHERITED ([`default_control`] for one set by
    /// SetNamedSecurityInfo). What is made with a descriptor or set with
    /// SetFileSecurity inherits nothing, but is not shown protected unless
    /// its descriptor was, and hands its entries down unmarked (not
    /// INHERITED) unless it is auto-inherited.
    pub(crate) control: u16,
}

/// SE_DACL_PROTECTED, SE_DACL_AUTO_INHERITED.
pub const SE_DACL_PROTECTED: u16 = 0x1000;
pub const SE_DACL_AUTO_INHERITED: u16 = 0x0400;

/// The control a DACL set with SetNamedSecurityInfo or SetSecurityInfo
/// has: auto-inherited, protected if it was set so.
pub fn default_control(protected: bool) -> u16 {
    SE_DACL_AUTO_INHERITED | if protected { SE_DACL_PROTECTED } else { 0 }
}

/// What is kept for the objects of one place (a drive C: and the registry
/// on it, or the kernel's named objects): their DACLs, mandatory labels
/// and owners (#530). The owners of files and folders OTW knows: what a
/// process made where a DACL was kept on the way, or made with a
/// descriptor, or made in `C:\ProgramData` (#537). The owner is granted
/// READ_CONTROL and WRITE_DAC whatever the DACL says, and an inherited
/// CREATOR OWNER entry is for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub(crate) stored: HashMap<Object, Stored>,
    pub(crate) labels: HashMap<Object, Label>,
    pub(crate) owners: HashMap<Object, Sid>,
}

/// Whether `other` is `object` or below it (a file or folder in a folder,
/// a subkey).
fn under(object: &Object, other: &Object) -> bool {
    match (object, other) {
        (Object::File(parts), Object::File(o)) | (Object::Key(parts), Object::Key(o)) => o.len() >= parts.len() && o[..parts.len()] == parts[..],
        _ => other == object,
    }
}

/// `other` (`from` or below it) as it is named once `from` is `to`.
fn renamed(from: &Object, to: &Object, other: &Object) -> Object {
    match (from, to, other) {
        (Object::File(f), Object::File(t), Object::File(o)) => Object::File([&t[..], &o[f.len()..]].concat()),
        (Object::Key(f), Object::Key(t), Object::Key(o)) => Object::Key([&t[..], &o[f.len()..]].concat()),
        _ => to.clone(),
    }
}

impl Table {
    /// Whether a file's or a key's DACL, label or owner is kept here.
    fn has(&self, files: bool) -> bool {
        let of_kind = |o: &Object| matches!((o, files), (Object::File(_), true) | (Object::Key(_), false));
        self.stored.keys().any(of_kind) || self.labels.keys().any(of_kind) || self.owners.keys().any(of_kind)
    }

    /// Forget `object` and everything below it. Whether a DACL or a label
    /// went (not only owners).
    pub(super) fn forget_tree(&mut self, object: &Object) -> bool {
        let (dacls, labels) = (self.stored.len(), self.labels.len());
        self.stored.retain(|o, _| !under(object, o));
        self.labels.retain(|o, _| !under(object, o));
        self.owners.retain(|o, _| !under(object, o));
        dacls != self.stored.len() || labels != self.labels.len()
    }

    /// What is kept for `from` and below it is `to`'s and below it now.
    /// Whether a DACL or a label moved.
    pub(super) fn move_tree(&mut self, from: &Object, to: &Object) -> bool {
        fn take<V>(map: &mut HashMap<Object, V>, from: &Object, to: &Object) -> usize {
            let keys: Vec<Object> = map.keys().filter(|o| under(from, o)).cloned().collect();
            // (All taken out before any is put back: the same whatever
            // order the map gives them in, as the journal's line is done
            // again to a table read from the drive, #3047.)
            let taken: Vec<(Object, V)> = keys.iter().filter_map(|key| map.remove(key).map(|value| (renamed(from, to, key), value))).collect();
            map.extend(taken);
            keys.len()
        }
        let moved = take(&mut self.stored, from, to) + take(&mut self.labels, from, to);
        take(&mut self.owners, from, to);
        moved > 0
    }
}

/// A drive C:'s table, and how it stands with its files on the drive
/// (`kept`, `kept_log`).
pub(super) struct Drive {
    /// The host folder that is the drive.
    pub(super) root: std::path::PathBuf,
    pub(super) kept: Kept,
}

/// Everything kept: the kernel's named objects (for as long as OTW runs),
/// and per drive C: its files, folders and registry keys, kept on the
/// drive (`kept`, #536). The unit tests give each test thread a drive of
/// its own; OTW itself has one.
#[derive(Default)]
pub(super) struct State {
    kernel: Table,
    pub(super) drives: Vec<Drive>,
}

pub(super) fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl State {
    /// The drive C: the running thread uses, read from the drive when it
    /// is new here.
    fn drive(&mut self) -> &mut Drive {
        let root = crate::win32::crt::drive_root();
        if let Some(index) = self.drives.iter().position(|d| d.root == root) {
            return &mut self.drives[index];
        }
        let kept = super::kept::with_files(&root, Kept::load);
        if kept.table.has(true) {
            ANY_FILE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if kept.table.has(false) {
            ANY_KEY.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.drives.push(Drive { root, kept });
        self.drives.last_mut().expect("just pushed")
    }

    /// The table `object` is kept in.
    fn table(&mut self, object: &Object) -> &mut Table {
        match object {
            Object::Kernel(_) => &mut self.kernel,
            _ => &mut self.drive().kept.table,
        }
    }
}

/// Look at what is kept for `object`'s kind and place.
fn with<R>(object: &Object, f: impl FnOnce(&Table) -> R) -> R {
    f(state().table(object))
}

/// Change what is kept for `object`'s kind and place: `f` looks at it and
/// says what changes. It is so at once, for every process; when it is on
/// the drive is `kept_writer`'s business.
fn change<R>(object: &Object, f: impl FnOnce(&Table) -> (R, Vec<Op>)) -> R {
    let mut state = state();
    if matches!(object, Object::Kernel(_)) {
        let (result, ops) = f(&state.kernel);
        for op in &ops {
            state.kernel.apply(op);
        }
        return result;
    }
    let drive = state.drive();
    let (result, ops) = f(&drive.kept.table);
    for op in ops {
        drive.kept.change(op);
    }
    // (Asked only until it is so: the table is looked through, #3047.)
    if !ANY_FILE.load(std::sync::atomic::Ordering::Relaxed) && drive.kept.table.has(true) {
        ANY_FILE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if !ANY_KEY.load(std::sync::atomic::Ordering::Relaxed) && drive.kept.table.has(false) {
        ANY_KEY.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    super::kept_writer::changed(drive.kept.urgent(), drive.kept.waiting());
    result
}

pub use super::kept_writer::{flush, settle};

/// Whether a DACL, label or owner is kept for a file or folder on some
/// drive: until one is, the file layer's checks need not look (most runs
/// set none). What the drive keeps is read the first time it is asked.
static ANY_FILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a DACL, label or owner is kept for a registry key: until one
/// is, the registry's checks of a token in no sandbox need not look.
static ANY_KEY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether anything is kept for files and folders (see [`ANY_FILE`]).
pub fn any_file_security() -> bool {
    ANY_FILE.load(std::sync::atomic::Ordering::Relaxed) || {
        loaded();
        ANY_FILE.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Whether anything is kept for registry keys (see [`ANY_KEY`]).
pub fn any_key_security() -> bool {
    ANY_KEY.load(std::sync::atomic::Ordering::Relaxed) || {
        loaded();
        ANY_KEY.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Read what the running thread's drive keeps, if that is not done yet.
fn loaded() {
    state().drive();
}

/// Whether anything is kept for `object`'s kind (files, keys); kernel
/// objects always look.
fn any_for(object: &Object) -> bool {
    match object {
        Object::File(_) => any_file_security(),
        Object::Key(_) => any_key_security(),
        Object::Kernel(_) => true,
    }
}

/// `object`'s owner, if OTW knows it.
pub fn owner(object: &Object) -> Option<Sid> {
    if !any_for(object) {
        return None;
    }
    with(object, |t| t.owners.get(object).cloned())
}

/// Make `owner` `object`'s owner.
pub fn set_owner(object: Object, owner: Sid) {
    if owner_is(&object, &owner) {
        return;
    }
    let key = object.clone();
    change(&key, |_| ((), vec![Op::Owner(object, owner)]));
}

/// Whether OTW knows `owner` as `object`'s owner already.
fn owner_is(object: &Object, owner: &Sid) -> bool {
    any_for(object) && with(object, |t| t.owners.get(object) == Some(owner))
}

/// A file, folder or registry key `owner` just made: its owner is kept
/// when a DACL is kept on it or above it (so an inherited CREATOR OWNER
/// entry, and the owner's right to change the DACL, are its creator's);
/// elsewhere nothing needs it.
pub fn created(object: Object, owner: Sid) {
    if !any_for(&object) {
        return;
    }
    let kept = with(&object, |t| object.chain().iter().any(|link| t.stored.contains_key(link)));
    if kept {
        set_owner(object, owner);
    }
}

/// Forget what was kept for a file, folder or registry key that is not
/// there (any more) and for everything below it: a new one made in its
/// place starts with what it inherits, not with what an old one of that
/// name had (#530, #538); a deleted one's goes with it (#536).
pub fn forget_tree(object: &Object) {
    if !any_for(object) {
        return;
    }
    let found = with(object, |t| t.stored.keys().chain(t.labels.keys()).chain(t.owners.keys()).any(|o| under(object, o)));
    if found {
        change(object, |_| ((), vec![Op::Prune(object.clone())]));
    }
}

/// A file or folder (`folder`), or a registry key, was moved or renamed
/// from `from` to `to` (#536): what was kept for it and below it goes
/// with it, as Windows keeps a descriptor with its file (NTFS) or key
/// (the hive), and what was at `to` before (a file it replaced) is
/// forgotten. As on Windows, a file or folder moved within its drive
/// keeps what it inherited where it was: the entries the folders above
/// its old place handed down to it are written into its own DACL (marked
/// inherited), protected when they were all it had; one moved to another
/// drive is a new file there and inherits from its new folder.
pub fn moved(from: &Object, to: &Object, folder: bool) {
    if from == to || !any_for(from) {
        return;
    }
    let same_drive = match (from, to) {
        (Object::File(f), Object::File(t)) => f.first() == t.first(),
        (Object::Key(_), Object::Key(_)) => true,
        _ => false,
    };
    change(from, |t| {
        let stamp = if same_drive && matches!(from, Object::File(_)) { carried(t, from, folder) } else { None };
        let mut ops = vec![Op::Prune(to.clone()), if same_drive { Op::Move(from.clone(), to.clone()) } else { Op::Prune(from.clone()) }];
        ops.extend(stamp.map(|stamp| Op::Dacl(to.clone(), stamp)));
        ((), ops)
    });
}

/// A rename or move on a drive in two steps (#3067): what is kept for
/// `from` is written under `to` before the rename (so the object is
/// covered under both names while the drive renames), then `from`'s is
/// forgotten once the rename succeeded, or `to`'s restored if it failed.
pub struct CoveredMove {
    from: Object,
    to: Object,
    old_to: Vec<Op>,
    changed_to: bool,
    had_from: bool,
}

fn sorted_under<V: Clone>(map: &HashMap<Object, V>, root: &Object) -> Vec<(Object, V)> {
    let mut items: Vec<(Object, V)> = map.iter().filter(|(o, _)| under(root, o)).map(|(o, v)| (o.clone(), v.clone())).collect();
    items.sort_by(|(a, _), (b, _)| a.sort_key().cmp(&b.sort_key()));
    items
}

/// Step one of a rename or move of `from` (`folder` when a directory) to
/// `to` (#3067): put `from`'s entries under `to` (replacing anything kept
/// there) and settle the journal before the drive renames. None when
/// neither end has anything kept, or one is the other or inside it.
pub fn cover_move(from: &Object, to: &Object, folder: bool) -> Option<CoveredMove> {
    if under(from, to) || under(to, from) || (!any_for(from) && !any_for(to)) {
        return None;
    }
    let same_drive = match (from, to) {
        (Object::File(f), Object::File(t)) => f.first() == t.first(),
        (Object::Key(_), Object::Key(_)) => true,
        _ => false,
    };
    let covered = change(from, |t| {
        let mut old_to: Vec<Op> = sorted_under(&t.stored, to).into_iter().map(|(o, s)| Op::Dacl(o, s)).collect();
        old_to.extend(sorted_under(&t.labels, to).into_iter().map(|(o, l)| Op::Label(o, l)));
        old_to.extend(sorted_under(&t.owners, to).into_iter().map(|(o, s)| Op::Owner(o, s)));
        let had_from = t.stored.keys().chain(t.labels.keys()).chain(t.owners.keys()).any(|o| under(from, o));
        let mut for_to = Vec::new();
        if same_drive {
            let stamp = if matches!(from, Object::File(_)) { carried(t, from, folder) } else { None };
            for (o, s) in sorted_under(&t.stored, from) {
                if o != *from || stamp.is_none() {
                    for_to.push(Op::Dacl(renamed(from, to, &o), s));
                }
            }
            if let Some(stamp) = stamp {
                for_to.push(Op::Dacl(to.clone(), stamp));
            }
            for_to.extend(sorted_under(&t.labels, from).into_iter().map(|(o, l)| Op::Label(renamed(from, to, &o), l)));
            for_to.extend(sorted_under(&t.owners, from).into_iter().map(|(o, s)| Op::Owner(renamed(from, to, &o), s)));
        }
        let changed_to = !old_to.is_empty() || !for_to.is_empty();
        if !changed_to && !had_from {
            return (None, Vec::new());
        }
        let mut ops = Vec::new();
        if !old_to.is_empty() {
            ops.push(Op::Prune(to.clone()));
        }
        ops.extend(for_to);
        (Some(CoveredMove { from: from.clone(), to: to.clone(), old_to, changed_to, had_from }), ops)
    });
    if covered.as_ref().is_some_and(|c| c.changed_to) {
        super::kept_writer::settle();
    }
    covered
}

impl CoveredMove {
    /// Step two after the rename succeeded: forget `from` and settle.
    pub fn finish(self) {
        if self.had_from {
            change(&self.from, |_| ((), vec![Op::Prune(self.from.clone())]));
            super::kept_writer::settle();
        }
    }

    /// Roll back `to` after the rename failed (`to_there`: whether `to`
    /// is still on the drive).
    pub fn cancel(self, to_there: bool) {
        if self.changed_to {
            change(&self.to, |_| {
                let mut ops = vec![Op::Prune(self.to.clone())];
                if to_there {
                    ops.extend(self.old_to);
                }
                ((), ops)
            });
            super::kept_writer::settle();
        }
    }
}

/// The DACL a file or folder at `object` keeps when it is moved within its
/// drive: its own entries, then what the folders above it hand down to it
/// (its kind's), marked inherited; protected when the folders' entries
/// ended at a protected DACL (nothing of the place's own came in). None
/// when nothing is handed down to it (it keeps its own, if any, as it is)
/// or its own DACL is protected or NULL.
fn carried(table: &Table, object: &Object, folder: bool) -> Option<Stored> {
    let own = table.stored.get(object);
    if own.is_some_and(|s| s.protected || s.dacl.is_none()) {
        return None;
    }
    let owner = table.owners.get(object).cloned();
    let (inherited, complete) = handed_down(table, object, folder, owner.as_ref())?;
    let mut aces: Vec<Ace> = own.and_then(|s| s.dacl.as_deref()).map(|d| acl::parse(d).unwrap_or_default()).unwrap_or_default();
    aces.extend(inherited);
    let control = own.map_or(default_control(complete), |s| s.control | if complete { SE_DACL_PROTECTED } else { 0 });
    Some(Stored { dacl: Some(acl::build(&aces)), protected: complete, control })
}

/// What the folders above `object` (a file, or a folder: `folder`) hand
/// down to it, as Windows writes inherited entries into a new object's
/// DACL: nearest first, up to a protected DACL (then `complete`). None
/// when none of them has a DACL kept.
fn handed_down(table: &Table, object: &Object, folder: bool, owner: Option<&Sid>) -> Option<(Vec<Ace>, bool)> {
    let mut aces = Vec::new();
    let mut any = false;
    for (distance, link) in object.chain().iter().enumerate().skip(1) {
        let Some(entry) = table.stored.get(link) else {
            continue;
        };
        any = true;
        if let Some(dacl) = &entry.dacl {
            for ace in acl::parse(dacl).unwrap_or_default() {
                aces.extend(inherit(&ace, distance, folder, owner));
            }
        }
        if entry.protected {
            return Some((aces, true));
        }
    }
    any.then_some((aces, false))
}

/// The entries `ace`, on a folder `distance` levels above an object (a
/// folder, or a file), gives that object, as Windows' inheritance writes
/// them (marked INHERITED): none unless it is inheritable by the object's
/// kind (OBJECT_INHERIT for files, CONTAINER_INHERIT for folders; a
/// no-propagate one only one level down); a folder keeps an entry's
/// inheritance flags so it hands it on (inherit-only when only files
/// inherit it); a CREATOR OWNER entry is the owner's (and, on a folder
/// that hands it on, stays CREATOR OWNER's, inherit-only, beside it); so
/// is an inherit-only one with generic rights, as Windows splits it
/// (`(A;OICIIO;GA;;;SY)` on `C:\` gives a folder below `(A;ID;GA;;;SY)`,
/// shown mapped to FA, and `(A;OICIIOID;GA;;;SY)`; icacls shows a Program
/// Files folder's TrustedInstaller `(I)(F)` and `(I)(CI)(IO)(F)`). Entries
/// a program set that apply where they are set keep their generic rights
/// in OTW until shown, but Windows mapped them then: those are not split. The rules are
/// [`super::private::inherit_ace`]'s, shared with
/// CreatePrivateObjectSecurity; the rights are mapped by whoever shows
/// or checks them.
fn inherit(ace: &Ace, distance: usize, folder: bool, owner: Option<&Sid>) -> Vec<Ace> {
    if ace.flags & NO_PROPAGATE_INHERIT != 0 && distance > 1 {
        return Vec::new();
    }
    let creators = super::private::Creators { owner, group: None };
    super::private::inherit_split(ace, folder, &[], creators, None, true, ace.flags & INHERIT_ONLY != 0)
}

/// A place's own security, as Windows sets it up (#452,
/// `access::place`): the folder or key at its top, the DACL there (with
/// what it hands down), how that DACL is shown, and the owners OTW gives
/// it and what is below it when it knows none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub root: Object,
    pub dacl: Vec<Ace>,
    /// SE_DACL_PROTECTED, SE_DACL_AUTO_INHERITED as shown on the root;
    /// auto-inherited: what it hands down is marked INHERITED.
    pub control: u16,
    pub root_owner: Sid,
    pub owner: Sid,
    /// The label the place gives what is in it (`AppData\LocalLow`'s,
    /// an AppContainer's folder's: Low), handed down from its top.
    pub label: Option<Label>,
}

/// What GetNamedSecurityInfo and GetSecurityInfo give for a file, a
/// folder or a key (#452): its DACL as Windows shows it, its owner, its
/// mandatory label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// The DACL's entries (None: a NULL DACL): its own, then what the
    /// folders or keys above it hand down (nearest first, up to a
    /// protected DACL or the place's top), generic rights made the kind's
    /// in the entries that apply to it.
    pub dacl: Option<Vec<Ace>>,
    /// SE_DACL_PROTECTED, SE_DACL_AUTO_INHERITED.
    pub control: u16,
    pub owner: Sid,
    /// Its label's SACL entry, if it has a label.
    pub label: Option<Ace>,
}

/// What `token` is shown of `object` (a file, folder or key; `place`
/// the place it is in): see [`View`]. Entries handed down by a DACL that
/// is auto-inherited are marked INHERITED; those from one made with a
/// descriptor or set with SetFileSecurity are not, as on Windows (the
/// windows-latest runner, testdata/namedsec-appcontainer-objects-
/// windows.txt).
pub fn view(object: &Object, place: &Place) -> View {
    let mapping = if matches!(object, Object::Key(_)) { KEY_MAPPING } else { FILE_MAPPING };
    let chain = object.chain();
    let (stored, kept_owner): (Vec<Option<Stored>>, Option<Sid>) = if any_for(object) {
        with(object, |t| (chain.iter().map(|link| t.stored.get(link).cloned()).collect(), t.owners.get(object).cloned()))
    } else {
        (vec![None; chain.len()], None)
    };
    let owner = kept_owner.unwrap_or_else(|| if *object == place.root { place.root_owner.clone() } else { place.owner.clone() });
    let folder = is_folder(object).unwrap_or(matches!(object, Object::Key(_)));
    let depth = |o: &Object| match o {
        Object::File(p) | Object::Key(p) => p.len(),
        Object::Kernel(_) => 0,
    };
    let root_depth = depth(&place.root);
    let label = view_label(object, place, folder);
    let map = |aces: Vec<Ace>| -> Vec<Ace> {
        aces.into_iter()
            .map(|mut ace| {
                if ace.kind <= ACCESS_DENIED && ace.flags & INHERIT_ONLY == 0 {
                    ace.mask = mapping.map(ace.mask);
                }
                ace
            })
            .collect()
    };
    let own = stored[0].clone();
    if own.is_none() && *object == place.root {
        return View { dacl: Some(map(place.dacl.clone())), control: place.control, owner, label };
    }
    if let Some(Stored { dacl: None, control, .. }) = &own {
        return View { dacl: None, control: *control, owner, label };
    }
    let mut aces: Vec<Ace> = own.as_ref().and_then(|s| s.dacl.as_deref()).map(|d| acl::parse(d).unwrap_or_default()).unwrap_or_default();
    let mut auto = None;
    let hand_down = |aces: &mut Vec<Ace>, from: &[Ace], distance: usize, marked: bool| {
        for ace in from {
            for mut got in inherit(ace, distance, folder, Some(&owner)) {
                if !marked {
                    got.flags &= !acl::INHERITED;
                }
                aces.push(got);
            }
        }
    };
    if !own.as_ref().is_some_and(|s| s.protected) {
        for (distance, link) in chain.iter().enumerate().skip(1) {
            let at_root = depth(link) <= root_depth;
            if let Some(entry) = &stored[distance] {
                let marked = entry.control & SE_DACL_AUTO_INHERITED != 0;
                auto.get_or_insert(marked);
                if let Some(dacl) = &entry.dacl {
                    hand_down(&mut aces, &acl::parse(dacl).unwrap_or_default(), distance, marked);
                }
                if entry.protected {
                    break;
                }
            }
            if at_root {
                let marked = place.control & SE_DACL_AUTO_INHERITED != 0;
                auto.get_or_insert(marked);
                hand_down(&mut aces, &place.dacl, depth(object) - root_depth, marked);
                break;
            }
        }
    }
    let control = own.map_or_else(|| if auto.unwrap_or(false) { SE_DACL_AUTO_INHERITED } else { 0 }, |s| s.control);
    View { dacl: Some(map(aces)), control, owner, label }
}

/// The label entry Windows shows for `object` (a `folder` or not) in
/// `place`: its own, one handed down to it (marked INHERITED, and, on a
/// folder, with the flags that hand it on), or the place's.
fn view_label(object: &Object, place: &Place, folder: bool) -> Option<Ace> {
    let shown = |label: Label, inherited: bool| {
        let flags = label.flags();
        if !inherited {
            return label.ace(flags);
        }
        let on = if folder && flags & NO_PROPAGATE_INHERIT == 0 { flags & (OBJECT_INHERIT | CONTAINER_INHERIT) } else { 0 };
        label.ace(acl::INHERITED | on)
    };
    if let Some((label, inherited)) = label_entry(object) {
        return Some(shown(label, inherited));
    }
    let label = place.label?;
    Some(shown(label, *object != place.root))
}

/// The files and folders below `object` (not itself) that have a DACL
/// kept on them.
pub fn kept_below(object: &Object) -> Vec<Object> {
    if !any_file_security() {
        return Vec::new();
    }
    let Object::File(parts) = object else {
        return Vec::new();
    };
    with(object, |t| t.stored.keys().filter(|o| matches!(o, Object::File(p) if p.len() > parts.len() && p[..parts.len()] == parts[..])).cloned().collect())
}

/// Let go of what is kept for the running thread's drive C: (written to
/// it first), as a restart does: the next question reads it from the
/// drive.
#[cfg(any(test, feature = "testing"))]
pub fn restart() {
    flush();
    forget_drive();
}

/// Let go of what is in memory for the running thread's drive C: without
/// writing it, as a crash or a power cut does: the next question reads
/// only what reached the drive before.
#[cfg(any(test, feature = "testing"))]
pub(super) fn forget_drive() {
    super::kept_writer::forget_unsettled();
    let mut state = state();
    let root = crate::win32::crt::drive_root();
    state.drives.retain(|d| d.root != root);
}

/// ERROR_INVALID_ACL.
const INVALID_ACL: u32 = 1336;

/// Set `object`'s DACL (`None`: a NULL DACL), protected from inheritance
/// or not. Err(ERROR_INVALID_ACL) for one that does not parse.
pub fn set(object: Object, dacl: Option<&[u8]>, protected: bool) -> Result<(), u32> {
    set_shown(object, dacl, protected, default_control(protected))
}

/// [`set`], with the control Windows shows for it (SE_DACL_PROTECTED,
/// SE_DACL_AUTO_INHERITED; see [`Stored::control`]).
pub fn set_shown(object: Object, dacl: Option<&[u8]>, protected: bool, control: u16) -> Result<(), u32> {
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
    let key = object.clone();
    change(&key, |_| ((), vec![Op::Dacl(object, Stored { dacl: dacl.map(<[u8]>::to_vec), protected, control })]));
    Ok(())
}

/// The DACL set on `object`: None if none was, Some(None) for a NULL one.
pub fn dacl(object: &Object) -> Option<Option<Vec<u8>>> {
    if !any_for(object) {
        return None;
    }
    with(object, |t| t.stored.get(object).map(|s| s.dacl.clone()))
}

/// Whether `object`'s DACL is shown protected (SE_DACL_PROTECTED): set so,
/// or made with a descriptor that was.
pub fn shown_protected(object: &Object) -> bool {
    any_for(object) && with(object, |t| t.stored.get(object).is_some_and(|s| s.control & SE_DACL_PROTECTED != 0))
}

/// Whether `object`'s DACL was set protected.
pub fn protected(object: &Object) -> bool {
    any_for(object) && with(object, |t| t.stored.get(object).is_some_and(|s| s.protected))
}

/// Forget `object`'s DACL, label and owner (it is gone).
pub fn forget(object: &Object) {
    if !any_for(object) {
        return;
    }
    change(object, |_| ((), vec![Op::Forget(object.clone())]));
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

/// CREATOR OWNER: in an inheritable entry, whoever owns what inherits it.
const CREATOR_OWNER: &str = "S-1-3-0";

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

/// What a file's object is, for what it inherits from the folders above
/// it (#536): files take the entries marked OBJECT_INHERIT, folders those
/// marked CONTAINER_INHERIT. Registry keys are all containers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// Look on the drive. One that is not there takes both, as OTW did
    /// before it knew.
    Find,
}

/// Whether the file or folder `object` is a folder: None when it is not
/// on the drive. Keys are containers.
fn is_folder(object: &Object) -> Option<bool> {
    let Object::File(parts) = object else {
        return Some(true);
    };
    let path = format!("{}\\{}", parts[0], parts[1..].join("\\"));
    let host = crate::win32::crt::host_path(path.as_bytes())?;
    std::fs::metadata(&host).ok().map(|m| m.is_dir())
}

/// The entries of the access lists set on `object` and the folders or
/// keys above it that apply to it, nearest first (its own, then the
/// inheritable ones above, by its kind: [`Kind`]), up to and including
/// the first DACL set protected. None when nothing is set on the chain;
/// Some((entries, complete)), `complete` when the chain ended at a
/// protected DACL or a NULL one on the object itself (Some(None) entries:
/// that NULL DACL), so nothing the places' own lists grant is inherited
/// into it.
fn chain_entries(object: &Object, kind: Kind) -> Option<(Option<Vec<Ace>>, bool)> {
    // An inherited entry for CREATOR OWNER is, on what inherits it, an
    // entry for that object's owner (when OTW knows it; else nobody's).
    let creator_owner = Sid::parse(CREATOR_OWNER).expect("well-known SIDs parse");
    let mut folder: Option<Option<bool>> = match (object, kind) {
        (Object::Key(_), _) | (_, Kind::Folder) => Some(Some(true)),
        (_, Kind::File) => Some(Some(false)),
        _ => None,
    };
    let mut state = state();
    let store = state.table(object);
    let own = store.owners.get(object).cloned();
    let mut aces = Vec::new();
    let mut any = false;
    for (distance, link) in object.chain().iter().enumerate() {
        let Some(entry) = store.stored.get(link) else {
            continue;
        };
        any = true;
        let Some(dacl) = &entry.dacl else {
            // A NULL DACL on the object itself; above, it hands nothing down.
            if distance == 0 {
                return Some((None, true));
            }
            if entry.protected {
                return Some((Some(aces), true));
            }
            continue;
        };
        for mut ace in acl::parse(dacl).unwrap_or_default() {
            let flags = ace.flags;
            let applies = if distance == 0 {
                flags & INHERIT_ONLY == 0
            } else if flags & (OBJECT_INHERIT | CONTAINER_INHERIT) == 0 || (flags & NO_PROPAGATE_INHERIT != 0 && distance > 1) {
                false
            } else if flags & OBJECT_INHERIT != 0 && flags & CONTAINER_INHERIT != 0 {
                true
            } else {
                match *folder.get_or_insert_with(|| is_folder(object)) {
                    Some(true) => flags & CONTAINER_INHERIT != 0,
                    Some(false) => flags & OBJECT_INHERIT != 0,
                    None => true,
                }
            };
            if applies {
                // Inherited: it applies to the object (inherit-only no more).
                ace.flags &= !INHERIT_ONLY;
                if distance > 0 && ace.sid.as_ref() == Some(&creator_owner) {
                    match &own {
                        Some(owner) => ace.sid = Some(owner.clone()),
                        None => continue,
                    }
                }
                aces.push(ace);
            }
        }
        if entry.protected {
            return Some((Some(aces), true));
        }
    }
    any.then_some((Some(aces), false))
}

/// What the access lists set on `object` (and inherited from above it)
/// say to `token`'s package pass for `desired` (specific rights, mapped
/// with `mapping`): Some(true) granted, Some(false) denied, None nothing
/// either way (the places' own access lists, inherited into it, decide).
/// Always None for a token in no AppContainer.
///
/// As the windows-latest runner showed for files and keys (#449,
/// scripts/windows-oracle/namedsec.c `appcontainer-objects`), as for
/// pipes (#447): only allowing entries count (one denying the package,
/// ALL APPLICATION PACKAGES or a capability, before or after the grant,
/// took nothing); a NULL DACL grants nothing; a protected DACL that does
/// not grant it denies (nothing above, or of the place, is inherited).
pub fn package_verdict(token: &Token, object: &Object, desired: u32, mapping: Mapping) -> Option<bool> {
    let ours = package_sids(token)?;
    let (aces, complete) = chain_entries(object, Kind::Find)?;
    let Some(aces) = aces else {
        return Some(false);
    };
    let granted = rights_granted(&aces, &ours, &[], mapping);
    if desired & !granted == 0 {
        Some(true)
    } else if complete {
        Some(false)
    } else {
        None
    }
}

/// What the access lists set on `object` (and above it) say to an
/// AppContainer token's first pass, as its user and groups, for `desired`
/// (#449): Some(true) granted, Some(false) denied (an entry denies a
/// right asked for before one grants it, or the chain ends protected
/// without granting it), None nothing either way (the place's own
/// lists, inherited, decide). A NULL DACL on the object grants it.
/// Always None for a token in no AppContainer.
pub fn user_verdict(token: &Token, object: &Object, desired: u32, mapping: Mapping) -> Option<bool> {
    package_sids(token)?;
    first_pass(token, object, desired, mapping, Kind::Find)
}

/// What the access lists set on `object` (and inherited from above it)
/// say to any token, as its user and groups, for `desired` (#530): the
/// same answer as [`user_verdict`] gives an AppContainer's first pass.
/// Some(false): an entry denies a right asked for before one grants it,
/// or the chain ends at a protected DACL (or one a program made the
/// object with) that does not grant it; Some(true): the entries grant it
/// all (a NULL DACL grants everything); None: they say nothing either
/// way, and what the place grants, inherited into it, decides.
pub fn dacl_verdict(token: &Token, object: &Object, desired: u32, mapping: Mapping) -> Option<bool> {
    dacl_verdict_as(token, object, Kind::Find, desired, mapping)
}

/// [`dacl_verdict`] for a file or folder whose kind the caller knows (one
/// being made: a new file, a new folder).
pub fn dacl_verdict_as(token: &Token, object: &Object, kind: Kind, desired: u32, mapping: Mapping) -> Option<bool> {
    if !any_for(object) {
        return None;
    }
    first_pass(token, object, desired, mapping, kind)
}

fn first_pass(token: &Token, object: &Object, desired: u32, mapping: Mapping, kind: Kind) -> Option<bool> {
    let (aces, complete) = chain_entries(object, kind)?;
    let Some(aces) = aces else {
        return Some(true);
    };
    let (granted, denied) = user_rights(token, &aces, mapping);
    if desired & !granted == 0 {
        Some(true)
    } else if complete || desired & denied != 0 {
        Some(false)
    } else {
        None
    }
}

/// What a DACL's entries grant and deny `token` as its user and groups
/// (the first pass): allowing entries for its enabled SIDs, denying ones
/// for those and its deny-only ones.
fn user_rights(token: &Token, aces: &[Ace], mapping: Mapping) -> (u32, u32) {
    rights_and_denials(aces, &token.granting_sids(), &denying_sids(token), mapping)
}

/// The SIDs a denying entry names `token` by: its enabled ones and its
/// deny-only ones.
fn denying_sids(token: &Token) -> Vec<Sid> {
    let mut denying = token.granting_sids();
    denying.extend(token.groups().into_iter().filter(|(_, a)| a & super::token::GROUP_USE_FOR_DENY_ONLY != 0).map(|(sid, _)| sid));
    denying.extend(token.limits.deny_only.iter().cloned());
    denying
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

/// The owner a new object of `token`'s gets (its TokenOwner on Windows):
/// an elevated administrator's objects are the Administrators group's
/// (unless a sandbox made the group deny-only: then the user's, #441),
/// LocalSystem's its own, anyone else's the user's.
pub fn default_owner(token: &Token) -> Sid {
    let system = Sid::parse(sid::LOCAL_SYSTEM).expect("well-known SIDs parse");
    let admins = Sid::parse(sid::ADMINISTRATORS).expect("well-known SIDs parse");
    if token.user.sid == system {
        system
    } else if token.is_admin() && token.is_member(&admins) {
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
    acl::build(&[allow(mapping.all, first), allow(mapping.all, system), allow(read, token.logon_sid())])
}

/// The DACL Windows gives a named pipe that `token`'s process makes
/// without a descriptor (#442; the windows-latest runner,
/// scripts/windows-oracle/namedsec.c): full control for SYSTEM,
/// Administrators and the creator's owner, reading for Everyone and
/// ANONYMOUS LOGON (`(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;<owner>)
/// (A;;FR;;;WD)(A;;FR;;;AN)`), whoever made it. So a client that is not
/// an administrator, the creator or SYSTEM (an unelevated process
/// opening an elevated one's pipe, a sandboxed one) may read it but not
/// write to it.
///
/// A pipe an AppContainer (or LPAC) process makes also grants its package
/// full control, after Administrators (#447:
/// `(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;<package>)(A;;FA;;;<owner>)
/// (A;;FR;;;WD)(A;;FR;;;AN)`), so the processes of its package open it;
/// another package's do not.
pub fn named_pipe_dacl(token: &Token) -> Vec<u8> {
    let parse = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
    let allow = |mask: u32, sid: Sid| Ace::new(ACCESS_ALLOWED, 0, mask, sid);
    let all = FILE_MAPPING.all;
    let read = FILE_MAPPING.read;
    let mut aces = vec![allow(all, parse(sid::LOCAL_SYSTEM)), allow(all, parse(sid::ADMINISTRATORS))];
    if let Some(app_container) = &token.limits.app_container {
        aces.push(allow(all, app_container.package.clone()));
    }
    aces.extend([allow(all, default_owner(token)), allow(read, parse(sid::EVERYONE)), allow(read, parse("S-1-5-7"))]);
    acl::build(&aces)
}

/// FILE_CREATE_PIPE_INSTANCE: what making another instance of a pipe
/// asks of the pipe (the same bit as FILE_APPEND_DATA).
pub const FILE_CREATE_PIPE_INSTANCE: u32 = 0x4;

/// Whether `token`'s SIDs pass both of Windows' checks for an entry
/// granting any of `grantees`: one of its enabled SIDs is there and, for
/// a restricted token, one of its restricting SIDs too.
fn granted_to(token: &Token, grantees: &[Sid]) -> bool {
    let first = token.granting_sids().iter().any(|sid| grantees.contains(sid));
    let second = !token.is_restricted() || token.limits.restricting.iter().any(|sid| grantees.contains(sid));
    first && second
}

/// Whether `token` may make a new named event, mutex, semaphore, timer
/// or section in its session's namespace (`global` false) or in
/// `Global\`: what the directory's DACL and label let it make there
/// (DIRECTORY_CREATE_OBJECT), as the windows-latest runner showed (#441):
/// - `\Sessions\<n>\BaseNamedObjects` lets SYSTEM, Administrators, the
///   session's user and its logon SID make objects (Everyone may only
///   look); `\BaseNamedObjects` lets Everyone. A restricted token needs
///   one of them among its restricting SIDs too: Chromium's sandbox adds
///   the logon SID to them (USER_LIMITED) "to be able to create objects
///   in BNO"; a lockdown token (only the NULL SID) makes none anywhere.
/// - Both are labelled Low, no-write-up: a Low process may make objects,
///   an Untrusted one may not.
pub fn may_create_named(token: &Token, global: bool) -> bool {
    if token.integrity_rid() < super::token::LOW {
        return false;
    }
    let parse = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
    let mut grantees = vec![parse(sid::LOCAL_SYSTEM)];
    if global {
        grantees.push(parse(sid::EVERYONE));
    } else {
        grantees.extend([parse(sid::ADMINISTRATORS), logon_sid()]);
        if !token.separate_logon {
            grantees.push(token.user.sid.clone());
        }
    }
    granted_to(token, &grantees)
}

/// Whether `token` may make a pipe of a new name: the pipe file system
/// lets Everyone (a sandbox's lockdown token, with Everyone deny-only
/// and only the NULL SID restricting, may not; #442).
pub fn may_create_pipe(token: &Token) -> bool {
    granted_to(token, &[Sid::parse(sid::EVERYONE).expect("well-known SIDs parse")])
}

/// Whether `token` may make a section in `Global\`: only with
/// SeCreateGlobalPrivilege, which an elevated administrator's token has
/// (and LocalSystem's) and a standard, UAC-filtered or sandboxed one has
/// not (#438). Events, mutexes and the like need no privilege there.
pub fn may_create_global_section(token: &Token) -> bool {
    token.is_admin() && !token.limits.no_privileges
}

/// The label Windows gives what `token`'s process makes with no label
/// of its own: none at Medium and above (an object with none counts as
/// Medium), its own level with no-write-up below (#441: a Low process's
/// events, sections and pipes are `S:(ML;;NW;;;LW)`), so other Low
/// processes may write to them.
pub fn creator_label(token: &Token) -> Option<Label> {
    let rid = token.integrity_rid();
    (rid < super::token::MEDIUM).then_some(Label { rid, policy: NO_WRITE_UP })
}

/// A mandatory label: the integrity level's RID and its policy
/// (SYSTEM_MANDATORY_LABEL_NO_WRITE_UP 1, NO_READ_UP 2, NO_EXECUTE_UP 4).
/// A label set on a folder or key may be handed down (#452): its entry's
/// inheritance flags (OBJECT_INHERIT, CONTAINER_INHERIT, NO_PROPAGATE,
/// INHERIT_ONLY) are kept in the policy's top byte ([`Label::flags`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label {
    pub rid: u32,
    pub policy: u32,
}

/// Where a label's entry flags are in its policy.
const LABEL_FLAGS_SHIFT: u32 = 24;

impl Label {
    /// The label entry's inheritance flags.
    pub fn flags(&self) -> u8 {
        (self.policy >> LABEL_FLAGS_SHIFT) as u8 & (OBJECT_INHERIT | CONTAINER_INHERIT | NO_PROPAGATE_INHERIT | INHERIT_ONLY)
    }

    /// The policy alone (no flags).
    pub fn mask(&self) -> u32 {
        self.policy & ((1 << LABEL_FLAGS_SHIFT) - 1)
    }

    /// The SACL entry for it (SYSTEM_MANDATORY_LABEL_ACE), with `flags`.
    pub fn ace(&self, flags: u8) -> Ace {
        let sid = Sid::new(16, &[self.rid]);
        Ace { kind: MANDATORY_LABEL, flags, mask: 0, sid: None, body: [self.mask().to_le_bytes().as_slice(), &sid.to_bytes()].concat() }
    }
}

/// SYSTEM_MANDATORY_LABEL_NO_WRITE_UP.
pub const NO_WRITE_UP: u32 = 1;
/// SYSTEM_MANDATORY_LABEL_NO_READ_UP.
pub const NO_READ_UP: u32 = 2;

/// SYSTEM_MANDATORY_LABEL_ACE_TYPE.
pub const MANDATORY_LABEL: u8 = 0x11;

/// The mandatory label in a SACL, if it has one (its first label ACE:
/// mask the policy, then the `S-1-16-<rid>` SID).
pub fn label_of(sacl: &[u8]) -> Option<Label> {
    acl::parse(sacl).ok()?.into_iter().find_map(|ace| {
        if ace.kind != MANDATORY_LABEL || ace.body.len() < 12 {
            return None;
        }
        let policy = u32::from_le_bytes(ace.body[..4].try_into().ok()?) & 0xFF;
        let sid = Sid::from_bytes(&ace.body[4..])?;
        let text = sid.to_string();
        let rid = text.strip_prefix("S-1-16-")?.parse().ok()?;
        let flags = ace.flags & (OBJECT_INHERIT | CONTAINER_INHERIT | NO_PROPAGATE_INHERIT | INHERIT_ONLY);
        Some(Label { rid, policy: policy | u32::from(flags) << LABEL_FLAGS_SHIFT })
    })
}

/// Give `object` a mandatory label (from its creator's descriptor, or
/// its creator's level below Medium: `creator_label`). An object with
/// none is Medium, and Windows gives none to what a process at Medium or
/// above makes without one: an elevated process's objects are not High
/// (#438).
pub fn set_label(object: Object, label: Label) {
    let key = object.clone();
    change(&key, |_| ((), vec![Op::Label(object, label)]));
}

/// Take `object`'s own mandatory label away (LABEL_SECURITY_INFORMATION
/// with no label in the SACL, #452): it is Medium again, or what the
/// folders or keys above it hand down.
pub fn remove_label(object: &Object) {
    if !any_for(object) || with(object, |t| !t.labels.contains_key(object)) {
        return;
    }
    change(object, |_| ((), vec![Op::Unlabel(object.clone())]));
}

/// `object`'s mandatory label, if it was given one or a folder or key
/// above it hands one down (#452).
pub fn label(object: &Object) -> Option<Label> {
    label_entry(object).map(|(label, _)| label)
}

/// `object`'s mandatory label and whether it is inherited: its own (one
/// that is not inherit-only), else one the nearest folder or key above it
/// with a label hands down to its kind (OBJECT_INHERIT to files,
/// CONTAINER_INHERIT to folders and keys; a no-propagate one only one
/// level down), as Windows copies inheritable label entries into what is
/// made below. A nearer label that is not handed down hides one further
/// up.
pub fn label_entry(object: &Object) -> Option<(Label, bool)> {
    if !any_for(object) {
        return None;
    }
    let found = with(object, |t| object.chain().iter().enumerate().find_map(|(distance, link)| t.labels.get(link).map(|label| (distance, *label))));
    let (distance, label) = found?;
    let flags = label.flags();
    if distance == 0 {
        return (flags & INHERIT_ONLY == 0).then_some((label, false));
    }
    if flags & (OBJECT_INHERIT | CONTAINER_INHERIT) == 0 || (flags & NO_PROPAGATE_INHERIT != 0 && distance > 1) {
        return None;
    }
    let reaches = flags & OBJECT_INHERIT != 0 && flags & CONTAINER_INHERIT != 0
        || match is_folder(object) {
            Some(true) => flags & CONTAINER_INHERIT != 0,
            Some(false) => flags & OBJECT_INHERIT != 0,
            None => true,
        };
    reaches.then_some((label, true))
}

/// MAXIMUM_ALLOWED.
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
/// The standard rights the no-write-up policy takes: DELETE, WRITE_DAC,
/// WRITE_OWNER.
const STANDARD_WRITE: u32 = 0x000D_0000;
/// READ_CONTROL and SYNCHRONIZE: no policy takes them.
const UNLABELLED: u32 = 0x0012_0000;

/// Whether `token` may have `desired` (generic or specific rights,
/// `mapping` the kind's) to the named kernel `object` (an event, mutex,
/// semaphore, timer, section or pipe), as Windows' access check holds a
/// token (#438, #441, #442):
/// - the object's mandatory label, or Medium no-write-up if it has none
///   (#441: an unlabelled object counts as Medium), if it is above the
///   token's integrity level, takes the write rights (no-write-up) and
///   the read rights (no-read-up) its policy names;
/// - its DACL: a NULL one grants everything; else its entries in order,
///   a denying one for any of the token's SIDs (deny-only ones too)
///   takes the rights it names that are not granted yet, the allowing
///   ones for its enabled SIDs (the user's, its groups', its logon SID)
///   grant what is not denied;
/// - a restricted token (Chromium's sandbox levels) is checked a second
///   time with only its restricting SIDs, and gets only what both
///   passes grant: one restricting only the NULL SID (a lockdown) gets
///   nothing from a DACL, only from a NULL one.
///
/// An AppContainer's (lowbox) token, as the windows-latest runner showed
/// for named pipes (#447) and events, mutexes, semaphores and sections
/// (#449; scripts/windows-oracle/namedsec.c, its own AppContainer and
/// LPAC processes):
/// - it gets only what both passes grant: the first as above (its user
///   and groups), the second as its package, its capabilities and ALL
///   APPLICATION PACKAGES (an LPAC one: only ALL RESTRICTED APPLICATION
///   PACKAGES), from the allowing entries alone (an entry denying its
///   package, ALL APPLICATION PACKAGES or a capability, all rights or
///   some, before or after the grant, took nothing);
/// - a NULL DACL grants it nothing (the second pass finds no entry);
/// - the label is held against Medium, not its own Low level
///   (`label_integrity`): no label or a Medium one does not stop it, a
///   High one does.
///
/// Every right asked must be granted; MAXIMUM_ALLOWED: any right.
/// An object with no DACL stored here (made before, or not by name) is
/// open to all.
pub fn kernel_access(token: &Token, object: &Object, desired: u32, mapping: Mapping) -> bool {
    let maximum = desired & MAXIMUM_ALLOWED != 0;
    let wanted = mapping.map(desired & !MAXIMUM_ALLOWED);
    let Some(dacl) = with(object, |t| t.stored.get(object).map(|s| s.dacl.clone())) else {
        return true;
    };
    let package = package_sids(token);
    let label = label(object).unwrap_or(Label { rid: super::token::MEDIUM, policy: NO_WRITE_UP });
    let mut taken = 0;
    if label_integrity(token) < label.rid {
        if label.policy & NO_WRITE_UP != 0 {
            taken |= (mapping.write | STANDARD_WRITE) & !UNLABELLED;
        }
        if label.policy & NO_READ_UP != 0 {
            taken |= mapping.read & !UNLABELLED;
        }
        if wanted & taken != 0 {
            return false;
        }
    }
    let mut granted = match dacl {
        None if package.is_some() => 0,
        None => u32::MAX,
        Some(dacl) => {
            let Ok(aces) = acl::parse(&dacl) else {
                return false;
            };
            let mut granted = user_rights(token, &aces, mapping).0;
            if token.is_restricted() {
                let restricting = &token.limits.restricting;
                granted &= rights_granted(&aces, restricting, restricting, mapping);
            }
            if let Some(package) = &package {
                granted &= rights_granted(&aces, package, &[], mapping);
            }
            granted
        }
    };
    granted &= !taken;
    if maximum {
        return granted & mapping.all != 0 && wanted & !granted == 0;
    }
    wanted & !granted == 0
}

/// The integrity level an object's mandatory label is compared with for
/// `token`: its own, but Medium for an AppContainer's (lowbox) token,
/// whatever level it runs at (#449: the windows-latest runner's Low
/// AppContainers, from a Medium and from a High token, wrote to objects,
/// files and keys with no label and with a Medium no-write-up,
/// no-read-up one, and were refused writing and reading under a High
/// one).
pub fn label_integrity(token: &Token) -> u32 {
    if token.limits.app_container.is_some() {
        super::token::MEDIUM.max(token.integrity_rid())
    } else {
        token.integrity_rid()
    }
}

/// What a DACL's entries grant a set of SIDs (`granting`, and `denying`
/// for the denying entries), in order: a right a denying entry names
/// before an allowing one granted it is not granted.
pub(super) fn rights_granted(aces: &[Ace], granting: &[Sid], denying: &[Sid], mapping: Mapping) -> u32 {
    rights_and_denials(aces, granting, denying, mapping).0
}

/// [`rights_granted`], and the rights denied before they were granted.
fn rights_and_denials(aces: &[Ace], granting: &[Sid], denying: &[Sid], mapping: Mapping) -> (u32, u32) {
    let (mut granted, mut denied) = (0, 0);
    for ace in aces {
        let Some(sid) = &ace.sid else { continue };
        if ace.flags & INHERIT_ONLY != 0 {
            continue;
        }
        let mask = mapping.map(ace.mask);
        match ace.kind {
            ACCESS_DENIED if denying.contains(sid) => denied |= mask & !granted,
            ACCESS_ALLOWED if granting.contains(sid) => granted |= mask & !denied,
            _ => {}
        }
    }
    (granted, denied)
}

/// AccessCheck's verdict for `token` on a descriptor with `dacl` (None:
/// a NULL DACL or none, which grants everything) and `owner`, for
/// `desired` (generic rights mapped with `mapping`; MAXIMUM_ALLOWED for
/// all the DACL grants): (the rights granted, whether every right asked
/// for is). The owner may always read and change the DACL (READ_CONTROL,
/// WRITE_DAC), whatever an entry denies, unless the DACL has entries for
/// OWNER RIGHTS, which then say what the owner has.
pub fn access_check(token: &Token, dacl: Option<&[u8]>, owner: Option<&Sid>, desired: u32, mapping: Mapping) -> (u32, bool) {
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    const OWNER_RIGHTS: u32 = 0x0006_0000;
    let maximum = desired & MAXIMUM_ALLOWED != 0;
    let wanted = mapping.map(desired & !MAXIMUM_ALLOWED);
    let available = match dacl {
        None => mapping.all | wanted,
        Some(dacl) => {
            let aces = acl::parse(dacl).unwrap_or_default();
            let (granted, _) = user_rights(token, &aces, mapping);
            if !owner.is_some_and(|owner| token.granting_sids().contains(owner)) {
                granted
            } else {
                // The owner (tokacc2335.c, #2335): entries for OWNER
                // RIGHTS (S-1-3-4) are its own, and with one there it has
                // no more than the entries give; with none it may read
                // the descriptor and write the DACL whatever an entry
                // denies.
                let owner_rights = Sid::parse("S-1-3-4");
                let named = aces.iter().any(|ace| ace.sid.is_some() && ace.sid == owner_rights && ace.flags & INHERIT_ONLY == 0);
                match owner_rights.filter(|_| named) {
                    Some(owner_rights) => {
                        let mut granting = token.granting_sids();
                        granting.push(owner_rights.clone());
                        let mut denying = denying_sids(token);
                        denying.push(owner_rights);
                        rights_granted(&aces, &granting, &denying, mapping)
                    }
                    None => granted | OWNER_RIGHTS,
                }
            }
        }
    };
    let all = wanted & !available == 0 && (!maximum || available != 0);
    match (all, maximum) {
        (false, _) => (0, false),
        (true, true) => (available | wanted, true),
        (true, false) => (wanted, true),
    }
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

    fn forget_label(object: &Object) {
        change(object, |_| ((), vec![Op::Unlabel(object.clone())]));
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
    fn access_check_holds_a_token_to_the_dacl_it_is_given() {
        // #482: LibreOffice asks AccessCheck whether it may write to its
        // folders and files (hundreds of times as it starts).
        let token = alice();
        let user = token.granting_sids()[0].clone();
        let other = Sid::new(5, &[21, 9, 9, 9, 1001]);
        let (read, write) = (FILE_MAPPING.read, FILE_MAPPING.write);
        // A NULL DACL: everything.
        assert_eq!(access_check(&token, None, None, 0x4000_0000, FILE_MAPPING), (write, true));
        assert_eq!(access_check(&token, None, None, 0x0200_0000, FILE_MAPPING), (FILE_MAPPING.all, true));
        // The user may read, not write.
        let dacl = acl::build(&[grant(ACCESS_ALLOWED, 0, 0x8000_0000, user.clone())]);
        assert_eq!(access_check(&token, Some(&dacl), None, 0x8000_0000, FILE_MAPPING), (read, true));
        assert_eq!(access_check(&token, Some(&dacl), None, 0xC000_0000, FILE_MAPPING), (0, false));
        assert_eq!(access_check(&token, Some(&dacl), None, 0x0200_0000, FILE_MAPPING), (read, true));
        // Another user's grant is not this one's; an entry denying comes
        // first.
        let dacl = acl::build(&[grant(ACCESS_ALLOWED, 0, 0x1000_0000, other.clone())]);
        assert_eq!(access_check(&token, Some(&dacl), None, 0x8000_0000, FILE_MAPPING), (0, false));
        let dacl = acl::build(&[grant(ACCESS_DENIED, 0, 0x0000_0002, user.clone()), grant(ACCESS_ALLOWED, 0, 0x1000_0000, user.clone())]);
        assert_eq!(access_check(&token, Some(&dacl), None, 0x8000_0000, FILE_MAPPING), (read, true));
        assert_eq!(access_check(&token, Some(&dacl), None, 0x0000_0002, FILE_MAPPING), (0, false), "FILE_WRITE_DATA is denied");
        // An empty DACL grants nothing, but its owner may read and change it.
        let empty = acl::build(&[]);
        assert_eq!(access_check(&token, Some(&empty), None, 0x0200_0000, FILE_MAPPING), (0, false));
        assert_eq!(access_check(&token, Some(&empty), Some(&user), 0x0004_0000, FILE_MAPPING), (0x0004_0000, true));
        assert_eq!(access_check(&token, Some(&empty), Some(&other), 0x0004_0000, FILE_MAPPING), (0, false));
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
        // A protected DACL below stops what comes from above, and what
        // the place grants (#449): denied.
        set(folder.clone(), Some(&acl::build(&[grant(ACCESS_ALLOWED, 3, 0x1, package.clone())])), false).unwrap();
        set(file("C:\\Data421\\Cdm\\sub").unwrap(), Some(&acl::build(&[])), true).unwrap();
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), Some(false));
        forget(&file("C:\\Data421\\Cdm\\sub").unwrap());
        assert_eq!(package_verdict(&cdm, &inside, 0x1, FILE_MAPPING), Some(true));
        forget(&folder);
    }

    #[test]
    fn capabilities_and_package_groups_grant_and_denials_take_nothing() {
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
        // A denial for the package takes nothing in this pass (#447, #449):
        // the capability's grant after it holds.
        let package = with.limits.app_container.as_ref().unwrap().package.clone();
        set(
            media.clone(),
            Some(&acl::build(&[grant(ACCESS_DENIED, 2, 0x2, package), grant(ACCESS_ALLOWED, 2, 0x1000_0000, sid::capability("lpacMedia").0)])),
            false,
        )
        .unwrap();
        assert_eq!(package_verdict(&with, &below, 0x2, KEY_MAPPING), Some(true));
        assert_eq!(package_verdict(&with, &below, 0x1, KEY_MAPPING), Some(true));
        // A NULL DACL on the object grants an AppContainer nothing (#449);
        // its first pass, everything.
        set(all.clone(), None, false).unwrap();
        assert_eq!(package_verdict(&lowbox("otw.421.caps", &[], true), &all, 0x2, KEY_MAPPING), Some(false));
        assert_eq!(user_verdict(&lowbox("otw.421.caps", &[], true), &all, 0x2, KEY_MAPPING), Some(true));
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
        forget_label(&object);
        forget(&object);
    }

    /// The tokens scripts/windows-oracle/namedsec.c acts as, made as OTW
    /// makes them (`Token::restricted` is CreateRestrictedToken), from
    /// `admin(true)` as the runner made them from its elevated token.
    fn oracle_token(tag: &str) -> Token {
        use super::super::token::{LOW, MEDIUM};
        let parse = |text: &str| Sid::parse(text).unwrap();
        let high = admin(true);
        let groups: Vec<Sid> = high.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
        let admins = parse(sid::ADMINISTRATORS);
        let at = |mut token: Token, rid: u32| {
            assert!(token.set_integrity(rid));
            token
        };
        match tag {
            "filtered-same-logon" => at(high.restricted(&[admins], true, &[]), MEDIUM),
            "filtered-no-logon-sid" => at(high.restricted(&[admins, logon_sid()], true, &[]), MEDIUM),
            "low-same-logon" => at(high.restricted(&[admins], true, &[]), LOW),
            "other-admin-filtered" => {
                let mut other = Token::user("Other", Sid::new(5, &[21, 1, 2, 3, 1003]), true, "C:\\Users\\Other", false);
                other.separate_logon = true;
                other
            }
            // USER_RESTRICTED_SAME_ACCESS: every SID of its own restricting.
            "sandbox-same-access" => {
                let mut all = groups.clone();
                all.push(high.user.sid.clone());
                at(high.restricted(&[], false, &all), MEDIUM)
            }
            // USER_LIMITED: every group but Users, Everyone, Interactive
            // (and the logon SID) deny-only; Users, Everyone, RESTRICTED
            // and the logon SID (TokenLogonSid) restricting.
            "sandbox-limited" | "sandbox-limited-low" | "sandbox-limited-no-logon-sid" => {
                let keep = [parse(sid::USERS), parse(sid::EVERYONE), parse(sid::INTERACTIVE), logon_sid()];
                let deny: Vec<Sid> = groups.iter().filter(|sid| !keep.contains(sid)).cloned().collect();
                let mut restricting = vec![parse(sid::USERS), parse(sid::EVERYONE), parse(sid::RESTRICTED)];
                if tag != "sandbox-limited-no-logon-sid" {
                    restricting.push(logon_sid());
                }
                at(high.restricted(&deny, true, &restricting), if tag == "sandbox-limited-low" { LOW } else { MEDIUM })
            }
            // USER_LOCKDOWN: the user and every group deny-only, only the
            // NULL SID restricting.
            "sandbox-lockdown-low" => {
                let mut deny: Vec<Sid> = groups.iter().filter(|sid| **sid != logon_sid()).cloned().collect();
                deny.push(high.user.sid.clone());
                at(high.restricted(&deny, true, &[parse(sid::NULL)]), LOW)
            }
            other => panic!("{other}"),
        }
    }

    const ORACLE_TAGS: [&str; 9] = [
        "filtered-same-logon",
        "filtered-no-logon-sid",
        "other-admin-filtered",
        "low-same-logon",
        "sandbox-same-access",
        "sandbox-limited",
        "sandbox-limited-low",
        "sandbox-limited-no-logon-sid",
        "sandbox-lockdown-low",
    ];

    /// The SDDL rights letters namedsec's output uses.
    fn sddl_mask(text: &str) -> u32 {
        if let Some(hex) = text.strip_prefix("0x") {
            return u32::from_str_radix(hex, 16).unwrap();
        }
        let letters = [
            ("GA", 0x1000_0000), ("GR", 0x8000_0000), ("GW", 0x4000_0000), ("GX", 0x2000_0000), ("FA", 0x1F_01FF), ("FR", 0x12_0089), ("FW", 0x12_0116),
            ("KA", 0xF_003F), ("KR", 0x2_0019), ("KW", 0x2_0006), ("CC", 0x1), ("DC", 0x2), ("LC", 0x4), ("SW", 0x8), ("RP", 0x10), ("WP", 0x20), ("SD", 0x1_0000), ("RC", 0x2_0000), ("WD", 0x4_0000), ("WO", 0x8_0000),
        ];
        (0..text.len()).step_by(2).map(|i| letters.iter().find(|(l, _)| *l == &text[i..i + 2]).unwrap_or_else(|| panic!("{text}")).1).fold(0, |a, b| a | b)
    }

    /// The DACL of an SDDL string as (kind, mask, SID) in OTW's terms:
    /// the runner's user (`LA`, `-500`) is `admin`'s, its second
    /// administrator (`-1003`) the "Other" one, its session's logon SID
    /// `logon_sid()` and the second one's logon the separate logon's.
    fn sddl_dacl(sddl: &str, session_logon: &str) -> Vec<(u8, u32, Sid)> {
        let dacl = &sddl[sddl.find("D:").unwrap() + 2..];
        let dacl = &dacl[..dacl.find("S:").unwrap_or(dacl.len())];
        dacl.split(')')
            .filter(|ace| ace.starts_with('('))
            .map(|ace| {
                let fields: Vec<&str> = ace[1..].split(';').collect();
                let sid = match fields[5] {
                    "SY" => sid::LOCAL_SYSTEM.to_string(),
                    "BA" => sid::ADMINISTRATORS.to_string(),
                    "WD" => sid::EVERYONE.to_string(),
                    "AN" => "S-1-5-7".to_string(),
                    "RC" => "S-1-5-12".to_string(),
                    "AC" => sid::ALL_APP_PACKAGES.to_string(),
                    "LA" => "S-1-5-21-1-2-3-1000".to_string(),
                    text if text.ends_with("-500") => "S-1-5-21-1-2-3-1000".to_string(),
                    text if text.ends_with("-1003") => "S-1-5-21-1-2-3-1003".to_string(),
                    text if text == session_logon => logon_sid().to_string(),
                    text if text.starts_with("S-1-5-5-0-") => Sid::new(5, &[5, 0, 0x0001_0439]).to_string(),
                    text => text.to_string(),
                };
                (if fields[0] == "A" { ACCESS_ALLOWED } else { ACCESS_DENIED }, sddl_mask(fields[2]), Sid::parse(&sid).unwrap())
            })
            .collect()
    }

    fn dacl_triples(dacl: &[u8]) -> Vec<(u8, u32, Sid)> {
        acl::parse(dacl).unwrap().into_iter().map(|a| (a.kind, a.mask, a.sid.unwrap())).collect()
    }

    /// The block of the oracle's output after `head` (for `tag`'s turn),
    /// up to the line starting with `end`.
    fn oracle_block<'a>(windows: &'a str, tag: &str, head: &str, end: &str) -> &'a str {
        let turn = windows.find(&format!("== as {tag} (impersonating) ==")).expect(tag);
        let start = turn + windows[turn..].find(head).unwrap_or_else(|| panic!("{tag}: {head}"));
        let block = &windows[start..];
        let block = &block[block.find('\n').unwrap() + 1..];
        &block[..block.find(&format!("\n{end}")).map_or(block.len(), |n| n + 1)]
    }

    fn kind_of(name: &str) -> (Mapping, [u32; 3]) {
        let kind = name.split('_').rev().nth(1).unwrap();
        match kind {
            "event" => (EVENT_MAPPING, [0x1F_0003, 0x10_0000, 0x2]),
            "mutex" => (MUTANT_MAPPING, [0x1F_0001, 0x10_0000, 0x1]),
            "semaphore" => (SEMAPHORE_MAPPING, [0x1F_0003, 0x10_0000, 0x2]),
            "mapping" => (SECTION_MAPPING, [0xF_001F, 0x4, 0x2]),
            other => panic!("{other}"),
        }
    }

    #[test]
    fn what_other_tokens_get_of_an_elevated_process_s_objects_matches_windows() {
        // The windows-latest runner's answers (scripts/windows-oracle/
        // namedsec.c, testdata/namedsec-windows.txt, #438 and #441): for
        // each object the elevated side made, with each descriptor,
        // whether a filtered token of the same logon, one without the
        // logon SID, another logon's, a Low one and Chromium's sandbox
        // tokens could open it for all access, for reading or waiting,
        // for modifying, and CreateX it. OTW must answer the same.
        let windows = include_str!("testdata/namedsec-windows.txt");
        let high = admin(true);
        let everyone = || acl::build(&[Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())]);
        let mut checked = 0;
        for tag in ORACLE_TAGS {
            let token = oracle_token(tag);
            let start = windows.find(&format!("the elevated side's objects, as {tag}:")).expect(tag);
            let block = &windows[start..];
            let block = &block[..block.find("its own objects").unwrap()];
            let mut lines = block.lines().skip(1);
            while let Some(line) = lines.next() {
                let name = line.trim().trim_end_matches(':');
                let variant = name.trim_start_matches("Global\\").strip_prefix("otw438_elev_").unwrap().split_once('_').unwrap().1;
                let (mapping, rights) = kind_of(name);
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
                    assert_eq!(kernel_access(&token, &object, desired, mapping), ok, "{tag}: {name}: {answer}");
                }
                forget_label(&object);
                forget(&object);
                checked += 1;
            }
        }
        assert_eq!(checked, 9 * 6 * 4);
    }

    #[test]
    fn what_each_token_makes_and_who_opens_it_matches_windows() {
        // The same run: each token makes an event, mutex, semaphore and
        // section with no descriptor in the session's namespace and in
        // Global\ (or may not: a sandbox's lockdown token makes none, one
        // without the logon SID among its restricting SIDs none in the
        // session's, a filtered one no section in Global\), with the DACL
        // and label printed; it opens them itself, and the elevated side
        // opens them.
        let windows = include_str!("testdata/namedsec-windows.txt");
        let session_logon = windows.lines().find_map(|l| l.trim().strip_prefix("TokenLogonSid ")).unwrap();
        let high = admin(true);
        let mut checked = 0;
        for tag in ORACLE_TAGS {
            let token = oracle_token(tag);
            let made = oracle_block(windows, tag, "its own objects (no SA):", "its own objects, opened by itself:");
            let by_itself = oracle_block(windows, tag, "its own objects, opened by itself:", "pipes, as");
            let by_elevated = oracle_block(windows, tag, "its objects, from the elevated side:", "its pipe");
            for (line, itself) in made.lines().zip(by_itself.lines()) {
                let (name, rest) = line.trim().split_once(": ").unwrap();
                let global = name.starts_with("Global\\");
                let (mapping, rights) = kind_of(name);
                let may = may_create_named(&token, global) && !(global && mapping == SECTION_MAPPING && !may_create_global_section(&token));
                assert_eq!(may, !rest.starts_with("create fails"), "{tag}: {name}: {rest}");
                if !may {
                    continue;
                }
                let dacl = named_object_dacl(&token, global, mapping);
                assert_eq!(dacl_triples(&dacl), sddl_dacl(rest, session_logon), "{tag}: {name}");
                let label = creator_label(&token);
                assert_eq!(label.is_some(), rest.contains("(ML;;NW;;;LW)"), "{tag}: {name}");
                let object = Object::Kernel(u64::MAX - 8800 - checked);
                set(object.clone(), Some(&dacl), false).unwrap();
                if let Some(label) = label {
                    set_label(object.clone(), label);
                }
                assert_eq!(kernel_access(&token, &object, rights[0], mapping), itself.contains(": ok"), "{tag}: {itself}");
                let from_elevated = by_elevated.lines().skip_while(|l| l.trim().trim_end_matches(':') != name).nth(1).unwrap();
                assert_eq!(kernel_access(&high, &object, rights[0], mapping), from_elevated.contains(": ok"), "{tag}: {name}: {from_elevated}");
                forget_label(&object);
                forget(&object);
                checked += 1;
            }
        }
        assert!(checked > 40, "{checked}");
    }

    #[test]
    fn pipes_and_who_opens_them_match_windows() {
        // #442, the same run: the elevated side's pipes (no descriptor:
        // SYSTEM, Administrators and the owner all, Everyone and
        // ANONYMOUS LOGON reading; one for Everyone; one for Everyone
        // labelled Low), what each token gets opening them for reading,
        // reading and writing, writing, FILE_READ_DATA|FILE_WRITE_DATA,
        // and making another instance; the pipe each token makes, and the
        // elevated side opening that.
        let windows = include_str!("testdata/namedsec-windows.txt");
        let session_logon = windows.lines().find_map(|l| l.trim().strip_prefix("TokenLogonSid ")).unwrap();
        let high = admin(true);
        let made = &windows[windows.find("the elevated side's pipes:\n").unwrap()..];
        let nosa = made.lines().find_map(|l| l.trim().strip_prefix("\\\\.\\pipe\\otw442_elev_nosa: ")).unwrap();
        assert_eq!(dacl_triples(&named_pipe_dacl(&high)), sddl_dacl(nosa, session_logon));
        let everyone = acl::build(&[Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())]);
        let pipes = [
            ("nosa", named_pipe_dacl(&high), None),
            ("everyone", everyone.clone(), None),
            ("everyone-low", everyone, Some(Label { rid: super::super::token::LOW, policy: NO_WRITE_UP })),
        ];
        let mut checked = 0;
        for tag in ORACLE_TAGS {
            let token = oracle_token(tag);
            let block = oracle_block(windows, tag, &format!("pipes, as {tag}:"), "its objects, from the elevated side:");
            let mut lines = block.lines();
            for (i, (variant, dacl, label)) in pipes.iter().enumerate() {
                assert_eq!(lines.next().unwrap().trim(), format!("\\\\.\\pipe\\otw442_elev_{variant}:"));
                let object = Object::Kernel(u64::MAX - 9900 - i as u64);
                set(object.clone(), Some(dacl), false).unwrap();
                if let Some(label) = label {
                    set_label(object.clone(), *label);
                }
                for desired in [0x8000_0000, 0xC000_0000, 0x4000_0000, 0x10_0003, FILE_CREATE_PIPE_INSTANCE] {
                    let answer = lines.next().unwrap();
                    assert_eq!(kernel_access(&token, &object, desired, FILE_MAPPING), answer.contains(": ok"), "{tag}: {variant}: {answer}");
                    checked += 1;
                }
                forget_label(&object);
                forget(&object);
            }
            let own = lines.next().unwrap();
            let rest = own.trim().split_once(": ").unwrap().1;
            assert_eq!(may_create_pipe(&token), !rest.starts_with("CreateNamedPipe fails"), "{tag}: {own}");
            if !may_create_pipe(&token) {
                continue;
            }
            let dacl = named_pipe_dacl(&token);
            assert_eq!(dacl_triples(&dacl), sddl_dacl(rest, session_logon), "{tag}");
            assert_eq!(creator_label(&token).is_some(), rest.contains("(ML;;NW;;;LW)"), "{tag}");
            let object = Object::Kernel(u64::MAX - 9950);
            set(object.clone(), Some(&dacl), false).unwrap();
            if let Some(label) = creator_label(&token) {
                set_label(object.clone(), label);
            }
            let from_elevated = oracle_block(windows, tag, "its pipe, from the elevated side:", "==");
            let answer = from_elevated.lines().nth(1).unwrap();
            assert_eq!(kernel_access(&high, &object, 0xC000_0000, FILE_MAPPING), answer.contains(": ok"), "{tag}: {answer}");
            forget_label(&object);
            forget(&object);
        }
        assert_eq!(checked, 9 * 3 * 5);
    }

    #[test]
    fn app_container_processes_and_pipes_match_windows() {
        // #447: the windows-latest runner (scripts/windows-oracle/
        // namedsec.c `appcontainer`, testdata/namedsec-appcontainer-
        // windows.txt) started real AppContainer processes of the package
        // otw447.appcontainer: one with the capability otw447Capability,
        // one with none, an LPAC one with it (all from a UAC-filtered
        // Medium token) and one from the elevated token. Each opened the
        // elevated side's pipes (as printed: no descriptor, Everyone, ALL
        // APPLICATION PACKAGES, ALL RESTRICTED APPLICATION PACKAGES, the
        // package, the capability, a denial for the package, NULL DACLs,
        // labelled Low or not) for reading, reading and writing, writing,
        // FILE_READ_DATA|FILE_WRITE_DATA, and made another instance; made
        // a pipe of a plain name (refused) and a `LOCAL\` one (in its
        // directory, with the DACL and label printed); and the elevated
        // side and the filtered token opened that by six names.
        use super::super::token::LOW;
        use crate::win32::kobj::{pipe_directory, pipe_key_in};
        let windows = include_str!("testdata/namedsec-appcontainer-windows.txt");
        let field = |prefix: &str| windows.lines().find_map(|l| l.strip_prefix(prefix)).unwrap();
        let package = Sid::parse(field("package otw447.appcontainer ")).unwrap();
        let capability = Sid::parse(field("capability otw447Capability ")).unwrap();
        // DeriveAppContainerSidFromAppContainerName and
        // DeriveCapabilitySidsFromName as OTW derives them.
        assert_eq!(package, sid::app_container("otw447.appcontainer"));
        assert_eq!(capability, sid::capability("otw447Capability").0);
        let session_logon = windows.lines().find_map(|l| l.trim().strip_prefix("group ")?.strip_suffix(" attrs 0xc0000007")).unwrap();
        let high = admin(true);
        let filtered = oracle_token("filtered-same-logon");
        let boxed = |base: &Token, caps: bool, lpac: bool| {
            base.lowbox(AppContainer { package: package.clone(), capabilities: if caps { vec![capability.clone()] } else { Vec::new() }, lpac })
        };
        let children = [
            ("ac", boxed(&filtered, true, false)),
            ("ac-nocap", boxed(&filtered, false, false)),
            ("lpac", boxed(&filtered, true, true)),
            ("ac-elevated", boxed(&high, true, false)),
        ];
        let low = Label { rid: LOW, policy: NO_WRITE_UP };
        // The elevated side's pipes, with the descriptors printed.
        let made = &windows[windows.find("the elevated side's pipes:\n").unwrap()..windows.find("filtered Medium token:").unwrap()];
        let mut pipes = Vec::new();
        for (i, line) in made.lines().skip(1).enumerate() {
            let (name, sddl) = line.trim().split_once(": ").unwrap();
            let object = Object::Kernel(u64::MAX - 44_700 - i as u64);
            let dacl = (!sddl.contains("D:NO_ACCESS_CONTROL"))
                .then(|| acl::build(&sddl_dacl(sddl, session_logon).into_iter().map(|(kind, mask, sid)| Ace::new(kind, 0, mask, sid)).collect::<Vec<_>>()));
            if name.ends_with("_nosa") {
                assert_eq!(dacl_triples(&named_pipe_dacl(&high)), sddl_dacl(sddl, session_logon));
            }
            set(object.clone(), dacl.as_deref(), false).unwrap();
            if sddl.contains("(ML;;NW;;;LW)") {
                set_label(object.clone(), low);
            }
            pipes.push((name, object));
        }
        assert_eq!(pipes.len(), 13);
        let mut checked = 0;
        for (tag, token) in &children {
            let start = windows.find(&format!("== child {tag} (")).expect(tag);
            let block = &windows[start..];
            let block = &block[..block[1..].find("\n== child").map_or(block.len(), |n| n + 2)];
            let mut lines = block[block.find(&format!("the elevated side's pipes, as {tag}:")).unwrap()..].lines().skip(1);
            for (name, object) in &pipes {
                assert_eq!(lines.next().unwrap().trim(), format!("{name}:"));
                for desired in [0x8000_0000, 0xC000_0000, 0x4000_0000, 0x10_0003, FILE_CREATE_PIPE_INSTANCE] {
                    let answer = lines.next().unwrap();
                    assert_eq!(kernel_access(token, object, desired, FILE_MAPPING), answer.contains(": ok"), "{tag}: {name}: {answer}");
                    checked += 1;
                }
            }
            assert_eq!(lines.next().unwrap(), "its own pipes:");
            // A new name of the pipe file system's own: refused.
            let plain = lines.next().unwrap().trim().trim_end_matches(':');
            assert!(!pipe_key_in(plain, Some(&package)).starts_with(&pipe_directory(&package)), "{tag}: {plain}");
            assert_eq!(lines.next().unwrap().trim(), "CreateNamedPipe fails, error 5", "{tag}");
            // `LOCAL\`: in its directory (the runner's session is 2, OTW's 1).
            let local = lines.next().unwrap().trim().trim_end_matches(':');
            let key = pipe_key_in(local, Some(&package));
            let named = lines.next().unwrap().trim().strip_prefix("its name: ").unwrap().replace("\\Sessions\\2\\", "\\Sessions\\1\\");
            assert_eq!(key, format!("\\\\.\\pipe{named}").to_ascii_lowercase(), "{tag}");
            assert!(key.starts_with(&pipe_directory(&package)));
            let sddl = lines.next().unwrap().trim().strip_prefix("its descriptor: ").unwrap();
            assert_eq!(dacl_triples(&named_pipe_dacl(token)), sddl_dacl(sddl, session_logon), "{tag}");
            assert!(sddl.ends_with("S:(ML;;NW;;;LW)"), "{tag}");
            assert_eq!(creator_label(token), Some(low), "{tag}");
            let object = Object::Kernel(u64::MAX - 44_800);
            set(object.clone(), Some(&named_pipe_dacl(token)), false).unwrap();
            set_label(object.clone(), low);
            let answer = lines.next().unwrap();
            assert!(answer.contains("by itself: ok") && kernel_access(token, &object, 0xC000_0000, FILE_MAPPING), "{tag}: {answer}");
            for (who, other) in [("elevated side", &high), ("filtered Medium token", &filtered)] {
                let mut lines = block[block.find(&format!("its pipes, from the {who}:")).unwrap()..].lines().skip(1);
                for _ in 0..6 {
                    let name = lines.next().unwrap().trim().trim_end_matches(':').replace("\\Sessions\\2\\", "\\Sessions\\1\\");
                    let answer = lines.next().unwrap();
                    let found = pipe_key_in(&name, None) == key;
                    assert_eq!(!found, answer.contains("error 2"), "{tag}: {who}: {name}: {answer}");
                    assert_eq!(found && kernel_access(other, &object, 0xC000_0000, FILE_MAPPING), answer.contains(": ok"), "{tag}: {who}: {name}: {answer}");
                    checked += 1;
                }
            }
            forget_label(&object);
            forget(&object);
        }
        for (_, object) in &pipes {
            forget_label(object);
            forget(object);
        }
        assert_eq!(checked, 4 * 13 * 5 + 4 * 2 * 6);
    }

    /// An SDDL DACL as ACEs, flags kept (`OI`, `CI`, `IO`, `NP`, `ID`),
    /// SIDs as [`sddl_dacl`] maps them; and whether it is protected. None
    /// for a NULL DACL.
    fn sddl_aces(sddl: &str, session_logon: &str) -> (Option<Vec<u8>>, bool) {
        let dacl = &sddl[sddl.find("D:").unwrap() + 2..];
        if dacl.starts_with("NO_ACCESS_CONTROL") {
            return (None, false);
        }
        let protected = dacl.starts_with('P');
        // Its flags (`P`, `AI`) before the first entry, left out.
        let dacl = &dacl[dacl.find('(').unwrap_or(dacl.len())..];
        let sddl = format!("D:{dacl}");
        let flags: Vec<u8> = dacl[..dacl.find("S:").unwrap_or(dacl.len())]
            .split(')')
            .filter_map(|ace| ace.find('(').map(|at| &ace[at + 1..]))
            .map(|ace| {
                let text = ace.split(';').nth(1).unwrap();
                (0..text.len()).step_by(2).fold(0, |all, i| {
                    all | match &text[i..i + 2] {
                        "OI" => OBJECT_INHERIT,
                        "CI" => CONTAINER_INHERIT,
                        "NP" => NO_PROPAGATE_INHERIT,
                        "IO" => INHERIT_ONLY,
                        "ID" => 0x10,
                        other => panic!("{other}"),
                    }
                })
            })
            .collect();
        let aces: Vec<Ace> = sddl_dacl(&sddl, session_logon).into_iter().zip(flags).map(|((kind, mask, sid), flags)| Ace::new(kind, flags, mask, sid)).collect();
        (Some(acl::build(&aces)), protected)
    }

    /// The mandatory label of an SDDL string's SACL, if it has one.
    fn sddl_label(sddl: &str) -> Option<Label> {
        let sacl = &sddl[sddl.find("S:")? + 2..];
        let ace = &sacl[sacl.find("(ML;")? + 4..];
        let fields: Vec<&str> = ace.split(';').collect();
        let policy = (0..fields[1].len()).step_by(2).fold(0, |all, i| {
            all | match &fields[1][i..i + 2] {
                "NW" => NO_WRITE_UP,
                "NR" => NO_READ_UP,
                "NX" => 4,
                other => panic!("{other}"),
            }
        });
        let rid = match fields[4].trim_end_matches(')') {
            "LW" => super::super::token::LOW,
            "ME" => super::super::token::MEDIUM,
            "HI" => super::super::token::HIGH,
            other => panic!("{other}"),
        };
        Some(Label { rid, policy })
    }

    /// The lines of an oracle block: each `  NAME:` (or `  NAME: SDDL`)
    /// and the `    …` lines under it.
    fn oracle_entries(block: &str) -> Vec<(String, Vec<String>)> {
        let mut entries: Vec<(String, Vec<String>)> = Vec::new();
        for line in block.lines() {
            if let Some(answer) = line.strip_prefix("    ") {
                entries.last_mut().unwrap().1.push(answer.to_string());
            } else if let Some(entry) = line.strip_prefix("  ") {
                entries.push((entry.to_string(), Vec::new()));
            }
        }
        entries
    }

    /// The part of `text` from the line `head` to the next line that is
    /// not indented.
    fn oracle_section<'a>(text: &'a str, head: &str) -> &'a str {
        let start = text.find(&format!("{head}\n")).unwrap_or_else(|| panic!("{head}"));
        let block = &text[start + head.len() + 1..];
        let end = block.lines().take_while(|l| l.starts_with("  ")).map(|l| l.len() + 1).sum::<usize>();
        &block[..end]
    }

    #[test]
    fn app_container_processes_and_named_objects_files_and_keys_match_windows() {
        // #449: the windows-latest runner (scripts/windows-oracle/
        // namedsec.c `appcontainer-objects`, testdata/namedsec-
        // appcontainer-objects-windows.txt) started real AppContainer
        // processes of otw449.appcontainer (with the capability
        // otw449Capability, without, an LPAC one, one from the elevated
        // token). Each opened the elevated side's events, mutexes,
        // semaphores and sections in Global\ (all access, read or wait,
        // modify, and CreateX), its files (read, read/write, write, data)
        // and its keys (KEY_READ, KEY_QUERY_VALUE, KEY_SET_VALUE,
        // KEY_READ|KEY_WRITE), each with the descriptors printed: none,
        // Everyone, ALL APPLICATION PACKAGES, ALL RESTRICTED APPLICATION
        // PACKAGES, the package, the capability, denials of each, NULL
        // DACLs, labelled Low, Medium or High or not, and folders and keys
        // with inheritable entries. Then it made objects of its own, and
        // the elevated side and the filtered token opened them by name.
        use super::super::access::{registry, sandbox_allows, Decision, FileOp, RegOp};
        use crate::win32::kobj::{object_name_in, shadowed};
        let windows = include_str!("testdata/namedsec-appcontainer-objects-windows.txt");
        let field = |prefix: &str| windows.lines().find_map(|l| l.strip_prefix(prefix)).unwrap();
        let package = Sid::parse(field("package otw449.appcontainer ")).unwrap();
        let capability = Sid::parse(field("capability otw449Capability ")).unwrap();
        assert_eq!(package, sid::app_container("otw449.appcontainer"));
        assert_eq!(capability, sid::capability("otw449Capability").0);
        // GetAppContainerNamedObjectPath: the directory OTW keeps its names in.
        let dir = format!("AppContainerNamedObjects\\{package}\\");
        assert_eq!(format!("{}\\", field("GetAppContainerNamedObjectPath ")), dir);
        let session_logon = windows.lines().find_map(|l| l.trim().strip_prefix("group ")?.strip_suffix(" attrs 0xc0000007")).unwrap();
        let kernel_name = |answer: &str| answer.split_once(", named ").map(|(_, n)| n.replace("\\Sessions\\2\\", "\\"));
        let key_of = |name: &str| format!("\\{name}");
        let high = admin(true);
        let filtered = oracle_token("filtered-same-logon");
        let boxed = |base: &Token, caps: bool, lpac: bool| {
            base.lowbox(AppContainer { package: package.clone(), capabilities: if caps { vec![capability.clone()] } else { Vec::new() }, lpac })
        };
        let children = [
            ("ac", boxed(&filtered, true, false)),
            ("ac-nocap", boxed(&filtered, false, false)),
            ("lpac", boxed(&filtered, true, true)),
            ("ac-elevated", boxed(&high, true, false)),
        ];
        // What the elevated side made, with the descriptors printed.
        let mut objects = Vec::new();
        for (i, (name, _)) in oracle_entries(oracle_section(windows, "the elevated side's objects:")).iter().enumerate() {
            let (name, sddl) = name.split_once(": ").unwrap();
            let object = Object::Kernel(u64::MAX - 44_900 - i as u64);
            let (dacl, _) = sddl_aces(sddl, session_logon);
            set(object.clone(), dacl.as_deref(), false).unwrap();
            if let Some(label) = sddl_label(sddl) {
                set_label(object.clone(), label);
            }
            objects.push((name.to_string(), object));
        }
        assert_eq!(objects.len(), 4 * 21);
        // Files: below C:\otw449. One made with a descriptor has that DACL
        // and no other (CreateFile and CreateDirectory inherit nothing
        // then): protected here.
        let mut files = Vec::new();
        for (entry, _) in oracle_entries(oracle_section(windows, "the elevated side's files:")) {
            let (path, sddl) = entry.split_once(": ").unwrap();
            let object = file(path).unwrap();
            let made_with_one = !path.ends_with("f_nosa") && !path.ends_with("\\inherited");
            if made_with_one {
                let (dacl, protected) = sddl_aces(sddl, session_logon);
                let _ = protected;
                set(object.clone(), dacl.as_deref(), true).unwrap();
                if let Some(label) = sddl_label(sddl) {
                    set_label(object.clone(), label);
                }
            }
            files.push(path.to_string());
        }
        assert_eq!(files.len(), 1 + 21 + 8);
        // Keys: HKCU\Software\otw449\…, the user's own hive.
        let hkcu = |token: &Token, path: &str| -> Vec<String> {
            let mut parts = token.hkcu();
            parts.extend(path.strip_prefix("HKCU\\").unwrap().split('\\').map(String::from));
            parts
        };
        let mut keys = Vec::new();
        for (entry, _) in oracle_entries(oracle_section(windows, "the elevated side's keys:")) {
            let (path, sddl) = entry.split_once(": ").unwrap();
            let object = key(&hkcu(&filtered, path));
            if !path.ends_with("\\nosa") && !path.ends_with("\\inherited") {
                let (dacl, protected) = sddl_aces(sddl, session_logon);
                set(object.clone(), dacl.as_deref(), protected || !path.ends_with("\\otw449")).unwrap();
                if let Some(label) = sddl_label(sddl) {
                    set_label(object.clone(), label);
                }
            }
            keys.push(path.to_string());
        }
        assert_eq!(keys.len(), 1 + 21 + 8);
        let mut checked = 0;
        for (tag, token) in &children {
            let start = windows.find(&format!("== child {tag} (")).expect(tag);
            let block = &windows[start..];
            let block = &block[..block[1..].find("\n== child").map_or(block.len(), |n| n + 2)];
            // The elevated side's objects in Global\: opened there (the
            // kernel named \BaseNamedObjects\X) as both passes give it;
            // CreateX made its own in its directory's Global.
            let opened = oracle_entries(oracle_section(block, &format!("the elevated side's objects, as {tag}:")));
            assert_eq!(opened.len(), objects.len());
            for ((name, answers), (made, object)) in opened.iter().zip(&objects) {
                assert_eq!(name.trim_end_matches(':'), made);
                let (mapping, rights) = kind_of(made);
                let key = object_name_in(made, Some(&package));
                for (desired, answer) in rights.iter().zip(answers) {
                    assert_eq!(kernel_access(token, object, *desired, mapping), answer.contains(": ok"), "{tag}: {made}: {answer}");
                    if let Some(named) = kernel_name(answer) {
                        assert_eq!(key_of(&shadowed(&key).unwrap().replace("Global\\", "BaseNamedObjects\\")), named, "{tag}: {made}");
                    }
                    checked += 1;
                }
                assert_eq!(kernel_name(&answers[3]).unwrap(), key_of(&key), "{tag}: {made}");
                assert!(!answers[3].contains("ALREADY_EXISTS"), "{tag}: {made}");
            }
            // In its own directory (`Local\`): all granted, whatever the
            // descriptor.
            for (name, answers) in oracle_entries(oracle_section(block, &format!("the elevated side's objects in its directory, as {tag}:"))) {
                let name = name.trim_end_matches(':');
                assert!(object_name_in(name, Some(&package)).starts_with(&dir), "{name}");
                assert!(answers.iter().all(|a| a.contains(": ok")), "{tag}: {name}");
                checked += 1;
            }
            // Files.
            let opened = oracle_entries(oracle_section(block, &format!("the elevated side's files, as {tag}:")));
            assert_eq!(opened.len(), files.len() - 1);
            for (name, answers) in &opened {
                let path = name.trim_end_matches(':');
                for (ops, answer) in [&[FileOp::Read][..], &[FileOp::Read, FileOp::Write], &[FileOp::Write], &[FileOp::Read, FileOp::Write]].iter().zip(answers) {
                    let otw = ops.iter().all(|op| sandbox_allows(token, *op, path));
                    assert_eq!(otw, answer.contains(": ok"), "{tag}: {path}: {answer}");
                    checked += 1;
                }
            }
            // Keys.
            let opened = oracle_entries(oracle_section(block, &format!("the elevated side's keys, as {tag}:")));
            assert_eq!(opened.len(), keys.len() - 1);
            for (name, answers) in &opened {
                let path = hkcu(token, name.trim_end_matches(':'));
                for (ops, answer) in [&[RegOp::Read][..], &[RegOp::Read], &[RegOp::Write], &[RegOp::Read, RegOp::Write]].iter().zip(answers) {
                    let otw = ops.iter().all(|op| registry(token, *op, &path) != Decision::Deny);
                    assert_eq!(otw, answer.contains(": ok"), "{tag}: {name}: {answer}");
                    checked += 1;
                }
            }
            // Its own objects: in its directory (`Global\` in its own
            // Global), opened by itself; the elevated side and the filtered
            // token find them by the directory's full name only.
            let made = oracle_entries(oracle_section(block, "its own objects:"));
            let mut keys_made = Vec::new();
            for (entry, lines) in &made {
                let (name, _) = entry.split_once(": ").unwrap();
                let key = object_name_in(name, Some(&package));
                assert_eq!(key_of(&key), lines[0].strip_prefix("named ").unwrap().replace("\\Sessions\\2\\", "\\"), "{tag}: {name}");
                keys_made.push(key);
                checked += 1;
            }
            assert_eq!(keys_made.len(), 16);
            for (name, answers) in oracle_entries(oracle_section(block, "its own objects, opened by itself:")) {
                let key = object_name_in(name.trim_end_matches(':'), Some(&package));
                assert!(keys_made.contains(&key) && key.starts_with(&dir) && answers[0].contains(": ok"), "{tag}: {name}");
            }
            for who in ["elevated side", "filtered Medium token"] {
                for (name, answers) in oracle_entries(oracle_section(block, &format!("its objects, from the {who}:"))) {
                    let key = object_name_in(name.trim_end_matches(':'), None);
                    assert_eq!(keys_made.contains(&key), answers[0].contains(": ok"), "{tag}: {who}: {name}: {}", answers[0]);
                    checked += 1;
                }
            }
        }
        for (_, object) in &objects {
            forget_label(object);
            forget(object);
        }
        for path in &files {
            forget_label(&file(path).unwrap());
            forget(&file(path).unwrap());
        }
        for path in &keys {
            let object = key(&hkcu(&filtered, path));
            forget_label(&object);
            forget(&object);
        }
        assert_eq!(checked, 4 * (84 * 3 + 20 + 29 * 4 + 29 * 4 + 16 + 2 * 28));
    }

    #[test]
    fn a_restricted_token_is_checked_twice_and_a_low_one_writes_no_unlabelled_object() {
        use super::super::token::{LOW, MEDIUM};
        let object = Object::Kernel(u64::MAX - 441);
        let user = admin(false);
        let everyone = Sid::parse(sid::EVERYONE).unwrap();
        // The session's object of an unelevated user's: SYSTEM, the user,
        // the logon SID.
        set(object.clone(), Some(&named_object_dacl(&user, false, EVENT_MAPPING)), false).unwrap();
        assert!(kernel_access(&user, &object, 0x1F_0003, EVENT_MAPPING));
        // Restricting Everyone only: the first pass grants (the user),
        // the second not.
        let restricted = user.restricted(&[], true, &[everyone.clone()]);
        assert!(!kernel_access(&restricted, &object, 0x10_0000, EVENT_MAPPING));
        // With the logon SID among them, both do.
        let with_logon = user.restricted(&[], true, &[everyone.clone(), logon_sid()]);
        assert!(kernel_access(&with_logon, &object, 0x1F_0003, EVENT_MAPPING));
        // MAXIMUM_ALLOWED: what both grant.
        assert!(kernel_access(&with_logon, &object, 0x0200_0000, EVENT_MAPPING));
        assert!(!kernel_access(&restricted, &object, 0x0200_0000, EVENT_MAPPING));
        // A denial for a restricting SID denies in the second pass.
        set(
            object.clone(),
            Some(&acl::build(&[Ace::new(ACCESS_DENIED, 0, 0x2, logon_sid()), Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone.clone())])),
            false,
        )
        .unwrap();
        let only_logon = user.restricted(&[logon_sid()], true, &[everyone.clone(), logon_sid()]);
        assert!(!kernel_access(&only_logon, &object, 0x2, EVENT_MAPPING), "deny-only in the first, restricting in the second");
        assert!(kernel_access(&only_logon, &object, 0x10_0000, EVENT_MAPPING));
        // Low: no write to an unlabelled object (Medium), even with a NULL
        // DACL; waiting and querying are fine; a Low label lets it write.
        let mut low = user.clone();
        assert!(low.set_integrity(LOW));
        set(object.clone(), None, false).unwrap();
        assert!(!kernel_access(&low, &object, 0x2, EVENT_MAPPING));
        assert!(kernel_access(&low, &object, 0x10_0001, EVENT_MAPPING));
        assert!(kernel_access(&user, &object, 0x1F_0003, EVENT_MAPPING));
        set_label(object.clone(), creator_label(&low).unwrap());
        assert!(kernel_access(&low, &object, 0x1F_0003, EVENT_MAPPING));
        assert_eq!(creator_label(&user), None);
        assert_eq!(creator_label(&low), Some(Label { rid: LOW, policy: NO_WRITE_UP }));
        // Nothing stored: open to all, Low too.
        forget_label(&object);
        forget(&object);
        assert!(kernel_access(&low, &object, 0x1F_0003, EVENT_MAPPING));
        let _ = MEDIUM;
    }

    #[test]
    fn who_may_make_named_objects_and_pipes() {
        use super::super::token::{LOW, UNTRUSTED};
        let user = admin(false);
        assert!(may_create_named(&user, false) && may_create_named(&user, true) && may_create_pipe(&user));
        let mut untrusted = user.clone();
        assert!(untrusted.set_integrity(UNTRUSTED));
        assert!(!may_create_named(&untrusted, false), "the directories are labelled Low");
        let mut low = user.clone();
        assert!(low.set_integrity(LOW));
        assert!(may_create_named(&low, false));
        let lockdown = oracle_token("sandbox-lockdown-low");
        assert!(!may_create_named(&lockdown, false) && !may_create_named(&lockdown, true) && !may_create_pipe(&lockdown));
        let no_logon = oracle_token("sandbox-limited-no-logon-sid");
        assert!(!may_create_named(&no_logon, false) && may_create_named(&no_logon, true) && may_create_pipe(&no_logon));
        assert!(!may_create_global_section(&no_logon));
        assert!(may_create_global_section(&admin(true)) && !may_create_global_section(&user));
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

    // ── Kept on the drive, moved, forgotten, inherited by kind (#536) ──

    fn admins_only() -> Vec<u8> {
        let all = |text: &str| grant(ACCESS_ALLOWED, 3, 0x1F_01FF, Sid::parse(text).unwrap());
        acl::build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])
    }

    #[test]
    fn what_is_kept_for_files_and_keys_is_there_after_a_restart() {
        let drive = crate::win32::crt::TestDir::drive("object-acl-restart");
        let folder = file(r"C:\ProgramData\Otw536Kept").unwrap();
        let inside = file(r"C:\ProgramData\Otw536Kept\data.bin").unwrap();
        let low = file(r"C:\Users\Alice\AppData\LocalLow\Otw536").unwrap();
        let key_of = |p: &str| key(&p.split('\\').map(String::from).collect::<Vec<_>>());
        let machine = key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536");
        let admins = Sid::parse(sid::ADMINISTRATORS).unwrap();
        set(folder.clone(), Some(&admins_only()), true).unwrap();
        set_owner(folder.clone(), admins.clone());
        set_owner(inside.clone(), admins.clone());
        set_label(low.clone(), Label { rid: super::super::token::LOW, policy: NO_WRITE_UP });
        set(machine.clone(), None, false).unwrap();
        // A DACL is on the drive as the call that set it ends (#3047).
        settle();
        assert!(drive.join("WINDOWS/system32/config/DESCRIPTORS.LOG").is_file());
        restart();
        assert_eq!(dacl(&folder), Some(Some(admins_only())));
        assert!(protected(&folder));
        assert_eq!(owner(&folder), Some(admins.clone()));
        assert_eq!(owner(&inside), Some(admins.clone()), "owners too (written as the drive is let go)");
        assert_eq!(label(&low), Some(Label { rid: super::super::token::LOW, policy: NO_WRITE_UP }));
        assert_eq!(dacl(&machine), Some(None), "a key's NULL DACL");
        // A medium token is still shut out of the folder.
        let bob = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false);
        assert_eq!(dacl_verdict(&bob, &inside, 0x2, FILE_MAPPING), Some(false));
        // Forgotten, and forgotten after the next restart too.
        forget_tree(&folder);
        restart();
        assert_eq!(dacl(&folder), None);
        assert_eq!(owner(&inside), None);
        assert_eq!(dacl(&machine), Some(None));
    }

    #[test]
    fn a_kernel_object_is_kept_only_while_otw_runs() {
        let _drive = crate::win32::crt::TestDir::drive("object-acl-kernel");
        let event = Object::Kernel(0x536_0001);
        set(event.clone(), Some(&admins_only()), false).unwrap();
        restart();
        assert_eq!(dacl(&event), Some(Some(admins_only())), "in memory, not on the drive");
        let text = std::fs::read_to_string(_drive.join("WINDOWS/system32/config/DESCRIPTORS")).unwrap_or_default();
        assert!(!text.contains("dacl\t"), "{text}");
        forget(&event);
    }

    #[test]
    fn a_move_carries_what_is_kept_and_a_delete_forgets_it() {
        let _drive = crate::win32::crt::TestDir::drive("object-acl-move");
        let path = |p: &str| file(p).unwrap();
        let admins = Sid::parse(sid::ADMINISTRATORS).unwrap();
        // A protected folder, a file in it with an owner, a folder deeper
        // with a DACL of its own.
        set(path(r"C:\Data536\Vendor"), Some(&admins_only()), true).unwrap();
        set_owner(path(r"C:\Data536\Vendor\a.txt"), admins.clone());
        set(path(r"C:\Data536\Vendor\Deep"), None, false).unwrap();
        moved(&path(r"C:\Data536\Vendor"), &path(r"C:\Data536\Renamed"), true);
        assert_eq!(dacl(&path(r"C:\Data536\Vendor")), None);
        assert_eq!(dacl(&path(r"C:\Data536\Renamed")), Some(Some(admins_only())));
        assert!(protected(&path(r"C:\Data536\Renamed")));
        assert_eq!(owner(&path(r"C:\Data536\Renamed\a.txt")), Some(admins.clone()));
        assert_eq!(dacl(&path(r"C:\Data536\Renamed\Deep")), Some(None));
        assert_eq!(owner(&path(r"C:\Data536\Vendor\a.txt")), None);
        // Kept across a restart under the new name.
        restart();
        assert_eq!(dacl(&path(r"C:\Data536\Renamed")), Some(Some(admins_only())));
        // Moved over another: what that one had is gone.
        set(path(r"C:\Data536\Target"), Some(&acl::build(&[])), true).unwrap();
        set_owner(path(r"C:\Data536\Target\old.txt"), admins.clone());
        moved(&path(r"C:\Data536\Renamed"), &path(r"C:\Data536\Target"), true);
        assert_eq!(dacl(&path(r"C:\Data536\Target")), Some(Some(admins_only())));
        assert_eq!(owner(&path(r"C:\Data536\Target\old.txt")), None);
        // Deleted: everything below goes.
        forget_tree(&path(r"C:\Data536\Target"));
        for p in [r"C:\Data536\Target", r"C:\Data536\Target\Deep"] {
            assert_eq!(dacl(&path(p)), None, "{p}");
        }
        assert_eq!(owner(&path(r"C:\Data536\Target\a.txt")), None);
        // A key renamed takes its own and its subkeys'.
        let key_of = |p: &str| key(&p.split('\\').map(String::from).collect::<Vec<_>>());
        set(key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536\Old\Sub"), Some(&admins_only()), true).unwrap();
        moved(&key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536\Old"), &key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536\New"), true);
        assert_eq!(dacl(&key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536\New\Sub")), Some(Some(admins_only())));
        assert_eq!(dacl(&key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536\Old\Sub")), None);
        forget_tree(&key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536"));
    }

    #[test]
    fn a_file_moved_out_of_its_folder_keeps_what_it_inherited_there() {
        // As NTFS: a move within a volume keeps the descriptor, inherited
        // entries and all; the new folder's are not added.
        let _drive = crate::win32::crt::TestDir::drive("object-acl-carry");
        let path = |p: &str| file(p).unwrap();
        let admins = Sid::parse(sid::ADMINISTRATORS).unwrap();
        let co = Sid::parse(CREATOR_OWNER).unwrap();
        let users = Sid::parse(sid::USERS).unwrap();
        // SY and BA all (OICI), CREATOR OWNER all (OICIIO), Users may add
        // folders (CI only).
        let mut aces = acl::parse(&admins_only()).unwrap();
        aces.push(grant(ACCESS_ALLOWED, 0x0B, 0x1000_0000, co.clone()));
        aces.push(grant(ACCESS_ALLOWED, 2, 0x4, users.clone()));
        set(path(r"C:\Safe536"), Some(&acl::build(&aces)), true).unwrap();
        set_owner(path(r"C:\Safe536\setup.exe"), admins.clone());
        moved(&path(r"C:\Safe536\setup.exe"), &path(r"C:\Public536\setup.exe"), false);
        let carried = acl::parse(&dacl(&path(r"C:\Public536\setup.exe")).unwrap().unwrap()).unwrap();
        let triples: Vec<(u8, u32, String)> = carried.iter().map(|a| (a.flags, a.mask, a.sid.as_ref().unwrap().to_string())).collect();
        assert_eq!(
            triples,
            [(0x10, 0x1F_01FF, sid::LOCAL_SYSTEM.to_string()), (0x10, 0x1F_01FF, sid::ADMINISTRATORS.to_string()), (0x10, 0x1000_0000, sid::ADMINISTRATORS.to_string())],
            "a file: OI entries, inherited, CREATOR OWNER its owner's, not the folders-only one"
        );
        assert!(protected(&path(r"C:\Public536\setup.exe")), "what was handed down was all it had");
        let bob = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false);
        assert_eq!(dacl_verdict(&bob, &path(r"C:\Public536\setup.exe"), 0x1, FILE_MAPPING), Some(false), "still shut to Bob");
        // A folder keeps the inheritance flags, to hand them on; CREATOR
        // OWNER both its owner's and, inherit-only, handed on.
        set_owner(path(r"C:\Safe536\Sub"), admins.clone());
        moved(&path(r"C:\Safe536\Sub"), &path(r"C:\Public536\Sub"), true);
        let carried = acl::parse(&dacl(&path(r"C:\Public536\Sub")).unwrap().unwrap()).unwrap();
        let triples: Vec<(u8, u32, String)> = carried.iter().map(|a| (a.flags, a.mask, a.sid.as_ref().unwrap().to_string())).collect();
        assert_eq!(
            triples,
            [
                (0x13, 0x1F_01FF, sid::LOCAL_SYSTEM.to_string()),
                (0x13, 0x1F_01FF, sid::ADMINISTRATORS.to_string()),
                (0x10, 0x1000_0000, sid::ADMINISTRATORS.to_string()),
                (0x1B, 0x1000_0000, "S-1-3-0".to_string()),
                (0x12, 0x4, sid::USERS.to_string()),
            ]
        );
        // A file in the moved folder now inherits from it.
        assert_eq!(dacl_verdict(&bob, &path(r"C:\Public536\Sub\x.txt"), 0x1, FILE_MAPPING), Some(false));
        // Its own entries come first, then the inherited.
        let own = acl::build(&[grant(ACCESS_ALLOWED, 0, 0x1, users.clone())]);
        set(path(r"C:\Safe536\readme.txt"), Some(&own), false).unwrap();
        moved(&path(r"C:\Safe536\readme.txt"), &path(r"C:\Public536\readme.txt"), false);
        let carried = acl::parse(&dacl(&path(r"C:\Public536\readme.txt")).unwrap().unwrap()).unwrap();
        assert_eq!(carried.len(), 3, "its own, SY, BA (CREATOR OWNER: no owner known)");
        assert_eq!(carried[0], grant(ACCESS_ALLOWED, 0, 0x1, users.clone()));
        assert_eq!(dacl_verdict(&bob, &path(r"C:\Public536\readme.txt"), 0x1, FILE_MAPPING), Some(true));
        // To another drive: a new file there, nothing carried.
        set_owner(path(r"C:\Safe536\b.txt"), admins.clone());
        moved(&path(r"C:\Safe536\b.txt"), &path(r"D:\b.txt"), false);
        assert_eq!(dacl(&path(r"D:\b.txt")), None);
        assert_eq!(owner(&path(r"C:\Safe536\b.txt")), None);
        // Nothing kept above it: its own DACL moves as it is.
        set(path(r"C:\Plain536\c.txt"), Some(&own), false).unwrap();
        moved(&path(r"C:\Plain536\c.txt"), &path(r"C:\Plain536\d.txt"), false);
        assert_eq!(dacl(&path(r"C:\Plain536\d.txt")), Some(Some(own.clone())));
        assert!(!protected(&path(r"C:\Plain536\d.txt")));
        for p in [r"C:\Safe536", r"C:\Public536", r"C:\Plain536"] {
            forget_tree(&path(p));
        }
    }

    #[test]
    fn files_take_object_inherit_entries_and_folders_container_inherit_ones() {
        let drive = crate::win32::crt::TestDir::drive("object-acl-kind");
        std::fs::create_dir_all(drive.join("Tree536/Sub/Deeper")).unwrap();
        std::fs::write(drive.join("Tree536/a.txt"), b"a").unwrap();
        std::fs::write(drive.join("Tree536/Sub/b.txt"), b"b").unwrap();
        let path = |p: &str| file(p).unwrap();
        let bob = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false);
        let users = Sid::parse(sid::USERS).unwrap();
        let verdict = |p: &str| dacl_verdict(&bob, &path(p), 0x2, FILE_MAPPING);
        // Users may not write: files only (OI).
        set(path(r"C:\Tree536"), Some(&acl::build(&[grant(ACCESS_DENIED, 1, 0x2, users.clone())])), false).unwrap();
        assert_eq!(verdict(r"C:\Tree536\a.txt"), Some(false));
        assert_eq!(verdict(r"C:\Tree536\Sub\b.txt"), Some(false), "through a folder, as inherit-only");
        assert_eq!(verdict(r"C:\Tree536\Sub"), None, "not the folders");
        assert_eq!(verdict(r"C:\Tree536\Sub\Deeper"), None);
        assert_eq!(verdict(r"C:\Tree536"), Some(false), "the folder itself: its own entry");
        // Folders only (CI).
        set(path(r"C:\Tree536"), Some(&acl::build(&[grant(ACCESS_DENIED, 2, 0x2, users.clone())])), false).unwrap();
        assert_eq!(verdict(r"C:\Tree536\a.txt"), None);
        assert_eq!(verdict(r"C:\Tree536\Sub\b.txt"), None);
        assert_eq!(verdict(r"C:\Tree536\Sub"), Some(false));
        assert_eq!(verdict(r"C:\Tree536\Sub\Deeper"), Some(false));
        // One being made: the caller says what it is; one that is not
        // there and not said takes both, as before.
        assert_eq!(dacl_verdict_as(&bob, &path(r"C:\Tree536\new.txt"), Kind::File, 0x2, FILE_MAPPING), None);
        assert_eq!(dacl_verdict_as(&bob, &path(r"C:\Tree536\New"), Kind::Folder, 0x2, FILE_MAPPING), Some(false));
        assert_eq!(verdict(r"C:\Tree536\unknown"), Some(false));
        // Keys are containers: CI reaches subkeys, OI alone does not.
        let key_of = |p: &str| key(&p.split('\\').map(String::from).collect::<Vec<_>>());
        let below = key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536Kind\Sub");
        set(key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536Kind"), Some(&acl::build(&[grant(ACCESS_DENIED, 1, 0x2, users.clone())])), false).unwrap();
        assert_eq!(dacl_verdict(&bob, &below, 0x2, KEY_MAPPING), None);
        set(key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536Kind"), Some(&acl::build(&[grant(ACCESS_DENIED, 2, 0x2, users.clone())])), false).unwrap();
        assert_eq!(dacl_verdict(&bob, &below, 0x2, KEY_MAPPING), Some(false));
        forget_tree(&path(r"C:\Tree536"));
        forget_tree(&key_of(r"HKEY_LOCAL_MACHINE\SOFTWARE\Otw536Kind"));
    }
}
