//! A list box's LB_DIR and LB_ADDFILE (a combo box's CB_DIR is its list's
//! LB_DIR), as Windows Server 2022 and 2025 give them, 32- and 64-bit
//! alike (#1566, `scripts/windows-oracle/lbdir1566.c`, runs 51287532570
//! and 51288190515). The names come from the program's own
//! FindFirstFileW and FindNextFileW, so they are what the program finds
//! there itself: its drives, their attributes and the names' case.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};

pub(super) const DDL_HIDDEN: u32 = 0x0002;
pub(super) const DDL_SYSTEM: u32 = 0x0004;
pub(super) const DDL_DIRECTORY: u32 = 0x0010;
pub(super) const DDL_DRIVES: u32 = 0x4000;
pub(super) const DDL_EXCLUSIVE: u32 = 0x8000;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// The attributes a name is listed for only when asked: hidden, system,
/// directory.
const ASKED: u32 = DDL_HIDDEN | DDL_SYSTEM | DDL_DIRECTORY;
/// WIN32_FIND_DATAW: its name at 44, 260 units.
const FIND_DATA_W: u32 = 44 + 2 * (260 + 14);
const ERROR_NO_WILDCARD: u32 = 1417;

/// A KERNEL32 call, as the program would make it (a 64-bit program's as
/// a 64-bit call).
pub(super) fn kernel32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), memory.ptr_size() == 8);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).map_or(0, |o| o.value)
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

pub(super) fn set_last_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// UTF-16 text in a scratch buffer, NUL-terminated (free it).
pub(super) fn scratch_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16]) -> u32 {
    let va = user::scratch(ctx, (units.len() as u32 + 1) * 2);
    if va != 0 {
        crate::win32::unicode::write_wide(memory, va, units, true);
    }
    va
}

/// A file or folder found: its attributes and name.
pub(super) struct Found {
    pub(super) attributes: u32,
    pub(super) name: Vec<u16>,
}

impl Found {
    pub(super) fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    /// Its text in a list: a folder's in brackets (`[SubDir]`, `[..]`).
    fn text(&self) -> Vec<u16> {
        if self.is_dir() {
            [&[u16::from(b'[')][..], &self.name, &[u16::from(b']')]].concat()
        } else {
            self.name.clone()
        }
    }
}

/// What FindFirstFileW and FindNextFileW find for `pattern`, in their
/// order; else FindFirstFileW's error (its last error stays).
pub(super) fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, pattern: &[u16]) -> Result<Vec<Found>, u32> {
    let path = scratch_wide(ctx, memory, pattern);
    let data = user::scratch(ctx, FIND_DATA_W);
    if path == 0 || data == 0 {
        user::free_scratch(ctx, path);
        user::free_scratch(ctx, data);
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    let handle = kernel32(ctx, memory, "FindFirstFileW", &[path, data]);
    let found = if handle == u32::MAX || handle == 0 {
        Err(last_error(ctx))
    } else {
        let mut out = Vec::new();
        loop {
            let attributes = memory.read_u32(data).unwrap_or(0);
            let bytes = memory.read_bytes(data + 44, 520).unwrap_or_default();
            let name: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            out.push(Found { attributes, name });
            if kernel32(ctx, memory, "FindNextFileW", &[handle, data]) == 0 {
                break;
            }
        }
        // (FindClose keeps FindNextFileW's ERROR_NO_MORE_FILES, as the
        // last error LB_DIR leaves.)
        let error = last_error(ctx);
        kernel32(ctx, memory, "FindClose", &[handle]);
        set_last_error(ctx, error);
        Ok(out)
    };
    user::free_scratch(ctx, path);
    user::free_scratch(ctx, data);
    found
}

/// Whether LB_DIR lists a name of `attributes` for the DDL_* flags
/// `mask`: hidden, system and directory names only when the flags ask
/// for each of those they have; with DDL_EXCLUSIVE only names with one of
/// the attributes asked for (DDL_READWRITE alone lists none). The
/// read-only and archive bits list nothing more without DDL_EXCLUSIVE.
pub(super) fn listed(attributes: u32, mask: u32) -> bool {
    if attributes & ASKED & !mask != 0 {
        return false;
    }
    mask & DDL_EXCLUSIVE == 0 || attributes & mask & 0x37 != 0
}

/// The drives as LB_DIR lists them: `[-c-]`, in small letters, A: to Z:.
pub(super) fn drive_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<Vec<u16>> {
    let mask = kernel32(ctx, memory, "GetLogicalDrives", &[]);
    (0..26u8).filter(|bit| mask & 1 << bit != 0).map(|bit| "[-x-]".bytes().map(|b| u16::from(if b == b'x' { b'a' + bit } else { b })).collect()).collect()
}

/// A list item of a found name: its UTF-16 text, and as ANSI each
/// character the code page lacks as its best fit, as an ANSI program
/// reads a name from Windows' list (`z\xf3lw.dat` for `żółw.dat`).
fn name_item(units: Vec<u16>) -> (Vec<u8>, u32, Vec<u16>) {
    let ansi = crate::win32::unicode::fit_per_unit(&units);
    let wide = if crate::win32::unicode::ansi_to_wide(&ansi) == units { Vec::new() } else { units };
    (ansi, 0, wide)
}

fn sorted(ctx: &ApiContext, hwnd: u32) -> bool {
    window_style(ctx, hwnd) & 0x2 != 0 // LBS_SORT (a combo's list has it for CBS_SORT)
}

fn count(ctx: &ApiContext, hwnd: u32) -> usize {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.items.len())
}

/// What to put in a list from a folder.
#[derive(Clone, Copy)]
pub(super) enum Pass {
    /// LB_DIR's: the names `mask` lists.
    Names(u32),
    /// DlgDirList's second: the folders only, hidden and system ones as
    /// `mask` asks.
    Folders(u32),
}

/// Add what `pattern` finds to the list `hwnd` as `pass` picks (where
/// they sort in an LBS_SORT list, else in the order found; never `.`).
/// The error, when nothing was found.
pub(super) fn add_found(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, pattern: &[u16], pass: Pass) -> Result<(), u32> {
    let found = find(ctx, memory, pattern)?;
    let sorted = sorted(ctx, hwnd);
    for entry in found.iter().filter(|e| e.name != [u16::from(b'.')]) {
        let wanted = match pass {
            Pass::Names(mask) => listed(entry.attributes, mask),
            Pass::Folders(mask) => entry.is_dir() && listed(entry.attributes, mask | DDL_DIRECTORY),
        };
        if wanted {
            list_box::add_item(ctx, memory, hwnd, name_item(entry.text()), None, sorted, 0);
        }
    }
    Ok(())
}

/// The drives at the end of the list `hwnd`, sorted or not (as Windows
/// puts them: after `~` an LBS_SORT list had).
pub(super) fn add_drives(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    for text in drive_texts(ctx, memory) {
        list_box::add_item(ctx, memory, hwnd, name_item(text), None, false, 0);
    }
    set_last_error(ctx, 0);
}

/// LB_DIR: the names `path` (with wildcards, or a name) finds that the
/// DDL_* flags `mask` list, as `[name]` for a folder, then with
/// DDL_DRIVES the drives; the box's items stay. It answers the index of
/// the box's last item (LB_ERR for an empty box), whatever it added;
/// the last error FindNextFileW's ERROR_NO_MORE_FILES, FindFirstFileW's
/// when it found nothing, 0 with the drives.
pub(super) fn list_dir(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, mask: u32, path: &[u16]) -> u32 {
    let _ = add_found(ctx, memory, hwnd, path, Pass::Names(mask));
    if mask & DDL_DRIVES != 0 {
        add_drives(ctx, memory, hwnd);
    }
    (count(ctx, hwnd) as i32 - 1) as u32
}

/// LB_ADDFILE: the name of the first file or folder `name` finds (as on
/// the disk, `[name]` for a folder), where it sorts in an LBS_SORT list
/// or at the end; its index. LB_ERR when there is none, with
/// FindFirstFileW's error.
pub(super) fn add_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, name: &[u16]) -> u32 {
    let Ok(found) = find(ctx, memory, name) else { return u32::MAX };
    let Some(entry) = found.first() else { return u32::MAX };
    set_last_error(ctx, 0);
    let sorted = sorted(ctx, hwnd);
    list_box::add_item(ctx, memory, hwnd, name_item(entry.text()), None, sorted, 0).map_or(u32::MAX, |i| i as u32)
}

/// DlgDirList's error for a path without wildcards that is no folder.
pub(super) const NO_WILDCARD: u32 = ERROR_NO_WILDCARD;
