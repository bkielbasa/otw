//! The views of the tree: `HKEY_CLASSES_ROOT` merged from the user's and the machine's classes, the virtual store, and the 32- and 64-bit views (WOW64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `HKEY_CLASSES_ROOT`'s handles name keys under this pseudo root.
pub(super) const CLASSES_ROOT: &str = "HKEY_CLASSES_ROOT";
pub(super) const MACHINE_CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";

/// A key under `HKEY_CLASSES_ROOT` as Windows (2000 on) merges it: the
/// user's (`HKCU\Software\Classes\X`) and the machine's
/// (`HKLM\SOFTWARE\Classes\X`), in that order. None for other keys.
/// Firefox registers its classes in the user's when it may not write the
/// machine's, and then looks them up through `HKEY_CLASSES_ROOT`.
pub(super) fn classes_view(token: &Token, path: &[String]) -> Option<(Vec<String>, Vec<String>)> {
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
pub(super) fn write_target(token: &Token, path: &[String]) -> Result<Vec<String>, u32> {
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

pub(super) fn may_read(token: &Token, path: &[String]) -> bool {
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
pub(super) fn merged_subkeys(root: &Key, paths: &[Vec<String>]) -> Option<Vec<String>> {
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

pub(super) fn merged_values(root: &Key, paths: &[Vec<String>]) -> Option<Vec<Value>> {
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
pub(super) fn wow64_fallback(path: &[String]) -> Option<Vec<String>> {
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
pub(super) fn in_view(path: Vec<String>, access: u32, x86: bool) -> Vec<String> {
    let thirty_two = access & KEY_WOW64_32KEY != 0 || (x86 && access & KEY_WOW64_64KEY == 0);
    if thirty_two { wow64_view(&path) } else { wow64_link(&path) }
}

/// [`read_paths`] of a key as a process sees it: a 32-bit process's
/// reads of its view fall back on the 64-bit one ([`wow64_fallback`]).
pub(super) fn view_read_paths(token: &Token, path: &[String], x86: bool) -> Vec<Vec<String>> {
    let mut paths = read_paths(token, path);
    if x86 {
        if let Some(native) = wow64_fallback(path) {
            paths.extend(read_paths(token, &native));
        }
    }
    paths
}
