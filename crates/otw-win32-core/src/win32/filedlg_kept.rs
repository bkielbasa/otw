//! What the file dialogs keep from one dialog to the next (#2314), as
//! measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/filedlg2314.c`, kept in
//! `testdata/filedlg2314-windows.txt`):
//!
//! * The folder a file was last chosen in (not one the user only looked
//!   at: a cancelled dialog keeps nothing), which the next dialog that
//!   names no folder opens in. Open and Save As share it.
//! * It belongs to the program's file name, or to the GUID a program gave
//!   IFileDialog::SetClientGuid, whatever the program is called. The item
//!   dialogs and GetOpenFileName / GetSaveFileName without a hook or
//!   template share one; the Explorer-style dialogs with a hook or
//!   template have another of their own.
//! * Where an item dialog was and how big when it closed (`Places`,
//!   #2315), by the same program name or GUID.
//! * The files chosen lately, the user's in every program (`names`,
//!   #2316): File name's list.
//!
//! Windows keeps this in the user's registry hive; so does OTW, under a
//! key of its own (`Software\OTW\FileDialogs` of the user's hive): it
//! outlives the program and one user's is not another's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;
use crate::win32::ApiContext;

/// Whose dialogs keep something together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Client {
    /// The program's item dialogs, and its GetOpenFileName /
    /// GetSaveFileName dialogs without a hook or template.
    #[default]
    Program,
    /// The dialogs given this GUID (IFileDialog::SetClientGuid), of any
    /// program.
    Guid([u8; 16]),
    /// The program's Explorer-style dialogs with a hook or template.
    Hooked,
}

const FOLDERS: &str = "Software\\OTW\\FileDialogs\\Folders";
const PLACES: &str = "Software\\OTW\\FileDialogs\\Places";
const RECENT: &str = "Software\\OTW\\FileDialogs\\Recent";
/// The value of `RECENT` that holds the files' paths, a line each.
const NAMES: &str = "Files";
const NAMES_KEPT: usize = 200;
const REG_BINARY: u32 = 3;

/// A GUID as text: `{6C1F2314-0001-4E5A-9110-231400000001}`.
pub fn guid_text(guid: &[u8; 16]) -> String {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    let reversed = |bytes: &[u8]| hex(&bytes.iter().rev().copied().collect::<Vec<u8>>());
    format!("{{{}-{}-{}-{}-{}}}", reversed(&guid[0..4]), reversed(&guid[4..6]), reversed(&guid[6..8]), hex(&guid[8..10]), hex(&guid[10..16]))
}

/// The name `client`'s values have: the program's file name in small
/// letters (`notepad++.exe`), with `|hook` after it for its hooked
/// dialogs (no file name has a `|`), or the GUID.
pub fn name(ctx: &ApiContext, client: &Client) -> String {
    let path = String::from_utf8_lossy(&ctx.shared.borrow().program_path).into_owned();
    let program = path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    match client {
        Client::Program => program,
        Client::Hooked => format!("{program}|hook"),
        Client::Guid(guid) => guid_text(guid),
    }
}

/// The key `part` is under, in the user's hive.
fn key(ctx: &ApiContext, part: &str) -> String {
    format!("{}\\{part}", ctx.shared.borrow().token.hkcu().join("\\"))
}

/// A value of `client`'s under `part`.
pub(super) fn value(ctx: &ApiContext, part: &str, client: &Client) -> Option<Vec<u8>> {
    registry::query(&key(ctx, part), &name(ctx, client)).filter(|(kind, _)| *kind == REG_BINARY).map(|(_, data)| data)
}

pub(super) fn set_value(ctx: &ApiContext, part: &str, client: &Client, data: &[u8]) {
    registry::set(&key(ctx, part), &name(ctx, client), REG_BINARY, data);
}

pub(super) fn delete_value(ctx: &ApiContext, part: &str, client: &Client) {
    registry::delete_value(&key(ctx, part), &name(ctx, client));
}

/// The folder a file was last chosen in by `client`'s dialogs.
pub fn folder(ctx: &ApiContext, client: &Client) -> Option<String> {
    value(ctx, FOLDERS, client).and_then(|data| String::from_utf8(data).ok()).filter(|folder| !folder.is_empty())
}

/// A file was chosen in `folder`.
pub fn keep_folder(ctx: &ApiContext, client: &Client, folder: &str) {
    set_value(ctx, FOLDERS, client, folder.as_bytes());
}

/// Where an item dialog was when it closed (its window on the screen),
/// and where its owner's window was then (None: it had none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub rect: (i32, i32, i32, i32),
    pub owner: Option<(i32, i32)>,
}

/// The places a client's item dialogs left (#2315; filedlg2253.c's
/// rounds seq and filedlg2314.c's groups place and kind, kept in
/// `testdata/filedlg2315-windows.txt`). Every dialog leaves its place as
/// it closes, cancelled or not. Open and Save As share one (`large`),
/// but a Save As closed lower than an Open dialog can be leaves its
/// place apart (`small`): Open still comes up as the last dialog that
/// was high enough for it did, and Save As as it was itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Places {
    pub large: Option<Place>,
    pub small: Option<Place>,
    /// The last Save As left `small`.
    pub save_small: bool,
}

impl Places {
    /// The place a Save As (`save`) or Open dialog comes up by.
    pub fn of(&self, save: bool) -> Option<Place> {
        if save && self.save_small {
            self.small.or(self.large)
        } else {
            self.large
        }
    }

    /// A dialog closed at `place`; `open_least` is the least height of
    /// an Open dialog. (Measured: a Save As 300 high and lower left its
    /// place apart, one 330 high and higher did not; an Open dialog is
    /// 306 high at least, which is taken as the line.)
    pub fn closed(&mut self, save: bool, place: Place, open_least: i32) {
        let small = save && place.rect.3 < open_least;
        if small {
            self.small = Some(place);
        } else {
            self.large = Some(place);
        }
        if save {
            self.save_small = small;
        }
    }

    /// As kept: `save_small`, then each place as eight numbers (there or
    /// not, the rectangle, an owner or not, the owner's corner), each
    /// four bytes.
    fn bytes(&self) -> Vec<u8> {
        let place = |place: Option<Place>| match place {
            Some(Place { rect: (x, y, w, h), owner }) => [1, x, y, w, h, i32::from(owner.is_some()), owner.map_or(0, |o| o.0), owner.map_or(0, |o| o.1)],
            None => [0; 8],
        };
        let numbers = [&[i32::from(self.save_small)][..], &place(self.large), &place(self.small)].concat();
        numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    fn from_bytes(data: &[u8]) -> Option<Places> {
        let numbers: Vec<i32> = data.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        if data.len() != 68 {
            return None;
        }
        let place = |n: &[i32]| (n[0] != 0).then(|| Place { rect: (n[1], n[2], n[3], n[4]), owner: (n[5] != 0).then_some((n[6], n[7])) });
        Some(Places { large: place(&numbers[1..9]), small: place(&numbers[9..17]), save_small: numbers[0] != 0 })
    }
}

/// The places `client`'s item dialogs left.
pub fn places(ctx: &ApiContext, client: &Client) -> Places {
    value(ctx, PLACES, client).and_then(|data| Places::from_bytes(&data)).unwrap_or_default()
}

/// An item dialog of `client`'s closed at `place`.
pub fn keep_place(ctx: &ApiContext, client: &Client, save: bool, place: Place, open_least: i32) {
    let mut all = places(ctx, client);
    all.closed(save, place, open_least);
    set_value(ctx, PLACES, client, &all.bytes());
}

/// The files chosen lately in the user's file dialogs, whole paths, the
/// latest first: what File name's list shows (#2316; filedlg2314.c,
/// groups names and names2: every program's and every kind of dialog's,
/// a file chosen again moves to the front). Windows shows 20 of a type;
/// how many it keeps in all was not measured, OTW keeps `NAMES_KEPT`.
pub fn names(ctx: &ApiContext) -> Vec<String> {
    let data = registry::query(&key(ctx, RECENT), NAMES).filter(|(kind, _)| *kind == REG_BINARY).map(|(_, data)| data);
    data.and_then(|data| String::from_utf8(data).ok()).map(|text| text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// Files were chosen: `paths`, in the order given.
pub fn keep_names(ctx: &ApiContext, paths: &[String]) {
    let mut all = names(ctx);
    for path in paths.iter().filter(|p| !p.is_empty() && !p.contains('\n')) {
        all.retain(|kept| kept.to_lowercase() != path.to_lowercase());
        all.insert(0, path.clone());
    }
    all.truncate(NAMES_KEPT);
    registry::set(&key(ctx, RECENT), NAMES, REG_BINARY, all.join("\n").as_bytes());
}

/// IFileDialog::ClearClientData: what `client`'s dialogs kept is gone.
/// Windows does this for a client GUID's folder only: the place its
/// dialogs come up at stays, and without a GUID the next dialog still
/// opens where the last one chose a file.
pub fn clear(ctx: &ApiContext, client: &Client) {
    if matches!(client, Client::Guid(_)) {
        delete_value(ctx, FOLDERS, client);
    }
}

#[cfg(test)]
#[path = "filedlg_kept_tests.rs"]
mod tests;
