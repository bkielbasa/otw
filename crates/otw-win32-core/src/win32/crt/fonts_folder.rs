//! C:\WINDOWS\Fonts on a host (#2146): the folder itself, and what a
//! listing of it holds.
//!
//! On bare metal the folder is drive C:'s own, holding OTW's fonts. On a
//! host (the runner, the tests) OTW's fonts are `fonts/` beside the
//! sources, and the drive's folder only shows them: opening
//! `C:\WINDOWS\Fonts\NAME` finds the file (`translate`). The folder
//! itself was not there, and listing it found nothing, so a program that
//! looks for its fonts there found none: GIMP 3's fontconfig checks the
//! folder (GetFileAttributesEx "C:/WINDOWS/fonts": not there) and lists
//! it (_findfirst), so Pango had no font and every piece of GTK text was
//! a row of empty boxes. Now the folder is there (made on the drive when
//! a path names it or something in it) and a listing of it holds OTW's
//! fonts as well as the drive's own files, a file of the drive's own with
//! the same name in their place.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const FOLDER: &str = "C:\\WINDOWS\\FONTS";

/// Whether `guest` (a full path, `/` or `\`, any case, `\\?\` or not)
/// is the fonts folder itself or a path inside it.
pub(super) fn in_or_is_fonts_folder(guest: &[u8]) -> bool {
    let text = String::from_utf8_lossy(guest).replace('/', "\\").to_ascii_uppercase();
    let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
    text.strip_prefix(FOLDER).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

/// Whether OTW shows its fonts in the folder (not with OTW_NO_HOST_FONTS).
fn shows_fonts() -> bool {
    std::env::var_os("OTW_NO_HOST_FONTS").is_none()
}

/// Make the drive's fonts folder when `guest` names it or something in
/// it and it is not there: `root` is drive C:'s folder.
pub(super) fn make_fonts_folder(root: &std::path::Path, guest: &[u8]) {
    if !shows_fonts() || !in_or_is_fonts_folder(guest) {
        return;
    }
    let windows = super::windows_folder(root);
    let folder = spelled(&windows, "FONTS");
    if !folder.exists() {
        let _ = std::fs::create_dir_all(&folder);
    }
}

/// `name` in `folder` as the folder spells it (any case), or as given.
fn spelled(folder: &std::path::Path, name: &str) -> PathBuf {
    let found = std::fs::read_dir(folder)
        .ok()
        .and_then(|entries| entries.filter_map(Result::ok).map(|e| e.file_name()).find(|n| n.to_string_lossy().eq_ignore_ascii_case(name)));
    folder.join(found.map_or_else(|| name.into(), |n| n.to_string_lossy().into_owned()))
}

/// OTW's fonts as entries of the fonts folder (`host_dir`) a search of
/// `pattern` finds: those the drive has no file of its own for, added to
/// `entries` (the drive's own).
pub fn add_shown_fonts(dir: &[u8], host_dir: &std::path::Path, pattern: &[u8], entries: &mut Vec<(Vec<u8>, std::fs::Metadata)>) {
    if !shows_fonts() {
        return;
    }
    // (The folder itself, not one inside it.)
    let text = String::from_utf8_lossy(dir).replace('/', "\\").to_ascii_uppercase();
    if text.trim_start_matches("\\\\?\\").trim_end_matches('\\') != FOLDER {
        return;
    }
    let db = crate::win32::fonts::db();
    // (A removed font's file keeps its number: #2475.)
    let mut shown: Vec<(Vec<u8>, std::fs::Metadata)> = db
        .files
        .iter()
        .enumerate()
        .filter(|(i, f)| f.embedded.is_none() && db.has_file(*i))
        .map(|(_, f)| f)
        .filter(|f| !entries.iter().any(|(name, _)| otw_fs::filesystem::same_name(&String::from_utf8_lossy(name), &f.guest_name)))
        .filter_map(|f| Some((f.guest_name.as_bytes().to_vec(), std::fs::metadata(&f.path).ok()?)))
        .collect();
    crate::win32::fileattr::retain_found(host_dir, pattern, &mut shown);
    entries.append(&mut shown);
}
