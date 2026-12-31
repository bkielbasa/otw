//! The dialog helpers on LB_DIR and CB_DIR: DlgDirList(A/W),
//! DlgDirListComboBox(A/W), DlgDirSelectEx(A/W) and
//! DlgDirSelectComboBoxEx(A/W), as Windows Server 2022 and 2025 give
//! them, 32- and 64-bit alike (#1566, `scripts/windows-oracle/lbdir1566.c`,
//! runs 51287532570 and 51288190515).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dir_list::{add_drives, add_found, kernel32, scratch_wide, set_last_error, Pass, DDL_DIRECTORY, DDL_DRIVES, DDL_EXCLUSIVE, DDL_HIDDEN, DDL_SYSTEM, NO_WILDCARD};
use super::*;

const LB_RESETCONTENT: u32 = 0x0184;
const LB_GETCURSEL: u32 = 0x0188;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_GETCURSEL: u32 = 0x0147;
const DDL_POSTMSGS: u32 = 0x2000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DlgDirListA" | "DlgDirListW" | "DlgDirListComboBoxA" | "DlgDirListComboBoxW" => 5,
        "DlgDirSelectExA" | "DlgDirSelectExW" | "DlgDirSelectComboBoxExA" | "DlgDirSelectComboBoxExW" => 4,
        _ => return None,
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let wide = name.ends_with('W');
    let combo = name.contains("ComboBox");
    match name {
        "DlgDirListA" | "DlgDirListW" | "DlgDirListComboBoxA" | "DlgDirListComboBoxW" => Some(dlg_dir_list(ctx, memory, wide, combo, args)),
        "DlgDirSelectExA" | "DlgDirSelectExW" | "DlgDirSelectComboBoxExA" | "DlgDirSelectComboBoxExW" => Some(select(ctx, memory, wide, combo, args)),
        _ => None,
    }
}

fn units_of(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn is_wild(units: &[u16]) -> bool {
    units.iter().any(|&u| u == u16::from(b'*') || u == u16::from(b'?'))
}

fn cased(units: &[u16], upper: bool) -> Vec<u16> {
    units.iter().map(|&u| crate::win32::unicode::case_map(u, upper)).collect()
}

/// Text for an A or W caller's buffer, NUL-terminated.
fn write_text(memory: &mut dyn GuestMemory, va: u64, units: &[u16], wide: bool) {
    if wide {
        crate::win32::unicode::write_wide_at(memory, va, units, true);
    } else {
        let _ = crate::win32::write_cstr_at(memory, va, &crate::win32::unicode::fit_per_unit(units));
    }
}

/// DlgDirList(hDlg, lpPathSpec, nIDListBox, nIDStaticPath, uFileType) and
/// DlgDirListComboBox: the path (made capitals; the W form's buffer
/// holds them at once) is a folder and a name with wildcards, or a
/// folder alone (`SubDir`, `..`, `X:\`: its names are `*`). It changes
/// the process's current directory to the folder (failing: 0, the last
/// error SetCurrentDirectory's, ERROR_NO_WILDCARD_CHARACTERS for a path
/// without wildcards that is no folder, the A form's buffer left), puts
/// the name with wildcards in the buffer, empties the box and lists in
/// it the files the name finds (none with DDL_EXCLUSIVE and
/// DDL_DIRECTORY), then with DDL_DIRECTORY all the folders (hidden and
/// system ones as the flags ask), then with DDL_DRIVES the drives; the
/// static shows the current directory in small letters, shortened to fit
/// (`c:\...\subdir\name`, else `c:\...`). A list or static the dialog
/// lacks is left out; it answers 1. DDL_DRIVES alone lists the drives
/// alone. (DDL_POSTMSGS: listed at once.)
fn dlg_dir_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, combo: bool, args: &[u32]) -> u32 {
    let (dialog, box_id, static_id, mask) = (args[0], args[2], args[3], args[4]);
    // (The path's buffer whole: a 64-bit program's may be above 4 GiB, #2375.)
    let spec_va = crate::win32::x64::whole_arg(ctx, args, 1);
    // DDL_DRIVES alone lists the drives alone (no files).
    let mask = if mask & !DDL_POSTMSGS == DDL_DRIVES { mask | DDL_EXCLUSIVE } else { mask };
    let mut names = None;
    if spec_va != 0 {
        let given = if wide { crate::win32::unicode::read_wstr_at(memory, spec_va) } else { crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, spec_va)) };
        let spec = cased(&given, true);
        if wide {
            crate::win32::unicode::write_wide_at(memory, spec_va, &spec, true);
        }
        let cut = spec.iter().rposition(|&u| u == u16::from(b'\\') || u == u16::from(b':')).map_or(0, |i| i + 1);
        let (folder, name) = if is_wild(&spec[cut..]) { (spec[..cut].to_vec(), spec[cut..].to_vec()) } else { (spec.clone(), units_of("*")) };
        if !spec.is_empty() && !folder.is_empty() {
            let va = scratch_wide(ctx, memory, &folder);
            let changed = kernel32(ctx, memory, "SetCurrentDirectoryW", &[va]) != 0;
            user::free_scratch(ctx, va);
            if !changed {
                if !is_wild(&spec) {
                    set_last_error(ctx, NO_WILDCARD);
                }
                return 0;
            }
        }
        // (An empty path stays empty and finds no files.)
        let name = if spec.is_empty() { Vec::new() } else { name };
        write_text(memory, spec_va, &name, wide);
        names = Some(name);
    }
    let list = if box_id != 0 { dialog_item(ctx, dialog, box_id) } else { 0 };
    if list != 0 {
        send(ctx, memory, list, if combo { CB_RESETCONTENT } else { LB_RESETCONTENT }, 0, 0);
        let holder = list_of(ctx, list);
        match names {
            Some(name) if !name.is_empty() && !(mask & DDL_EXCLUSIVE != 0 && mask & (DDL_DIRECTORY | DDL_DRIVES) != 0) => {
                let _ = add_found(ctx, memory, holder, &name, Pass::Names(mask & !(DDL_DIRECTORY | DDL_DRIVES)));
            }
            _ => {}
        }
        if mask & DDL_DIRECTORY != 0 {
            let _ = add_found(ctx, memory, holder, &units_of("*.*"), Pass::Folders(mask & (DDL_HIDDEN | DDL_SYSTEM)));
        }
        if mask & DDL_DRIVES != 0 {
            add_drives(ctx, memory, holder);
        }
        list_box::fit_list_scroll_bar(ctx, memory, holder);
        redraw(ctx, holder);
    }
    let label = if static_id != 0 { dialog_item(ctx, dialog, static_id) } else { 0 };
    if label != 0 {
        let buffer = user::scratch(ctx, 2 * 262);
        let length = kernel32(ctx, memory, "GetCurrentDirectoryW", &[261, buffer]) as usize;
        let current = crate::win32::unicode::read_wstr(memory, buffer);
        user::free_scratch(ctx, buffer);
        let current = cased(&current[..length.min(current.len())], false);
        let shown = shortened(ctx, label, &current);
        let ansi = crate::win32::unicode::ansi_per_unit(&shown);
        let va = user::scratch(ctx, ansi.len() as u32 + 1);
        let _ = write_cstr(memory, va, &ansi);
        crate::win32::unicode::with_text(ctx, &ansi, &shown, || send(ctx, memory, label, WM_SETTEXT, 0, va));
        user::free_scratch(ctx, va);
    }
    1
}

/// `path` as DlgDirList's static shows it in `label`'s width and font:
/// whole when it fits, else its root, `...` and as many of its last
/// folders as fit (`c:\...\subdir\name`), else the root and `...`.
pub(super) fn shortened(ctx: &ApiContext, label: u32, path: &[u16]) -> Vec<u16> {
    let width = ctx.shared.borrow().gui.window(label).map_or(0, |w| client_size(w).0);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Info);
    select_font(ctx, label, hdc);
    let fits = |text: &[u16]| units_extent(ctx, hdc, text).0 <= width;
    let shown = (|| {
        if fits(path) {
            return path.to_vec();
        }
        let root_len = if path.get(1) == Some(&u16::from(b':')) { 3.min(path.len()) } else { 0 };
        let (root, rest) = path.split_at(root_len);
        let folders: Vec<&[u16]> = rest.split(|&u| u == u16::from(b'\\')).filter(|f| !f.is_empty()).collect();
        for first in 1..folders.len() {
            let mut text = [root, &units_of("...")[..]].concat();
            for folder in &folders[first..] {
                text.push(u16::from(b'\\'));
                text.extend_from_slice(folder);
            }
            if fits(&text) {
                return text;
            }
        }
        [root, &units_of("...")[..]].concat()
    })();
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    shown
}

/// What DlgDirSelectEx gives for a list item: a folder's name and `\`
/// (`[..]` is `..\`), a drive's letter and `:` (`[-c-]` is `c:`), both
/// with true; a file's name, false.
pub(super) fn selected_path(text: &[u16]) -> (Vec<u16>, bool) {
    let bracket = |u: u16, c: u8| u == u16::from(c);
    match text {
        [open, inner @ .., close] if bracket(*open, b'[') && bracket(*close, b']') => match inner {
            [dash, letter, end] if bracket(*dash, b'-') && bracket(*end, b'-') => (vec![*letter, u16::from(b':')], true),
            _ => ([inner, &[u16::from(b'\\')][..]].concat(), true),
        },
        _ => (text.to_vec(), false),
    }
}

/// DlgDirSelectEx(hwndDlg, lpString, chCount, idListBox) and
/// DlgDirSelectComboBoxEx: the selected item as `selected_path` makes it,
/// cut to the buffer's room (its NUL in it); whether it is a folder or a
/// drive. With nothing selected 0, the W form's buffer left, the A form's
/// emptied.
fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, combo: bool, args: &[u32]) -> u32 {
    let (dialog, room, id) = (args[0], args[2] as i32, args[3]);
    // (The buffer whole, #2375.)
    let out = crate::win32::x64::whole_arg(ctx, args, 1);
    let item = dialog_item(ctx, dialog, id);
    let selected = if item == 0 { -1 } else { send(ctx, memory, item, if combo { CB_GETCURSEL } else { LB_GETCURSEL }, 0, 0) as i32 };
    let holder = list_of(ctx, item);
    let text = (selected >= 0).then(|| ctx.shared.borrow().gui.window(holder).and_then(|w| w.control.items.get(selected as usize).map(item_units))).flatten();
    let Some(text) = text else {
        if !wide && room > 0 && out != 0 {
            let _ = crate::win32::write_cstr_at(memory, out, b"");
        }
        return 0;
    };
    let (path, special) = selected_path(&text);
    if room > 0 && out != 0 {
        let kept = path.len().min(room as usize - 1);
        write_text(memory, out, &path[..kept], wide);
    }
    u32::from(special)
}
