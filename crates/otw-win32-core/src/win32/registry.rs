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
use crate::win32::{crt, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};
#[cfg(test)]
use crate::win32::read_cstr;

mod transactions;
mod hive;
mod regedit;
/// REG.EXE on the registry (#2848).
pub mod reg_exe;
mod api;
pub mod connect;
mod broker;
mod views;
/// Open keys as NTDLL's key calls see them (#1955).
pub mod native;
/// A key's changes setting an event (RegNotifyChangeKeyValue, #2132).
pub mod notify;
#[cfg(test)]
mod notify_tests;
mod seeded;
/// The machine's time zone on a drive that never had one set (#2196).
mod zone_seed;
#[cfg(test)]
mod zone_seed_tests;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod regedit_tests;
#[cfg(test)]
mod hive_tests;
#[cfg(test)]
mod api_tests;
#[cfg(test)]
mod views_tests;
#[cfg(test)]
mod subkeys_tests;
#[cfg(test)]
mod transactions_tests;
#[cfg(test)]
mod high_tests;
mod get_value;
#[cfg(test)]
mod get_value_tests;
mod mui;
#[cfg(test)]
mod mui_tests;
/// A deleted key's open handles (#2209).
mod deleted;

pub use self::{transactions::*, hive::*, api::*, broker::*, views::*, get_value::get_value, deleted::{is_deleted, no_key}};
use self::regedit::*;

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
const REG_QWORD: u32 = 11;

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
        r.handle_copied(handle, copy);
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
        r.handle_closed(handle);
        r.transactions.keys.remove(&handle);
        true
    })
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

/// Whether a key is one Windows 95 programs must not find: Windows NT's
/// (many tell Windows NT from Windows 95 by it).
fn hidden_from_95(path: &[String]) -> bool {
    let nt = split(NT_CURRENT_VERSION);
    path.len() >= 4 && path[..4].iter().zip(&nt).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    let file = crt::windows_folder(&crt::drive_root()).join("REGISTRY.REG");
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

/// A handle of its own to the key at `path`, as RegOpenKeyEx gives one,
/// for keys the subsystem opens for a program (SETUPAPI's and CFGMGR32's
/// device keys, #2118); with `create` the key is made if it is not there.
/// None: no such key.
pub fn open_key(path: &str, create: bool) -> Option<u32> {
    let path = canonical(path);
    with(|r| {
        if r.root.find(&path).is_none() {
            if !create {
                return None;
            }
            if !r.root.create(&path) {
                r.changed(&path);
            }
        }
        Some(r.open(path))
    })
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
                r.keys_gone(&path);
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

/// Write pending changes to drive C:.
pub fn flush() {
    let file = crt::windows_folder(&crt::drive_root()).join("REGISTRY.REG");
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

/// Registry text is Unicode end to end (#728): what a W function stores
/// (names, REG_SZ, REG_EXPAND_SZ, REG_MULTI_SZ) comes back whole from the
/// W functions and in the code page from the A ones; a file from before
/// keeps reading as it did; for 32- and 64-bit programs, as their imports
/// call the functions.
#[cfg(test)]
mod unicode_text;
