//! The registry (ADVAPI32 `Reg*`, ANSI and Unicode).
//!
//! One tree serves every program, as in Windows, and is kept on drive C: in
//! `C:\WINDOWS\REGISTRY.REG`, a REGEDIT4 file, so what an installer
//! registers is there the next time a program runs. `HKEY_CLASSES_ROOT` is
//! `HKEY_LOCAL_MACHINE\SOFTWARE\Classes` and `HKEY_CURRENT_USER` is the
//! process's user's `HKEY_USERS\<SID>` (`HKEY_USERS\.DEFAULT` for the
//! legacy user, as on Windows 95 without user profiles); a new user's
//! starts as a copy of `.DEFAULT`.
//!
//! What a process may read and write is the token's to say
//! (`security::access`): `HKEY_LOCAL_MACHINE` is read-only without
//! elevation, other users' keys are closed; an old program's writes under
//! `HKEY_LOCAL_MACHINE\SOFTWARE` go to its user's virtual store, and its
//! reads see that store over the real keys.
//!
//! Names are case-insensitive and keep the case they were created with.
//! Names and string data are kept whole, as Unicode (string data in
//! UTF-8, OTW's form of text), as Windows NT keeps them in UTF-16: a `W`
//! function's text is stored and given back whole, an `A` function's
//! converted from and to the code page (UTF-8 for OTW's own call,
//! `crt::PathText`), '?' for what it lacks (#728). The subsystem's own
//! lookups (`query`, `set_string`) take and give UTF-8.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::win32::security::{access, Decision, RegOp, Token};
use crate::win32::{crt, read_cstr, ApiContext, ApiOutcome, GuestMemory};

const SUCCESS: u32 = 0;
const NOT_FOUND: u32 = 2;
const ACCESS_DENIED: u32 = 5;
const BAD_HANDLE: u32 = 6;
const INVALID_PARAMETER: u32 = 87;
const MORE_DATA: u32 = 234;
const NO_MORE_ITEMS: u32 = 259;

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const REG_EXPAND_SZ: u32 = 2;
const REG_MULTI_SZ: u32 = 7;

#[derive(Clone, Debug, Default, PartialEq)]
struct Key {
    name: String,
    subkeys: Vec<Key>,
    values: Vec<Value>,
    /// When the key or one of its values last changed (a FILETIME; 0:
    /// not known), as `RegQueryInfoKey` reports it.
    written: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Value {
    name: String,
    kind: u32,
    data: Vec<u8>,
}

impl Key {
    fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }

    fn child(&self, name: &str) -> Option<&Key> {
        self.subkeys.iter().find(|k| same_name(&k.name, name))
    }

    fn child_mut(&mut self, name: &str) -> Option<&mut Key> {
        self.subkeys
            .iter_mut()
            .find(|k| same_name(&k.name, name))
    }

    fn find(&self, path: &[String]) -> Option<&Key> {
        path.iter().try_fold(self, |key, part| key.child(part))
    }

    fn find_mut(&mut self, path: &[String]) -> Option<&mut Key> {
        path.iter().try_fold(self, |key, part| key.child_mut(part))
    }

    /// The key at `path`, created with its parents. Returns whether it existed.
    fn create(&mut self, path: &[String]) -> bool {
        let mut key = self;
        let mut existed = true;
        for part in path {
            if key.child(part).is_none() {
                key.subkeys.push(Key::named(part));
                existed = false;
            }
            key = key.child_mut(part).expect("just created");
        }
        existed
    }

    fn value(&self, name: &str) -> Option<&Value> {
        self.values.iter().find(|v| same_name(&v.name, name))
    }

    fn set_value(&mut self, name: &str, kind: u32, data: Vec<u8>) {
        match self.values.iter_mut().find(|v| same_name(&v.name, name)) {
            Some(value) => {
                value.kind = kind;
                value.data = data;
            }
            None => self.values.push(Value {
                name: name.to_owned(),
                kind,
                data,
            }),
        }
    }
}

/// The registry of one drive C:.
struct Registry {
    file: PathBuf,
    /// Holds `HKEY_LOCAL_MACHINE`, `HKEY_USERS` and `HKEY_DYN_DATA`.
    root: Key,
    handles: HashMap<u32, Vec<String>>,
    next_handle: u32,
    dirty: bool,
    saved: Instant,
    /// A key under a shared subtree (`SHARED`) changed: it goes to drive C:
    /// at once, for every process to see.
    shared_dirty: bool,
    /// The `SHARED_GENERATION` this tree's shared subtrees were last read
    /// from drive C: (or written) at.
    synced: u64,
    /// Kernel transactions (`ktmw32`) and the keys opened in them.
    transactions: Transactions,
}

/// Transactions: each sees the tree as it was when it first touched it,
/// with its own changes; others see none of them until it commits.
#[derive(Default)]
struct Transactions {
    /// By id (`transaction_id`).
    active: HashMap<u64, Transaction>,
    /// Committed or rolled back: what is still done through their keys
    /// fails.
    finished: std::collections::HashSet<u64>,
    /// Key handles opened in a transaction (`RegCreateKeyTransacted`, or
    /// under such a key), with it.
    keys: HashMap<u32, u64>,
    /// The tree is the running transaction's (saving would write it).
    swapped: bool,
    /// Handles DuplicateHandle made to a transaction (`transaction_id` of
    /// the copy), with the transaction's id (its first handle's, #335).
    copies: HashMap<u64, u64>,
    /// Transactions whose first handle was closed while a copy keeps
    /// them: that handle is no longer valid.
    first_closed: std::collections::HashSet<u64>,
}

impl Transactions {
    /// The transaction a process's handle (`transaction_id`) names: its
    /// own, or the one it is a copy of. A closed first handle names none.
    fn resolve(&self, handle: u64) -> u64 {
        if self.first_closed.contains(&handle) {
            return u64::MAX;
        }
        self.copies.get(&handle).copied().unwrap_or(handle)
    }

    fn known(&self, id: u64) -> bool {
        self.active.contains_key(&id) || self.finished.contains(&id)
    }
}

#[derive(Default)]
struct Transaction {
    /// The tree when the transaction first touched it, and the
    /// transaction's own (its changes made on it).
    trees: Option<(Key, Key)>,
}

/// ERROR_TRANSACTION_NOT_ACTIVE.
const TRANSACTION_NOT_ACTIVE: u32 = 6707;

/// A process's transaction handle as the registry knows it.
fn transaction_id(pid: u32, handle: u32) -> u64 {
    u64::from(pid) << 32 | u64::from(handle)
}

thread_local! {
    /// The transaction the registry call under way on this host thread
    /// runs in.
    static IN_TRANSACTION: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// The key the registry call under way on this host thread made (the
    /// key, or its virtual-store copy): RegCreateKeyEx gives it the
    /// descriptor its SECURITY_ATTRIBUTES name (#538).
    static MADE: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// A key `token` just made at `path`: what was kept for an old key of
/// that name is gone with it, and its creator owns it where a DACL above
/// it is kept (#538).
fn key_made(token: &Token, path: &[String]) {
    use crate::win32::security::object_acl;
    let object = object_acl::key(path);
    object_acl::forget_tree(&object);
    object_acl::created(object, object_acl::default_owner(token));
    MADE.with(|m| *m.borrow_mut() = Some(path.to_vec()));
}

/// A key that is gone (deleted, or under one cleared): what was kept for
/// it and below it goes too (#538).
fn key_gone(path: &[String]) {
    use crate::win32::security::object_acl;
    object_acl::forget_tree(&object_acl::key(path));
}

/// Apply what a transaction changed (`work` against `base`, the tree it
/// started from) to `real`, noting each key changed in `changed`. What
/// others changed meanwhile and the transaction did not stays.
fn merge(real: &mut Key, base: Option<&Key>, work: &Key, path: &mut Vec<String>, changed: &mut Vec<Vec<String>>) {
    let mut touched = false;
    for value in &work.values {
        if base.and_then(|b| b.value(&value.name)) != Some(value) {
            real.set_value(&value.name, value.kind, value.data.clone());
            touched = true;
        }
    }
    for value in base.map(|b| b.values.as_slice()).unwrap_or_default() {
        if work.value(&value.name).is_none() {
            real.values.retain(|v| !same_name(&v.name, &value.name));
            touched = true;
        }
    }
    for sub in &work.subkeys {
        let before = base.and_then(|b| b.child(&sub.name));
        if real.child(&sub.name).is_none() {
            real.subkeys.push(Key::named(&sub.name));
            touched = true;
        }
        path.push(sub.name.clone());
        merge(real.child_mut(&sub.name).expect("made"), before, sub, path, changed);
        path.pop();
    }
    for sub in base.map(|b| b.subkeys.as_slice()).unwrap_or_default() {
        if work.child(&sub.name).is_none() {
            real.subkeys.retain(|k| !same_name(&k.name, &sub.name));
            touched = true;
        }
    }
    if touched {
        changed.push(path.clone());
    }
}

/// Whether `handle` may be an open key's (they are numbered from
/// 0x0C000010; the predefined keys, HKEY_LOCAL_MACHINE and the rest, are
/// not handles). A cheap test before the registry is looked at.
fn may_be_key(handle: u32) -> bool {
    (0x0C00_0010..0x8000_0000).contains(&handle) && handle & 3 == 0
}

/// DuplicateHandle of an open key: a handle of its own to the same key
/// (in the same transaction, if any), which RegCloseKey or CloseHandle
/// closes leaving the source open (#329). None if `handle` is no open key.
pub fn duplicate_key(handle: u32) -> Option<u32> {
    if !may_be_key(handle) {
        return None;
    }
    with(|r| {
        let path = r.handles.get(&handle)?.clone();
        let copy = r.open(path);
        if let Some(&transaction) = r.transactions.keys.get(&handle) {
            r.transactions.keys.insert(copy, transaction);
        }
        Some(copy)
    })
}

/// The key `handle` (an open key, or a predefined one) is, its root
/// spelled out; `HKEY_CLASSES_ROOT`'s are named as the machine's classes
/// (`HKEY_LOCAL_MACHINE\SOFTWARE\Classes`). None for no key.
pub fn handle_path(handle: u32) -> Option<Vec<String>> {
    let path = if may_be_key(handle) { with(|r| r.handles.get(&handle).cloned())? } else { root_path(handle)? };
    Some(match path.split_first() {
        Some((root, rest)) if root.eq_ignore_ascii_case(CLASSES_ROOT) => {
            let mut machine = split(MACHINE_CLASSES);
            machine.extend(rest.iter().cloned());
            machine
        }
        _ => path,
    })
}

/// CloseHandle of an open key (as RegCloseKey). Whether it was one.
pub fn close_key(handle: u32) -> bool {
    if !may_be_key(handle) {
        return false;
    }
    brokered_keys().remove(&handle);
    with(|r| {
        if r.handles.remove(&handle).is_none() {
            return false;
        }
        r.transactions.keys.remove(&handle);
        true
    })
}

/// CreateTransaction: process `pid`'s new transaction `handle`.
/// Whether process `pid`'s `handle` is a transaction's.
pub fn is_transaction(pid: u32, handle: u32) -> bool {
    if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return false;
    }
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        r.transactions.known(id)
    })
}

/// DuplicateHandle of process `pid`'s transaction `handle`: `copy` is a
/// handle of its own to it, and the transaction lives on (not rolled
/// back) while either is open (#335). Whether `handle` was one.
pub fn duplicate_transaction(pid: u32, handle: u32, copy: u32) -> bool {
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        if !r.transactions.known(id) {
            return false;
        }
        r.transactions.copies.insert(transaction_id(pid, copy), id);
        true
    })
}

/// CreateTransaction: process `pid`'s new transaction `handle`.
pub fn create_transaction(pid: u32, handle: u32) {
    TRANSACTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    with(|r| r.transactions.active.insert(transaction_id(pid, handle), Transaction::default()));
}

/// Transactions made and not closed yet, in any process (CloseHandle
/// looks for them only while there are any).
static TRANSACTIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// CommitTransaction: the transaction's changes go into the registry,
/// all at once. Err is the Win32 error.
pub fn commit_transaction(pid: u32, handle: u32) -> Result<(), u32> {
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        let Some(transaction) = r.transactions.active.remove(&id) else {
            return Err(if r.transactions.finished.contains(&id) { TRANSACTION_NOT_ACTIVE } else { BAD_HANDLE });
        };
        r.transactions.finished.insert(id);
        if let Some((base, work)) = transaction.trees {
            let mut changed = Vec::new();
            merge(&mut r.root, Some(&base), &work, &mut Vec::new(), &mut changed);
            for path in changed {
                r.changed(&path);
            }
        }
        Ok(())
    })
}

/// RollbackTransaction: its changes are let go.
pub fn rollback_transaction(pid: u32, handle: u32) -> Result<(), u32> {
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        if r.transactions.active.remove(&id).is_none() {
            return Err(if r.transactions.finished.contains(&id) { TRANSACTION_NOT_ACTIVE } else { BAD_HANDLE });
        }
        r.transactions.finished.insert(id);
        Ok(())
    })
}

/// CloseHandle of what may be a transaction: one not committed is rolled
/// back, as when Windows closes a transaction's last handle.
pub fn transaction_closed(pid: u32, handle: u32) {
    if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return;
    }
    let closed = transaction_id(pid, handle);
    with(|r| {
        let t = &mut r.transactions;
        let id = t.resolve(closed);
        if !t.known(id) {
            return;
        }
        // Only the transaction's last handle ends it (#335).
        t.copies.remove(&closed);
        let first_open = closed != id && !t.first_closed.contains(&id);
        if first_open || t.copies.values().any(|&other| other == id) {
            if closed == id {
                t.first_closed.insert(id);
            }
            return;
        }
        t.first_closed.remove(&id);
        if t.active.remove(&id).is_some() || t.finished.remove(&id) {
            t.keys.retain(|_, k| *k != id);
            TRANSACTIONS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
}

impl Registry {
    /// Run `f` on transaction `id`'s tree (made from the registry's as it
    /// is now when the transaction first touches it).
    fn in_transaction<R>(&mut self, id: u64, f: impl FnOnce(&mut Registry) -> R) -> R {
        let Some(transaction) = self.transactions.active.get_mut(&id) else {
            return f(self);
        };
        let (base, mut tree) = transaction.trees.take().unwrap_or_else(|| (self.root.clone(), self.root.clone()));
        let (dirty, shared_dirty) = (self.dirty, self.shared_dirty);
        std::mem::swap(&mut self.root, &mut tree);
        self.transactions.swapped = true;
        let result = f(self);
        self.transactions.swapped = false;
        std::mem::swap(&mut self.root, &mut tree);
        // Nothing of the registry itself changed (yet).
        (self.dirty, self.shared_dirty) = (dirty, shared_dirty);
        if let Some(transaction) = self.transactions.active.get_mut(&id) {
            transaction.trees = Some((base, tree));
        }
        result
    }
}

/// Subtrees every process sees at once, rather than when the process that
/// changed them saves the registry: the firewall policy, which programs
/// and the desktop change while others run.
pub const SHARED: [&str; 1] = ["HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy"];

/// Bumped at every change, by any process (Settings' Apps page follows
/// installers and uninstallers by it).
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// How many times the registry has changed (any key, any process).
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bumped whenever a process writes a shared subtree to drive C:.
static SHARED_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// By registry file: how many times a shared subtree was written to it
/// (a tree's shared subtrees are taken from its file again only when that
/// file's moved, not when another drive's did).
static FILE_GENERATIONS: std::sync::Mutex<std::collections::BTreeMap<PathBuf, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// How many times a shared subtree was written to registry file `file`.
fn file_generation(file: &Path) -> u64 {
    FILE_GENERATIONS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(file).copied().unwrap_or(0)
}
/// Held while a shared subtree is merged into the registry file.
static PUBLISHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many times a shared subtree (`SHARED`) has changed on drive C:: a
/// cache of what one holds stays good while this stays the same.
pub fn shared_generation() -> u64 {
    SHARED_GENERATION.load(std::sync::atomic::Ordering::SeqCst)
}

/// The registries in use, one for each drive C: (the most recently used
/// last). Every process works on the same tree, as on Windows: what a
/// program started alongside another writes, the other reads at once, and
/// neither writes the other's changes over when it saves.
static REGISTRIES: std::sync::Mutex<Registries> = std::sync::Mutex::new(Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() });
/// Drives whose registries stay in memory at once (tests use many).
const KEPT: usize = 8;

/// The registries in memory, and what processes still hold of those let
/// go (their trees are on drive C:, their open keys only here).
struct Registries {
    /// The most recently used last.
    kept: Vec<Registry>,
    /// By registry file: what a registry let go of had open, given back
    /// when it is loaded again.
    let_go: std::collections::BTreeMap<PathBuf, Open>,
}

/// What a registry has open for processes, as opposed to its tree: the
/// key handles and kernel transactions. Letting a registry's tree go must
/// not close them: a process holding an `HKEY` on a drive not used for a
/// while still uses it.
struct Open {
    handles: HashMap<u32, Vec<String>>,
    next_handle: u32,
    transactions: Transactions,
}

thread_local! {
    /// The current call is an A function's that OTW's own code made: its
    /// strings are UTF-8, not in the code page (`crt::PathText`, #728).
    static A_UTF8: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This host thread leaves the registry file to others: it runs a
    /// helper process (a browser's content process), whose parent saves.
    static READ_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What `HKEY_CURRENT_USER` is on this thread (its process's user's key).
    static CURRENT_USER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The process calling on this thread is a Windows 95 program: told
    /// it runs on Windows 95, it has one view of the registry (no WOW64,
    /// as it has no file system redirector), whatever its pointer size.
    static WINDOWS_95: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Make `HKEY_CURRENT_USER` the key `hkcu` (`HKEY_USERS\<SID>`) for what
/// this thread does next.
pub fn set_current_user(hkcu: &[String]) {
    CURRENT_USER.with(|user| {
        let mut user = user.borrow_mut();
        if *user != hkcu {
            *user = hkcu.to_vec();
        }
    });
}

fn current_user() -> Vec<String> {
    CURRENT_USER.with(|user| {
        let user = user.borrow();
        if user.len() == 2 {
            user.clone()
        } else {
            split("HKEY_USERS\\.DEFAULT")
        }
    })
}

/// Keep this host thread's changes to the registry in memory.
pub fn set_read_only() {
    READ_ONLY.with(|r| r.set(true));
}

fn split(path: &str) -> Vec<String> {
    path.split('\\')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn root_path(key: u32) -> Option<Vec<String>> {
    Some(split(match key {
        // A view, not a key: the user's classes over the machine's
        // (`classes_view`).
        0x8000_0000 => CLASSES_ROOT,
        0x8000_0001 => return Some(current_user()),
        0x8000_0002 => "HKEY_LOCAL_MACHINE",
        0x8000_0003 => "HKEY_USERS",
        0x8000_0005 => "HKEY_LOCAL_MACHINE\\Config\\0001",
        0x8000_0006 => "HKEY_DYN_DATA",
        _ => return None,
    }))
}

/// Where Windows keeps its User Account Control settings.
const UAC_POLICIES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System";

impl Registry {
    fn load(file: PathBuf) -> Self {
        let mut registry = Self {
            file,
            root: Key::default(),
            handles: HashMap::new(),
            next_handle: 0x0C00_0010,
            dirty: false,
            saved: Instant::now(),
            shared_dirty: false,
            synced: 0,
            transactions: Transactions::default(),
        };
        registry.synced = file_generation(&registry.file);
        match std::fs::read(&registry.file) {
            Ok(text) => registry.root = parse(&String::from_utf8_lossy(&text)),
            Err(_) => {
                registry.seed();
                registry.dirty = true;
            }
        }
        // The keys every Windows has: COM servers register under
        // HKEY_CLASSES_ROOT\CLSID, Interface and TypeLib, opening them for
        // KEY_CREATE_SUB_KEY first (VLC's axvlc.dll gives up with
        // SELFREG_E_CLASS when CLSID is not there, #591).
        for root in [
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib",
            "HKEY_USERS\\.DEFAULT",
        ] {
            registry.root.create(&split(root));
        }
        registry.seed_nt();
        registry
    }

    /// What Windows 10 keeps about itself, for programs told they run on
    /// it (installers read the version here); hidden from Windows 95
    /// programs (see `hidden_from`).
    fn seed_nt(&mut self) {
        let current = split(NT_CURRENT_VERSION);
        self.root.create(&current);
        let key = self.root.find_mut(&current).expect("created");
        for (name, value) in [
            ("CurrentVersion", "6.3"),
            ("CurrentBuild", "19045"),
            ("CurrentBuildNumber", "19045"),
            ("ProductName", "Windows 10 Pro"),
            ("EditionID", "Professional"),
            ("InstallationType", "Client"),
            ("DisplayVersion", "22H2"),
            ("ReleaseId", "2009"),
            ("SystemRoot", "C:\\WINDOWS"),
            ("RegisteredOwner", "OTW"),
        ] {
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
        for (name, value) in [("CurrentMajorVersionNumber", 10u32), ("CurrentMinorVersionNumber", 0), ("UBR", 0)] {
            key.set_value(name, REG_DWORD, value.to_le_bytes().to_vec());
        }
        // 64-bit Windows' program files folders (#483): its own, and a
        // 32-bit program's (in the 32-bit view, `wow64_view`); what a
        // drive has stays.
        for (path, values) in [
            (
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion",
                &[
                    ("ProgramFilesDir", "C:\\Program Files"),
                    ("CommonFilesDir", "C:\\Program Files\\Common Files"),
                    ("ProgramFilesDir (x86)", "C:\\Program Files (x86)"),
                    ("CommonFilesDir (x86)", "C:\\Program Files (x86)\\Common Files"),
                    ("ProgramW6432Dir", "C:\\Program Files"),
                    ("CommonW6432Dir", "C:\\Program Files\\Common Files"),
                ][..],
            ),
            (
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion",
                &[
                    ("ProgramFilesDir", "C:\\Program Files (x86)"),
                    ("CommonFilesDir", "C:\\Program Files (x86)\\Common Files"),
                    ("ProgramFilesDir (x86)", "C:\\Program Files (x86)"),
                    ("CommonFilesDir (x86)", "C:\\Program Files (x86)\\Common Files"),
                    ("ProgramW6432Dir", "C:\\Program Files"),
                    ("CommonW6432Dir", "C:\\Program Files\\Common Files"),
                ][..],
            ),
        ] {
            let path = split(path);
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            for (name, value) in values {
                if key.value(name).is_none() {
                    key.set_value(name, REG_SZ, sz(value.as_bytes()));
                }
            }
        }
        // The names OTW's fonts stand in for (Calibri: Carlito), as OTW
        // resolves them (`fonts`); what a user changed stays.
        let substitutes = split(FONT_SUBSTITUTES);
        self.root.create(&substitutes);
        let key = self.root.find_mut(&substitutes).expect("created");
        for (name, value) in crate::win32::fonts::registry_substitutes() {
            if key.value(name).is_none() {
                key.set_value(name, REG_SZ, sz(value.as_bytes()));
            }
        }
        // The fonts each face's missing characters come from (#107), as
        // OTW links them (`fontlink`); what a user changed stays.
        let links = split(SYSTEM_LINK);
        self.root.create(&links);
        let key = self.root.find_mut(&links).expect("created");
        for (name, entries) in crate::win32::fontlink::system_link() {
            if key.value(name).is_none() {
                key.set_value(name, REG_MULTI_SZ, crate::win32::fontlink::multi_sz(&entries));
            }
        }
        // User Account Control is on: administrators run unelevated until
        // they agree to elevate (installers' UAC plug-ins read this).
        let policies = split(UAC_POLICIES);
        self.root.create(&policies);
        let key = self.root.find_mut(&policies).expect("created");
        for (name, value) in [("EnableLUA", 1u32), ("ConsentPromptBehaviorAdmin", 5), ("PromptOnSecureDesktop", 0)] {
            key.set_value(name, REG_DWORD, value.to_le_bytes().to_vec());
        }
        // The graphics adapter's driver and video keys, as Windows' device
        // manager keeps them (Firefox's GfxInfo reads the driver version
        // there, #192).
        for (path, name, value) in crate::win32::gpu::registry() {
            let path = split(path);
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
        // The .NET Framework unpacked onto drive C: is installed: the keys
        // its installer writes (`mscoree::installed_keys`); what is there
        // stays. The 32-bit framework's keys are in the 32-bit view.
        for x64 in [true, false] {
            if !crate::win32::mscoree::framework_on_drive(x64) {
                continue;
            }
            for (path, name, value) in crate::win32::mscoree::installed_keys(x64) {
                let path = split(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{}{path}", if x64 { "" } else { "WOW6432Node\\" }));
                self.root.create(&path);
                let key = self.root.find_mut(&path).expect("created");
                match value {
                    Some(_) if key.value(name).is_some() => {}
                    Some(crate::win32::mscoree::Value::Sz(text)) => key.set_value(name, REG_SZ, sz(text.as_bytes())),
                    Some(crate::win32::mscoree::Value::Dword(number)) => key.set_value(name, REG_DWORD, number.to_le_bytes().to_vec()),
                    None => {}
                }
            }
        }
        // The DoH servers Windows knows (#526): its shipped list, unless
        // the list is there (a server deleted stays deleted).
        let doh = split(crate::win32::netcfg::doh::SERVERS);
        if self.root.find(&doh).is_none() {
            for (server, template) in crate::win32::netcfg::doh::WELL_KNOWN {
                let mut path = doh.clone();
                path.push(server.to_string());
                self.root.create(&path);
                self.root.find_mut(&path).expect("created").set_value("Template", REG_SZ, sz(template.as_bytes()));
            }
        }
        // The machine's processor, as installers look it up (Visual C++'s
        // tells x64 from ARM64 by it).
        let environment = split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
        self.root.create(&environment);
        let key = self.root.find_mut(&environment).expect("created");
        for (name, value) in [("PROCESSOR_ARCHITECTURE", "AMD64"), ("OS", "Windows_NT")] {
            if key.value(name).is_none() {
                key.set_value(name, REG_SZ, sz(value.as_bytes()));
            }
        }
        // As many as a new process is told of (#435), whatever an earlier
        // run saved.
        let processors = crate::win32::machine_processors().clamp(1, 64).to_string();
        key.set_value("NUMBER_OF_PROCESSORS", REG_SZ, sz(processors.as_bytes()));
    }

    /// What Windows 95 Setup leaves for programs to find.
    fn seed(&mut self) {
        let current = split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion");
        self.root.create(&current);
        let key = self.root.find_mut(&current).expect("created");
        for (name, value) in [
            ("ProgramFilesDir", "C:\\Program Files"),
            ("CommonFilesDir", "C:\\Program Files\\Common Files"),
            ("SystemRoot", "C:\\WINDOWS"),
            ("MediaPath", "C:\\WINDOWS\\MEDIA"),
            ("Version", "Windows 95"),
            ("VersionNumber", "4.00.950"),
            ("SubVersionNumber", ""),
            ("ProductName", "Microsoft Windows 95"),
            ("RegisteredOwner", "OTW"),
        ] {
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
    }

    fn path(&self, handle: u32) -> Option<Vec<String>> {
        root_path(handle).or_else(|| self.handles.get(&handle).cloned())
    }

    fn open(&mut self, path: Vec<String>) -> u32 {
        let handle = self.next_handle;
        self.next_handle += 4;
        self.handles.insert(handle, path);
        handle
    }

    /// Write the tree to drive C: when it has unsaved changes, unless
    /// this host thread leaves that to others (`READ_ONLY`).
    fn save(&mut self) {
        if READ_ONLY.with(|r| r.get()) {
            return;
        }
        self.write();
    }

    /// Write the tree to drive C: when it has unsaved changes, whatever
    /// thread asks: the tree is every process's of the drive, so what is
    /// unsaved in it may be any of theirs.
    fn write(&mut self) {
        if !self.dirty || self.transactions.swapped {
            return;
        }
        // What other processes put in the shared subtrees stays.
        self.sync_shared();
        // Its folder (`C:\WINDOWS`) is made when missing, but not the drive
        // it is on: a drive that went away (a test's, removed as the test
        // ended) is not made again by a tree let go later (#190).
        if let Some(parent) = self.file.parent() {
            let _ = std::fs::create_dir(parent);
        }
        if std::fs::write(&self.file, format(&self.root)).is_ok() {
            self.dirty = false;
        }
        self.saved = Instant::now();
    }

    /// Note a change to the key at `path` (or to one of its values): its
    /// last write time is now (a deleted key's parent's, as on Windows).
    fn changed(&mut self, path: &[String]) {
        let now = crate::win32::clock::now_filetime();
        let mut at = path;
        loop {
            if let Some(key) = self.root.find_mut(at) {
                if !at.is_empty() {
                    key.written = now;
                }
                break;
            }
            let Some((_, parent)) = at.split_last() else { break };
            at = parent;
        }
        self.dirty = true;
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.shared_dirty |= is_shared(path);
    }

    /// Take the shared subtrees from drive C: when another process
    /// changed them since this tree last did.
    fn sync_shared(&mut self) {
        let generation = file_generation(&self.file);
        // A change of this tree's not on the drive yet stays (it is
        // published next).
        if self.synced == generation || self.shared_dirty {
            return;
        }
        self.synced = generation;
        let Ok(text) = std::fs::read(&self.file) else {
            return;
        };
        let disk = parse(&String::from_utf8_lossy(&text));
        for prefix in SHARED {
            let path = split(prefix);
            replace_subtree(&mut self.root, &path, disk.find(&path));
        }
    }

    /// Put this tree's shared subtrees on drive C: (merged into the file
    /// as it is there, so other processes' unsaved changes are not
    /// written over), for other processes to take. Whatever thread asks,
    /// a helper process's too (#123): the tree is every process's of the
    /// drive, and only the shared subtrees go to the file. What could not
    /// be written stays to be published (`shared_dirty`).
    fn publish_shared(&mut self) {
        let _guard = PUBLISHING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(text) = std::fs::read(&self.file) else {
            // No file yet: all of this tree goes there.
            self.write();
            if !self.dirty {
                self.published();
            }
            return;
        };
        let mut disk = parse(&String::from_utf8_lossy(&text));
        for prefix in SHARED {
            let path = split(prefix);
            replace_subtree(&mut disk, &path, self.root.find(&path));
        }
        if std::fs::write(&self.file, format(&disk)).is_ok() {
            self.published();
        }
    }

    /// The shared subtrees on drive C: are this tree's now.
    fn published(&mut self) {
        self.shared_dirty = false;
        SHARED_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut generations = FILE_GENERATIONS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = generations.entry(self.file.clone()).or_default();
        *generation += 1;
        self.synced = *generation;
    }

    /// Save now and then while keys are being written.
    fn save_soon(&mut self) {
        if self.dirty && self.saved.elapsed() > Duration::from_secs(2) {
            self.save();
        }
    }
}

/// Whether a change at `path` changes a shared subtree: a key in one, or
/// one that holds one (deleting it deletes the subtree).
fn is_shared(path: &[String]) -> bool {
    SHARED.iter().any(|prefix| {
        let shared = split(prefix);
        let common = path.len().min(shared.len());
        path[..common].iter().zip(&shared[..common]).all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// Make the subtree at `path` of `root` a copy of `from` (none: remove it).
fn replace_subtree(root: &mut Key, path: &[String], from: Option<&Key>) {
    let Some((last, parent)) = path.split_last() else {
        return;
    };
    match from {
        Some(from) => {
            root.create(path);
            let key = root.find_mut(path).expect("created");
            let name = key.name.clone();
            *key = from.clone();
            key.name = name;
        }
        None => {
            if let Some(parent) = root.find_mut(parent) {
                parent.subkeys.retain(|k| !same_name(&k.name, last));
            }
        }
    }
}

const NT_CURRENT_VERSION: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
const FONT_SUBSTITUTES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\FontSubstitutes";
const SYSTEM_LINK: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\FontLink\\SystemLink";

/// Whether a key is one Windows 95 programs must not find: Windows NT's
/// (many tell Windows NT from Windows 95 by it).
fn hidden_from_95(path: &[String]) -> bool {
    let nt = split(NT_CURRENT_VERSION);
    path.len() >= 4 && path[..4].iter().zip(&nt).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    let file = crt::drive_root().join("WINDOWS").join("REGISTRY.REG");
    let mut registries = REGISTRIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let registry = take_registry(&mut registries, file, Registry::load);
    registry.sync_shared();
    let result = match IN_TRANSACTION.with(std::cell::Cell::get) {
        Some(id) => registry.in_transaction(id, f),
        None => f(registry),
    };
    if registry.shared_dirty {
        registry.publish_shared();
    }
    result
}

/// The registry of the drive whose file is `file` (`load`ed when no
/// process uses it yet), made the most recently used. The least recently
/// used beyond `KEPT` are saved and their trees let go; the keys and
/// transactions processes have open in them stay, and are theirs again
/// when the registry is loaded again.
fn take_registry(registries: &mut Registries, file: PathBuf, load: impl FnOnce(PathBuf) -> Registry) -> &mut Registry {
    let Registries { kept, let_go } = registries;
    match kept.iter().position(|r| r.file == file) {
        Some(index) if index + 1 == kept.len() => {}
        Some(index) => {
            let registry = kept.remove(index);
            kept.push(registry);
        }
        None => {
            while kept.len() >= KEPT {
                let mut old = kept.remove(0);
                // Its tree goes now: what any process left unsaved in it
                // is written, even when the call that lets it go is a
                // helper process's (#121).
                old.write();
                let open = Open {
                    handles: std::mem::take(&mut old.handles),
                    next_handle: old.next_handle,
                    transactions: std::mem::take(&mut old.transactions),
                };
                let_go.insert(old.file, open);
            }
            let mut registry = load(file);
            if let Some(open) = let_go.remove(&registry.file) {
                registry.handles = open.handles;
                registry.next_handle = open.next_handle;
                registry.transactions = open.transactions;
            }
            kept.push(registry);
        }
    }
    kept.last_mut().expect("loaded")
}

/// A value, for the subsystem's own lookups: `path` is a full key path
/// such as `HKEY_CLASSES_ROOT\\CLSID\\{...}\\InprocServer32`; an empty
/// `value` is the key's default value. Strings come without their
/// terminator.
pub fn query(path: &str, value: &str) -> Option<(u32, Vec<u8>)> {
    let path = canonical(path);
    with(|r| {
        let found = r.root.find(&path)?.value(value)?;
        let mut data = found.data.clone();
        if is_string(found.kind) && data.last() == Some(&0) {
            data.pop();
        }
        Some((found.kind, data))
    })
}

/// A key's values: (name, type, data, strings without their terminator).
pub fn values(path: &str) -> Vec<(String, u32, Vec<u8>)> {
    let path = canonical(path);
    with(|r| {
        r.root
            .find(&path)
            .map(|key| {
                key.values
                    .iter()
                    .map(|v| {
                        let mut data = v.data.clone();
                        if is_string(v.kind) && data.last() == Some(&0) {
                            data.pop();
                        }
                        (v.name.clone(), v.kind, data)
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The names of a key's subkeys.
pub fn subkeys(path: &str) -> Vec<String> {
    let path = canonical(path);
    with(|r| r.root.find(&path).map(|key| key.subkeys.iter().map(|k| k.name.clone()).collect()).unwrap_or_default())
}

/// Set a string value (creating the key).
pub fn set_string(path: &str, value: &str, data: &[u8]) {
    let path = canonical(path);
    with(|r| {
        r.root.create(&path);
        r.root.find_mut(&path).expect("created").set_value(value, REG_SZ, sz(data));
        r.changed(&path);
    });
}

/// Set a value of any type (creating the key). String data is ANSI and
/// gets its terminator here.
pub fn set(path: &str, value: &str, kind: u32, data: &[u8]) {
    let path = canonical(path);
    let data = if is_string(kind) && data.last() != Some(&0) { sz(data) } else { data.to_vec() };
    with(|r| {
        r.root.create(&path);
        r.root.find_mut(&path).expect("created").set_value(value, kind, data);
        r.changed(&path);
    });
}

/// Create a key with no values.
pub fn create_key(path: &str) {
    let path = canonical(path);
    with(|r| {
        if !r.root.create(&path) {
            r.changed(&path);
        }
    });
}

/// When the key at `path` last changed (a FILETIME), if it is there.
pub fn last_write(path: &str) -> Option<u64> {
    let path = canonical(path);
    with(|r| r.root.find(&path).map(|k| k.written))
}

/// Whether a key exists.
pub fn key_exists(path: &str) -> bool {
    let path = canonical(path);
    with(|r| r.root.find(&path).is_some())
}

/// Delete a key and everything under it.
pub fn delete_key(path: &str) {
    let path = canonical(path);
    let Some((last, parent)) = path.split_last() else {
        return;
    };
    with(|r| {
        if let Some(parent) = r.root.find_mut(parent) {
            let before = parent.subkeys.len();
            parent.subkeys.retain(|k| !same_name(&k.name, last));
            if parent.subkeys.len() != before {
                r.changed(&path);
            }
        }
    });
}

/// Delete one value.
pub fn delete_value(path: &str, value: &str) {
    let path = canonical(path);
    with(|r| {
        if let Some(key) = r.root.find_mut(&path) {
            let before = key.values.len();
            key.values.retain(|v| !same_name(&v.name, value));
            if key.values.len() != before {
                r.changed(&path);
            }
        }
    });
}

/// A key path with its root spelled out as stored.
fn canonical(path: &str) -> Vec<String> {
    let mut parts = split(path);
    if parts.is_empty() {
        return parts;
    }
    let root = match parts[0].to_ascii_uppercase().as_str() {
        "HKEY_CLASSES_ROOT" | "HKCR" => 0x8000_0000,
        "HKEY_CURRENT_USER" | "HKCU" => 0x8000_0001,
        "HKEY_LOCAL_MACHINE" | "HKLM" => 0x8000_0002,
        "HKEY_USERS" | "HKU" => 0x8000_0003,
        _ => return parts,
    };
    // The subsystem's own lookups read the machine's classes.
    let mut full = if root == 0x8000_0000 { split(MACHINE_CLASSES) } else { root_path(root).unwrap_or_default() };
    full.extend(parts.drain(1..));
    full
}

/// Give a user their `HKEY_CURRENT_USER` (`hkcu`, `HKEY_USERS\\<SID>`)
/// the first time: a copy of the defaults (`HKEY_USERS\\.DEFAULT`). Saved at
/// once, for the user's programs to find.
pub fn ensure_user_hive(hkcu: &str) {
    let path = canonical(hkcu);
    with(|r| {
        if r.root.find(&path).is_some() {
            return;
        }
        let defaults = r.root.find(&split("HKEY_USERS\\.DEFAULT")).cloned().unwrap_or_default();
        r.root.create(&path);
        let key = r.root.find_mut(&path).expect("created");
        let name = key.name.clone();
        *key = defaults;
        key.name = name;
        r.changed(&path);
        r.save();
    });
}

/// The per-user shell folders of the user whose `HKEY_CURRENT_USER` is
/// `hkcu`: `User Shell Folders` (`%USERPROFILE%\\...`, REG_EXPAND_SZ) and
/// `Shell Folders` (the paths), each value only if the user has none yet
/// (what they changed stays). Saved at once.
pub fn ensure_shell_folders(hkcu: &str, folders: &crate::win32::security::profile::Folders) {
    use crate::win32::security::profile;
    let explorer = format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer");
    let user = canonical(&format!("{explorer}\\User Shell Folders"));
    let plain = canonical(&format!("{explorer}\\Shell Folders"));
    with(|r| {
        let mut changed = false;
        for (name, path) in profile::shell_folder_values(folders) {
            for (key, kind, data) in [
                (&user, REG_EXPAND_SZ, profile::with_profile_variable(folders, &path)),
                (&plain, REG_SZ, path.clone()),
            ] {
                r.root.create(key);
                let key_ref = r.root.find_mut(key).expect("created");
                if key_ref.value(name).is_none() {
                    key_ref.set_value(name, kind, sz(data.as_bytes()));
                    changed = true;
                }
            }
        }
        if changed {
            r.changed(&user);
            r.changed(&plain);
            r.save();
        }
    });
}

/// Internet Explorer 3's WinInet cache settings, for a machine with user
/// accounts: the cache, cookies and history in each user's profile
/// (`%USERPROFILE%`, which WinInet expands), where Windows keeps them,
/// rather than in `C:\\WINDOWS`, where a standard user may not write.
/// (It reads only these machine-wide settings, never the user's shell
/// folders.) Settings already there stay.
pub fn ensure_internet_cache_settings() {
    use crate::win32::security::profile::Folders;
    let cache = canonical("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache");
    let f = Folders::of_profile("%USERPROFILE%");
    let sub = |names: &[&str]| {
        let mut path = cache.clone();
        path.extend(names.iter().map(|n| n.to_string()));
        path
    };
    let limit = 8192u32.to_le_bytes().to_vec();
    with(|r| {
        if r.root.find(&sub(&["Paths"])).is_some() || r.root.find(&sub(&["Special Paths"])).is_some() {
            return;
        }
        let mut put = |path: Vec<String>, values: Vec<(&str, u32, Vec<u8>)>| {
            r.root.create(&path);
            let key = r.root.find_mut(&path).expect("created");
            for (name, kind, data) in values {
                key.set_value(name, kind, data);
            }
        };
        put(sub(&["Paths"]), vec![("Directory", REG_EXPAND_SZ, sz(f.cache.as_bytes())), ("Paths", REG_DWORD, 4u32.to_le_bytes().to_vec())]);
        for index in 1..=4 {
            let path = format!("{}\\Cache{index}", f.cache);
            put(sub(&["Paths", &format!("path{index}")]), vec![("CachePath", REG_EXPAND_SZ, sz(path.as_bytes())), ("CacheLimit", REG_DWORD, limit.clone())]);
        }
        for (name, directory, prefix) in [("Cookies", &f.cookies, "Cookie:"), ("History", &f.history, "Visited:")] {
            put(
                sub(&["Special Paths", name]),
                vec![("Directory", REG_EXPAND_SZ, sz(directory.as_bytes())), ("CacheLimit", REG_DWORD, limit.clone()), ("CachePrefix", REG_SZ, sz(prefix.as_bytes()))],
            );
        }
        r.changed(&cache);
        r.save();
    });
}

/// Write pending changes to drive C:.
pub fn flush() {
    let file = crt::drive_root().join("WINDOWS").join("REGISTRY.REG");
    let mut registries = REGISTRIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(registry) = registries.kept.iter_mut().find(|r| r.file == file) {
        registry.save();
    }
}

/// A string value as stored: the bytes and a terminator.
fn sz(text: &[u8]) -> Vec<u8> {
    let mut data = text.to_vec();
    data.push(0);
    data
}

/// Key and value names match in any case of their letters (any
/// letters', as Windows NT matches them).
fn same_name(a: &str, b: &str) -> bool {
    otw_fs::filesystem::same_name(a, b)
}

fn is_string(kind: u32) -> bool {
    matches!(kind, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ)
}

// ── REGEDIT4 files ─────────────────────────────────────────────────────────

/// The comment after the header of a file whose text is UTF-8: names and
/// string data whole (#728). A file without it has its string data in the
/// code page, one character per byte (as OTW kept it before).
const UTF8_TEXT: &str = ";OTW-Text=UTF-8";

fn format(root: &Key) -> String {
    let mut out = format!("REGEDIT4\r\n{UTF8_TEXT}\r\n");
    fn walk(key: &Key, path: &str, out: &mut String) {
        if !path.is_empty() {
            out.push_str(&format!("\r\n[{path}]\r\n"));
            // A comment to other readers of REGEDIT4 files.
            if key.written != 0 {
                out.push_str(&format!("{LAST_WRITE}{:016x}\r\n", key.written));
            }
            for value in &key.values {
                let name = if value.name.is_empty() {
                    "@".to_owned()
                } else {
                    format!("\"{}\"", escape(&value.name))
                };
                out.push_str(&format!("{name}={}\r\n", format_data(value)));
            }
        }
        for child in &key.subkeys {
            let child_path = if path.is_empty() {
                child.name.clone()
            } else {
                format!("{path}\\{}", child.name)
            };
            walk(child, &child_path, out);
        }
    }
    walk(root, "", &mut out);
    out
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out
}

fn format_data(value: &Value) -> String {
    let data = &value.data;
    let plain = value.kind == REG_SZ
        && data.last() == Some(&0)
        && !data[..data.len() - 1].iter().any(|&b| b == 0 || b == b'\r' || b == b'\n')
        && std::str::from_utf8(&data[..data.len() - 1]).is_ok();
    if plain {
        return format!("\"{}\"", escape(&String::from_utf8_lossy(&data[..data.len() - 1])));
    }
    if value.kind == 4 && data.len() == 4 {
        return format!("dword:{:08x}", u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
    }
    let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
    let hex = hex.join(",");
    if value.kind == 3 {
        format!("hex:{hex}")
    } else {
        format!("hex({:x}):{hex}", value.kind)
    }
}

/// The comment line after a key's name that holds its last write time.
const LAST_WRITE: &str = ";LastWrite=";

fn parse(text: &str) -> Key {
    // (A file from before #728: its string data in the code page.)
    let utf8 = text.lines().take(2).any(|line| line.trim_end_matches('\r') == UTF8_TEXT);
    let mut root = Key::default();
    let mut current: Option<Vec<String>> = None;
    let mut lines = text.lines().map(str::to_owned).collect::<Vec<_>>().into_iter();
    while let Some(mut line) = lines.next() {
        // Hex data continues on the next line after a trailing backslash.
        while line.trim_end().ends_with('\\') && line.contains("=hex") {
            line = line.trim_end().trim_end_matches('\\').to_owned();
            match lines.next() {
                Some(next) => line.push_str(next.trim()),
                None => break,
            }
        }
        let line = line.trim_end_matches('\r');
        if let Some(path) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let path = split(path);
            root.create(&path);
            current = Some(path);
            continue;
        }
        let Some(path) = &current else {
            continue;
        };
        if let Some(hex) = line.strip_prefix(LAST_WRITE) {
            if let (Some(key), Ok(time)) = (root.find_mut(path), u64::from_str_radix(hex.trim(), 16)) {
                key.written = time;
            }
            continue;
        }
        let Some((name, (kind, data))) = parse_value(line, utf8) else {
            continue;
        };
        let data = if utf8 || !is_string(kind) { data } else { stored_text(&data) };
        if let Some(key) = root.find_mut(path) {
            key.set_value(&name, kind, data);
        }
    }
    root
}

/// String data of a file from before #728 (in the code page, one
/// character per byte) as it is kept now, in UTF-8: what is UTF-8 already
/// (the subsystem's own values) stays.
fn stored_text(data: &[u8]) -> Vec<u8> {
    if data.is_ascii() || std::str::from_utf8(data).is_ok() {
        data.to_vec()
    } else {
        crate::win32::unicode::ansi_to_string(data).into_bytes()
    }
}

/// One `name=data` line (`utf8`: the file's text is UTF-8, #728).
fn parse_value(line: &str, utf8: bool) -> Option<(String, (u32, Vec<u8>))> {
    let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
        (String::new(), rest.strip_prefix('=')?)
    } else {
        let (name, rest) = parse_quoted(line.strip_prefix('"')?, utf8)?;
        (String::from_utf8_lossy(&name).into_owned(), rest.strip_prefix('=')?)
    };
    let data = if let Some(text) = rest.strip_prefix('"') {
        (REG_SZ, sz(&parse_quoted(text, utf8)?.0))
    } else if let Some(hex) = rest.strip_prefix("dword:") {
        (4, u32::from_str_radix(hex.trim(), 16).ok()?.to_le_bytes().to_vec())
    } else if let Some(hex) = rest.strip_prefix("hex:") {
        (3, parse_hex(hex))
    } else if let Some(rest) = rest.strip_prefix("hex(") {
        let (kind, hex) = rest.split_once("):")?;
        (u32::from_str_radix(kind, 16).ok()?, parse_hex(hex))
    } else {
        return None;
    };
    Some((name, data))
}

/// The bytes of a quoted string (after its opening quote) and the rest:
/// its text in UTF-8 (`utf8`), or one byte per character (a file from
/// before #728).
fn parse_quoted(text: &str, utf8: bool) -> Option<(Vec<u8>, &str)> {
    let mut bytes = Vec::new();
    let mut push = |c: char| {
        if utf8 {
            bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            bytes.push(c as u32 as u8);
        }
    };
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '\\' => {
                let (_, next) = chars.next()?;
                push(next);
            }
            '"' => return Some((bytes, &text[index + 1..])),
            _ => push(c),
        }
    }
    None
}

fn parse_hex(text: &str) -> Vec<u8> {
    text.split(',')
        .filter_map(|b| u8::from_str_radix(b.trim(), 16).ok())
        .collect()
}

// ── The API ────────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W')).unwrap_or(name);
    Some(match base {
        "RegCloseKey" | "RegFlushKey" => 1,
        "RegDeleteKey" | "RegDeleteValue" | "RegDeleteTree" => 2,
        "RegOpenKey" | "RegCreateKey" | "RegRenameKey" => 3,
        "RegQueryValue" | "RegEnumKey" => 4,
        "RegOpenKeyEx" | "RegSetValue" | "RegNotifyChangeKeyValue" => 5,
        "RegDeleteKeyEx" => 4,
        "RegQueryValueEx" | "RegSetValueEx" | "RegSetKeyValue" => 6,
        "RegEnumKeyEx" | "RegEnumValue" => 8,
        "RegCreateKeyEx" => 9,
        "RegQueryInfoKey" => 12,
        // The non-transacted forms' arguments, then the transaction and
        // a reserved pointer.
        "RegDeleteKeyTransacted" => 6,
        "RegOpenKeyTransacted" => 7,
        "RegCreateKeyTransacted" => 11,
        _ => return None,
    })
}

/// A string argument, whole: UTF-16 for the `W` functions, the code page
/// for the `A` ones (UTF-8 for OTW's own call, #728).
fn read_name(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    } else {
        narrow_text(&read_cstr(memory, va))
    }
}

/// An A function's text as a string: from the code page, or UTF-8 for
/// OTW's own call.
fn narrow_text(bytes: &[u8]) -> String {
    if A_UTF8.with(|u| u.get()) {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        crate::win32::unicode::ansi_to_string(bytes)
    }
}

/// Text as an A function gives it: in the code page (a best fit or '?'
/// for what it lacks, #707), or UTF-8 for OTW's own call.
fn narrow_bytes(text: &str) -> Vec<u8> {
    if A_UTF8.with(|u| u.get()) {
        text.as_bytes().to_vec()
    } else {
        crate::win32::unicode::string_to_cp(text)
    }
}

/// A name as the caller's characters (UTF-16 units, or bytes).
fn name_units(name: &str, wide: bool) -> Vec<u16> {
    if wide {
        name.encode_utf16().collect()
    } else {
        narrow_bytes(name).into_iter().map(u16::from).collect()
    }
}

/// Write a name into a buffer of `capacity` characters (with terminator):
/// its length in the caller's characters, or `None` when it does not fit.
fn write_name(
    memory: &mut dyn GuestMemory,
    va: u32,
    capacity: u32,
    name: &str,
    wide: bool,
) -> Option<u32> {
    let units = name_units(name, wide);
    if units.len() as u32 >= capacity {
        return None;
    }
    let data: Vec<u8> = if wide {
        units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect()
    } else {
        units.iter().map(|&u| u as u8).chain([0]).collect()
    };
    memory.write_bytes(va, &data)?;
    Some(units.len() as u32)
}

/// Copy value data to a caller's buffer (`size_va` holds its size in bytes
/// and receives the size needed).
fn write_data(
    memory: &mut dyn GuestMemory,
    data: &[u8],
    data_va: u32,
    size_va: u32,
) -> u32 {
    if size_va == 0 {
        return if data_va == 0 { SUCCESS } else { INVALID_PARAMETER };
    }
    let capacity = memory.read_u32(size_va).unwrap_or(0) as usize;
    let _ = memory.write_u32(size_va, data.len() as u32);
    if data_va == 0 {
        return SUCCESS;
    }
    if capacity < data.len() {
        return MORE_DATA;
    }
    let _ = memory.write_bytes(data_va, data);
    SUCCESS
}

/// Value data as a caller sees it: strings (kept in UTF-8) in UTF-16 for
/// `W` functions, in the code page for `A` ones (#728).
fn visible(kind: u32, data: &[u8], wide: bool) -> Vec<u8> {
    if !is_string(kind) {
        return data.to_vec();
    }
    let text = String::from_utf8_lossy(data);
    if wide {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        narrow_bytes(&text)
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // RegRenameKey has only a Unicode form.
    let wide = name.ends_with('W') || name == "RegRenameKey";
    // An A function's text: in the code page for the program's call,
    // UTF-8 for OTW's own (#728).
    A_UTF8.with(|u| u.set(!wide && crt::paths_utf8(ctx, memory)));
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W')).unwrap_or(name);
    let token = crate::win32::security::handles::effective(ctx);
    set_current_user(&token.hkcu());
    // Windows NT's own keys are not there for Windows 95 programs.
    let windows_95 = { let shared = ctx.shared.borrow(); !shared.x64 && !shared.needs_nt };
    WINDOWS_95.with(|w| w.set(windows_95));
    if windows_95 && matches!(base, "RegOpenKey" | "RegOpenKeyEx") {
        if let Some(mut path) = with(|r| r.path(args[0])) {
            path.extend(split(&read_name(memory, args[1], wide)));
            if hidden_from_95(&path) {
                return Some(ApiOutcome::new(2, count)); // ERROR_FILE_NOT_FOUND
            }
        }
    }
    let pid = ctx.shared.borrow().pid;
    // A key its broker opened for a sandboxed process is read (and
    // written, if opened so) through its handle as the broker allowed.
    let token = match granted(args[0]) {
        Some(access) if acts_on_the_key(base, access) => unconfined(&token),
        _ => token,
    };
    MADE.with(|m| m.borrow_mut().take());
    let mut status = call_transacted(memory, &token, pid, base, wide, args);
    // A key made with SECURITY_ATTRIBUTES keeps their DACL, owner and
    // label (#538, #452).
    if let Some(made) = MADE.with(|m| m.borrow_mut().take()) {
        if status == SUCCESS && base == "RegCreateKeyEx" && args[6] != 0 {
            crate::win32::security::api::secure_new_key(ctx, memory, &made, args[6]);
        }
    }
    if status == ACCESS_DENIED && matches!(base, "RegOpenKey" | "RegOpenKeyEx" | "RegCreateKey" | "RegCreateKeyEx") {
        // A sandboxed process: its broker may open it for it.
        if brokered_open(ctx, memory, base, wide, args) {
            status = SUCCESS;
        }
    }
    if std::env::var_os("OTW_TRACE_REGISTRY").is_some() {
        let sub = match base {
            "RegCloseKey" | "RegFlushKey" | "RegEnumKey" | "RegEnumKeyEx" | "RegEnumValue"
            | "RegQueryInfoKey" | "RegNotifyChangeKeyValue" => String::new(),
            _ => read_name(memory, args[1], wide),
        };
        let path = with(|r| r.path(args[0])).map(|p| p.join("\\")).unwrap_or_default();
        eprintln!("[reg] {name} {path} {sub:?} -> {status}");
    }
    Some(ApiOutcome::new(status, count))
}

/// A registry function of process `pid`, in the transaction it names
/// (`Reg*Transacted`) or its key was opened in, if any: what it reads
/// and changes is the transaction's view of the tree, and the keys it
/// opens are in the transaction too.
/// Keys a sandboxed process's broker opened for it, with the access the
/// process asked for: the broker checked the access when it opened the
/// key, and the handle keeps it (Windows checks a key's access when it
/// is opened, not at each use).
fn brokered_keys() -> std::sync::MutexGuard<'static, HashMap<u32, u32>> {
    static KEYS: std::sync::OnceLock<std::sync::Mutex<HashMap<u32, u32>>> = std::sync::OnceLock::new();
    KEYS.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The access a sandbox's broker opened `handle` with for its process.
pub fn granted(handle: u32) -> Option<u32> {
    if !may_be_key(handle) {
        return None;
    }
    brokered_keys().get(&handle).copied()
}

/// Note that the broker opened `handle` with `access` for its process.
pub fn grant(handle: u32, access: u32) {
    brokered_keys().insert(handle, access);
}

/// KEY_SET_VALUE, or MAXIMUM_ALLOWED / GENERIC_ALL / GENERIC_WRITE: the
/// key's values may be changed through the handle.
const SET_VALUE_ACCESS: u32 = 0x0002 | 0x0200_0000 | 0x1000_0000 | 0x4000_0000;

/// Whether `base` reads or writes the key `handle` names itself (not a
/// subkey of it, which is checked as it is opened), and `access` allows
/// it.
fn acts_on_the_key(base: &str, access: u32) -> bool {
    match base {
        "RegQueryValueEx" | "RegEnumKey" | "RegEnumKeyEx" | "RegEnumValue" | "RegQueryInfoKey" | "RegNotifyChangeKeyValue" => true,
        "RegSetValueEx" | "RegDeleteValue" => access & SET_VALUE_ACCESS != 0,
        _ => false,
    }
}

/// The token without what a sandbox took away: what its broker's
/// handles are used as.
fn unconfined(token: &Token) -> Token {
    let mut token = token.clone();
    token.limits = Default::default();
    token
}

/// A key's native name (`HKEY_LOCAL_MACHINE\X` is `\REGISTRY\MACHINE\X`,
/// `HKEY_USERS\X` `\REGISTRY\USER\X`, `HKEY_CLASSES_ROOT\X` the
/// machine's classes' X), as ADVAPI32 hands it to NtOpenKey.
pub fn native_key_name(path: &[String]) -> Option<String> {
    let (root, rest) = path.split_first()?;
    let mut native = match root.to_ascii_uppercase().as_str() {
        "HKEY_LOCAL_MACHINE" => String::from("\\REGISTRY\\MACHINE"),
        "HKEY_USERS" => String::from("\\REGISTRY\\USER"),
        "HKEY_CLASSES_ROOT" => String::from("\\REGISTRY\\MACHINE\\SOFTWARE\\Classes"),
        _ => return None,
    };
    for part in rest {
        native.push('\\');
        native.push_str(part);
    }
    Some(native)
}

/// RegOpenKey(Ex) or RegCreateKey(Ex) its token refused, in a sandboxed
/// process whose broker intercepts NtOpenKey(Ex)/NtCreateKey: asked of
/// the broker, as Windows' ADVAPI32 would through NTDLL. Whether the
/// broker opened it (the handle written where the call asked).
fn brokered_open(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: &str, wide: bool, args: &[u32]) -> bool {
    let Some(mut path) = with(|r| r.path(args[0])) else {
        return false;
    };
    path.extend(split(&read_name(memory, args[1], wide).replace('/', "\\")));
    let Some(native) = native_key_name(&path) else {
        return false;
    };
    // MAXIMUM_ALLOWED for the old forms.
    let (access, out, create) = match base {
        "RegOpenKey" => (0x0200_0000, args[2], None),
        "RegCreateKey" => (0x0200_0000, args[2], Some(0)),
        "RegOpenKeyEx" => (args[3], args[4], None),
        _ => (args[5], args[7], Some(args[4])),
    };
    let Some((handle, disposition)) = crate::win32::ntfile::brokered_key(ctx, memory, &native, access, create) else {
        return false;
    };
    grant(handle, access);
    let _ = memory.write_ptr(out, u64::from(handle));
    if base == "RegCreateKeyEx" && args[8] != 0 {
        let _ = memory.write_u32(args[8], if disposition == 0 { 2 } else { disposition });
    }
    true
}

fn call_transacted(memory: &mut dyn GuestMemory, token: &Token, pid: u32, name: &str, wide: bool, args: &[u32]) -> u32 {
    let (name, args, named) = match name {
        "RegCreateKeyTransacted" => ("RegCreateKeyEx", &args[..9], Some(args[9])),
        "RegOpenKeyTransacted" => ("RegOpenKeyEx", &args[..5], Some(args[5])),
        "RegDeleteKeyTransacted" => ("RegDeleteKey", &args[..2], Some(args[4])),
        _ => (name, args, None),
    };
    let transaction = match named {
        Some(handle) => {
            let id = with(|r| r.transactions.resolve(transaction_id(pid, handle)));
            let known = with(|r| {
                if r.transactions.active.contains_key(&id) {
                    Ok(())
                } else if r.transactions.finished.contains(&id) {
                    Err(TRANSACTION_NOT_ACTIVE)
                } else {
                    Err(BAD_HANDLE)
                }
            });
            if let Err(code) = known {
                return code;
            }
            Some(id)
        }
        None if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 => None,
        None => args.first().and_then(|key| with(|r| r.transactions.keys.get(key).copied())),
    };
    let Some(id) = transaction else {
        return call(memory, token, name, wide, args);
    };
    if name == "RegCloseKey" {
        with(|r| r.transactions.keys.remove(&args[0]));
        return call(memory, token, name, wide, args);
    }
    if !with(|r| r.transactions.active.contains_key(&id)) {
        return TRANSACTION_NOT_ACTIVE;
    }
    let outer = IN_TRANSACTION.with(|t| t.replace(Some(id)));
    let status = call(memory, token, name, wide, args);
    IN_TRANSACTION.with(|t| t.set(outer));
    let out = match name {
        "RegOpenKey" | "RegCreateKey" => Some(args[2]),
        "RegOpenKeyEx" => Some(args[4]),
        "RegCreateKeyEx" => Some(args[7]),
        _ => None,
    };
    if let Some(out) = out.filter(|_| status == SUCCESS) {
        let key = memory.read_ptr(out).unwrap_or(0) as u32;
        with(|r| r.transactions.keys.insert(key, id));
    }
    status
}

/// `HKEY_CLASSES_ROOT`'s handles name keys under this pseudo root.
const CLASSES_ROOT: &str = "HKEY_CLASSES_ROOT";
const MACHINE_CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";

/// A key under `HKEY_CLASSES_ROOT` as Windows (2000 on) merges it: the
/// user's (`HKCU\Software\Classes\X`) and the machine's
/// (`HKLM\SOFTWARE\Classes\X`), in that order. None for other keys.
/// Firefox registers its classes in the user's when it may not write the
/// machine's, and then looks them up through `HKEY_CLASSES_ROOT`.
fn classes_view(token: &Token, path: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    if !path.first().is_some_and(|root| root.eq_ignore_ascii_case(CLASSES_ROOT)) {
        return None;
    }
    let mut user = token.hkcu();
    user.extend(["Software", "Classes"].map(String::from));
    let mut machine = split(MACHINE_CLASSES);
    user.extend(path[1..].iter().cloned());
    machine.extend(path[1..].iter().cloned());
    Some((user, machine))
}

/// How many of `path`'s parts below `root` (its first `root` parts) are
/// keys that are there.
fn depth_there(path: &[String], root: usize) -> usize {
    with(|r| (root..=path.len()).rev().find(|&n| r.root.find(&path[..n]).is_some()).map_or(0, |n| n - root))
}

/// Where a write to the key at `path` goes, if the token allows it: the
/// key itself, or its copy in the virtual store. Under
/// `HKEY_CLASSES_ROOT`: the user's classes when the key (or the most of
/// its path) is theirs, else the machine's, as Windows decides it.
fn write_target(token: &Token, path: &[String]) -> Result<Vec<String>, u32> {
    if let Some((user, machine)) = classes_view(token, path) {
        let (user_root, machine_root) = (user.len() - (path.len() - 1), machine.len() - (path.len() - 1));
        let (in_user, in_machine) = (depth_there(&user, user_root), depth_there(&machine, machine_root));
        return if in_user > 0 && in_user >= in_machine { write_target(token, &user) } else { write_target(token, &machine) };
    }
    match access::registry(token, RegOp::Write, path) {
        Decision::Allow => Ok(path.to_vec()),
        Decision::Deny => Err(ACCESS_DENIED),
        Decision::Redirect(store) => Ok(split(&store)),
    }
}

/// Where a write to the key at `path` goes for `token`, as the registry
/// functions decide it (`HKEY_CLASSES_ROOT\...`: the user's classes or
/// the machine's; the virtual store): Err(ERROR_ACCESS_DENIED) when the
/// token may not write it. For writers in Rust that act for a program
/// (RegisterTypeLib).
pub fn write_path(token: &Token, path: &str) -> Result<String, u32> {
    write_target(token, &split(path)).map(|parts| parts.join("\\"))
}

fn may_read(token: &Token, path: &[String]) -> bool {
    if let Some((user, machine)) = classes_view(token, path) {
        return may_read(token, &user) || may_read(token, &machine);
    }
    access::registry(token, RegOp::Read, path) != Decision::Deny
}

/// The keys a read of `path` looks at, the one that wins first: the
/// virtual store's copy (for a virtualized process), then the key; under
/// `HKEY_CLASSES_ROOT`, the user's classes, then the machine's.
fn read_paths(token: &Token, path: &[String]) -> Vec<Vec<String>> {
    if let Some((user, machine)) = classes_view(token, path) {
        let mut paths = vec![user];
        paths.extend(read_paths(token, &machine));
        return paths;
    }
    let mut paths = Vec::new();
    if let Some(store) = access::registry_virtual_path(token, path) {
        paths.push(store);
    }
    paths.push(path.to_vec());
    paths
}

/// A key's subkeys' names as the token sees them (the virtual store's
/// first), `None` when the key is not there.
fn merged_subkeys(root: &Key, paths: &[Vec<String>]) -> Option<Vec<String>> {
    let mut found = false;
    let mut names: Vec<String> = Vec::new();
    for path in paths {
        if let Some(key) = root.find(path) {
            found = true;
            for sub in &key.subkeys {
                if !names.iter().any(|n| same_name(&n, &sub.name)) {
                    names.push(sub.name.clone());
                }
            }
        }
    }
    found.then_some(names)
}

fn merged_values(root: &Key, paths: &[Vec<String>]) -> Option<Vec<Value>> {
    let mut found = false;
    let mut values: Vec<Value> = Vec::new();
    for path in paths {
        if let Some(key) = root.find(path) {
            found = true;
            for value in &key.values {
                if !values.iter().any(|v| same_name(&v.name, &value.name)) {
                    values.push(value.clone());
                }
            }
        }
    }
    found.then_some(values)
}

/// The keys under `HKLM\SOFTWARE` whose 32-bit view shows nothing of the
/// 64-bit one on OTW: the .NET Framework's, whose `InstallRoot` names
/// `Framework64` for 64-bit programs and `Framework` for 32-bit ones
/// (#444). The rest of a 32-bit program's view falls back on the 64-bit
/// one ([`wow64_fallback`]).
const WOW64_SPLIT: [&str; 2] = ["Microsoft\\.NETFramework", "Microsoft\\NET Framework Setup"];

/// The keys under `HKLM\SOFTWARE` that 64-bit Windows (7 and later)
/// shares between the 64-bit and the 32-bit view: the registry
/// redirector leaves them as they are ("Registry Keys Affected by
/// WOW64"). `Classes` is shared but for the keys of [`WOW64_CLASSES`].
const WOW64_SHARED: [&str; 44] = [
    "Classes",
    "Clients",
    "Policies",
    "RegisteredApplications",
    "Microsoft\\COM3",
    "Microsoft\\Cryptography\\Calais\\Current",
    "Microsoft\\Cryptography\\Calais\\Readers",
    "Microsoft\\Cryptography\\Services",
    "Microsoft\\CTF\\SystemShared",
    "Microsoft\\CTF\\TIP",
    "Microsoft\\DFS",
    "Microsoft\\Driver Signing",
    "Microsoft\\EnterpriseCertificates",
    "Microsoft\\EventSystem",
    "Microsoft\\MSMQ",
    "Microsoft\\Non-Driver Signing",
    "Microsoft\\Notepad\\DefaultFonts",
    "Microsoft\\OLE",
    "Microsoft\\RAS",
    "Microsoft\\RPC",
    "Microsoft\\Shared Tools\\MSInfo",
    "Microsoft\\SystemCertificates",
    "Microsoft\\TermServLicensing",
    "Microsoft\\Transaction Server",
    "Microsoft\\Windows\\CurrentVersion\\App Paths",
    "Microsoft\\Windows\\CurrentVersion\\Control Panel\\Cursors\\Schemes",
    "Microsoft\\Windows\\CurrentVersion\\Explorer\\AutoplayHandlers",
    "Microsoft\\Windows\\CurrentVersion\\Explorer\\DriveIcons",
    "Microsoft\\Windows\\CurrentVersion\\Explorer\\KindMap",
    "Microsoft\\Windows\\CurrentVersion\\Group Policy",
    "Microsoft\\Windows\\CurrentVersion\\Policies",
    "Microsoft\\Windows\\CurrentVersion\\PreviewHandlers",
    "Microsoft\\Windows\\CurrentVersion\\Setup",
    "Microsoft\\Windows\\CurrentVersion\\Telephony\\Locations",
    "Microsoft\\Windows NT\\CurrentVersion\\Console",
    "Microsoft\\Windows NT\\CurrentVersion\\FontDpi",
    "Microsoft\\Windows NT\\CurrentVersion\\FontLink",
    "Microsoft\\Windows NT\\CurrentVersion\\FontMapper",
    "Microsoft\\Windows NT\\CurrentVersion\\Fonts",
    "Microsoft\\Windows NT\\CurrentVersion\\FontSubstitutes",
    "Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options",
    "Microsoft\\Windows NT\\CurrentVersion\\ProfileList",
    "Microsoft\\Windows NT\\CurrentVersion\\Time Zones",
    "Microsoft\\Windows NT\\CurrentVersion\\Print",
];

/// The keys of `Classes` (the machine's `HKLM\SOFTWARE\Classes`, a
/// user's `Software\Classes`, so `HKEY_CLASSES_ROOT`) that 64-bit Windows
/// keeps a 32-bit view of, in `Classes\WOW6432Node` (#483): a 32-bit and
/// a 64-bit COM server registered under one class ID keep their own
/// `InprocServer32`.
const WOW64_CLASSES: [&str; 5] = ["CLSID", "Interface", "DirectShow", "Media Type", "MediaFoundation"];

/// `KEY_WOW64_64KEY`, `KEY_WOW64_32KEY`: the view of the registry asked
/// for, whatever the process's own.
pub const KEY_WOW64_64KEY: u32 = 0x100;
pub const KEY_WOW64_32KEY: u32 = 0x200;

/// The 32-bit view's own key, `WOW6432Node`, under `HKLM\SOFTWARE`.
const WOW64_NODE: &str = "WOW6432Node";

/// Whether `path`'s parts from `at` on start with one of `keys`.
fn starts_with_any(path: &[String], at: usize, keys: &[&str]) -> bool {
    keys.iter().any(|key| {
        let parts = split(key);
        path.len() >= at + parts.len() && path[at..at + parts.len()].iter().zip(&parts).all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// Whether `path` is `HKLM\SOFTWARE\...` (with something below it).
fn under_software(path: &[String]) -> bool {
    path.len() > 2 && path[0].eq_ignore_ascii_case("HKEY_LOCAL_MACHINE") && path[1].eq_ignore_ascii_case("SOFTWARE")
}

/// How many parts of `path` name a `Classes` key: `HKEY_CLASSES_ROOT`
/// (1), `HKLM\SOFTWARE\Classes` (3), `HKEY_USERS\<user>\Software\Classes`
/// (4); None for a key that is not under one.
fn classes_root_len(path: &[String]) -> Option<usize> {
    let is = |i: usize, name: &str| path.get(i).is_some_and(|p| p.eq_ignore_ascii_case(name));
    if is(0, CLASSES_ROOT) {
        Some(1)
    } else if is(0, "HKEY_LOCAL_MACHINE") && is(1, "SOFTWARE") && is(2, "Classes") {
        Some(3)
    } else if is(0, "HKEY_USERS") && path.len() > 1 && is(2, "Software") && is(3, "Classes") {
        Some(4)
    } else {
        None
    }
}

/// `HKLM\SOFTWARE\WOW6432Node\Classes\X` is a link to the 32-bit view
/// of the machine's classes (`HKLM\SOFTWARE\Classes\WOW6432Node\X` for
/// the keys of [`WOW64_CLASSES`], the shared `HKLM\SOFTWARE\Classes\X`
/// for the others), whatever the view: the key it names.
fn wow64_link(path: &[String]) -> Vec<String> {
    if !(under_software(path) && path[2].eq_ignore_ascii_case(WOW64_NODE) && path.len() > 3 && path[3].eq_ignore_ascii_case("Classes")) {
        return path.to_vec();
    }
    let mut target = path[..2].to_vec();
    target.push(path[3].clone());
    if starts_with_any(path, 4, &WOW64_CLASSES) {
        target.push(WOW64_NODE.into());
    }
    target.extend(path[4..].iter().cloned());
    target
}

/// The 32-bit view of a key, as 64-bit Windows' registry redirector shows
/// it to a 32-bit program (#465): `HKLM\SOFTWARE\X` is
/// `HKLM\SOFTWARE\WOW6432Node\X`, but for the keys both views share
/// ([`WOW64_SHARED`]); any other key (and one in `WOW6432Node` already)
/// as it is.
pub fn wow64_view(path: &[String]) -> Vec<String> {
    let path = &wow64_link(path)[..];
    // The redirected keys of the machine's and the users' classes (#483).
    if let Some(at) = classes_root_len(path) {
        if !starts_with_any(path, at, &WOW64_CLASSES) {
            return path.to_vec();
        }
        let mut view = path[..at].to_vec();
        view.push(WOW64_NODE.into());
        view.extend(path[at..].iter().cloned());
        return view;
    }
    if !under_software(path) || path[2].eq_ignore_ascii_case(WOW64_NODE) || starts_with_any(path, 2, &WOW64_SHARED) {
        return path.to_vec();
    }
    let mut view = path[..2].to_vec();
    view.push(WOW64_NODE.into());
    view.extend(path[2..].iter().cloned());
    view
}

/// [`wow64_view`] of a key path written out (`HKEY_LOCAL_MACHINE\...`);
/// a key under another root as it is.
pub fn wow64_key(path: &str) -> String {
    let mut parts = split(path);
    let Some(root) = parts.first_mut() else {
        return path.to_string();
    };
    match root.to_ascii_uppercase().as_str() {
        "HKEY_LOCAL_MACHINE" | "HKLM" => *root = "HKEY_LOCAL_MACHINE".into(),
        "HKEY_CLASSES_ROOT" | "HKCR" => *root = CLASSES_ROOT.into(),
        "HKEY_USERS" | "HKU" => *root = "HKEY_USERS".into(),
        "HKEY_CURRENT_USER" | "HKCU" => {
            // Only its classes have a 32-bit view.
            parts.splice(0..1, current_user());
            let view = wow64_view(&parts);
            return if view.len() == parts.len() { path.to_string() } else { view.join("\\") };
        }
        _ => return path.to_string(),
    }
    let view = wow64_view(&parts);
    if view == parts { path.to_string() } else { view.join("\\") }
}

/// A value for the subsystem's own lookups ([`query`]) as a process of
/// the kind `x86` (a 32-bit program under WOW64) reads it: in its view
/// ([`wow64_key`]), then (a key from before the views were apart) the
/// 64-bit one.
pub fn query_view(path: &str, value: &str, x86: bool) -> Option<(u32, Vec<u8>)> {
    if x86 {
        let view = wow64_key(path);
        if view != path {
            if let Some(found) = query(&view, value) {
                return Some(found);
            }
        }
    }
    query(path, value)
}

/// Where a 32-bit program's read of a key in the 32-bit view goes when
/// the view does not have it: the same key in the 64-bit view. OTW kept
/// one view before #465, so what 32-bit programs wrote then (and what
/// OTW itself keeps there: the Windows version, its folders) is in the
/// 64-bit one; a key or value of the 32-bit view's own comes first. The
/// .NET Framework's keys ([`WOW64_SPLIT`]) have none.
fn wow64_fallback(path: &[String]) -> Option<Vec<String>> {
    // The 32-bit view of a class key (#483): the shared one.
    if let Some(at) = classes_root_len(path) {
        if path.len() > at + 1 && path[at].eq_ignore_ascii_case(WOW64_NODE) && starts_with_any(path, at + 1, &WOW64_CLASSES) {
            let mut native = path[..at].to_vec();
            native.extend(path[at + 1..].iter().cloned());
            return Some(native);
        }
        return None;
    }
    if !under_software(path) || path.len() < 4 || !path[2].eq_ignore_ascii_case(WOW64_NODE) || starts_with_any(path, 3, &WOW64_SPLIT) {
        return None;
    }
    let mut native = path[..2].to_vec();
    native.extend(path[3..].iter().cloned());
    Some(native)
}

/// The key a registry function names in the view it asks for: the
/// 32-bit one ([`wow64_view`]) for a 32-bit process (`x86`) or with
/// `KEY_WOW64_32KEY`, unless it asks for the 64-bit one
/// (`KEY_WOW64_64KEY`).
fn in_view(path: Vec<String>, access: u32, x86: bool) -> Vec<String> {
    let thirty_two = access & KEY_WOW64_32KEY != 0 || (x86 && access & KEY_WOW64_64KEY == 0);
    if thirty_two { wow64_view(&path) } else { wow64_link(&path) }
}

/// [`read_paths`] of a key as a process sees it: a 32-bit process's
/// reads of its view fall back on the 64-bit one ([`wow64_fallback`]).
fn view_read_paths(token: &Token, path: &[String], x86: bool) -> Vec<Vec<String>> {
    let mut paths = read_paths(token, path);
    if x86 {
        if let Some(native) = wow64_fallback(path) {
            paths.extend(read_paths(token, &native));
        }
    }
    paths
}

/// Access rights that change a key (KEY_SET_VALUE, KEY_CREATE_SUB_KEY,
/// DELETE, WRITE_DAC, WRITE_OWNER).
const WRITE_ACCESS: u32 = 0x0002 | 0x0004 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000;

/// The data a value is set to (`size` bytes at `va`), as it is kept:
/// strings whole, in UTF-8, with their terminator (#728).
fn value_data(memory: &mut dyn GuestMemory, kind: u32, va: u32, size: u32, wide: bool) -> Vec<u8> {
    let mut data = memory.read_bytes(va, size as usize).unwrap_or_default();
    if is_string(kind) {
        data = if wide {
            let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units).into_bytes()
        } else {
            narrow_text(&data).into_bytes()
        };
        // A string's stored length covers its terminator.
        if data.last() != Some(&0) {
            data.push(0);
        }
    }
    data
}

/// Delete the key at `path` (with everything under it) as `token` may.
fn delete_key_at(token: &Token, path: &[String]) -> u32 {
    let target = match write_target(token, path) {
        Ok(target) => target,
        Err(code) => return code,
    };
    let Some((last, parent)) = target.split_last() else {
        return INVALID_PARAMETER;
    };
    with(|r| {
        let removed = r.root.find_mut(parent).is_some_and(|parent| {
            let before = parent.subkeys.len();
            parent.subkeys.retain(|k| !same_name(&k.name, last));
            parent.subkeys.len() != before
        });
        if removed {
            r.changed(&target);
            key_gone(&target);
            SUCCESS
        } else if target != path && r.root.find(path).is_some() {
            // Only the virtual store's copy is the program's to delete.
            ACCESS_DENIED
        } else {
            NOT_FOUND
        }
    })
}

/// Take everything under the key at `path` and its values away (the key
/// stays), as `token` may.
fn clear_key_at(token: &Token, path: &[String]) -> u32 {
    let target = match write_target(token, path) {
        Ok(target) => target,
        Err(code) => return code,
    };
    with(|r| match r.root.find_mut(&target) {
        Some(key) => {
            let gone: Vec<String> = key.subkeys.iter().map(|k| k.name.clone()).collect();
            key.subkeys.clear();
            key.values.clear();
            r.changed(&target);
            for name in gone {
                key_gone(&[target.clone(), vec![name]].concat());
            }
            SUCCESS
        }
        None => NOT_FOUND,
    })
}

/// Delete one value of the key at `path`, as `token` may.
fn delete_value_at(token: &Token, path: &[String], value: &str) -> u32 {
    let target = match write_target(token, path) {
        Ok(target) => target,
        Err(code) => return code,
    };
    with(|r| {
        let removed = r.root.find_mut(&target).is_some_and(|key| {
            let before = key.values.len();
            key.values.retain(|v| !same_name(&v.name, value));
            key.values.len() != before
        });
        if removed {
            r.changed(&target);
            SUCCESS
        } else if target != path && r.root.find(path).and_then(|k| k.value(value)).is_some() {
            ACCESS_DENIED
        } else {
            NOT_FOUND
        }
    })
}

fn call(memory: &mut dyn GuestMemory, token: &Token, name: &str, wide: bool, args: &[u32]) -> u32 {
    let Some(base) = with(|r| r.path(args[0])) else {
        return BAD_HANDLE;
    };
    // A 32-bit process sees the 32-bit view (`wow64_view`); a Windows 95
    // program the one view Windows 95 has.
    let x86 = memory.ptr_size() == 4 && !WINDOWS_95.with(|w| w.get());
    let sub_path = |memory: &mut dyn GuestMemory, va: u32| {
        let mut path = base.clone();
        path.extend(split(&read_name(memory, va, wide).replace('/', "\\")));
        in_view(path, 0, x86)
    };
    match name {
        "RegCloseKey" => with(|r| {
            r.handles.remove(&args[0]);
            brokered_keys().remove(&args[0]);
            r.save_soon();
            SUCCESS
        }),
        "RegFlushKey" => with(|r| {
            r.save();
            SUCCESS
        }),
        "RegNotifyChangeKeyValue" => SUCCESS,
        "RegOpenKey" | "RegOpenKeyEx" | "RegCreateKey" | "RegCreateKeyEx" => {
            // The key in the view the process sees or asks for.
            let access = match name {
                "RegOpenKeyEx" => args[3],
                "RegCreateKeyEx" => args[5],
                _ => 0,
            };
            let mut path = base.clone();
            path.extend(split(&read_name(memory, args[1], wide).replace('/', "\\")));
            let path = in_view(path, access, x86);
            let out = match name {
                "RegOpenKey" | "RegCreateKey" => args[2],
                "RegOpenKeyEx" => args[4],
                _ => args[7],
            };
            if out == 0 {
                return INVALID_PARAMETER;
            }
            let creating = name.starts_with("RegCreate");
            // Opening for writing is a write (Windows refuses it at once),
            // but only a key that is there can be refused: opening a
            // missing one fails as missing.
            let writing = creating || (name == "RegOpenKeyEx" && args[3] & WRITE_ACCESS != 0);
            if writing && !creating && may_read(token, &path) {
                let readable = view_read_paths(token, &path, x86);
                if !with(|r| readable.iter().any(|p| r.root.find(p).is_some())) {
                    let _ = memory.write_ptr(out, 0);
                    return NOT_FOUND;
                }
            }
            let target = if writing {
                match write_target(token, &path) {
                    Ok(target) => Some(target),
                    Err(_) if !creating && access::opens_for_reading_instead(&path) && may_read(token, &path) => None,
                    Err(code) => {
                        let _ = memory.write_ptr(out, 0);
                        return code;
                    }
                }
            } else if may_read(token, &path) {
                None
            } else {
                let _ = memory.write_ptr(out, 0);
                return ACCESS_DENIED;
            };
            let readable = view_read_paths(token, &path, x86);
            let result = with(|r| {
                let exists = readable.iter().any(|p| r.root.find(p).is_some());
                let existed = if creating {
                    let target = target.as_ref().expect("a write");
                    // The key, or its virtual-store copy, made.
                    let made = !r.root.create(target);
                    if made {
                        r.changed(target);
                        key_made(token, target);
                    }
                    exists || !made
                } else if !exists {
                    return None;
                } else {
                    true
                };
                // The handle names the key itself; reads and writes through
                // it find the virtual store again.
                Some((r.open(path), existed))
            });
            match result {
                Some((handle, existed)) => {
                    let _ = memory.write_ptr(out, u64::from(handle));
                    if name == "RegCreateKeyEx" && args[8] != 0 {
                        let _ = memory.write_u32(args[8], if existed { 2 } else { 1 });
                    }
                    SUCCESS
                }
                None => {
                    let _ = memory.write_ptr(out, 0);
                    NOT_FOUND
                }
            }
        }
        "RegDeleteKey" | "RegDeleteKeyEx" => {
            let path = if name == "RegDeleteKeyEx" {
                // RegDeleteKeyEx(key, subkey, view, reserved).
                let mut path = base.clone();
                path.extend(split(&read_name(memory, args[1], wide).replace('/', "\\")));
                in_view(path, args[2], x86)
            } else {
                sub_path(memory, args[1])
            };
            let status = delete_key_at(token, &path);
            // A 32-bit program's key from before the 32-bit view was its
            // own is in the 64-bit view.
            match wow64_fallback(&path) {
                Some(native) if status == NOT_FOUND && x86 => delete_key_at(token, &native),
                _ => status,
            }
        }
        // RegDeleteTree(key, subkey): the subkey with everything under it;
        // without a subkey, everything under the key and its values (the
        // key stays). Firefox's uninstaller's default browser agent.
        "RegDeleteTree" => {
            if args[1] != 0 && !read_name(memory, args[1], wide).is_empty() {
                return call(memory, token, "RegDeleteKey", wide, args);
            }
            let status = clear_key_at(token, &base);
            match wow64_fallback(&base) {
                Some(native) if status == NOT_FOUND && x86 => clear_key_at(token, &native),
                _ => status,
            }
        }
        // RegRenameKey(key, subkey, new name): the key (or its subkey)
        // takes the new name; handles to it and under it follow it.
        // Firefox renames an association key around its UserChoice write.
        "RegRenameKey" => {
            let path = sub_path(memory, args[1]);
            let new_name = read_name(memory, args[2], true);
            if new_name.is_empty() || new_name.contains('\\') {
                return INVALID_PARAMETER;
            }
            let target = match write_target(token, &path) {
                Ok(target) => target,
                Err(code) => return code,
            };
            if target.len() < 3 {
                return INVALID_PARAMETER;
            }
            let (_, parent) = target.split_last().expect("a key under a root");
            with(|r| {
                let Some(parent_key) = r.root.find_mut(parent) else {
                    return NOT_FOUND;
                };
                let last = target.last().expect("a key under a root");
                if !same_name(&last, &new_name) && parent_key.child(&new_name).is_some() {
                    return ACCESS_DENIED;
                }
                let Some(key) = parent_key.child_mut(last) else {
                    return NOT_FOUND;
                };
                key.name = new_name.clone();
                // Handles name keys by path (the key's own, or its
                // virtual-store copy's).
                for prefix in [&path, &target] {
                    for handle_path in r.handles.values_mut() {
                        if handle_path.len() >= prefix.len() && handle_path.iter().zip(prefix.iter()).all(|(a, b)| same_name(&a, b)) {
                            handle_path[prefix.len() - 1] = new_name.clone();
                        }
                    }
                }
                let mut new_path = target.clone();
                *new_path.last_mut().expect("a key") = new_name;
                // What is kept for the key and its subkeys goes with it
                // (#536, #538).
                use crate::win32::security::object_acl;
                if object_acl::any_key_security() {
                    object_acl::moved(&object_acl::key(&target), &object_acl::key(&new_path), true);
                }
                r.changed(&new_path);
                SUCCESS
            })
        }
        "RegDeleteValue" => {
            let value = read_name(memory, args[1], wide);
            let status = delete_value_at(token, &base, &value);
            // A value a 32-bit program set before its view was its own.
            match wow64_fallback(&base) {
                Some(native) if status == NOT_FOUND && x86 => delete_value_at(token, &native, &value),
                _ => status,
            }
        }
        "RegSetValue" => {
            // RegSetValue(key, subkey, REG_SZ, data, length): a subkey's default.
            let path = sub_path(memory, args[1]);
            let target = match write_target(token, &path) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let text = read_name(memory, args[3], wide);
            with(|r| {
                r.root.create(&target);
                r.root.find_mut(&target).expect("created").set_value("", REG_SZ, sz(text.as_bytes()));
                r.changed(&target);
                SUCCESS
            })
        }
        // RegSetKeyValue(key, subkey, value, type, data, size): the subkey
        // (made if need be) gets the value, as RegCreateKeyEx and
        // RegSetValueEx would do (Firefox's default browser agent).
        "RegSetKeyValue" => {
            let path = sub_path(memory, args[1]);
            let value = read_name(memory, args[2], wide);
            let target = match write_target(token, &path) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let kind = args[3];
            let data = value_data(memory, kind, args[4], args[5], wide);
            with(|r| {
                r.root.create(&target);
                r.root.find_mut(&target).expect("created").set_value(&value, kind, data);
                r.changed(&target);
                SUCCESS
            })
        }
        "RegSetValueEx" => {
            let value = read_name(memory, args[1], wide);
            let target = match write_target(token, &base) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let kind = args[3];
            let data = value_data(memory, kind, args[4], args[5], wide);
            // A 32-bit program's key that is only in the 64-bit view (from
            // before its own view): the write makes its view's.
            let fallback = if x86 { wow64_fallback(&base) } else { None };
            with(|r| {
                if r.root.find(&base).is_none() && r.root.find(&target).is_none() && !fallback.as_ref().is_some_and(|native| r.root.find(native).is_some()) {
                    return BAD_HANDLE;
                }
                // The first write of a virtualized key makes its copy.
                r.root.create(&target);
                r.root.find_mut(&target).expect("created").set_value(&value, kind, data);
                r.changed(&target);
                SUCCESS
            })
        }
        "RegQueryValue" => {
            // RegQueryValue(key, subkey, data, &size): a subkey's default, ""
            // when it has none.
            let path = sub_path(memory, args[1]);
            if !may_read(token, &path) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &path, x86);
            let Some(data) = with(|r| {
                let keys: Vec<&Key> = paths.iter().filter_map(|p| r.root.find(p)).collect();
                if keys.is_empty() {
                    return None;
                }
                Some(match keys.iter().find_map(|k| k.value("")) {
                    Some(value) if is_string(value.kind) => value.data.clone(),
                    _ => vec![0],
                })
            }) else {
                return NOT_FOUND;
            };
            write_data(memory, &visible(REG_SZ, &data, wide), args[2], args[3])
        }
        "RegQueryValueEx" => {
            let value = read_name(memory, args[1], wide);
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some((kind, data)) = with(|r| {
                let found = paths.iter().filter_map(|p| r.root.find(p)).find_map(|k| k.value(&value))?;
                Some((found.kind, found.data.clone()))
            }) else {
                return NOT_FOUND;
            };
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], kind);
            }
            write_data(memory, &visible(kind, &data, wide), args[4], args[5])
        }
        "RegEnumKey" | "RegEnumKeyEx" => {
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some(child) = with(|r| merged_subkeys(&r.root, &paths).and_then(|names| names.get(args[1] as usize).cloned())) else {
                return NO_MORE_ITEMS;
            };
            if name == "RegEnumKey" {
                return if write_name(memory, args[2], args[3], &child, wide).is_some() {
                    SUCCESS
                } else {
                    MORE_DATA
                };
            }
            let capacity = memory.read_u32(args[3]).unwrap_or(0);
            let Some(length) = write_name(memory, args[2], capacity, &child, wide) else {
                return MORE_DATA;
            };
            let _ = memory.write_u32(args[3], length);
            if args[5] != 0 && args[6] != 0 {
                let capacity = memory.read_u32(args[6]).unwrap_or(0);
                let _ = write_name(memory, args[5], capacity, "", wide);
                let _ = memory.write_u32(args[6], 0);
            }
            if args[7] != 0 {
                let _ = memory.write_bytes(args[7], &[0; 8]);
            }
            SUCCESS
        }
        "RegEnumValue" => {
            // (key, index, name, &name_len, reserved, &type, data, &data_size)
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some(value) = with(|r| merged_values(&r.root, &paths).and_then(|values| values.get(args[1] as usize).cloned())) else {
                return NO_MORE_ITEMS;
            };
            let capacity = memory.read_u32(args[3]).unwrap_or(0);
            let Some(length) = write_name(memory, args[2], capacity, &value.name, wide) else {
                return MORE_DATA;
            };
            let _ = memory.write_u32(args[3], length);
            if args[5] != 0 {
                let _ = memory.write_u32(args[5], value.kind);
            }
            write_data(memory, &visible(value.kind, &value.data, wide), args[6], args[7])
        }
        "RegQueryInfoKey" => {
            // (key, class, &class_len, reserved, &subkeys, &max_subkey_len,
            //  &max_class_len, &values, &max_value_name_len, &max_value_len,
            //  &security_descriptor_size, &last_write_time)
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some(info) = with(|r| {
                let subkeys = merged_subkeys(&r.root, &paths)?;
                let values = merged_values(&r.root, &paths)?;
                // (In the caller's characters and bytes, #728.)
                Some([
                    subkeys.len() as u32,
                    subkeys.iter().map(|k| name_units(k, wide).len() as u32).max().unwrap_or(0),
                    0,
                    values.len() as u32,
                    values.iter().map(|v| name_units(&v.name, wide).len() as u32).max().unwrap_or(0),
                    values.iter().map(|v| visible(v.kind, &v.data, wide).len() as u32).max().unwrap_or(0),
                    0,
                ])
            }) else {
                return BAD_HANDLE;
            };
            if args[1] != 0 && args[2] != 0 {
                let capacity = memory.read_u32(args[2]).unwrap_or(0);
                let _ = write_name(memory, args[1], capacity, "", wide);
                let _ = memory.write_u32(args[2], 0);
            }
            for (index, value) in (4..11).zip(info) {
                if args[index] != 0 {
                    let _ = memory.write_u32(args[index], value);
                }
            }
            if args[11] != 0 {
                let written = with(|r| paths.iter().find_map(|p| r.root.find(p)).map_or(0, |k| k.written));
                let _ = memory.write_bytes(args[11], &written.to_le_bytes());
            }
            SUCCESS
        }
        _ => NOT_FOUND,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn regedit_files_round_trip() {
        let mut root = Key::default();
        let path = split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{1}\\InprocServer32");
        root.create(&path);
        let key = root.find_mut(&path).unwrap();
        key.set_value("", REG_SZ, sz(b"C:\\WINDOWS\\SYSTEM\\A \"B\".DLL"));
        key.set_value("ThreadingModel", REG_SZ, sz(b"Apartment"));
        key.set_value("Flags", 4, 0x1234u32.to_le_bytes().to_vec());
        key.set_value("Raw", 3, vec![1, 2, 0xFF]);
        key.set_value("Path", REG_EXPAND_SZ, sz(b"%windir%"));
        let text = format(&root);
        assert!(text.contains("@=\"C:\\\\WINDOWS\\\\SYSTEM\\\\A \\\"B\\\".DLL\""));
        assert!(text.contains("\"Flags\"=dword:00001234"));
        assert_eq!(parse(&text), root);
    }

    #[test]
    fn windows_nt_keys_are_for_nt_programs() {
        let mut registry = Registry {
            file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
            root: Key::default(),
            handles: HashMap::new(),
            next_handle: 0x0C00_0010,
            dirty: false,
            saved: Instant::now(),
            shared_dirty: false,
            synced: 0,
            transactions: Transactions::default(),
        };
        // What an earlier run saved, when every process was told of one.
        let environment = split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
        registry.root.create(&environment);
        registry.root.find_mut(&environment).unwrap().set_value("NUMBER_OF_PROCESSORS", REG_SZ, sz(b"99"));
        registry.seed_nt();
        // As many processors as a new process is told of (#435).
        let told = crate::win32::machine_processors().to_string();
        assert_eq!(registry.root.find(&environment).unwrap().value("NUMBER_OF_PROCESSORS").map(|v| v.data.clone()), Some(sz(told.as_bytes())));
        let key = registry.root.find(&split(NT_CURRENT_VERSION)).unwrap();
        assert_eq!(key.value("currentbuildnumber").map(|v| v.data.clone()), Some(sz(b"19045")));
        assert_eq!(key.value("CurrentMajorVersionNumber").map(|v| (v.kind, v.data.clone())), Some((REG_DWORD, 10u32.to_le_bytes().to_vec())));
        assert!(hidden_from_95(&split("HKEY_LOCAL_MACHINE\\software\\Microsoft\\windows nt\\CurrentVersion")));
        assert!(hidden_from_95(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT")));
        assert!(!hidden_from_95(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion")));
    }

    #[test]
    fn font_substitutes_name_the_fonts_standing_in() {
        let mut registry = Registry {
            file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
            root: Key::default(),
            handles: HashMap::new(),
            next_handle: 0x0C00_0010,
            dirty: false,
            saved: Instant::now(),
            shared_dirty: false,
            synced: 0,
            transactions: Transactions::default(),
        };
        registry.seed_nt();
        let path = split(FONT_SUBSTITUTES);
        let value = |registry: &Registry, name: &str| registry.root.find(&path).unwrap().value(name).map(|v| v.data.clone());
        // Windows' own, and OTW's stand-ins.
        assert_eq!(value(&registry, "MS Shell Dlg 2"), Some(sz(b"Tahoma")));
        assert_eq!(value(&registry, "Helv"), Some(sz(b"MS Sans Serif")));
        assert_eq!(value(&registry, "Calibri"), Some(sz(b"Carlito")));
        assert_eq!(value(&registry, "Cambria"), Some(sz(b"Caladea")));
        assert_eq!(value(&registry, "Segoe UI"), Some(sz(b"Selawik")));
        assert_eq!(value(&registry, "Arial"), Some(sz(b"Liberation Sans")));
        assert_eq!(value(&registry, "Consolas"), Some(sz(b"Inconsolata SemiExpanded")));
        assert_eq!(value(&registry, "SimSun"), Some(sz(b"Droid Sans Fallback")));
        assert_eq!(value(&registry, "Tahoma"), None, "Wine's Tahoma is Tahoma");
        // The fonts linked to each face (#107).
        let links = split(SYSTEM_LINK);
        let link = |registry: &Registry, name: &str| registry.root.find(&links).unwrap().value(name).map(|v| (v.kind, v.data.clone()));
        assert_eq!(
            link(&registry, "Segoe UI"),
            Some((REG_MULTI_SZ, b"DEJAVUSANS.TTF,DejaVu Sans\0DROIDSANSFALLBACKFULL.TTF,Droid Sans Fallback\0NANUMGOTHIC-REGULAR.TTF,NanumGothic\0NOTOEMOJI-REGULAR.TTF,Noto Emoji\0\0".to_vec()))
        );
        assert!(link(&registry, "SimSun").is_some_and(|(_, d)| d.starts_with(b"LIBERATIONSANS-REGULAR.TTF,Liberation Sans\0")));
        // A user's change stays.
        registry.root.find_mut(&path).unwrap().set_value("Calibri", REG_SZ, sz(b"DejaVu Sans"));
        registry.seed_nt();
        assert_eq!(value(&registry, "Calibri"), Some(sz(b"DejaVu Sans")));
    }

    #[test]
    fn names_are_case_insensitive() {
        let mut root = Key::default();
        assert!(!root.create(&split("HKEY_USERS\\.Default\\Software")));
        assert!(root.create(&split("hkey_users\\.DEFAULT\\SOFTWARE")));
        assert_eq!(root.find(&split("HKEY_USERS\\.default")).unwrap().name, ".Default");
    }

    #[test]
    fn changes_under_shared_subtrees_are_noticed() {
        assert!(is_shared(&split(&format!("{}\\FirewallRules", SHARED[0]))));
        assert!(is_shared(&split(&SHARED[0].to_ascii_lowercase())));
        // Deleting a key that holds the subtree deletes it.
        assert!(is_shared(&split("HKEY_LOCAL_MACHINE\\SYSTEM")));
        assert!(!is_shared(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft")));
        assert!(!is_shared(&split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Tcpip")));
    }

    #[test]
    fn shared_subtrees_are_replaced_whole() {
        let path = split(&format!("{}\\FirewallRules", SHARED[0]));
        let mut ours = Key::default();
        ours.create(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Mine"));
        ours.create(&path);
        ours.find_mut(&path).unwrap().set_value("Old", REG_SZ, sz(b"x"));
        let mut disk = Key::default();
        disk.create(&path);
        disk.find_mut(&path).unwrap().set_value("New", REG_SZ, sz(b"y"));
        replace_subtree(&mut ours, &path, disk.find(&path));
        let rules = ours.find(&path).unwrap();
        assert!(rules.value("Old").is_none());
        assert_eq!(rules.value("New").unwrap().data, sz(b"y"));
        // The rest of the tree stays.
        assert!(ours.find(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Mine")).is_some());
        // A subtree missing from the source goes.
        replace_subtree(&mut ours, &path, None);
        assert!(ours.find(&path).is_none());
        assert!(ours.find(&split(SHARED[0])).is_some());
    }

    #[test]
    fn processes_running_side_by_side_share_one_tree() {
        // A program started alongside its parent (a host thread of its
        // own) writes; the parent reads it at once, and its own save does
        // not write the child's change over.
        let root = crate::win32::crt::TestDir::drive("registry-alongside").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        const KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Alongside";
        set_string(KEY, "Parent", b"1");
        let child_root = root.clone();
        std::thread::spawn(move || {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(child_root));
            assert_eq!(query(KEY, "Parent").map(|(_, data)| data), Some(b"1".to_vec()), "the parent's unsaved change");
            set_string(KEY, "Child", b"2");
        })
        .join()
        .unwrap();
        assert_eq!(query(KEY, "Child").map(|(_, data)| data), Some(b"2".to_vec()));
        flush();
        let text = std::fs::read_to_string(root.join("WINDOWS/REGISTRY.REG")).unwrap();
        assert!(text.contains("\"Parent\"=\"1\"") && text.contains("\"Child\"=\"2\""));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_net_framework_on_drive_c_has_its_installers_keys() {
        // Unpacked onto drive C:, the framework is installed: its
        // installer's keys are there (the shim looks the `.config`'s sku up
        // under SKUs; installers check NDP\v4\Full's Release).
        let root = crate::win32::crt::TestDir::drive("registry-netfx").kept();
        let framework = root.join("WINDOWS/Microsoft.NET/Framework64/v4.0.30319");
        std::fs::create_dir_all(&framework).unwrap();
        std::fs::write(framework.join("clr.dll"), b"MZ").unwrap();
        const FULL: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full";
        assert_eq!(query(FULL, "Release").map(|(kind, data)| (kind, data)), Some((REG_DWORD, 528_049u32.to_le_bytes().to_vec())));
        assert_eq!(query(FULL, "Version").map(|(_, data)| data), Some(b"4.8.03761".to_vec()));
        assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework\\v4.0.30319\\SKUs\\.NETFramework,Version=v4.8"));
        assert_eq!(
            query("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework", "InstallRoot").map(|(_, data)| data),
            Some(b"C:\\WINDOWS\\Microsoft.NET\\Framework64\\".to_vec())
        );
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
        // Without it, none of them.
        let root = crate::win32::crt::TestDir::drive("registry-no-netfx").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        assert!(!key_exists(FULL));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn registries_of_drives_no_longer_used_are_saved_and_let_go() {
        let dir = crate::win32::crt::TestDir::new("registry-kept").kept();
        let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
        let files: Vec<PathBuf> = (0..=KEPT).map(|i| dir.join(format!("{i}/REGISTRY.REG"))).collect();
        let empty = |file: PathBuf| Registry {
            file,
            root: Key::default(),
            handles: HashMap::new(),
            next_handle: 0x0C00_0010,
            dirty: true,
            saved: Instant::now(),
            shared_dirty: false,
            synced: 0,
            transactions: Transactions::default(),
        };
        for file in &files {
            take_registry(&mut registries, file.clone(), empty);
        }
        assert_eq!(registries.kept.len(), KEPT);
        // The first was saved as it went.
        assert!(files[0].is_file());
        assert!(!files[1].is_file());
        // Using one again makes it the most recently used, without loading.
        let again = take_registry(&mut registries, files[1].clone(), |_| unreachable!());
        assert_eq!(again.file, files[1]);
        assert_eq!(registries.kept.last().map(|r| r.file.clone()), Some(files[1].clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #190: a test's drive is removed as the test ends, its registry's
    /// tree still unsaved in the process-wide cache. Let go later (another
    /// test loading its own), the tree must not make that drive again
    /// just to hold `WINDOWS\REGISTRY.REG`.
    #[test]
    fn a_tree_let_go_after_its_drive_went_away_does_not_make_it_again() {
        let dir = crate::win32::crt::TestDir::new("registry-gone").kept();
        let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
        let gone = dir.join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        let empty = |file: PathBuf| Registry {
            file,
            root: Key::default(),
            handles: HashMap::new(),
            next_handle: 0x0C00_0010,
            dirty: true,
            saved: Instant::now(),
            shared_dirty: false,
            synced: 0,
            transactions: Transactions::default(),
        };
        take_registry(&mut registries, gone.join("WINDOWS/REGISTRY.REG"), empty);
        std::fs::remove_dir_all(&gone).unwrap();
        let others: Vec<PathBuf> = (1..=KEPT).map(|i| dir.join(format!("{i}/WINDOWS/REGISTRY.REG"))).collect();
        for (i, file) in others.iter().enumerate() {
            std::fs::create_dir_all(dir.join(format!("{}", i + 1))).unwrap();
            take_registry(&mut registries, file.clone(), empty);
        }
        assert!(registries.kept.iter().all(|r| !r.file.starts_with(&gone)), "let go");
        assert!(!gone.exists(), "the drive is not made again");
        // A drive that is there gets its WINDOWS folder made and the file.
        take_registry(&mut registries, dir.join("extra/WINDOWS/REGISTRY.REG"), empty);
        assert!(others[0].is_file(), "saved as it went");
    }

    /// #121: a helper process's host thread (read-only) whose call lets
    /// another drive's registry go still writes that registry's unsaved
    /// changes: they are other processes' (every process of a drive works
    /// on the one tree), and the tree is dropped right after.
    #[test]
    fn a_registry_let_go_by_a_read_only_thread_is_saved() {
        let dir = crate::win32::crt::TestDir::new("registry-let-go-read-only").kept();
        let files: Vec<PathBuf> = (0..=KEPT).map(|i| dir.join(format!("{i}/REGISTRY.REG"))).collect();
        let path = split("HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW\\Unsaved");
        let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
        // A process on the first drive changes a key and has not saved.
        let r = take_registry(&mut registries, files[0].clone(), Registry::load);
        r.root.create(&path);
        r.changed(&path);
        let mut registries = std::thread::spawn(move || {
            // A helper process's thread uses eight other drives: the
            // first's tree is let go.
            set_read_only();
            for file in &files[1..] {
                take_registry(&mut registries, file.clone(), Registry::load);
            }
            registries
        })
        .join()
        .unwrap();
        let first = dir.join("0/REGISTRY.REG");
        assert!(registries.kept.iter().all(|r| r.file != first));
        let disk = parse(&String::from_utf8_lossy(&std::fs::read(&first).expect("saved as it was let go")));
        assert!(disk.find(&path).is_some());
        // Loaded again, the change is there.
        let r = take_registry(&mut registries, first.clone(), Registry::load);
        assert!(r.root.find(&path).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #117: a process's keys on a drive whose registry was let go (more
    /// than `KEPT` drives used since) are still its keys when it comes back.
    #[test]
    fn keys_stay_open_while_their_registry_is_let_go() {
        let dir = crate::win32::crt::TestDir::new("registry-let-go").kept();
        let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
        let files: Vec<PathBuf> = (0..=KEPT + 1).map(|i| dir.join(format!("{i}/REGISTRY.REG"))).collect();
        let path = split("HKEY_USERS\\.DEFAULT\\Software\\OTW\\Kept");
        let r = take_registry(&mut registries, files[0].clone(), Registry::load);
        r.root.create(&path);
        r.changed(&path);
        let handle = r.open(path.clone());
        r.transactions.active.insert(7, Transaction::default());
        // Nine other drives: the first's tree is saved and let go.
        for file in &files[1..] {
            take_registry(&mut registries, file.clone(), Registry::load);
        }
        assert!(registries.kept.iter().all(|r| r.file != files[0]));
        // Back on the first drive: loaded again, with the key still open.
        let r = take_registry(&mut registries, files[0].clone(), Registry::load);
        assert_eq!(r.path(handle), Some(path.clone()));
        assert!(r.root.find(&path).is_some());
        assert!(r.transactions.active.contains_key(&7));
        // New keys get handles of their own.
        assert_ne!(r.open(path.clone()), handle);
        assert!(!registries.let_go.contains_key(&files[0]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn processes_see_each_others_shared_changes_at_once() {
        let dir = crate::win32::crt::TestDir::new("registry-shared").kept();
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("REGISTRY.REG");
        let mut first = Registry::load(file.clone());
        first.save();
        let mut second = Registry::load(file.clone());
        let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
        // The second process has a change of its own it has not saved.
        second.root.create(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second"));
        second.changed(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second"));
        assert!(!second.shared_dirty);
        // The first adds a rule: it is on the drive at once.
        first.root.create(&rules);
        first.root.find_mut(&rules).unwrap().set_value("R1", REG_SZ, sz(b"v2.10|Action=Allow|"));
        first.changed(&rules);
        assert!(first.shared_dirty);
        first.publish_shared();
        assert!(!first.shared_dirty);
        assert_eq!(first.synced, file_generation(&file));
        // The second takes it (keeping its own change), and saving keeps it.
        second.sync_shared();
        assert!(second.root.find(&rules).and_then(|k| k.value("R1")).is_some());
        assert!(second.root.find(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second")).is_some());
        second.save();
        let disk = parse(&String::from_utf8_lossy(&std::fs::read(&file).unwrap()));
        assert!(disk.find(&rules).and_then(|k| k.value("R1")).is_some());
        assert!(disk.find(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second")).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #123: a helper process's host thread (read-only) changing a shared
    /// subtree publishes it like any other: another drive's publish
    /// afterwards does not take it back, and other processes see it.
    #[test]
    fn a_read_only_threads_shared_change_is_published_and_kept() {
        let dir = crate::win32::crt::TestDir::new("registry-shared-read-only").kept();
        std::fs::create_dir_all(dir.join("C")).unwrap();
        std::fs::create_dir_all(dir.join("D")).unwrap();
        let file = dir.join("C/REGISTRY.REG");
        let mut registry = Registry::load(file.clone());
        registry.save();
        let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
        let firewall = shared_generation();
        let mut registry = std::thread::spawn(move || {
            set_read_only();
            registry.root.create(&rules);
            registry.root.find_mut(&rules).unwrap().set_value("Helper", REG_SZ, sz(b"v2.10|Action=Block|"));
            registry.changed(&rules);
            registry.publish_shared();
            registry
        })
        .join()
        .unwrap();
        let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
        // On the drive, for every process (and their firewall caches).
        let disk = parse(&String::from_utf8_lossy(&std::fs::read(&file).unwrap()));
        assert!(disk.find(&rules).and_then(|k| k.value("Helper")).is_some(), "published");
        assert!(shared_generation() > firewall);
        // Another drive publishes its own shared subtree.
        let mut other = Registry::load(dir.join("D/REGISTRY.REG"));
        other.root.create(&rules);
        other.changed(&rules);
        other.publish_shared();
        registry.sync_shared();
        assert!(registry.root.find(&rules).and_then(|k| k.value("Helper")).is_some(), "kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #123: a shared change not on the drive yet (its publish failed) is
    /// not replaced by what is there.
    #[test]
    fn an_unpublished_shared_change_is_not_synced_over() {
        let dir = crate::win32::crt::TestDir::new("registry-shared-unpublished").kept();
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("REGISTRY.REG");
        let mut first = Registry::load(file.clone());
        first.save();
        let mut second = Registry::load(file.clone());
        let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
        // The first's change is still only in memory.
        first.root.create(&rules);
        first.root.find_mut(&rules).unwrap().set_value("Mine", REG_SZ, sz(b"x"));
        first.changed(&rules);
        assert!(first.shared_dirty);
        // The second publishes meanwhile.
        second.root.create(&rules);
        second.root.find_mut(&rules).unwrap().set_value("Theirs", REG_SZ, sz(b"y"));
        second.changed(&rules);
        second.publish_shared();
        first.sync_shared();
        assert!(first.root.find(&rules).and_then(|k| k.value("Mine")).is_some());
        assert!(first.shared_dirty, "still to be published");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Guest memory for calling the registry functions: flat, from 0.
    struct Flat(Vec<u8>);

    impl GuestMemory for Flat {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    /// Call a registry function with strings at 0x100.. and out-values at 0x10.
    struct Calls {
        token: Token,
        memory: Flat,
    }

    const OUT: u32 = 0x10;
    const NAME: u32 = 0x100;
    const VALUE: u32 = 0x200;
    const DATA: u32 = 0x300;

    impl Calls {
        fn new(token: Token) -> Self {
            set_current_user(&token.hkcu());
            Self { token, memory: Flat(vec![0; 0x1000]) }
        }
        fn put(&mut self, at: u32, text: &str) {
            let _ = self.memory.write_bytes(at, &[text.as_bytes(), &[0]].concat());
        }
        fn create(&mut self, root: u32, path: &str) -> Result<u32, u32> {
            self.put(NAME, path);
            let status = call(&mut self.memory, &self.token, "RegCreateKey", false, &[root, NAME, OUT]);
            if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
        }
        fn open(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
            self.put(NAME, path);
            let status = call(&mut self.memory, &self.token, "RegOpenKeyEx", false, &[root, NAME, 0, access, OUT]);
            if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
        }
        fn set(&mut self, key: u32, value: &str, data: &str) -> u32 {
            self.put(VALUE, value);
            self.put(DATA, data);
            call(&mut self.memory, &self.token, "RegSetValueEx", false, &[key, VALUE, 0, REG_SZ, DATA, data.len() as u32 + 1])
        }
        fn get(&mut self, key: u32, value: &str) -> Option<String> {
            self.put(VALUE, value);
            let _ = self.memory.write_u32(0x20, 0x80);
            let status = call(&mut self.memory, &self.token, "RegQueryValueEx", false, &[key, VALUE, 0, 0, 0x400, 0x20]);
            (status == SUCCESS).then(|| String::from_utf8_lossy(&read_cstr(&mut self.memory, 0x400)).into_owned())
        }
    }

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("registry-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        root
    }

    fn user(rid: u32, elevated: bool) -> Token {
        Token::user("U", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, rid]), true, &format!("C:\\Users\\U{rid}"), elevated)
    }

    const HKCU: u32 = 0x8000_0001;
    const HKLM: u32 = 0x8000_0002;
    const HKU: u32 = 0x8000_0003;

    #[test]
    fn hkcu_is_the_users_own_key_and_others_are_closed() {
        let root = drive("hkcu");
        let mut alice = Calls::new(user(1000, false));
        let key = alice.create(HKCU, "Software\\App").unwrap();
        assert_eq!(alice.set(key, "Colour", "blue"), SUCCESS);
        assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\App"));
        assert!(!key_exists("HKEY_USERS\\.DEFAULT\\Software\\App"));
        let mut bob = Calls::new(user(1001, false));
        assert_eq!(bob.open(HKU, "S-1-5-21-1-2-3-1000\\Software\\App", 1), Err(ACCESS_DENIED));
        assert_eq!(bob.create(HKU, "S-1-5-21-1-2-3-1000\\Software\\Evil"), Err(ACCESS_DENIED));
        let key = bob.open(HKCU, "Software\\App", 1);
        assert_eq!(key, Err(NOT_FOUND), "Bob's HKCU is his own");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_key_made_with_a_dacl_keeps_it_for_every_token_and_loses_it_when_deleted() {
        // #538: an elevated program makes HKLM\SOFTWARE\Otw538Made with
        // RegCreateKeyEx and SECURITY_ATTRIBUTES whose descriptor is
        // D:P(A;CI;KA;;;SY)(A;CI;KA;;;BA). A standard user's program may
        // not read it; the administrator's may. Deleted and made again
        // without one, the key is everyone's to read as before. A user's
        // own key made so is shut to the user's Medium token too, until
        // its owner, the user, changes the DACL back.
        use crate::win32::security::acl::{build, Ace, ACCESS_ALLOWED};
        use crate::win32::security::{descriptor, object_acl, sid};
        let root = drive("made-dacl");
        let ctx = ApiContext::default();
        let elevated = user(1000, true);
        let standard = Token::user("S", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\S", false);
        let mut memory = Flat(vec![0; 0x1000]);
        let all = |text: &str| Ace::new(ACCESS_ALLOWED, 2, 0xF_003F, crate::win32::security::Sid::parse(text).unwrap());
        let mut sd = descriptor::self_relative(None, None, Some(&build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])));
        sd[3] |= 0x10; // SE_DACL_PROTECTED (0x1000)
        let _ = memory.write_bytes(0x700, &sd);
        let _ = memory.write_u32(0x600, 12);
        let _ = memory.write_u32(0x604, 0x700);
        let _ = memory.write_u32(0x608, 0);
        let mut subkey: &str;
        let mut run = |token: &Token, name: &str, key: &str, args: &[u32]| {
            ctx.shared.borrow_mut().token = token.clone();
            let _ = memory.write_bytes(NAME, &[key.as_bytes(), &[0]].concat());
            dispatch(&ctx, &mut memory, name, args).unwrap().value
        };
        // RegCreateKeyExA(root, name, 0, class, options, access, attributes, out, disposition).
        subkey = "SOFTWARE\\Otw538Made";
        assert_eq!(run(&elevated, "RegCreateKeyExA", subkey, &[HKLM, NAME, 0, 0, 0, 0xF003F, 0x600, OUT, 0]), SUCCESS);
        let object = object_acl::key(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Otw538Made"));
        assert!(object_acl::dacl(&object).is_some(), "kept");
        assert_eq!(object_acl::owner(&object).map(|o| o.to_string()).as_deref(), Some(sid::ADMINISTRATORS));
        // KEY_READ.
        assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), ACCESS_DENIED, "a standard user may not read it");
        assert_eq!(run(&elevated, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), SUCCESS);
        subkey = "SOFTWARE\\Otw538Made\\Sub";
        assert_eq!(run(&elevated, "RegCreateKeyExA", subkey, &[HKLM, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS, "what it hands down: SYSTEM, Administrators");
        assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), ACCESS_DENIED);
        // Deleted (and what is under it), and made again with nothing.
        assert_eq!(run(&elevated, "RegDeleteTreeA", subkey, &[HKLM, NAME]), SUCCESS);
        subkey = "SOFTWARE\\Otw538Made";
        assert_eq!(run(&elevated, "RegDeleteKeyA", subkey, &[HKLM, NAME]), SUCCESS);
        assert_eq!(object_acl::dacl(&object), None, "the old key's DACL went with it");
        assert_eq!(run(&elevated, "RegCreateKeyExA", subkey, &[HKLM, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
        assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), SUCCESS, "the machine's keys: everyone reads");
        assert_eq!(object_acl::dacl(&object), None);
        // The user's own key, made with the same descriptor.
        subkey = "Software\\Otw538Mine";
        assert_eq!(run(&standard, "RegCreateKeyExA", subkey, &[HKCU, NAME, 0, 0, 0, 0xF003F, 0x600, OUT, 0]), SUCCESS);
        let mine = object_acl::key(&split("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Software\\Otw538Mine"));
        assert_eq!(object_acl::owner(&mine), Some(standard.user.sid.clone()), "its maker's");
        assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKCU, NAME, 0, 0x2_0019, OUT]), ACCESS_DENIED);
        assert!(crate::win32::security::access::may_change_security(&standard, &mine), "its owner may open it again");
        // Without SECURITY_ATTRIBUTES nothing is kept.
        subkey = "Software\\Otw538Plain";
        assert_eq!(run(&standard, "RegCreateKeyExA", subkey, &[HKCU, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
        assert_eq!(object_acl::dacl(&object_acl::key(&split("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Software\\Otw538Plain"))), None);
        assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKCU, NAME, 0, 0x2_0019, OUT]), SUCCESS);
        object_acl::forget_tree(&mine);
        object_acl::forget_tree(&object);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// [`Flat`] of a 64-bit process.
    struct Flat64(Flat);

    impl GuestMemory for Flat64 {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    /// 64-bit Windows shows a 32-bit process the 32-bit view of the .NET
    /// Framework's keys (`WOW6432Node`): its shim reads `InstallRoot`
    /// there and loads the 32-bit runtime from `Framework` (#444).
    #[test]
    fn a_32_bit_process_sees_the_32_bit_frameworks_keys() {
        let root = drive("wow64-netfx");
        for framework in ["Framework64", "Framework"] {
            let folder = root.join(format!("WINDOWS/Microsoft.NET/{framework}/v4.0.30319"));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("clr.dll"), b"MZ").unwrap();
        }
        const NETFX: &str = "SOFTWARE\\Microsoft\\.NETFramework";
        const X64_ROOT: &str = "C:\\WINDOWS\\Microsoft.NET\\Framework64\\";
        const X86_ROOT: &str = "C:\\WINDOWS\\Microsoft.NET\\Framework\\";
        let mut x86 = Calls::new(user(1002, false));
        let key = x86.open(HKLM, NETFX, 1).unwrap();
        assert_eq!(x86.get(key, "InstallRoot").as_deref(), Some(X86_ROOT));
        // KEY_WOW64_64KEY: the 64-bit view.
        let key = x86.open(HKLM, NETFX, 1 | KEY_WOW64_64KEY).unwrap();
        assert_eq!(x86.get(key, "InstallRoot").as_deref(), Some(X64_ROOT));
        // Opened a part at a time, the same.
        let microsoft = x86.open(HKLM, "SOFTWARE\\Microsoft", 1).unwrap();
        let key = x86.open(microsoft, ".NETFramework", 1).unwrap();
        assert_eq!(x86.get(key, "InstallRoot").as_deref(), Some(X86_ROOT));
        let full = x86.open(HKLM, "SOFTWARE\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full", 1).unwrap();
        assert_eq!(x86.get(full, "InstallPath").as_deref(), Some("C:\\WINDOWS\\Microsoft.NET\\Framework\\v4.0.30319\\"));
        assert!(x86.open(HKLM, "SOFTWARE\\Microsoft\\.NETFramework\\v4.0.30319\\SKUs\\.NETFramework,Version=v4.8", 1).is_ok());
        // Nothing of the 64-bit view shows through in the 32-bit one.
        set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework", "Only64", REG_SZ, b"yes");
        let key = x86.open(HKLM, NETFX, 1).unwrap();
        assert_eq!(x86.get(key, "Only64"), None);
        let user = split("HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\.NETFramework");
        assert_eq!(wow64_view(&user), user);

        // A 64-bit process: the 64-bit view, unless it asks for the other.
        let token = x86.token.clone();
        let mut memory = Flat64(Flat(vec![0; 0x1000]));
        let mut open64 = |access: u32| {
            let _ = memory.write_bytes(NAME, &[NETFX.as_bytes(), &[0]].concat());
            assert_eq!(call(&mut memory, &token, "RegOpenKeyEx", false, &[HKLM, NAME, 0, access, OUT]), SUCCESS);
            let key = memory.read_u32(OUT).unwrap();
            let _ = memory.write_bytes(VALUE, b"InstallRoot\0");
            let _ = memory.write_u32(0x20, 0x80);
            assert_eq!(call(&mut memory, &token, "RegQueryValueEx", false, &[key, VALUE, 0, 0, 0x400, 0x20]), SUCCESS);
            String::from_utf8_lossy(&read_cstr(&mut memory, 0x400)).into_owned()
        };
        assert_eq!(open64(1), X64_ROOT);
        assert_eq!(open64(1 | KEY_WOW64_32KEY), X86_ROOT);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// 64-bit Windows' registry redirector (#465): a 32-bit process's
    /// `HKLM\SOFTWARE\X` is `HKLM\SOFTWARE\WOW6432Node\X`, so a 32-bit and
    /// a 64-bit install of one product keep their keys apart;
    /// KEY_WOW64_64KEY / KEY_WOW64_32KEY pick a view.
    #[test]
    fn a_32_bit_process_writes_the_32_bit_view() {
        let root = drive("wow64-split");
        let token = user(1000, true);
        let mut x86 = Calls::new(token.clone());
        let mut x64 = Calls64::new(token.clone());
        const APP: &str = "SOFTWARE\\Vendor\\Product";
        let key = x86.create(HKLM, APP).unwrap();
        assert_eq!(x86.set(key, "Path", "C:\\Program Files (x86)\\Product"), SUCCESS);
        assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Product"));
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor\\Product"));
        // The 64-bit one's install of the same product.
        assert_eq!(x64.open(HKLM, APP, 1), Err(NOT_FOUND));
        let key = x64.create(HKLM, APP, 0).unwrap();
        assert_eq!(x64.set(key, "Path", "C:\\Program Files\\Product"), SUCCESS);
        // Each sees its own.
        let key = x86.open(HKLM, APP, 1).unwrap();
        assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
        let key = x64.open(HKLM, APP, 1).unwrap();
        assert_eq!(x64.get(key, "Path").as_deref(), Some("C:\\Program Files\\Product"));
        // The other's on asking: the 32-bit view from the 64-bit process,
        // and the 64-bit view from the 32-bit one.
        let key = x64.open(HKLM, APP, 1 | KEY_WOW64_32KEY).unwrap();
        assert_eq!(x64.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
        let key = x86.open(HKLM, APP, 1 | KEY_WOW64_64KEY).unwrap();
        assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Program Files\\Product"));
        // Opened a part at a time, and through a key opened in a view.
        let software = x86.open(HKLM, "SOFTWARE", 1).unwrap();
        let key = x86.open(software, "Vendor\\Product", 1).unwrap();
        assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
        let wow = x64.open(HKLM, "SOFTWARE\\WOW6432Node\\Vendor", 1).unwrap();
        let key = x64.open(wow, "Product", 1).unwrap();
        assert_eq!(x64.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
        // A subkey's value set through the parent's handle (RegSetValue)
        // lands in the view too.
        x86.put(NAME, "Vendor\\Other");
        x86.put(DATA, "x86");
        assert_eq!(call(&mut x86.memory, &x86.token, "RegSetValue", false, &[software, NAME, REG_SZ, DATA, 4]), SUCCESS);
        assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Other"));
        // RegDeleteKeyEx takes the view it is told.
        x86.put(NAME, APP);
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKeyEx", false, &[HKLM, NAME, KEY_WOW64_64KEY, 0]), SUCCESS);
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor\\Product"));
        assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Product"));
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Product"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// #547: WiX Burn's engine (a 32-bit program) sets a RunOnce value
    /// while its bundle installs (the Visual C++ redistributable's
    /// `/burn.runonce`) and deletes it when done. RunOnce is not one of
    /// the keys the views share: the value is the 32-bit view's, where
    /// the logon looks for it too (`shell::startup`'s MachineRunOnce32),
    /// and deleting it through the same key leaves nothing in either.
    #[test]
    fn a_32_bit_installers_runonce_value_is_the_32_bit_views_and_goes_when_it_deletes_it() {
        let _root = drive("wow64-runonce");
        const RUN_ONCE: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
        const BUNDLE: &str = "{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}";
        let view32 = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{}", &RUN_ONCE[9..]);
        let view64 = format!("HKEY_LOCAL_MACHINE\\{RUN_ONCE}");
        let mut x86 = Calls::new(user(1000, true));
        let key = x86.create(HKLM, RUN_ONCE).unwrap();
        assert_eq!(x86.set(key, BUNDLE, "\"C:\\ProgramData\\Package Cache\\VC_redist.x64.exe\" /burn.runonce"), SUCCESS);
        assert_eq!(values(&view32).iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), [BUNDLE]);
        assert!(values(&view64).is_empty());
        assert!(wow64_key(&view64).eq_ignore_ascii_case(&view32));
        x86.put(VALUE, BUNDLE);
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteValue", false, &[key, VALUE]), SUCCESS);
        assert!(values(&view32).is_empty());
        assert!(values(&view64).is_empty());
    }

    /// The keys 64-bit Windows shares between the views stay where they
    /// are for a 32-bit process: the machine's classes (file types, type
    /// libraries; not the COM classes, #483), App Paths, the font
    /// substitutes.
    #[test]
    fn shared_keys_have_one_view() {
        for path in [
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.txt",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib\\{1}",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}",
            "HKEY_CLASSES_ROOT\\AppID\\{1}",
            "HKEY_CLASSES_ROOT\\CLSIDS",
            "HKEY_USERS\\S-1-5-21-1\\Software\\Classes\\.txt",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\app.exe",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\FontSubstitutes",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System",
            "HKEY_LOCAL_MACHINE\\SOFTWARE",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor",
            "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services",
            "HKEY_CURRENT_USER\\Software\\Vendor",
        ] {
            assert_eq!(wow64_view(&split(path)), split(path), "{path}");
        }
        for (path, view) in [
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\X", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\X"),
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86"),
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows NT\\CurrentVersion"),
            // The COM keys of the classes (#483).
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{1}\\InprocServer32", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}\\InprocServer32"),
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{2}", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\Interface\\{2}"),
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\clsid", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\clsid"),
            ("HKEY_CLASSES_ROOT\\CLSID\\{1}", "HKEY_CLASSES_ROOT\\WOW6432Node\\CLSID\\{1}"),
            ("HKEY_CLASSES_ROOT\\Media Type\\X", "HKEY_CLASSES_ROOT\\WOW6432Node\\Media Type\\X"),
            ("HKEY_USERS\\S-1-5-21-1\\Software\\Classes\\CLSID\\{1}", "HKEY_USERS\\S-1-5-21-1\\Software\\Classes\\WOW6432Node\\CLSID\\{1}"),
            // WOW6432Node\Classes links to the 32-bit view of the classes.
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Classes\\CLSID\\{1}", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}"),
            ("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Classes\\.txt", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.txt"),
        ] {
            assert_eq!(wow64_view(&split(path)), split(view), "{path}");
        }
        assert_eq!(wow64_key("HKLM\\SOFTWARE\\Vendor"), "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor");
        assert_eq!(wow64_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\X"), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\X");
        assert_eq!(wow64_key("HKEY_CLASSES_ROOT\\X"), "HKEY_CLASSES_ROOT\\X");
        assert_eq!(wow64_key("HKCR\\CLSID\\{1}"), "HKEY_CLASSES_ROOT\\WOW6432Node\\CLSID\\{1}");
        assert_eq!(wow64_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{1}"), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}");
        // A 64-bit process's KEY_WOW64_64KEY-less open of WOW6432Node\Classes.
        assert_eq!(in_view(split("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Classes\\CLSID\\{1}"), 0, false), split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}"));
        assert_eq!(in_view(split("HKEY_CLASSES_ROOT\\CLSID\\{1}"), 0, false), split("HKEY_CLASSES_ROOT\\CLSID\\{1}"));
        // A 32-bit class key falls back on the shared one.
        assert_eq!(wow64_fallback(&split("HKEY_CLASSES_ROOT\\WOW6432Node\\CLSID\\{1}")), Some(split("HKEY_CLASSES_ROOT\\CLSID\\{1}")));
        assert_eq!(wow64_fallback(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\Interface\\{2}")), Some(split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{2}")));
        assert_eq!(wow64_fallback(&split("HKEY_CLASSES_ROOT\\.txt")), None);
    }

    /// #483: a 32-bit and a 64-bit COM server registered under one class
    /// ID keep their own `InprocServer32` (the 32-bit one's in the 32-bit
    /// view of the classes); each kind of process, and OTW's COM for it,
    /// finds its own; a class registered before the views were apart is
    /// still found by a 32-bit process.
    #[test]
    fn a_32_bit_and_a_64_bit_com_server_keep_their_own_registrations() {
        const HKCR: u32 = 0x8000_0000;
        const CLASS: &str = "{0E5C4C4A-1B2B-4C3D-8E9F-A0B1C2D3E4F5}";
        let root = drive("wow64-classes");
        let token = user(1000, true);
        let mut x86 = Calls::new(token.clone());
        let mut x64 = Calls64::new(token.clone());
        let server = format!("CLSID\\{CLASS}\\InprocServer32");
        let key = x64.create(HKCR, &server, 0).unwrap();
        assert_eq!(x64.set(key, "", "C:\\Program Files\\App\\server.dll"), SUCCESS);
        let key = x86.create(HKCR, &server).unwrap();
        assert_eq!(x86.set(key, "", "C:\\Program Files (x86)\\App\\server.dll"), SUCCESS);
        assert_eq!(query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{server}"), "").map(|(_, d)| d), Some(b"C:\\Program Files\\App\\server.dll".to_vec()));
        assert_eq!(
            query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\{server}"), "").map(|(_, d)| d),
            Some(b"C:\\Program Files (x86)\\App\\server.dll".to_vec())
        );
        let key = x86.open(HKCR, &server, 1).unwrap();
        assert_eq!(x86.get(key, "").as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
        let key = x64.open(HKCR, &server, 1).unwrap();
        assert_eq!(x64.get(key, "").as_deref(), Some("C:\\Program Files\\App\\server.dll"));
        // The machine's classes opened by their full name, and through
        // WOW6432Node\Classes.
        let key = x86.open(HKLM, &format!("SOFTWARE\\Classes\\{server}"), 1).unwrap();
        assert_eq!(x86.get(key, "").as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
        let key = x64.open(HKLM, &format!("SOFTWARE\\WOW6432Node\\Classes\\{server}"), 1).unwrap();
        assert_eq!(x64.get(key, "").as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
        let key = x86.open(HKCR, &server, 1 | KEY_WOW64_64KEY).unwrap();
        assert_eq!(x86.get(key, "").as_deref(), Some("C:\\Program Files\\App\\server.dll"));
        // OTW's COM, for each kind of process.
        let clsid = crate::win32::com::guid(CLASS);
        assert_eq!(crate::win32::com::server_of(&clsid, true).as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
        assert_eq!(crate::win32::com::server_of(&clsid, false).as_deref(), Some("C:\\Program Files\\App\\server.dll"));
        // A class registered before the views were apart.
        const OLD: &str = "{11111111-2222-3333-4444-555555555555}";
        set_string(&format!("HKEY_CLASSES_ROOT\\CLSID\\{OLD}\\InprocServer32"), "", b"C:\\WINDOWS\\SYSTEM\\old.dll");
        let key = x86.open(HKCR, &format!("CLSID\\{OLD}\\InprocServer32"), 1).unwrap();
        assert_eq!(x86.get(key, "").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\old.dll"));
        assert_eq!(crate::win32::com::server_of(&crate::win32::com::guid(OLD), true).as_deref(), Some("C:\\WINDOWS\\SYSTEM\\old.dll"));
        // A 64-bit process does not see a 32-bit server's registration.
        const ONLY32: &str = "{22222222-2222-3333-4444-555555555555}";
        x86.create(HKCR, &format!("CLSID\\{ONLY32}\\InprocServer32")).unwrap();
        assert_eq!(x64.open(HKCR, &format!("CLSID\\{ONLY32}"), 1), Err(NOT_FOUND));
        assert!(x86.open(HKCR, &format!("CLSID\\{ONLY32}"), 1).is_ok());
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// #591: a new computer's HKEY_CLASSES_ROOT has CLSID, Interface and
    /// TypeLib, which COM servers open to register under (axvlc.dll's
    /// DllRegisterServer failed with SELFREG_E_CLASS without CLSID).
    #[test]
    fn com_servers_find_the_keys_they_register_under() {
        const HKCR: u32 = 0x8000_0000;
        const KEY_CREATE_SUB_KEY: u32 = 4;
        let root = drive("com-roots");
        let token = user(1000, true);
        let mut x64 = Calls64::new(token.clone());
        let mut x86 = Calls::new(token);
        for key in ["CLSID", "Interface", "TypeLib"] {
            assert!(x64.open(HKCR, key, KEY_CREATE_SUB_KEY).is_ok(), "{key}");
            assert!(x86.open(HKCR, key, KEY_CREATE_SUB_KEY).is_ok(), "{key}, 32-bit");
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// #483: `ProgramFilesDir` is `C:\Program Files (x86)` in the 32-bit
    /// view, `C:\Program Files` in the 64-bit one; a Windows 95 program
    /// has one view, Windows 95's.
    #[test]
    fn each_view_has_its_program_files_folder() {
        const CURRENT: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion";
        let root = drive("wow64-program-files");
        let token = user(1000, true);
        let mut x86 = Calls::new(token.clone());
        let mut x64 = Calls64::new(token);
        let key = x86.open(HKLM, CURRENT, 1).unwrap();
        assert_eq!(x86.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(x86.get(key, "CommonFilesDir").as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
        assert_eq!(x86.get(key, "ProgramW6432Dir").as_deref(), Some("C:\\Program Files"));
        // What the 32-bit view does not have comes from the 64-bit one.
        assert_eq!(x86.get(key, "SystemRoot").as_deref(), Some("C:\\WINDOWS"));
        let key = x86.open(HKLM, CURRENT, 1 | KEY_WOW64_64KEY).unwrap();
        assert_eq!(x86.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files"));
        let key = x64.open(HKLM, CURRENT, 1).unwrap();
        assert_eq!(x64.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files"));
        assert_eq!(x64.get(key, "ProgramFilesDir (x86)").as_deref(), Some("C:\\Program Files (x86)"));
        // A Windows 95 program.
        WINDOWS_95.with(|w| w.set(true));
        let key = x86.open(HKLM, CURRENT, 1).unwrap();
        assert_eq!(x86.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files"));
        let key = x86.create(HKLM, "SOFTWARE\\Old95").unwrap();
        assert_eq!(x86.set(key, "X", "1"), SUCCESS);
        WINDOWS_95.with(|w| w.set(false));
        assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old95"));
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Old95"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// What OTW kept in its one view before #465 stays a 32-bit program's:
    /// a key a 32-bit installer wrote then (and the Windows version OTW
    /// keeps in the 64-bit view) is read where the 32-bit view has none,
    /// a value of its own coming first; a write makes the 32-bit view's
    /// key; its uninstaller deletes the old key and values.
    #[test]
    fn a_32_bit_process_reads_the_64_bit_view_where_its_own_has_nothing() {
        let root = drive("wow64-fallback");
        set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App", "Path", REG_SZ, b"C:\\Old");
        set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App", "Colour", REG_SZ, b"blue");
        create_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App\\Plugins");
        let mut x86 = Calls::new(user(1000, true));
        let key = x86.open(HKLM, "SOFTWARE\\Old\\App", 1).unwrap();
        assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Old"));
        let version = x86.open(HKLM, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", 1).unwrap();
        assert_eq!(x86.get(version, "CurrentBuild").as_deref(), Some("19045"));
        // Listing: the subkey of the old key.
        let _ = x86.memory.write_u32(0x24, 0x40);
        assert_eq!(call(&mut x86.memory, &x86.token, "RegEnumKeyEx", false, &[key, 0, 0x500, 0x24, 0, 0, 0, 0]), SUCCESS);
        assert_eq!(read_cstr(&mut x86.memory, 0x500), b"Plugins");
        // A write through the handle makes the 32-bit view's key; its
        // value comes first, the others still show.
        assert_eq!(x86.set(key, "Colour", "red"), SUCCESS);
        assert_eq!(query("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Old\\App", "Colour").map(|(_, d)| d), Some(b"red".to_vec()));
        assert_eq!(x86.get(key, "Colour").as_deref(), Some("red"));
        assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Old"));
        // Its uninstaller: the old value, then the old key.
        x86.put(VALUE, "Path");
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteValue", false, &[key, VALUE]), SUCCESS);
        assert!(query("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App", "Path").is_none());
        x86.put(NAME, "SOFTWARE\\Old\\App");
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Old\\App"));
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App"));
        assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), NOT_FOUND);
        // A 64-bit process sees the 32-bit view as it is.
        set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Only64", "X", REG_SZ, b"1");
        let mut x64 = Calls64::new(user(1000, true));
        assert_eq!(x64.open(HKLM, "SOFTWARE\\WOW6432Node\\Only64", 1), Err(NOT_FOUND));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// [`Calls`] from a 64-bit process.
    struct Calls64 {
        token: Token,
        memory: Flat64,
    }

    impl Calls64 {
        fn new(token: Token) -> Self {
            set_current_user(&token.hkcu());
            Self { token, memory: Flat64(Flat(vec![0; 0x1000])) }
        }
        fn put(&mut self, at: u32, text: &str) {
            let _ = self.memory.write_bytes(at, &[text.as_bytes(), &[0]].concat());
        }
        fn open(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
            self.put(NAME, path);
            let status = call(&mut self.memory, &self.token, "RegOpenKeyEx", false, &[root, NAME, 0, access, OUT]);
            if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
        }
        fn create(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
            self.put(NAME, path);
            let status = call(&mut self.memory, &self.token, "RegCreateKeyEx", false, &[root, NAME, 0, 0, 0, 0x20006 | access, 0, OUT, 0]);
            if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
        }
        fn set(&mut self, key: u32, value: &str, data: &str) -> u32 {
            self.put(VALUE, value);
            self.put(DATA, data);
            call(&mut self.memory, &self.token, "RegSetValueEx", false, &[key, VALUE, 0, REG_SZ, DATA, data.len() as u32 + 1])
        }
        fn get(&mut self, key: u32, value: &str) -> Option<String> {
            self.put(VALUE, value);
            let _ = self.memory.write_u32(0x20, 0x80);
            let status = call(&mut self.memory, &self.token, "RegQueryValueEx", false, &[key, VALUE, 0, 0, 0x400, 0x20]);
            (status == SUCCESS).then(|| String::from_utf8_lossy(&read_cstr(&mut self.memory, 0x400)).into_owned())
        }
    }

    /// What NotepadNext's NSIS installer (MultiUser plug-in, `SetRegView
    /// 64`) does with its Uninstall entry: RegCreateKeyEx with
    /// KEY_WOW64_64KEY in samDesired, from its elevated copy into the
    /// machine's key (all users) or unelevated into the user's own ("For
    /// me"); its uninstaller takes the key away again with RegDeleteKey
    /// (#54).
    #[test]
    fn an_nsis_uninstall_entry_is_made_in_the_64_bit_view_and_taken_away_again() {
        const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext";
        const KEY_WRITE_64: u32 = 0x20006 | 0x100;
        let create_ex = |calls: &mut Calls, root: u32| -> Result<u32, u32> {
            calls.put(NAME, UNINSTALL);
            let status = call(&mut calls.memory, &calls.token, "RegCreateKeyEx", false, &[root, NAME, 0, 0, 0, KEY_WRITE_64, 0, OUT, 0]);
            if status == SUCCESS { Ok(calls.memory.read_u32(OUT).unwrap()) } else { Err(status) }
        };
        let root = drive("nsis-uninstall");
        // All users, from the elevated copy: the 64-bit view is the
        // machine's own key, not WOW6432Node.
        let mut elevated = Calls::new(user(1000, true));
        let key = create_ex(&mut elevated, HKLM).unwrap();
        assert_eq!(elevated.set(key, "DisplayName", "Notepad Next"), SUCCESS);
        assert_eq!(elevated.set(key, "QuietUninstallString", "\"C:\\Program Files\\Notepad Next\\uninstall.exe\" /allusers /S"), SUCCESS);
        assert!(key_exists("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
        // Its unelevated copy cannot write there.
        let mut unelevated = Calls::new(user(1000, false));
        assert_eq!(create_ex(&mut unelevated, HKLM), Err(ACCESS_DENIED));
        // For the user alone: the user's own key.
        let key = create_ex(&mut unelevated, HKCU).unwrap();
        assert_eq!(unelevated.set(key, "DisplayName", "Notepad Next"), SUCCESS);
        assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
        // The uninstallers take them away.
        for (calls, root) in [(&mut elevated, HKLM), (&mut unelevated, HKCU)] {
            calls.put(NAME, UNINSTALL);
            assert_eq!(call(&mut calls.memory, &calls.token, "RegDeleteKey", false, &[root, NAME]), SUCCESS);
        }
        assert!(!key_exists("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
        assert!(!key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_machines_keys_need_elevation() {
        let root = drive("hklm");
        let mut admin = Calls::new(user(1000, true));
        let key = admin.create(HKLM, "SOFTWARE\\Vendor").unwrap();
        assert_eq!(admin.set(key, "Version", "1"), SUCCESS);
        let mut limited = Calls::new(user(1000, false));
        let key = limited.open(HKLM, "SOFTWARE\\Vendor", 1).unwrap();
        assert_eq!(limited.get(key, "Version").as_deref(), Some("1"));
        assert_eq!(limited.set(key, "Version", "2"), ACCESS_DENIED);
        assert_eq!(limited.open(HKLM, "SOFTWARE\\Vendor", 0xF003F), Err(ACCESS_DENIED));
        // A key that is not there is missing, whatever access is asked for
        // (IE5's WinInet opens its cache settings with KEY_ALL_ACCESS).
        assert_eq!(limited.open(HKLM, "SOFTWARE\\Absent", 0xF003F), Err(NOT_FOUND));
        assert_eq!(limited.create(HKLM, "SOFTWARE\\Other"), Err(ACCESS_DENIED));
        assert_eq!(limited.create(HKLM, "SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\X"), Err(ACCESS_DENIED));
        // RegSetKeyValue (Firefox's default browser agent): the subkey is
        // made, the value set; the machine's keys still need elevation.
        let mut admin = Calls::new(user(1000, true));
        admin.put(NAME, "SOFTWARE\\SetKeyValue\\Default Browser Agent");
        admin.put(VALUE, "DisableTelemetry");
        admin.put(DATA, "1");
        let args = [HKLM, NAME, VALUE, REG_SZ, DATA, 2];
        assert_eq!(call(&mut admin.memory, &admin.token, "RegSetKeyValue", false, &args), SUCCESS);
        let key = admin.open(HKLM, "SOFTWARE\\SetKeyValue\\Default Browser Agent", 1).unwrap();
        assert_eq!(admin.get(key, "DisableTelemetry").as_deref(), Some("1"));
        let mut limited = Calls::new(user(1000, false));
        limited.put(NAME, "SOFTWARE\\SetKeyValueDenied");
        limited.put(VALUE, "Version");
        limited.put(DATA, "1");
        assert_eq!(call(&mut limited.memory, &limited.token, "RegSetKeyValue", false, &[HKLM, NAME, VALUE, REG_SZ, DATA, 2]), ACCESS_DENIED);
        // RegDeleteTree takes the subkey and what is under it; with no
        // subkey, what is under the key.
        let key = admin.create(HKLM, "SOFTWARE\\SetKeyValue").unwrap();
        assert_eq!(admin.set(key, "Kept", "no"), SUCCESS);
        admin.put(NAME, "Default Browser Agent");
        assert_eq!(call(&mut admin.memory, &admin.token, "RegDeleteTree", false, &[key, NAME]), SUCCESS);
        assert_eq!(admin.open(HKLM, "SOFTWARE\\SetKeyValue\\Default Browser Agent", 1), Err(NOT_FOUND));
        assert_eq!(admin.get(key, "Kept").as_deref(), Some("no"));
        assert_eq!(call(&mut admin.memory, &admin.token, "RegDeleteTree", false, &[key, 0]), SUCCESS);
        assert_eq!(admin.get(key, "Kept"), None);
        assert!(admin.open(HKLM, "SOFTWARE\\SetKeyValue", 1).is_ok(), "the key itself stays");
        assert_eq!(call(&mut limited.memory, &limited.token, "RegDeleteTree", false, &[key, 0]), ACCESS_DENIED);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn old_programs_write_hklm_software_into_their_virtual_store() {
        let root = drive("virtual");
        let mut admin = Calls::new(user(1000, true));
        let key = admin.create(HKLM, "SOFTWARE\\Game").unwrap();
        assert_eq!(admin.set(key, "Path", "C:\\Game"), SUCCESS);
        assert_eq!(admin.set(key, "Level", "1"), SUCCESS);
        let mut token = user(1000, false);
        token.virtualized = true;
        let mut game = Calls::new(token);
        let key = game.create(HKLM, "SOFTWARE\\Game").unwrap();
        assert_eq!(game.set(key, "Level", "7"), SUCCESS);
        // Its own value wins; the others still come from the real key.
        assert_eq!(game.get(key, "Level").as_deref(), Some("7"));
        assert_eq!(game.get(key, "Path").as_deref(), Some("C:\\Game"));
        // A 32-bit program's key, and its copy, in the 32-bit view.
        assert_eq!(query("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Game", "Level").unwrap().1, b"1");
        assert_eq!(
            query("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Classes\\VirtualStore\\MACHINE\\SOFTWARE\\WOW6432Node\\Game", "Level").unwrap().1,
            b"7"
        );
        // Deleting the real key is not the program's to do.
        game.put(NAME, "Path");
        assert_eq!(call(&mut game.memory, &game.token, "RegDeleteValue", false, &[key, NAME]), ACCESS_DENIED);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn new_users_get_shell_folders_in_their_profile() {
        let root = drive("shellfolders");
        let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1006";
        let folders = crate::win32::security::profile::Folders::of_profile("C:\\Users\\Bob");
        ensure_user_hive(hkcu);
        ensure_shell_folders(hkcu, &folders);
        let key = |which: &str| format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\{which}");
        assert_eq!(
            query(&key("Shell Folders"), "Cache").unwrap(),
            (REG_SZ, b"C:\\Users\\Bob\\AppData\\Local\\Microsoft\\Windows\\INetCache".to_vec())
        );
        assert_eq!(query(&key("Shell Folders"), "Local AppData").unwrap().1, b"C:\\Users\\Bob\\AppData\\Local");
        assert_eq!(query(&key("Shell Folders"), "Cookies").unwrap().1, b"C:\\Users\\Bob\\AppData\\Roaming\\Microsoft\\Windows\\Cookies");
        assert_eq!(
            query(&key("User Shell Folders"), "History").unwrap(),
            (REG_EXPAND_SZ, b"%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\History".to_vec())
        );
        assert_eq!(query(&key("User Shell Folders"), "AppData").unwrap().1, b"%USERPROFILE%\\AppData\\Roaming");
        // What the user changed stays.
        set(&key("User Shell Folders"), "Personal", REG_EXPAND_SZ, b"D:\\Docs");
        ensure_shell_folders(hkcu, &folders);
        assert_eq!(query(&key("User Shell Folders"), "Personal").unwrap().1, b"D:\\Docs");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ie3s_cache_settings_name_each_users_profile() {
        let root = drive("iecache");
        ensure_internet_cache_settings();
        let cache = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache";
        assert_eq!(
            query(&format!("{cache}\\Paths"), "Directory").unwrap(),
            (REG_EXPAND_SZ, b"%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache".to_vec())
        );
        assert_eq!(query(&format!("{cache}\\Paths"), "Paths").unwrap(), (REG_DWORD, 4u32.to_le_bytes().to_vec()));
        for index in 1..=4 {
            let (kind, path) = query(&format!("{cache}\\Paths\\path{index}"), "CachePath").unwrap();
            assert_eq!(kind, REG_EXPAND_SZ);
            assert_eq!(path, format!("%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache\\Cache{index}").into_bytes());
            // WinInet gives up on a path without its limit.
            assert!(query(&format!("{cache}\\Paths\\path{index}"), "CacheLimit").is_some());
        }
        assert_eq!(query(&format!("{cache}\\Special Paths\\Cookies"), "Directory").unwrap().1, b"%USERPROFILE%\\AppData\\Roaming\\Microsoft\\Windows\\Cookies");
        assert_eq!(query(&format!("{cache}\\Special Paths\\History"), "Directory").unwrap().1, b"%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\History");
        assert!(query(&format!("{cache}\\Special Paths\\History"), "CacheLimit").is_some());
        // Settings already there stay.
        set(&format!("{cache}\\Paths"), "Directory", REG_SZ, b"D:\\Cache");
        ensure_internet_cache_settings();
        assert_eq!(query(&format!("{cache}\\Paths"), "Directory").unwrap().1, b"D:\\Cache");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_standard_user_opens_ie3s_cache_settings_for_writing_as_a_read() {
        let root = drive("iecacheopen");
        ensure_internet_cache_settings();
        let mut bob = Calls::new(user(1001, false));
        // KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_CREATE_SUB_KEY |
        // KEY_ENUMERATE_SUB_KEYS, as WinInet asks.
        let cache = bob.open(HKLM, "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache", 0xF).unwrap();
        let paths = bob.open(cache, "Paths", 0xF).unwrap();
        // Reading through it works; writing does not.
        assert_eq!(bob.get(paths, "Directory").as_deref(), Some("%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache"));
        assert_eq!(bob.set(paths, "Directory", "C:\\Elsewhere"), ACCESS_DENIED);
        assert_eq!(bob.create(cache, "New"), Err(ACCESS_DENIED));
        // Other machine keys stay refused.
        assert_eq!(bob.open(HKLM, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion", 0xF), Err(ACCESS_DENIED));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn new_users_start_from_the_defaults() {
        let root = drive("hive");
        set("HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop", "Wallpaper", REG_SZ, b"(None)");
        ensure_user_hive("HKEY_USERS\\S-1-5-21-1-2-3-1005");
        assert_eq!(query("HKEY_USERS\\S-1-5-21-1-2-3-1005\\Control Panel\\Desktop", "Wallpaper").unwrap().1, b"(None)");
        // Only once: what the user changed stays.
        set("HKEY_USERS\\S-1-5-21-1-2-3-1005\\Control Panel\\Desktop", "Wallpaper", REG_SZ, b"x.bmp");
        ensure_user_hive("HKEY_USERS\\S-1-5-21-1-2-3-1005");
        assert_eq!(query("HKEY_USERS\\S-1-5-21-1-2-3-1005\\Control Panel\\Desktop", "Wallpaper").unwrap().1, b"x.bmp");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    // ── Transactions ──

    /// The process the transactions below are made in.
    const PID: u32 = 0x77;

    impl Calls {
        /// A registry function as process `PID` calls it.
        fn tx(&mut self, name: &str, args: &[u32]) -> u32 {
            call_transacted(&mut self.memory, &self.token, PID, name, false, args)
        }
        /// RegCreateKeyTransacted(root, path, ..., transaction).
        fn create_in(&mut self, transaction: u32, root: u32, path: &str) -> Result<u32, u32> {
            self.put(NAME, path);
            let status = self.tx("RegCreateKeyTransacted", &[root, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0, transaction, 0]);
            if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
        }
        fn set_in(&mut self, key: u32, value: &str, data: &str) -> u32 {
            self.put(VALUE, value);
            self.put(DATA, data);
            self.tx("RegSetValueEx", &[key, VALUE, 0, REG_SZ, DATA, data.len() as u32 + 1])
        }
        fn get_in(&mut self, key: u32, value: &str) -> Option<String> {
            self.put(VALUE, value);
            let _ = self.memory.write_u32(0x20, 0x80);
            let status = self.tx("RegQueryValueEx", &[key, VALUE, 0, 0, 0x400, 0x20]);
            (status == SUCCESS).then(|| String::from_utf8_lossy(&read_cstr(&mut self.memory, 0x400)).into_owned())
        }
    }

    fn string(path: &str, value: &str) -> Option<String> {
        query(path, value).map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
    }

    const USER_CHOICE: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice";

    #[test]
    fn what_a_transaction_writes_appears_when_it_commits() {
        // Firefox: CreateTransaction, RegCreateKeyTransactedW(UserChoice),
        // RegSetValueExW (ProgId, Hash), CommitTransaction.
        let root = drive("txn-commit");
        let mut firefox = Calls::new(user(1000, false));
        let transaction = 0x900;
        create_transaction(PID, transaction);
        let key = firefox.create_in(transaction, HKCU, "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice").unwrap();
        assert_eq!(firefox.set_in(key, "ProgId", "FirefoxURL-308046B0AF4A39CB"), SUCCESS);
        assert_eq!(firefox.set_in(key, "Hash", "abc="), SUCCESS);
        // The transaction sees its own writes; nobody else does yet.
        assert_eq!(firefox.get_in(key, "ProgId").as_deref(), Some("FirefoxURL-308046B0AF4A39CB"));
        assert!(!key_exists(USER_CHOICE));
        assert_eq!(commit_transaction(PID, transaction), Ok(()));
        assert_eq!(string(USER_CHOICE, "ProgId").as_deref(), Some("FirefoxURL-308046B0AF4A39CB"));
        assert_eq!(string(USER_CHOICE, "Hash").as_deref(), Some("abc="));
        // Its keys can only be closed now.
        assert_eq!(firefox.set_in(key, "Hash", "x"), TRANSACTION_NOT_ACTIVE);
        assert_eq!(commit_transaction(PID, transaction), Err(TRANSACTION_NOT_ACTIVE));
        assert_eq!(firefox.tx("RegCloseKey", &[key]), SUCCESS);
        transaction_closed(PID, transaction);
        assert_eq!(commit_transaction(PID, transaction), Err(BAD_HANDLE));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_transaction_rolled_back_or_closed_leaves_nothing() {
        let root = drive("txn-rollback");
        let mut app = Calls::new(user(1000, false));
        for close in [false, true] {
            let transaction = 0x904;
            create_transaction(PID, transaction);
            let key = app.create_in(transaction, HKCU, "Software\\Undone").unwrap();
            assert_eq!(app.set_in(key, "A", "1"), SUCCESS);
            if close {
                // Closing a transaction not committed rolls it back.
                transaction_closed(PID, transaction);
            } else {
                assert_eq!(rollback_transaction(PID, transaction), Ok(()));
                assert_eq!(rollback_transaction(PID, transaction), Err(TRANSACTION_NOT_ACTIVE));
                transaction_closed(PID, transaction);
            }
            assert!(!key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Undone"));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_commit_keeps_what_others_changed_meanwhile() {
        let root = drive("txn-merge");
        let mut app = Calls::new(user(1000, false));
        let plain = app.create(HKCU, "Software\\App").unwrap();
        assert_eq!(app.set(plain, "Kept", "old"), SUCCESS);
        assert_eq!(app.set(plain, "Gone", "x"), SUCCESS);
        let transaction = 0x908;
        create_transaction(PID, transaction);
        let key = app.create_in(transaction, HKCU, "Software\\App").unwrap();
        // Keys opened under a transacted key are in the transaction too.
        app.put(NAME, "Sub");
        assert_eq!(app.tx("RegCreateKeyEx", &[key, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
        let sub = app.memory.read_u32(OUT).unwrap();
        assert_eq!(app.set_in(sub, "New", "1"), SUCCESS);
        app.put(VALUE, "Gone");
        assert_eq!(app.tx("RegDeleteValue", &[key, VALUE]), SUCCESS);
        // Meanwhile, outside the transaction.
        assert_eq!(app.set(plain, "Kept", "changed"), SUCCESS);
        assert_eq!(app.set(plain, "Other", "y"), SUCCESS);
        assert_eq!(app.get(plain, "Gone").as_deref(), Some("x"));
        // The transaction does not see that.
        assert_eq!(app.get_in(key, "Kept").as_deref(), Some("old"));
        assert_eq!(commit_transaction(PID, transaction), Ok(()));
        let path = "HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\App";
        assert_eq!(string(path, "Kept").as_deref(), Some("changed"));
        assert_eq!(string(path, "Other").as_deref(), Some("y"));
        assert_eq!(string(path, "Gone"), None);
        assert_eq!(string(&format!("{path}\\Sub"), "New").as_deref(), Some("1"));
        transaction_closed(PID, transaction);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn keys_deleted_in_a_transaction_go_when_it_commits() {
        let root = drive("txn-delete");
        let mut app = Calls::new(user(1000, false));
        app.create(HKCU, "Software\\Old\\Child").unwrap();
        let transaction = 0x90C;
        create_transaction(PID, transaction);
        app.put(NAME, "Software\\Old\\Child");
        assert_eq!(app.tx("RegDeleteKeyTransacted", &[HKCU, NAME, 0, 0, transaction, 0]), SUCCESS);
        assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Old\\Child"));
        assert_eq!(commit_transaction(PID, transaction), Ok(()));
        assert!(!key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Old\\Child"));
        assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Old"));
        transaction_closed(PID, transaction);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_transaction_that_is_not_there_is_a_bad_handle() {
        let root = drive("txn-bad");
        let mut app = Calls::new(user(1000, false));
        assert_eq!(app.create_in(0x1234, HKCU, "Software\\X"), Err(BAD_HANDLE));
        app.put(NAME, "Software");
        assert_eq!(app.tx("RegOpenKeyTransacted", &[HKCU, NAME, 0, 1, OUT, 0x1234, 0]), BAD_HANDLE);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_transacted_functions_have_their_arguments_counted() {
        assert_eq!(arg_count("RegCreateKeyTransactedW"), Some(11));
        assert_eq!(arg_count("RegOpenKeyTransactedW"), Some(7));
        assert_eq!(arg_count("RegDeleteKeyTransactedW"), Some(6));
        let import = |name: &str| crate::kernel::pe::ImportName::ByName(name.into());
        for name in ["CreateTransaction", "CommitTransaction", "RollbackTransaction"] {
            assert!(crate::win32::has_implementation("ktmw32.dll", &import(name)), "{name}");
        }
        assert!(crate::win32::has_implementation("ADVAPI32.dll", &import("RegCreateKeyTransactedW")));
    }

    #[test]
    fn keys_keep_their_last_write_time_for_reg_query_info_key() {
        let root = drive("written");
        let mut app = Calls::new(user(1000, false));
        let before = crate::win32::clock::now_filetime();
        let key = app.create(HKCU, "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice").unwrap();
        assert_eq!(app.set(key, "ProgId", "FirefoxURL-1"), SUCCESS);
        // RegQueryInfoKey's last argument: the FILETIME of the last write.
        let mut args = [0u32; 12];
        args[0] = key;
        args[11] = 0x40;
        assert_eq!(call(&mut app.memory, &app.token, "RegQueryInfoKey", true, &args), SUCCESS);
        let reported = u64::from_le_bytes(app.memory.read_bytes(0x40, 8).unwrap().try_into().unwrap());
        assert!(reported >= before && reported <= crate::win32::clock::now_filetime(), "{reported:#x}");
        // It is kept in the registry's file (a comment line REGEDIT4
        // readers skip).
        let mut tree = Key::default();
        let path = split("HKEY_USERS\\S\\UserChoice");
        tree.create(&path);
        tree.find_mut(&path).unwrap().written = 0x01dd_82ff_df6d_4ed0;
        let text = format(&tree);
        assert!(text.contains(";LastWrite=01dd82ffdf6d4ed0"), "{text}");
        assert_eq!(parse(&text), tree);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn hkey_classes_root_is_the_users_classes_over_the_machines() {
        const HKCR: u32 = 0x8000_0000;
        let root = drive("classes");
        // The machine's .html (an installer, elevated).
        let mut admin = Calls::new(user(1000, true));
        let key = admin.create(HKLM, "SOFTWARE\\Classes\\.html").unwrap();
        assert_eq!(admin.set(key, "", "htmlfile"), SUCCESS);
        // Firefox, unelevated, may not write the machine's classes...
        let mut firefox = Calls::new(user(1000, false));
        assert_eq!(firefox.create(HKCR, "FirefoxURL-1\\shell\\open\\command"), Err(ACCESS_DENIED));
        // ...so it registers its class in the user's.
        let key = firefox.create(HKCU, "Software\\Classes\\FirefoxURL-1\\shell\\open\\command").unwrap();
        assert_eq!(firefox.set(key, "", "\"C:\\ff\\firefox.exe\" -osint -url \"%1\""), SUCCESS);
        // Through HKEY_CLASSES_ROOT it sees both.
        let key = firefox.open(HKCR, "FirefoxURL-1\\shell\\open\\command", 1).unwrap();
        assert_eq!(firefox.get(key, "").as_deref(), Some("\"C:\\ff\\firefox.exe\" -osint -url \"%1\""));
        let key = firefox.open(HKCR, ".html", 1).unwrap();
        assert_eq!(firefox.get(key, "").as_deref(), Some("htmlfile"));
        // A write to a class that is the user's goes there; to the
        // machine's, it is refused.
        let key = firefox.open(HKCR, "FirefoxURL-1", 0x2_0006).unwrap();
        assert_eq!(firefox.set(key, "FriendlyTypeName", "Firefox URL"), SUCCESS);
        assert_eq!(query("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Classes\\FirefoxURL-1", "FriendlyTypeName").map(|(_, d)| d), Some(b"Firefox URL".to_vec()));
        assert_eq!(firefox.open(HKCR, ".html", 0x2_0006), Err(ACCESS_DENIED));
        // Elevated, a new class goes to the machine's, as before.
        let key = admin.create(HKCR, "Elevated").unwrap();
        assert_eq!(admin.set(key, "", "x"), SUCCESS);
        assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Elevated"));
        // The subsystem's own lookups of HKEY_CLASSES_ROOT read the machine's.
        assert!(key_exists("HKEY_CLASSES_ROOT\\.html"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_renamed_key_keeps_its_handles() {
        // Firefox: open UrlAssociations\https, rename it to a GUID, write
        // its UserChoice through the same handle, rename it back.
        let root = drive("rename");
        let mut app = Calls::new(user(1000, false));
        let parent = "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations";
        app.create(HKCU, &format!("{parent}\\https\\UserChoice")).unwrap();
        let key = app.open(HKCU, &format!("{parent}\\https"), 0x2_0019 | 0x2_0006).unwrap();
        let wide = |memory: &mut Flat, at: u32, text: &str| {
            let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let _ = memory.write_bytes(at, &bytes);
        };
        wide(&mut app.memory, NAME, "{temp}");
        assert_eq!(call(&mut app.memory, &app.token, "RegRenameKey", true, &[key, 0, NAME]), SUCCESS);
        assert!(app.open(HKCU, &format!("{parent}\\https"), 1).is_err());
        assert!(app.open(HKCU, &format!("{parent}\\{{temp}}\\UserChoice"), 1).is_ok());
        let choice = app.create(key, "UserChoice").unwrap();
        assert_eq!(app.set(choice, "ProgId", "FirefoxURL-1"), SUCCESS);
        wide(&mut app.memory, NAME, "https");
        assert_eq!(call(&mut app.memory, &app.token, "RegRenameKey", true, &[key, 0, NAME]), SUCCESS);
        let choice = app.open(HKCU, &format!("{parent}\\https\\UserChoice"), 1).unwrap();
        assert_eq!(app.get(choice, "ProgId").as_deref(), Some("FirefoxURL-1"));
        // A sibling of that name already there: refused.
        app.create(HKCU, &format!("{parent}\\http")).unwrap();
        wide(&mut app.memory, NAME, "http");
        assert_eq!(call(&mut app.memory, &app.token, "RegRenameKey", true, &[key, 0, NAME]), ACCESS_DENIED);
        assert_eq!(arg_count("RegRenameKey"), Some(3));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_renamed_key_keeps_its_dacl_and_a_restart_keeps_it_too() {
        // #536 (#538's follow-up): a key's DACL moves with RegRenameKey,
        // and is there after a restart, with its subkeys'.
        use crate::win32::security::{acl, object_acl, sid};
        let root = drive("rename-dacl");
        let mut app = Calls::new(user(1000, false));
        let hkcu = app.token.hkcu().join("\\");
        app.create(HKCU, "Software\\Otw536\\Vault\\Inner").unwrap();
        let path = |p: &str| object_acl::key(&split(&format!("{hkcu}\\{p}")));
        let all = |text: &str| acl::Ace::new(acl::ACCESS_ALLOWED, 2, 0xF_003F, crate::win32::security::Sid::parse(text).unwrap());
        let shut = acl::build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)]);
        object_acl::set(path("Software\\Otw536\\Vault"), Some(&shut), true).unwrap();
        assert!(app.open(HKCU, "Software\\Otw536\\Vault\\Inner", 1).is_err(), "shut to its user's Medium token");
        // Its elevated program renames it.
        let mut admin = Calls::new(user(1000, true));
        let key = admin.open(HKCU, "Software\\Otw536", 0x2_0019 | 0x2_0006).unwrap();
        let bytes: Vec<u8> = "Moved".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = admin.memory.write_bytes(NAME, &bytes);
        let vault: Vec<u8> = "Vault".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = admin.memory.write_bytes(NAME + 0x80, &vault);
        assert_eq!(call(&mut admin.memory, &admin.token, "RegRenameKey", true, &[key, NAME + 0x80, NAME]), SUCCESS);
        assert!(admin.open(HKCU, "Software\\Otw536\\Moved\\Inner", 1).is_ok());
        assert_eq!(object_acl::dacl(&path("Software\\Otw536\\Vault")), None);
        assert_eq!(object_acl::dacl(&path("Software\\Otw536\\Moved")), Some(Some(shut.clone())));
        assert!(app.open(HKCU, "Software\\Otw536\\Moved\\Inner", 1).is_err(), "still shut under its new name");
        object_acl::restart();
        assert_eq!(object_acl::dacl(&path("Software\\Otw536\\Moved")), Some(Some(shut)), "after a restart");
        assert!(app.open(HKCU, "Software\\Otw536\\Moved\\Inner", 1).is_err());
        object_acl::forget_tree(&path("Software\\Otw536"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reg_get_key_security_gives_what_windows_shows_and_labels_hold() {
        // #452: RegGetKeySecurity gives a key's descriptor as Windows shows
        // it (a user's key: what HKEY_USERS\<SID> hands down, unmarked, as
        // the windows-latest runner showed); RegSetKeySecurity's label is
        // kept and shown.
        use crate::win32::security::descriptor;
        let root = drive("get-key-security");
        let mut app = Calls::new(user(1000, false));
        let key = app.create(HKCU, "Software\\Otw452").unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = app.token.clone();
        let mut m = Flat(vec![0; 0x2000]);
        let get = |m: &mut Flat, length: u32| {
            let _ = m.write_u32(0x10, length);
            let status = crate::win32::misc::dispatch(&ctx, m, "RegGetKeySecurity", &[key, 0x14, 0x100, 0x10]).unwrap().value;
            (status, m.read_u32(0x10).unwrap())
        };
        let (status, size) = get(&mut m, 4);
        assert_eq!(status, 122, "ERROR_INSUFFICIENT_BUFFER");
        assert_eq!(get(&mut m, size), (0, size));
        let user_sid = app.token.user.sid.to_string();
        let shown = descriptor::to_sddl(&m.read_bytes(0x100, size as usize).unwrap(), 0x14).unwrap();
        assert_eq!(shown, format!("D:(A;OICI;KA;;;{user_sid})(A;OICI;KA;;;SY)(A;OICI;KA;;;BA)(A;OICI;KR;;;RC)"));
        // A label from a descriptor (RegSetKeySecurity, LABEL_SECURITY_INFORMATION).
        let _ = m.write_bytes(0x800, &descriptor::from_sddl("S:(ML;CI;NW;;;LW)").unwrap());
        assert_eq!(crate::win32::misc::dispatch(&ctx, &mut m, "RegSetKeySecurity", &[key, 0x10, 0x800]).unwrap().value, 0);
        let (_, size) = get(&mut m, 0x400);
        let shown = descriptor::to_sddl(&m.read_bytes(0x100, size as usize).unwrap(), 0x10).unwrap();
        assert_eq!(shown, "S:AI(ML;CI;NW;;;LW)");
        let below = crate::win32::security::object_acl::key(&split(&format!("{}\\Software\\Otw452\\Inner", app.token.hkcu().join("\\"))));
        assert_eq!(crate::win32::security::object_acl::label(&below).map(|l| l.rid), Some(0x1000), "handed down to its subkeys");
        assert_eq!(crate::win32::misc::dispatch(&ctx, &mut m, "RegGetKeySecurity", &[0x1234, 4, 0x100, 0x10]).unwrap().value, 6);
        crate::win32::security::object_acl::forget_tree(&crate::win32::security::object_acl::key(&split(&format!("{}\\Software\\Otw452", app.token.hkcu().join("\\")))));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Registry text is Unicode end to end (#728): what a W function stores
/// (names, REG_SZ, REG_EXPAND_SZ, REG_MULTI_SZ) comes back whole from the
/// W functions and in the code page from the A ones; a file from before
/// keeps reading as it did; for 32- and 64-bit programs, as their imports
/// call the functions.
#[cfg(test)]
mod unicode_text {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::Sparse, unicode};

    const HKCU: u32 = 0x8000_0001;
    const PATH: &str = "C:\\Programy\\Zażółć 漢字 🐢";
    const NAME: u32 = 0x0001_0000;
    const DATA: u32 = 0x0001_4000;
    const OUT: u32 = 0x0002_0000;
    const SIZE: u32 = 0x0002_8000;
    const KIND: u32 = 0x0002_8010;
    const KEY: u32 = 0x0002_8020;

    struct Program {
        ctx: ApiContext,
        memory: Sparse,
        x64: bool,
    }

    impl Program {
        fn new(tag: &str, x64: bool) -> Self {
            let root = crate::win32::crt::TestDir::drive(&format!("regtext-{tag}-{}", if x64 { 64 } else { 32 })).kept();
            std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64 }
        }

        fn advapi(&mut self, name: &str, args: &[u32]) -> u32 {
            let import = ImportName::ByName(name.into());
            let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
            SystemCalls::call(&self.ctx, &mut self.memory, "ADVAPI32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
        }

        fn wide(&mut self, va: u32, text: &str) -> u32 {
            unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
            va
        }

        fn narrow(&mut self, va: u32, bytes: &[u8]) -> u32 {
            let _ = self.memory.write_bytes(va, &[bytes, &[0]].concat());
            va
        }

        /// HKCU\Software\`name` made with RegCreateKeyExW: its handle.
        fn key_w(&mut self, name: &str) -> u32 {
            let sub = self.wide(NAME, name);
            assert_eq!(self.advapi("RegCreateKeyExW", &[HKCU, sub, 0, 0, 0, 0xF003F, 0, KEY, 0]), 0);
            self.memory.read_u32(KEY).unwrap()
        }

        fn set_w(&mut self, key: u32, value: &str, kind: u32, units: &[u16]) -> u32 {
            let name = self.wide(NAME, value);
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            let _ = self.memory.write_bytes(DATA, &bytes);
            self.advapi("RegSetValueExW", &[key, name, 0, kind, DATA, bytes.len() as u32])
        }

        /// RegQueryValueExW: the type and the data's UTF-16 units.
        fn query_w(&mut self, key: u32, value: &str) -> (u32, Vec<u16>) {
            let name = self.wide(NAME, value);
            let _ = self.memory.write_u32(SIZE, 0x1000);
            assert_eq!(self.advapi("RegQueryValueExW", &[key, name, 0, KIND, OUT, SIZE]), 0, "RegQueryValueExW {value}");
            let size = self.memory.read_u32(SIZE).unwrap();
            let bytes = self.memory.read_bytes(OUT, size as usize).unwrap();
            (self.memory.read_u32(KIND).unwrap(), bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
        }

        /// RegQueryValueExA (the name in the code page): the data's bytes.
        fn query_a(&mut self, key: u32, value: &[u8]) -> Vec<u8> {
            let name = self.narrow(NAME, value);
            let _ = self.memory.write_u32(SIZE, 0x1000);
            assert_eq!(self.advapi("RegQueryValueExA", &[key, name, 0, KIND, OUT, SIZE]), 0, "RegQueryValueExA");
            let size = self.memory.read_u32(SIZE).unwrap();
            self.memory.read_bytes(OUT, size as usize).unwrap()
        }
    }

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn both(test: impl Fn(Program)) {
        for x64 in [false, true] {
            test(Program::new("t", x64));
        }
    }

    #[test]
    fn strings_set_with_the_w_functions_come_back_whole() {
        both(|mut p| {
            let key = p.key_w("Software\\Żółw 漢字");
            // REG_SZ, REG_EXPAND_SZ and REG_MULTI_SZ, under a Unicode name.
            assert_eq!(p.set_w(key, "InstallLocation", REG_SZ, &units(PATH)), 0);
            assert_eq!(p.set_w(key, "Ścieżka", REG_EXPAND_SZ, &units("%ProgramFiles%\\Żółw")), 0);
            let multi: Vec<u16> = "Żółw\0漢字\0🐢\0\0".encode_utf16().collect();
            assert_eq!(p.set_w(key, "Lista", REG_MULTI_SZ, &multi), 0);
            assert_eq!(p.query_w(key, "InstallLocation"), (REG_SZ, units(PATH)));
            assert_eq!(p.query_w(key, "ŚCIEŻKA"), (REG_EXPAND_SZ, units("%ProgramFiles%\\Żółw")), "a name in any case");
            assert_eq!(p.query_w(key, "Lista"), (REG_MULTI_SZ, multi.clone()));
            // The subsystem's own lookups see UTF-8.
            let hkcu = crate::win32::security::handles::effective(&p.ctx).hkcu().join("\\");
            assert_eq!(query(&format!("{hkcu}\\Software\\Żółw 漢字"), "InstallLocation"), Some((REG_SZ, PATH.as_bytes().to_vec())));
            // The A function: the code page, a best fit or '?' for what it
            // lacks (#707): ż ó ł ć as z ó l c.
            assert_eq!(p.query_a(key, b"InstallLocation"), [unicode::string_to_cp(PATH), vec![0]].concat());
            assert!(p.query_a(key, b"InstallLocation").starts_with(b"C:\\Programy\\Zaz\xF3lc ?"));
            // RegEnumValueW: the name whole, its length in UTF-16 units.
            let mut values = Vec::new();
            for index in 0..3 {
                let _ = p.memory.write_u32(SIZE, 260);
                let _ = p.memory.write_u32(SIZE + 4, 0x1000);
                assert_eq!(p.advapi("RegEnumValueW", &[key, index, OUT + 0x2000, SIZE, 0, KIND, OUT, SIZE + 4]), 0);
                values.push((String::from_utf16_lossy(&unicode::read_wstr(&mut p.memory, OUT + 0x2000)), p.memory.read_u32(SIZE).unwrap()));
            }
            assert!(values.contains(&("Ścieżka".to_string(), 7)), "{values:?}");
            // RegEnumKeyExW under Software: the key's name whole.
            let software = p.wide(NAME, "Software");
            assert_eq!(p.advapi("RegOpenKeyExW", &[HKCU, software, 0, 0x2_0019, KEY]), 0);
            let parent = p.memory.read_u32(KEY).unwrap();
            let mut names = Vec::new();
            for index in 0.. {
                let _ = p.memory.write_u32(SIZE, 260);
                if p.advapi("RegEnumKeyExW", &[parent, index, OUT, SIZE, 0, 0, 0, 0]) != 0 {
                    break;
                }
                names.push(String::from_utf16_lossy(&unicode::read_wstr(&mut p.memory, OUT)));
            }
            assert!(names.contains(&"Żółw 漢字".to_string()), "{names:?}");
            // RegOpenKeyExW by the name in other capitals.
            let upper = p.wide(NAME, "Software\\ŻÓŁW 漢字");
            assert_eq!(p.advapi("RegOpenKeyExW", &[HKCU, upper, 0, 0x2_0019, KEY]), 0);
        });
    }

    #[test]
    fn strings_set_with_the_a_functions_are_in_the_code_page() {
        both(|mut p| {
            let key = p.key_w("Software\\Kawiarnia");
            // "Café" in Windows-1252; a W reader sees it whole.
            let (name, data) = (p.narrow(NAME, b"Caf\xe9"), p.narrow(DATA, b"C:\\Caf\xe9\\na\xefve"));
            assert_eq!(p.advapi("RegSetValueExA", &[key, name, 0, REG_SZ, data, 14]), 0);
            assert_eq!(p.query_w(key, "Café"), (REG_SZ, units("C:\\Café\\naïve")));
            assert_eq!(p.query_a(key, b"Caf\xe9"), b"C:\\Caf\xe9\\na\xefve\0");
        });
    }

    #[test]
    fn otw_s_own_a_calls_take_and_give_utf8() {
        // The shell, a W function: an A function OTW's code calls has its
        // strings in UTF-8, whole.
        let mut p = Program::new("own", false);
        let key = p.key_w("Software\\Own");
        let (name, data) = (p.narrow(NAME, b"Path"), p.narrow(DATA, PATH.as_bytes()));
        let set = crate::win32::dispatch_with_memory(&p.ctx, &mut p.memory, "ADVAPI32.dll", &ImportName::ByName("RegSetValueExA".into()), &[key, name, 0, REG_SZ, data, PATH.len() as u32 + 1], 0).unwrap().value;
        assert_eq!(set, 0);
        assert_eq!(p.query_w(key, "Path"), (REG_SZ, units(PATH)));
    }

    #[test]
    fn query_info_counts_in_the_callers_characters() {
        both(|mut p| {
            let key = p.key_w("Software\\Info");
            assert_eq!(p.set_w(key, "Żółw", REG_SZ, &units("漢字🐢")), 0);
            let out = |i: u32| OUT + 4 * i;
            assert_eq!(p.advapi("RegQueryInfoKeyW", &[key, 0, 0, 0, out(0), out(1), out(2), out(3), out(4), out(5), 0, 0]), 0);
            // The longest name: 4 characters; the longest data: 5 UTF-16
            // units with the NUL, 10 bytes (at least).
            assert_eq!(p.memory.read_u32(out(4)).unwrap(), 4);
            assert!(p.memory.read_u32(out(5)).unwrap() >= 10);
        });
    }

    #[test]
    fn files_keep_text_whole_and_ones_from_before_read_as_they_did() {
        // A file written now: names and data whole, read back the same.
        let mut root = Key::default();
        let path = split("HKEY_USERS\\.DEFAULT\\Software\\Żółw 漢字");
        root.create(&path);
        let key = root.find_mut(&path).unwrap();
        key.set_value("Ścieżka", REG_SZ, sz(PATH.as_bytes()));
        key.set_value("Lista", REG_MULTI_SZ, "Żółw\0🐢\0\0".as_bytes().to_vec());
        key.set_value("Quote \"x\"", REG_SZ, sz(b"a\\b \"c\""));
        let text = format(&root);
        assert!(text.contains(UTF8_TEXT), "{text}");
        assert!(text.contains(&format!("\"Ścieżka\"=\"{}\"", PATH.replace('\\', "\\\\"))), "{text}");
        let again = parse(&text);
        assert_eq!(again.find(&path), root.find(&path));
        // A file from before: its string data in the code page, one
        // character per byte (é is 0xE9); names as they were written. What
        // the subsystem wrote in UTF-8 itself stays UTF-8.
        let old = "REGEDIT4\r\n\r\n[HKEY_USERS\\.DEFAULT\\Software\\Caf\u{e9}]\r\n\"Caf\u{c3}\u{a9}\"=\"C:\\\\Caf\u{e9}\"\r\n\"Own\"=\"\u{c5}\u{bb}\u{c3}\u{b3}\u{c5}\u{82}w\"\r\n\"Multi\"=hex(7):6e,61,ef,76,65,00,00\r\n";
        let read = parse(old);
        let key = read.find(&split("HKEY_USERS\\.DEFAULT\\Software\\Café")).expect("the key");
        assert_eq!(key.value("Café").map(|v| v.data.clone()), Some(sz("C:\\Café".as_bytes())));
        assert_eq!(key.value("Own").map(|v| v.data.clone()), Some(sz("Żółw".as_bytes())));
        assert_eq!(key.value("Multi").map(|v| v.data.clone()), Some("naïve\0\0".as_bytes().to_vec()));
    }
}
