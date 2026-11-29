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

use super::token::Token;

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
pub fn file(token: &Token, op: FileOp, path: &str, virtual_exists: &dyn Fn(&str) -> bool) -> Decision {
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
    READ_WHEN_OPENED_FOR_WRITING.iter().any(|key| {
        let key: Vec<&str> = key.split('\\').collect();
        path.len() >= key.len() && path.iter().zip(&key).all(|(a, b)| eq(a, b))
    })
}

pub fn registry(token: &Token, op: RegOp, path: &[String]) -> Decision {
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
}
