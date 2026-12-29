//! The folders the user's file dialogs have shown (#2408). Measured on
//! Windows Server 2025 and 2022 (`scripts/windows-oracle/filedlg2408.c`,
//! groups lookin and more, kept in `testdata/filedlg2408-windows.txt`):
//! Up, and Backspace in the list, into a folder tell the hook
//! CDN_FOLDERCHANGE and, with the folder left selected, CDN_SELCHANGE;
//! into a folder that no file dialog had shown before, CDN_FOLDERCHANGE
//! once more after them. It is once per folder for the user, not per
//! dialog or program: the folders a program's dialog walked up through
//! gave the third notification, the same walk again did not, and nor did
//! the folders an earlier program's dialog had shown. (Windows keeps how
//! each folder is viewed, by the folder; that is taken to be why. Two
//! things the lines do not fit: the user's Documents and its folders
//! never gave it, as `filedlg_bars` has it, and the Desktop folder gave
//! it again when reached as the shell's Desktop\... instead of by its
//! path.)
//!
//! OTW keeps the folders shown in the user's hive, the latest
//! `FOLDERS_KEPT` of them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::registry;

const SEEN: &str = "Software\\OTW\\FileDialogs\\Seen";
/// The value that holds the folders, a line each, the latest first.
const FOLDERS: &str = "Folders";
const FOLDERS_KEPT: usize = 500;
const REG_BINARY: u32 = 3;

fn key(ctx: &ApiContext) -> String {
    format!("{}\\{SEEN}", ctx.shared.borrow().token.hkcu().join("\\"))
}

fn named(folder: &str) -> String {
    folder.trim_end_matches('\\').to_lowercase()
}

fn folders(ctx: &ApiContext) -> Vec<String> {
    let data = registry::query(&key(ctx), FOLDERS).filter(|(kind, _)| *kind == REG_BINARY).map(|(_, data)| data);
    data.and_then(|data| String::from_utf8(data).ok()).map(|text| text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// Whether a dialog of the user's has shown `folder` (a place that is
/// no folder of the disk counts as shown).
pub(super) fn known(ctx: &ApiContext, folder: &str) -> bool {
    shell::is_place(folder) || folders(ctx).contains(&named(folder))
}

/// A dialog shows `folder`.
pub(super) fn mark(ctx: &ApiContext, folder: &str) {
    if shell::is_place(folder) || folder.contains('\n') {
        return;
    }
    let mut all = folders(ctx);
    let name = named(folder);
    if all.first() == Some(&name) {
        return;
    }
    all.retain(|kept| *kept != name);
    all.insert(0, name);
    all.truncate(FOLDERS_KEPT);
    registry::set(&key(ctx), FOLDERS, REG_BINARY, all.join("\n").as_bytes());
}
