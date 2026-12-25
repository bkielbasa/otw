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

/// IFileDialog::ClearClientData: what `client`'s dialogs kept is gone.
/// Windows does this for a client GUID's only (without one the next
/// dialog still comes up where the last was).
pub fn clear(ctx: &ApiContext, client: &Client) {
    if matches!(client, Client::Guid(_)) {
        delete_value(ctx, FOLDERS, client);
    }
}

#[cfg(test)]
#[path = "filedlg_kept_tests.rs"]
mod tests;
