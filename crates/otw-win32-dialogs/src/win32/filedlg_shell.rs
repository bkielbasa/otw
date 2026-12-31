//! The places of an Explorer-style file dialog that are no folders of the
//! disk (#2361), as measured on Windows Server 2025 at 96 DPI
//! (`scripts/windows-oracle/filedlg2361.c`, group places, kept in
//! `testdata/filedlg2361-windows.txt`):
//!
//! * Home ("Quick access" on Server 2022), Libraries, This PC and Network
//!   are shell folders: `CDM_GETFOLDERPATH` answers -1 there,
//!   `CDM_GETFOLDERIDLIST` one item of 20 bytes, New Folder is greyed.
//!   Windows names them by a GUID (their parsing names, as
//!   `SHGetNameFromIDList` gives them); the dialog's folder is that name
//!   here while it shows one.
//! * The Desktop place is the shell's root: `CDM_GETFOLDERPATH` answers
//!   the user's Desktop folder, `CDM_GETFOLDERIDLIST` an empty list, and
//!   Up is greyed there (and only there). The Desktop folder reached by
//!   its path is a folder like any other (Up goes to the user's profile).
//! * Up from a drive's root shows This PC; Up from any of the four shows
//!   the Desktop, the place left selected there if it is listed.
//!
//! What OTW lists in them: This PC the drives, by the names the shell
//! shows them by; Home the user's Desktop, Downloads, Documents, Pictures,
//! Music and Videos and Libraries the user's Documents, Music, Pictures
//! and Videos (the folders of the disk, where Windows has its pinned
//! folders and libraries of these names); Network nothing; the Desktop
//! This PC, Libraries and Network and then what the Desktop folder holds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The places' names for the dialog's folder (Windows' parsing names).
pub const HOME: &str = "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}";
pub const LIBRARIES: &str = "::{031E4825-7B94-4DC3-B131-E946B44C8DD5}";
pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const NETWORK: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
/// The shell's root. (OTW's own mark: Windows names it by the Desktop
/// folder's path, which is also a folder of the disk.)
pub const DESKTOP: &str = "::Desktop";

/// Whether the dialog's `folder` is one of the places.
pub fn is_place(folder: &str) -> bool {
    folder.starts_with("::")
}

/// The name a place is shown by (None: a folder of the disk).
pub fn name(folder: &str) -> Option<&'static str> {
    Some(match folder {
        HOME => "Home",
        LIBRARIES => "Libraries",
        THIS_PC => "This PC",
        NETWORK => "Network",
        DESKTOP => "Desktop",
        _ => return None,
    })
}

/// A special folder of the user's that is there.
pub(super) fn known(ctx: &ApiContext, csidl: u32) -> Option<String> {
    unicode::special_folder(ctx, csidl).filter(|path| is_folder(ctx, path))
}

/// The folder of the disk the dialog's `folder` is: itself; the Desktop
/// place the user's Desktop folder; None for the other places.
pub fn disk(ctx: &ApiContext, folder: &str) -> Option<String> {
    match folder {
        DESKTOP => known(ctx, 0x10),
        place if is_place(place) => None,
        folder => Some(folder.to_string()),
    }
}

/// One entry of a place's list: the name shown, whether it is gone into
/// (a folder, a drive, a place), and where it leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub target: String,
}

/// What a place lists (None: `folder` is a folder of the disk); in the
/// Desktop the files that match `patterns`.
pub fn entries(ctx: &ApiContext, folder: &str, patterns: &[String]) -> Option<Vec<Entry>> {
    let profile = |name: &str| known(ctx, 0x28).map(|home| join(&home, name)).filter(|path| is_folder(ctx, path));
    // (Each by the name Windows shows it by there, whatever its folder
    // is called on the disk.)
    let named = |name: &str, path: Option<String>| path.map(|target| Entry { name: name.to_string(), folder: true, target });
    let (documents, music, pictures, videos) = (named("Documents", known(ctx, 0x05)), named("Music", known(ctx, 0x0D)), named("Pictures", known(ctx, 0x27)), named("Videos", known(ctx, 0x0E)));
    Some(match folder {
        HOME => [named("Desktop", known(ctx, 0x10)), named("Downloads", profile("Downloads")), documents, pictures, music, videos].into_iter().flatten().collect(),
        LIBRARIES => [documents, music, pictures, videos].into_iter().flatten().collect(),
        THIS_PC => ('A'..='Z')
            .map(|letter| format!("{letter}:\\"))
            .filter(|root| is_folder(ctx, root))
            .map(|root| Entry { name: crate::win32::shellfolder::parsing_name(&root), folder: true, target: root })
            .collect(),
        NETWORK => Vec::new(),
        DESKTOP => {
            let places = [THIS_PC, LIBRARIES, NETWORK].into_iter().map(|place| Entry { name: name(place).unwrap_or_default().to_string(), folder: true, target: place.to_string() });
            let held = disk(ctx, folder).map(|desktop| {
                let listed = folder_entries(ctx, &desktop, patterns).into_iter();
                listed.map(|(name, is_folder)| Entry { target: join(&desktop, &name), name, folder: is_folder }).collect::<Vec<_>>()
            });
            places.chain(held.unwrap_or_default()).collect()
        }
        _ => return None,
    })
}

/// Where Up goes from `folder`: None on the Desktop; the Desktop from
/// another place; This PC from a drive's root; else the folder above.
pub fn above(folder: &str) -> Option<String> {
    if folder == DESKTOP {
        return None;
    }
    if is_place(folder) {
        return Some(DESKTOP.to_string());
    }
    let trimmed = folder.trim_end_matches('\\');
    match trimmed.rsplit_once('\\') {
        Some((up, _)) => Some(if up.len() == 2 { format!("{up}\\") } else { up.to_string() }),
        None => Some(THIS_PC.to_string()),
    }
}

/// A place's GUID as an item ID holds it (its parsing name's, in
/// memory order).
fn guid_bytes(place: &str) -> Option<[u8; 16]> {
    let text = place.strip_prefix("::{")?.strip_suffix('}')?;
    let digits: Vec<u8> = text.bytes().filter(|b| *b != b'-').collect();
    if digits.len() != 32 {
        return None;
    }
    let byte = |index: usize| u8::from_str_radix(core::str::from_utf8(&digits[index * 2..index * 2 + 2]).ok()?, 16).ok();
    let mut bytes = [0u8; 16];
    // Data1, Data2 and Data3 are little-endian; the rest as written.
    for (to, from) in [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15].into_iter().enumerate() {
        bytes[to] = byte(from)?;
    }
    Some(bytes)
}

/// The byte before the GUID in a place's item ID (where the shell sorts
/// it among the Desktop's; filedlg2408.c, group lookin).
fn sort_byte(place: &str) -> u8 {
    match place {
        HOME => 0x40,
        THIS_PC => 0x50,
        LIBRARIES => 0x54,
        NETWORK => 0x58,
        _ => 0,
    }
}

/// The dialog's folder as an item ID list with its terminator
/// (CDM_GETFOLDERIDLIST): the Desktop an empty list (2 bytes); another
/// place one item of 20 bytes (its type 0x1F, `sort_byte`, its GUID; 22
/// bytes); a folder of the disk the shell's list of its path.
pub fn id_list(folder: &str) -> Vec<u8> {
    let items = match folder {
        DESKTOP => Vec::new(),
        place if is_place(place) => guid_bytes(place).map(|guid| crate::win32::shellfolder::item(0x1F, &[&[sort_byte(place)][..], &guid].concat())).unwrap_or_default(),
        folder => crate::win32::shellfolder::path_items("", folder).unwrap_or_default(),
    };
    [items, vec![0, 0]].concat()
}

#[cfg(test)]
#[path = "filedlg_shell_tests.rs"]
mod tests;
