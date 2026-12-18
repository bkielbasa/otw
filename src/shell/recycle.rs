//! The Recycle Bin (#586, the first part of #24): what is deleted from
//! drive C: in the folder window or on the desktop goes to the user's
//! bin, from where it can be put back (Ctrl+Z, or the launcher's "Restore
//! last deleted" and its `bin` listing) until the bin is emptied.
//!
//! The layout is Windows' own since Vista, so a disk moved between OTW
//! and Windows keeps its bin: `C:\$Recycle.Bin\<the user's SID>\`, and for
//! each item two entries with the same six random letters and the
//! original's extension:
//!
//! - `$R3XK9Q2.txt`: the file or folder itself, moved there (renamed, not
//!   copied: deleting is quick whatever the size);
//! - `$I3XK9Q2.txt`: where it was and when, in Windows 10's format
//!   ([`encode`]): version 2, its size, the time as a FILETIME, then the
//!   original path's length and the path (UTF-16). Vista's version 1 (a
//!   fixed 260-character path) is read too.
//!
//! The folder window hides `$Recycle.Bin` at the root of drive C:, as
//! Explorer hides protected system folders.
//!
//! Pure functions first (the `$I` format, naming, totals, the words);
//! the shell's side (`impl Shell`) is below.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::volume::{from_guest, join, Volume, VolPath};
use super::Shell;

/// The bin's folder at the root of drive C:.
pub const BIN: &str = "$Recycle.Bin";
/// 100-nanosecond intervals from 1601 to 1970, for FILETIMEs.
const EPOCH_1601_US: i64 = 11_644_473_600_000_000;

/// What an `$I` file says: where the item was, its size, when it was
/// deleted (a FILETIME, UTC).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub original: String,
    pub size: u64,
    pub deleted: i64,
}

/// An `$I` file in Windows 10's format (version 2).
pub fn encode(info: &Info) -> Vec<u8> {
    let path: Vec<u16> = info.original.encode_utf16().chain(core::iter::once(0)).collect();
    let mut out = Vec::with_capacity(28 + path.len() * 2);
    out.extend(2u64.to_le_bytes());
    out.extend(info.size.to_le_bytes());
    out.extend(info.deleted.to_le_bytes());
    out.extend((path.len() as u32).to_le_bytes());
    for unit in path {
        out.extend(unit.to_le_bytes());
    }
    out
}

/// An `$I` file of version 2 (Windows 10 and later) or 1 (Vista to 8.1).
pub fn decode(bytes: &[u8]) -> Option<Info> {
    let u64_at = |at: usize| bytes.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let version = u64_at(0)?;
    let size = u64_at(8)?;
    let deleted = u64_at(16)? as i64;
    let units: &[u8] = match version {
        1 => bytes.get(24..24 + 520)?,
        2 => {
            let count = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
            bytes.get(28..28 + count.checked_mul(2)?)?
        }
        _ => return None,
    };
    let path: Vec<u16> = units.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    let original = String::from_utf16(&path).ok()?;
    (!original.is_empty()).then_some(Info { original, size, deleted })
}

/// A time as a FILETIME, from microseconds since 1970.
pub fn filetime(unix_us: i64) -> i64 {
    (unix_us + EPOCH_1601_US) * 10
}

/// The extension a name keeps in the bin (`.txt`, or none).
fn extension_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(at) if at > 0 => &name[at..],
        _ => "",
    }
}

/// An item's key in the bin, from `seed` (any number): six letters and
/// digits, then the original's extension. `taken` says whether a key is
/// in use already (another seed is tried).
pub fn key_for(mut seed: u64, name: &str, taken: &dyn Fn(&str) -> bool) -> String {
    const ALPHABET: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    loop {
        // xorshift: six letters that look random, as Windows' do.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let mut n = seed;
        let mut key = String::new();
        for _ in 0..6 {
            key.push(ALPHABET[(n % 36) as usize] as char);
            n /= 36;
        }
        key.push_str(extension_of(name));
        if !taken(&key) {
            return key;
        }
    }
}

/// One item in the bin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// What follows `$I` and `$R` in its two names (`3XK9Q2.txt`).
    pub key: String,
    /// Where it was (`C:\Users\ann\Documents\report.txt`).
    pub original: String,
    pub size: u64,
    /// When it was deleted (a FILETIME).
    pub deleted: i64,
    pub dir: bool,
}

impl Item {
    /// Its name as it was (`report.txt`).
    pub fn name(&self) -> &str {
        self.original.rsplit('\\').next().unwrap_or(&self.original)
    }

    /// The folder it was in (`C:\Users\ann\Documents`).
    pub fn folder(&self) -> &str {
        match self.original.rfind('\\') {
            Some(0) | None => "",
            Some(2) if self.original.as_bytes().get(1) == Some(&b':') => &self.original[..3],
            Some(at) => &self.original[..at],
        }
    }
}

/// The items of a bin folder from its listing (name, whether a folder)
/// and a way to read its `$I` files: each `$R` with its `$I`, newest
/// first. An `$R` without its `$I` (or the other way round) is skipped,
/// as Explorer skips it.
pub fn items(listing: &[(String, bool)], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<Item> {
    let mut out: Vec<Item> = listing
        .iter()
        .filter_map(|(name, _)| {
            let key = name.strip_prefix("$I")?;
            let (_, dir) = listing.iter().find(|(n, _)| n.len() > 2 && n[..2].eq_ignore_ascii_case("$R") && n[2..].eq_ignore_ascii_case(key))?;
            let info = decode(&read(name)?)?;
            Some(Item { key: key.to_string(), original: info.original, size: info.size, deleted: info.deleted, dir: *dir })
        })
        .collect();
    out.sort_by(|a, b| b.deleted.cmp(&a.deleted).then_with(|| crate::win32::collate::compare(&a.original, &b.original)));
    out
}

/// How many items, and their size together.
pub fn totals(items: &[Item]) -> (usize, u64) {
    (items.len(), items.iter().map(|i| i.size).sum())
}

/// "1 item", "12 items".
pub fn count_text(n: usize) -> String {
    format!("{n} item{}", if n == 1 { "" } else { "s" })
}

/// A size as Explorer writes it: "0 bytes", "512 bytes", "3.4 KB",
/// "12 MB", "1.5 GB" (1 KB = 1024 bytes; three figures at most).
pub fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    let text = if value < 10.0 { format!("{:.1}", (value * 10.0).floor() / 10.0) } else { format!("{}", value.floor() as u64) };
    format!("{} {}", text.trim_end_matches(".0"), units[unit])
}

/// "12 items (3.4 MB)", or "Empty".
pub fn summary(items: &[Item]) -> String {
    let (n, size) = totals(items);
    if n == 0 {
        String::from("Empty")
    } else {
        format!("{}, {}", count_text(n), size_text(size))
    }
}

/// How long ago something was deleted, from FILETIMEs.
pub fn ago_text(deleted: i64, now: i64) -> String {
    let minutes = (now - deleted).max(0) / 10_000_000 / 60;
    let plural = |n: i64, word: &str| format!("{n} {word}{} ago", if n == 1 { "" } else { "s" });
    match minutes {
        0 => String::from("just now"),
        1..=59 => plural(minutes, "minute"),
        60..=1439 => plural(minutes / 60, "hour"),
        1440..=2879 => String::from("yesterday"),
        2880..=43199 => plural(minutes / 1440, "day"),
        _ => plural(minutes / 43200, "month"),
    }
}

/// The name an item goes back under in a folder where `exists` says
/// which names are taken: its own, else `report (2).txt`, as Explorer
/// names a second copy.
pub fn restore_name(name: &str, exists: &dyn Fn(&str) -> bool) -> String {
    if !exists(name) {
        return name.to_string();
    }
    let ext = extension_of(name);
    let stem = &name[..name.len() - ext.len()];
    (2..).map(|n| format!("{stem} ({n}){ext}")).find(|candidate| !exists(candidate)).unwrap()
}

/// Whether a path can go to the bin: on drive C:, not a drive's root, not
/// the bin or anything in it.
pub fn recyclable(path: &[String]) -> bool {
    let other = path.first().is_some_and(|first| first.len() == 2 && first.ends_with(':'));
    !other && !Volume::is_root(path) && !path[0].eq_ignore_ascii_case(BIN)
}

/// A folder's entries as the folder window shows them: without the bin
/// at the root of drive C: (a protected system folder, as in Explorer).
pub fn shown(path: &[String], mut entries: Vec<super::volume::Entry>) -> Vec<super::volume::Entry> {
    if path.is_empty() {
        entries.retain(|e| !e.name.eq_ignore_ascii_case(BIN));
    }
    entries
}

/// The total size of a file, or of a folder and everything in it.
fn size_of(volume: &Volume, path: &[String]) -> u64 {
    let Some(entry) = volume.entry(path) else { return 0 };
    if !entry.is_dir {
        return entry.size;
    }
    volume.list(path).unwrap_or_default().iter().map(|e| if e.is_dir { size_of(volume, &join(path, &e.name)) } else { e.size }).sum()
}

// ── The shell's side ─────────────────────────────────────────────────────

/// The bin's state in the shell: what the last delete put there (what
/// Ctrl+Z puts back), and a counter for keys.
#[derive(Default)]
pub struct State {
    pub last: Vec<String>,
    seed: u64,
}

impl Shell {
    /// The user's bin folder: `$Recycle.Bin\<SID>` on drive C:.
    pub fn bin_dir(&self) -> VolPath {
        let token = self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy);
        vec![BIN.to_string(), token.user.sid.to_string()]
    }

    /// What is in the user's bin, newest first.
    pub fn bin_items(&self) -> Vec<Item> {
        let Some(volume) = &self.volume else { return Vec::new() };
        let dir = self.bin_dir();
        let listing: Vec<(String, bool)> = volume.list(&dir).unwrap_or_default().into_iter().map(|e| (e.name, e.is_dir)).collect();
        items(&listing, &|name| volume.read(&join(&dir, name)).ok())
    }

    /// Whether deleting `path` puts it in the bin (else it is gone for
    /// good: another drive, or a disk image).
    pub(super) fn goes_to_bin(&self, path: &[String]) -> bool {
        self.volume.as_ref().is_some_and(Volume::writable) && recyclable(path)
    }

    /// Move `path` to the bin: its `$I` written first, then it moves (a
    /// rename on the same drive). Its key, for Ctrl+Z.
    pub(super) fn recycle(&mut self, path: &[String]) -> Result<String, String> {
        let volume = self.volume.clone().ok_or("There is no drive.")?;
        if !self.goes_to_bin(path) {
            return Err(String::from("It cannot go to the Recycle Bin."));
        }
        let dir = self.bin_dir();
        if !volume.is_dir(&dir) {
            volume.create_dir(&dir)?;
        }
        let name = path.last().cloned().unwrap_or_default();
        let now = crate::win32::clock::now_us();
        self.bin.seed = self.bin.seed.wrapping_add(now as u64 | 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let names: Vec<String> = volume.list(&dir).unwrap_or_default().into_iter().map(|e| e.name.to_ascii_lowercase()).collect();
        let key = key_for(self.bin.seed, &name, &|k| names.contains(&format!("$r{}", k.to_ascii_lowercase())));
        let original = volume.guest_path(&volume.canonical(path));
        let info = Info { original, size: size_of(&volume, path), deleted: filetime(now) };
        let info_path = join(&dir, &format!("$I{key}"));
        volume.write(&info_path, &encode(&info))?;
        if let Err(error) = volume.move_to(path, &join(&dir, &format!("$R{key}"))) {
            let _ = volume.delete(&info_path);
            return Err(error);
        }
        Ok(key)
    }

    /// Put an item back where it was (its folder made again if it went
    /// too; a name taken there since gets " (2)"). Where it is now.
    pub fn restore_item(&mut self, key: &str) -> Result<VolPath, String> {
        let volume = self.volume.clone().ok_or("There is no drive.")?;
        let item = self.bin_items().into_iter().find(|i| i.key.eq_ignore_ascii_case(key)).ok_or("It is no longer in the Recycle Bin.")?;
        let original = from_guest(&item.original);
        let (name, parent) = original.split_last().ok_or("It has no name.")?;
        if !parent.is_empty() && !volume.is_dir(parent) {
            volume.create_dir(parent)?;
        }
        let names: Vec<String> = volume.list(parent).unwrap_or_default().into_iter().map(|e| e.name.to_ascii_lowercase()).collect();
        let target = join(parent, &restore_name(name, &|n| names.contains(&n.to_ascii_lowercase())));
        let dir = self.bin_dir();
        volume.move_to(&join(&dir, &format!("$R{}", item.key)), &target)?;
        let _ = volume.delete(&join(&dir, &format!("$I{}", item.key)));
        self.bin.last.retain(|k| !k.eq_ignore_ascii_case(key));
        self.refresh();
        Ok(target)
    }

    /// Delete an item in the bin for good.
    pub fn purge_item(&mut self, key: &str) -> Result<(), String> {
        let volume = self.volume.clone().ok_or("There is no drive.")?;
        let dir = self.bin_dir();
        let stored = join(&dir, &format!("$R{key}"));
        if volume.exists(&stored) {
            volume.delete(&stored)?;
        }
        volume.delete(&join(&dir, &format!("$I{key}")))?;
        self.bin.last.retain(|k| !k.eq_ignore_ascii_case(key));
        Ok(())
    }

    /// Empty the bin: how many items went, and their size.
    pub fn empty_bin(&mut self) -> (usize, u64) {
        let items = self.bin_items();
        let gone: Vec<&Item> = items.iter().filter(|i| self.purge_item(&i.key).is_ok()).collect();
        let done = (gone.len(), gone.iter().map(|i| i.size).sum());
        self.bin.last.clear();
        done
    }

    /// Ctrl+Z in the folder window or on the desktop: what the last delete
    /// put in the bin goes back. Whether there was anything.
    pub(super) fn undo_delete(&mut self) -> bool {
        let keys = std::mem::take(&mut self.bin.last);
        let mut restored = Vec::new();
        for key in &keys {
            match self.restore_item(key) {
                Ok(path) => restored.push(path),
                Err(error) => self.message("Undo Delete", &error),
            }
        }
        if let Some(name) = restored.first().and_then(|p| p.last()).cloned() {
            let place = if self.explorer_visible() && self.focus == super::Focus::Explorer { super::Place::Explorer } else { super::Place::Desktop };
            self.select_name(place, &name);
        }
        !keys.is_empty()
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn i_files_are_windows_10s_and_vistas() {
        let info = Info { original: String::from("C:\\Users\\ann\\Documents\\Résumé.txt"), size: 3456, deleted: 133_000_000_000_000_000 };
        let bytes = encode(&info);
        // Version 2, the size, the time, the length with its NUL, the path.
        assert_eq!(&bytes[..8], &2u64.to_le_bytes());
        assert_eq!(&bytes[8..16], &3456u64.to_le_bytes());
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 33 + 1);
        assert_eq!(bytes.len(), 28 + 34 * 2);
        assert_eq!(decode(&bytes), Some(info.clone()));
        // Vista's: a fixed 260-character path.
        let mut vista = Vec::new();
        vista.extend(1u64.to_le_bytes());
        vista.extend(10u64.to_le_bytes());
        vista.extend(5i64.to_le_bytes());
        let mut path: Vec<u8> = "C:\\a.txt".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        path.resize(520, 0);
        vista.extend(path);
        assert_eq!(decode(&vista), Some(Info { original: "C:\\a.txt".into(), size: 10, deleted: 5 }));
        // Cut short, or another version: not an item.
        assert_eq!(decode(&bytes[..40]), None);
        assert_eq!(decode(&[3, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(decode(&[]), None);
    }

    #[test]
    fn keys_are_six_letters_and_the_extension_and_never_taken() {
        let key = key_for(42, "report.final.txt", &|_| false);
        assert_eq!(key.len(), 6 + 4);
        assert!(key.ends_with(".txt") && key[..6].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()), "{key}");
        assert_eq!(key_for(42, "Makefile", &|_| false).len(), 6);
        assert_eq!(key_for(42, ".profile", &|_| false).len(), 6, "a dot file has no extension");
        let other = key_for(42, "report.txt", &|k| k == key);
        assert_ne!(other, key);
    }

    #[test]
    fn items_pair_their_two_files_newest_first() {
        let info = |path: &str, at: i64| encode(&Info { original: path.into(), size: 7, deleted: at });
        let listing: Vec<(String, bool)> = [("$IAAAAAA.txt", false), ("$RAAAAAA.txt", false), ("$IBBBBBB", false), ("$rbbbbbb", true), ("$ICCCCCC.doc", false), ("$RDDDDDD.doc", false), ("desktop.ini", false)]
            .iter()
            .map(|(n, d)| (n.to_string(), *d))
            .collect();
        let read = |name: &str| match name {
            "$IAAAAAA.txt" => Some(info("C:\\a\\old.txt", 1)),
            "$IBBBBBB" => Some(info("C:\\a\\Photos", 2)),
            "$ICCCCCC.doc" => Some(info("C:\\lost.doc", 3)),
            _ => None,
        };
        let found = items(&listing, &read);
        assert_eq!(found.len(), 2, "an $I without its $R, and an $R without its $I, are not items");
        assert_eq!((found[0].name(), found[0].dir, found[0].key.as_str()), ("Photos", true, "BBBBBB"));
        assert_eq!((found[1].name(), found[1].folder()), ("old.txt", "C:\\a"));
        assert_eq!(Item { key: String::new(), original: "C:\\top.txt".into(), size: 0, deleted: 0, dir: false }.folder(), "C:\\");
        assert_eq!(totals(&found), (2, 14));
        assert_eq!(summary(&found), "2 items, 14 bytes");
        assert_eq!(summary(&[]), "Empty");
    }

    #[test]
    fn items_deleted_together_sort_by_name_as_explorer() {
        let listing: Vec<(String, bool)> = ["A", "B", "C", "D"].iter().flat_map(|k| [(format!("$I{k}"), false), (format!("$R{k}"), false)]).collect();
        let read = |name: &str| {
            let original = match name {
                "$IA" => "C:\\Żółw.txt",
                "$IB" => "C:\\zebra.txt",
                "$IC" => "C:\\file10.txt",
                "$ID" => "C:\\ÉCOLE.doc",
                _ => return None,
            };
            Some(encode(&Info { original: original.into(), size: 1, deleted: 5 }))
        };
        let names: Vec<String> = items(&listing, &read).iter().map(|i| i.name().to_string()).collect();
        assert_eq!(names, ["ÉCOLE.doc", "file10.txt", "zebra.txt", "Żółw.txt"]);
    }

    #[test]
    fn sizes_counts_and_times_in_words() {
        assert_eq!(size_text(0), "0 bytes");
        assert_eq!(size_text(1), "1 byte");
        assert_eq!(size_text(1023), "1023 bytes");
        assert_eq!(size_text(1024), "1 KB");
        assert_eq!(size_text(3482), "3.4 KB");
        assert_eq!(size_text(12 * 1024 * 1024 + 5), "12 MB");
        assert_eq!(size_text(1536 * 1024 * 1024), "1.5 GB");
        assert_eq!(size_text(999 * 1024), "999 KB");
        assert_eq!(size_text(1000 * 1024), "0.9 MB");
        assert_eq!(count_text(1), "1 item");
        assert_eq!(count_text(0), "0 items");
        let minute = 600_000_000;
        assert_eq!(ago_text(0, 30_000_000), "just now");
        assert_eq!(ago_text(0, minute), "1 minute ago");
        assert_eq!(ago_text(0, 90 * minute), "1 hour ago");
        assert_eq!(ago_text(0, 25 * 60 * minute), "yesterday");
        assert_eq!(ago_text(0, 3 * 1440 * minute), "3 days ago");
        assert_eq!(ago_text(0, 70 * 1440 * minute), "2 months ago");
        assert_eq!(ago_text(10, 0), "just now", "a clock set back");
        assert_eq!(filetime(0), 116_444_736_000_000_000);
    }

    #[test]
    fn a_name_taken_since_goes_back_as_a_second_copy() {
        let taken = ["report.txt", "report (2).txt", "Photos"];
        let exists = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
        assert_eq!(restore_name("new.txt", &exists), "new.txt");
        assert_eq!(restore_name("REPORT.TXT", &exists), "REPORT (3).TXT");
        assert_eq!(restore_name("photos", &exists), "photos (2)");
    }

    #[test]
    fn only_what_is_on_drive_c_goes_to_the_bin() {
        let path = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert!(recyclable(&path(&["Users", "ann", "a.txt"])));
        assert!(!recyclable(&path(&["D:", "a.txt"])), "another drive: deleted for good");
        assert!(!recyclable(&path(&[])), "the root");
        assert!(!recyclable(&path(&["$RECYCLE.BIN", "S-1-5-21", "$RABCDEF"])));
    }
}
