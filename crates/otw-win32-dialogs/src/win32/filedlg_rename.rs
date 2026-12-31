//! A folder renamed in an Explorer-style file dialog's list to a name it
//! cannot simply take (#2408), as measured on Windows Server 2025 and
//! 2022 (`scripts/windows-oracle/filedlg2408.c`, group rename, kept in
//! `testdata/filedlg2408-windows.txt`): a box owned by the dialog comes
//! up, and after it the focus is the list view's, the dialog still up.
//!
//! * The name of a folder that is there (in any case of letters):
//!   "Confirm Folder Replace", with Yes (id 6, the default button) and
//!   No (id 2). Yes puts the folder into the one that is there: the new
//!   folder is gone, the other is selected and the hook hears
//!   CDN_SELCHANGE. No, or the box closed, keeps the folder's name.
//! * The name of a file that is there: "Rename Folder", with Try Again
//!   (id 4, the default button) and Cancel (id 2). Try Again tries the
//!   name once more (the box again while the file is there); Cancel
//!   keeps the folder's name.
//! * A name with a character no name has: "Rename", with OK; the name
//!   is kept.
//!
//! The boxes here are message boxes with the same captions, buttons and
//! default button (No is a message box's, id 7, where Windows' box has
//! Cancel's id for it), saying it in OTW's own words; Windows' boxes
//! also show the two folders and when they were made. A file renamed
//! to a name that is there was not measured: its name is kept, with no
//! box.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const MB_RETRYCANCEL: u32 = 0x5;
const IDRETRY: u32 = 4;

/// The boxes: Windows' caption, the message box's kind here, and the
/// button Enter presses (its default button's id on Windows).
pub(super) const REPLACE: (&str, u32, u32) = ("Confirm Folder Replace", MB_YESNO_WARNING, IDYES);
pub(super) const FILE_THERE: (&str, u32, u32) = ("Rename Folder", MB_RETRYCANCEL, IDRETRY);
pub(super) const CHARACTERS: (&str, u32, u32) = ("Rename", MB_OK_WARNING, 1);

/// The characters no name has.
pub(super) const NOT_IN_A_NAME: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// A message box over the dialog; the list view has the focus after it.
fn box_over(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, caption: &str, text: &str, kind: u32) -> u32 {
    let wide = with_state(ctx, dialog, |s| s.wide).unwrap_or(true);
    let text: Vec<u16> = text.encode_utf16().collect();
    let caption: Vec<u16> = caption.encode_utf16().collect();
    let answer = controls::message_box_wide(ctx, memory, dialog, &text, &caption, kind, wide);
    let list = view::list_of(ctx, dialog);
    if list != 0 && user::is_window(ctx, dialog) {
        user::set_focus(ctx, memory, list);
    }
    answer
}

/// The name typed has a character no name has: said in a box with OK.
pub(super) fn refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    box_over(ctx, memory, dialog, CHARACTERS.0, "A name cannot have any of these characters:\n\\ / : * ? \" < > |", CHARACTERS.1);
}

/// Put what the folder `from` holds into the folder `to` (what is there
/// under the same name stays where it is), and remove `from` once it
/// holds nothing.
fn merge(from: &std::path::Path, to: &std::path::Path) {
    if let Ok(entries) = std::fs::read_dir(from) {
        for entry in entries.filter_map(Result::ok) {
            let target = to.join(entry.file_name());
            if !target.exists() {
                let _ = std::fs::rename(entry.path(), target);
            }
        }
    }
    let _ = std::fs::remove_dir(from);
}

/// The entry at the host path `from` (a folder: `is_dir`) was given the
/// name `name`, which `to` (the dialog's `to_guest`) has already. True
/// when the name is free now and the entry may take it; false when the
/// entry keeps its name, or was put into the folder that is there.
pub(super) fn taken(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, is_dir: bool, name: &str, (from, to): (&std::path::Path, &std::path::Path), to_guest: &str) -> bool {
    // (A file's, and the entry's own name in other letters: kept.)
    if !is_dir || from.canonicalize().ok() == to.canonicalize().ok() {
        return false;
    }
    // (With no one to answer a box says its first button: nothing is
    // put together or tried again unasked.)
    if !user::interactive(ctx, memory) {
        return false;
    }
    if to.is_dir() {
        let text = format!("There is a folder named '{name}' here already.\n\nDo you want to put what this folder holds into it?");
        if box_over(ctx, memory, dialog, REPLACE.0, &text, REPLACE.1) != REPLACE.2 {
            return false;
        }
        merge(from, to);
        fill_list(ctx, memory, dialog);
        let trimmed = |path: &str| path.trim_end_matches('\\').to_lowercase();
        if let Some(index) = with_state(ctx, dialog, |s| s.targets.iter().position(|target| trimmed(target) == trimmed(to_guest))).flatten() {
            view::select(ctx, memory, dialog, index);
            notify(ctx, memory, dialog, CDN_SELCHANGE);
        }
        return false;
    }
    let text = format!("There is a file named '{name}' here already. Give the folder another name.");
    loop {
        if !user::interactive(ctx, memory) || box_over(ctx, memory, dialog, FILE_THERE.0, &text, FILE_THERE.1) != FILE_THERE.2 {
            return false;
        }
        if !to.exists() {
            return true;
        }
    }
}
