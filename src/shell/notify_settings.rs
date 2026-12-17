//! Which programs' notification-area icons the user keeps on the taskbar
//! and which stay behind the ^ button (#500), kept as Windows 11 keeps
//! them: a key per icon under the user's
//! `Control Panel\NotifyIconSettings`, with
//!
//! - `ExecutablePath` (REG_SZ): the program's executable. Windows writes
//!   some paths with a known folder's GUID in front
//!   (`{6D809377-...}\Firefox\firefox.exe`); both forms are read.
//! - `UID` (REG_DWORD): the icon's `uID`, or `IconGuid` (REG_SZ,
//!   `{XXXXXXXX-...}`) for an icon named by its GUID (`NIF_GUID`).
//! - `IsPromoted` (REG_DWORD): 1 on the taskbar, 0 (or absent) behind ^.
//! - `InitialTooltip` (REG_SZ): its tip when first seen (what Settings
//!   names it by while it is not running).
//!
//! An icon is told apart by its executable's path and its `uID` (or by its
//! GUID alone, which a program keeps whatever folder it runs from), so a
//! choice survives restarts and the program's updates in place; several
//! running copies of one program share theirs, as on Windows.
//!
//! The user's "Always show all icons on the taskbar" is Windows'
//! `EnableAutoTray` (0: all show; 1, the default: new icons go behind ^),
//! XP's "Hide inactive icons".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

/// Under the user's key.
pub const KEY: &str = "Control Panel\\NotifyIconSettings";
/// `EnableAutoTray`'s key, under the user's.
pub const EXPLORER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer";
/// The first-run hint about ^ was shown (`HintShown`), under the user's.
pub const SAVED: &str = "Software\\OTW\\NotificationArea";

const REG_DWORD: u32 = 4;
const REG_SZ: u32 = 1;

/// A program's icon, as the choice is kept for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The executable's full path (as the program was started).
    pub exe: String,
    pub id: u32,
    pub guid: Option<[u8; 16]>,
}

impl Identity {
    /// An icon of the program at `exe` (None: nothing to keep a choice
    /// by).
    pub fn new(exe: &str, id: u32, guid: Option<[u8; 16]>) -> Option<Self> {
        (!exe.is_empty()).then(|| Self { exe: exe.to_owned(), id, guid: guid.filter(|g| *g != [0; 16]) })
    }

    /// The name of its key: the same every time for the same icon (FNV-1a
    /// of what tells it apart, in decimal, as Windows' keys are numbers).
    pub fn key_name(&self) -> String {
        let text = match self.guid {
            Some(guid) => guid_text(&guid),
            None => format!("{}|{}", normal_path(&self.exe), self.id),
        };
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in text.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash}")
    }

    /// The executable's file name ("TRAYW.EXE").
    pub fn file_name(&self) -> &str {
        file_name(&self.exe)
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// A kept choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    /// Its key's name.
    pub key: String,
    pub exe: String,
    pub id: u32,
    pub guid: Option<[u8; 16]>,
    pub promoted: bool,
    pub tip: String,
}

impl Setting {
    /// Whether it is the choice for icon `who`: the same GUID, or (for an
    /// icon without one) the same executable and `uID`.
    pub fn matches(&self, who: &Identity) -> bool {
        match (who.guid, self.guid) {
            (Some(a), Some(b)) => a == b,
            (None, None) => self.id == who.id && normal_path(&self.exe) == normal_path(&who.exe),
            _ => false,
        }
    }
}

/// The known folders Windows writes in front of `ExecutablePath`, and
/// where OTW has them.
const KNOWN_FOLDERS: &[(&str, &str)] = &[
    // FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86.
    ("{6D809377-6AF0-444B-8957-A3773F02200E}", "C:\\Program Files"),
    ("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", "C:\\Program Files (x86)"),
    // FOLDERID_System, FOLDERID_Windows.
    ("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", "C:\\WINDOWS\\system32"),
    ("{F38BF404-1D43-42F2-9305-67DE0B28FC23}", "C:\\WINDOWS"),
];

/// A path as compared: a known folder's GUID in front made the folder,
/// `/` made `\`, upper case.
pub fn normal_path(path: &str) -> String {
    let mut path = path.trim().replace('/', "\\");
    for (guid, folder) in KNOWN_FOLDERS {
        if path.get(..guid.len()).is_some_and(|head| head.eq_ignore_ascii_case(guid)) {
            path = format!("{folder}{}", &path[guid.len()..]);
            break;
        }
    }
    path.to_ascii_uppercase()
}

/// A GUID as the registry writes it: `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`
/// (Data1 to Data3 little-endian in memory, Data4 as it is).
pub fn guid_text(g: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
    let d2 = u16::from_le_bytes([g[4], g[5]]);
    let d3 = u16::from_le_bytes([g[6], g[7]]);
    format!("{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15])
}

/// The GUID `text` writes (with or without braces), if it is one.
pub fn parse_guid(text: &str) -> Option<[u8; 16]> {
    let text = text.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = text.split('-').collect();
    if parts.iter().map(|p| p.len()).collect::<Vec<_>>() != [8, 4, 4, 4, 12] {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let rest = format!("{}{}", parts[3], parts[4]);
    let mut g = [0u8; 16];
    g[..4].copy_from_slice(&d1.to_le_bytes());
    g[4..6].copy_from_slice(&d2.to_le_bytes());
    g[6..8].copy_from_slice(&d3.to_le_bytes());
    for i in 0..8 {
        g[8 + i] = u8::from_str_radix(rest.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(g)
}

/// Whether icon `who` shows on the taskbar: the user's choice for it
/// (none yet: behind ^), unless every icon shows.
pub fn promoted(settings: &[Setting], who: &Identity) -> bool {
    settings.iter().find(|s| s.matches(who)).is_some_and(|s| s.promoted)
}

/// The user's choices, in their registry (`hkcu`: the user's key path).
#[derive(Clone, Debug)]
pub struct Store {
    hkcu: String,
}

impl Store {
    pub fn new(hkcu: &str) -> Self {
        Self { hkcu: hkcu.to_owned() }
    }

    fn root(&self) -> String {
        format!("{}\\{KEY}", self.hkcu)
    }

    fn dword(path: &str, value: &str) -> Option<u32> {
        let (_, data) = registry::query(path, value)?;
        Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
    }

    /// Every icon a program ever showed, with the choice for it, in the
    /// order they were first seen.
    pub fn load(&self) -> Vec<Setting> {
        let root = self.root();
        registry::subkeys(&root)
            .into_iter()
            .filter_map(|key| {
                let path = format!("{root}\\{key}");
                let mut setting = Setting { key: key.clone(), exe: String::new(), id: 0, guid: None, promoted: false, tip: String::new() };
                for (name, kind, data) in registry::values(&path) {
                    let text = || String::from_utf8_lossy(&data).into_owned();
                    let number = || data.get(..4).and_then(|d| d.try_into().ok()).map(u32::from_le_bytes);
                    match name.to_ascii_lowercase().as_str() {
                        "executablepath" => setting.exe = text(),
                        "uid" if kind == REG_DWORD => setting.id = number().unwrap_or(0),
                        "iconguid" => setting.guid = parse_guid(&text()),
                        "ispromoted" if kind == REG_DWORD => setting.promoted = number().unwrap_or(0) != 0,
                        "initialtooltip" => setting.tip = text(),
                        _ => {}
                    }
                }
                (!setting.exe.is_empty() || setting.guid.is_some()).then_some(setting)
            })
            .collect()
    }

    /// Icon `who` was seen for the first time: its key, behind ^ (written
    /// at once; flush afterwards).
    pub fn remember(&self, who: &Identity, tip: &str) -> Setting {
        let key = who.key_name();
        let path = format!("{}\\{key}", self.root());
        registry::set(&path, "ExecutablePath", REG_SZ, who.exe.as_bytes());
        match who.guid {
            Some(guid) => registry::set(&path, "IconGuid", REG_SZ, guid_text(&guid).as_bytes()),
            None => registry::set(&path, "UID", REG_DWORD, &who.id.to_le_bytes()),
        }
        registry::set(&path, "IsPromoted", REG_DWORD, &0u32.to_le_bytes());
        registry::set(&path, "InitialTooltip", REG_SZ, tip.as_bytes());
        Setting { key, exe: who.exe.clone(), id: who.id, guid: who.guid, promoted: false, tip: tip.to_owned() }
    }

    /// The icon of key `key` on the taskbar (`promoted`) or behind ^. A
    /// program that moved (a GUID icon run from elsewhere) has its path
    /// brought up to date (`exe`).
    pub fn set_promoted(&self, key: &str, promoted: bool, exe: Option<&str>) {
        let path = format!("{}\\{key}", self.root());
        registry::set(&path, "IsPromoted", REG_DWORD, &u32::from(promoted).to_le_bytes());
        if let Some(exe) = exe {
            registry::set(&path, "ExecutablePath", REG_SZ, exe.as_bytes());
        }
        registry::flush();
    }

    /// "Always show all icons on the taskbar" (`EnableAutoTray` 0).
    pub fn show_all(&self) -> bool {
        Self::dword(&format!("{}\\{EXPLORER}", self.hkcu), "EnableAutoTray") == Some(0)
    }

    pub fn set_show_all(&self, all: bool) {
        registry::set(&format!("{}\\{EXPLORER}", self.hkcu), "EnableAutoTray", REG_DWORD, &u32::from(!all).to_le_bytes());
        registry::flush();
    }

    /// Whether the first-run hint about ^ was shown to this user.
    pub fn hint_shown(&self) -> bool {
        Self::dword(&format!("{}\\{SAVED}", self.hkcu), "HintShown").unwrap_or(0) != 0
    }

    pub fn set_hint_shown(&self) {
        registry::set(&format!("{}\\{SAVED}", self.hkcu), "HintShown", REG_DWORD, &1u32.to_le_bytes());
        registry::flush();
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const GUID: [u8; 16] = [0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 1, 2, 3, 4, 5, 6, 7, 8];

    fn setting(exe: &str, id: u32, guid: Option<[u8; 16]>) -> Setting {
        Setting { key: "1".into(), exe: exe.into(), id, guid, promoted: true, tip: String::new() }
    }

    #[test]
    fn a_guid_is_written_and_read_as_the_registry_has_it() {
        assert_eq!(guid_text(&GUID), "{12345678-9ABC-DEF0-0102-030405060708}");
        assert_eq!(parse_guid("{12345678-9abc-def0-0102-030405060708}"), Some(GUID));
        assert_eq!(parse_guid("12345678-9ABC-DEF0-0102-030405060708"), Some(GUID));
        assert_eq!(parse_guid("{1234-9ABC}"), None);
        assert_eq!(parse_guid("{1234567G-9ABC-DEF0-0102-030405060708}"), None);
    }

    #[test]
    fn an_icon_is_told_apart_by_its_executable_and_uid_or_by_its_guid() {
        let who = Identity::new("C:\\Program Files\\Chat\\chat.exe", 1, None).unwrap();
        // The same program, written another way (case, a known folder's
        // GUID as Windows writes it): the same icon.
        assert!(setting("c:/program files/chat/CHAT.EXE", 1, None).matches(&who));
        assert!(setting("{6D809377-6AF0-444B-8957-A3773F02200E}\\Chat\\chat.exe", 1, None).matches(&who));
        // Another uID, or another program: another icon.
        assert!(!setting("C:\\Program Files\\Chat\\chat.exe", 2, None).matches(&who));
        assert!(!setting("C:\\Program Files\\Mail\\chat.exe", 1, None).matches(&who));
        // An icon named by its GUID is that GUID's wherever it runs from.
        let by_guid = Identity::new("C:\\Users\\a\\AppData\\Local\\Chat\\app-2.0\\chat.exe", 1, Some(GUID)).unwrap();
        assert!(setting("C:\\Users\\a\\AppData\\Local\\Chat\\app-1.0\\chat.exe", 9, Some(GUID)).matches(&by_guid));
        assert!(!setting("C:\\Users\\a\\AppData\\Local\\Chat\\app-2.0\\chat.exe", 1, None).matches(&by_guid));
        // A zero GUID is none; nothing to go by without a path.
        assert_eq!(Identity::new("C:\\A.EXE", 3, Some([0; 16])).unwrap().guid, None);
        assert!(Identity::new("", 3, None).is_none());
    }

    #[test]
    fn a_key_name_is_the_same_for_the_same_icon_every_time() {
        let a = Identity::new("C:\\TRAYW.EXE", 1, None).unwrap();
        assert_eq!(a.key_name(), Identity::new("c:\\trayw.exe", 1, None).unwrap().key_name());
        assert_ne!(a.key_name(), Identity::new("C:\\TRAYW.EXE", 2, None).unwrap().key_name());
        assert!(a.key_name().bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(a.file_name(), "TRAYW.EXE");
    }

    #[test]
    fn an_icon_never_chosen_is_behind_the_button() {
        let who = Identity::new("C:\\A.EXE", 1, None).unwrap();
        assert!(!promoted(&[], &who));
        let mut kept = setting("C:\\A.EXE", 1, None);
        assert!(promoted(&[kept.clone()], &who));
        kept.promoted = false;
        assert!(!promoted(&[kept], &who));
    }
}
