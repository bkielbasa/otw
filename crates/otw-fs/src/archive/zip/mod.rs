//! ZIP files (PKWARE's APPNOTE): what is common to reading and writing
//! them — entry names (UTF-8 or code page 437), DOS timestamps, and which
//! entry paths are safe to extract on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod read;
pub mod write;

pub use read::{Archive, Entry, EntryReader};
pub use write::{Sink, ZipWriter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipError(pub String);

impl std::fmt::Display for ZipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<std::io::Error> for ZipError {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

pub(crate) fn error<T>(message: impl Into<String>) -> Result<T, ZipError> {
    Err(ZipError(message.into()))
}

pub(crate) const LOCAL_HEADER: u32 = 0x0403_4B50;
pub(crate) const CENTRAL_HEADER: u32 = 0x0201_4B50;
pub(crate) const END_OF_DIRECTORY: u32 = 0x0605_4B50;
pub(crate) const ZIP64_END: u32 = 0x0606_4B50;
pub(crate) const ZIP64_LOCATOR: u32 = 0x0706_4B50;
/// General purpose flags.
pub(crate) const FLAG_ENCRYPTED: u16 = 1;
pub(crate) const FLAG_UTF8: u16 = 1 << 11;
pub(crate) const FLAG_STRONG_ENCRYPTION: u16 = 1 << 6;
/// Extra fields.
pub(crate) const EXTRA_ZIP64: u16 = 0x0001;
pub(crate) const EXTRA_NTFS: u16 = 0x000A;
pub(crate) const EXTRA_TIMESTAMP: u16 = 0x5455;
pub(crate) const EXTRA_UNICODE_PATH: u16 = 0x7075;

pub const STORED: u16 = 0;
pub const DEFLATED: u16 = 8;

/// What a compression method is called (for "not supported" messages).
pub fn method_name(method: u16) -> String {
    match method {
        0 => "Stored".into(),
        1 => "Shrunk".into(),
        2..=5 => "Reduced".into(),
        6 => "Imploded".into(),
        8 => "Deflate".into(),
        9 => "Deflate64".into(),
        12 => "BZip2".into(),
        14 => "LZMA".into(),
        93 => "Zstandard".into(),
        95 => "XZ".into(),
        98 => "PPMd".into(),
        99 => "AES-encrypted".into(),
        other => format!("method {other}"),
    }
}

/// Code page 437's characters 128-255 (the IBM PC's; ZIP names without
/// the UTF-8 flag are in it).
const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù',
    'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
    '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈',
    '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{A0}',
];

/// A name stored in code page 437.
pub fn from_cp437(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| if b < 128 { b as char } else { CP437_HIGH[b as usize - 128] }).collect()
}

/// A name in code page 437, when every character has a place in it.
pub fn to_cp437(name: &str) -> Option<Vec<u8>> {
    name.chars()
        .map(|c| if (c as u32) < 128 { Some(c as u8) } else { CP437_HIGH.iter().position(|&h| h == c).map(|i| i as u8 + 128) })
        .collect()
}

/// An entry's name: UTF-8 when the flag says so, code page 437 otherwise.
pub fn decode_name(bytes: &[u8], flags: u16) -> String {
    if flags & FLAG_UTF8 != 0 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        from_cp437(bytes)
    }
}

/// An entry's name, knowing the system that made the archive (the
/// central directory's "made by" high byte): Unix and macOS tools (Info-ZIP
/// on Linux among them) write UTF-8 names without the flag, so there a name
/// that is valid UTF-8 is read as UTF-8; DOS, Windows (NTFS) and OS/2
/// archives' names are code page 437.
pub fn decode_name_from(bytes: &[u8], flags: u16, host: u8) -> String {
    const DOS: u8 = 0;
    const OS2: u8 = 6;
    const NTFS: u8 = 10;
    const VFAT: u8 = 14;
    if flags & FLAG_UTF8 == 0 && !matches!(host, DOS | OS2 | NTFS | VFAT) {
        if let Ok(name) = std::str::from_utf8(bytes) {
            return name.to_string();
        }
    }
    decode_name(bytes, flags)
}

// ── Time ───────────────────────────────────────────────────────────────────

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of days since 1970-01-01: (year, month 1-12, day).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// A Unix time as an MS-DOS date and time (date << 16 | time), to two
/// seconds; before 1980 is 1980-01-01, after 2107 the last DOS day.
pub fn dos_time(unix: u64) -> u32 {
    let unix = unix as i64;
    let days = unix.div_euclid(86_400);
    let seconds = unix.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    if year < 1980 {
        return (1 << 5 | 1) << 16;
    }
    if year > 2107 {
        return ((127 << 9 | 12 << 5 | 31) << 16) | (23 << 11 | 59 << 5 | 29);
    }
    let date = ((year - 1980) << 9 | month << 5 | day) as u32;
    let time = ((seconds / 3600) << 11 | (seconds % 3600 / 60) << 5 | (seconds % 60) / 2) as u32;
    date << 16 | time
}

/// An MS-DOS date and time (date << 16 | time) as a Unix time.
pub fn unix_time(dos: u32) -> u64 {
    let (date, time) = (dos >> 16, dos & 0xFFFF);
    let year = 1980 + (date >> 9) as i64;
    let month = ((date >> 5) & 15).clamp(1, 12) as i64;
    let day = (date & 31).max(1) as i64;
    let seconds = ((time >> 11) as i64) * 3600 + ((time >> 5) & 63) as i64 * 60 + (time & 31) as i64 * 2;
    (days_from_civil(year, month, day) * 86_400 + seconds).max(0) as u64
}

/// A Windows FILETIME (100 ns since 1601) as a Unix time.
pub fn filetime_to_unix(filetime: u64) -> u64 {
    (filetime / 10_000_000).saturating_sub(11_644_473_600)
}

// ── Safe paths ─────────────────────────────────────────────────────────────

/// Why an entry's path cannot be extracted (a "zip slip": out of the
/// destination, or a name Windows cannot have).
fn unsafe_path(name: &str, why: &str) -> Result<Vec<String>, String> {
    Err(format!("{name}: {why}"))
}

/// The components of an entry's path, if it is safe to extract: inside the
/// destination (no `..`, not absolute, no drive letter) and each a name
/// Windows allows. Backslashes count as separators, as Windows' own tools
/// read them; `.` components are dropped.
pub fn safe_path(name: &str) -> Result<Vec<String>, String> {
    let path = name.replace('\\', "/");
    if path.starts_with('/') {
        return unsafe_path(name, "the path is absolute");
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => continue,
            ".." => return unsafe_path(name, "the path leads out of the folder (..)"),
            part => {
                if part.len() >= 2 && part.as_bytes()[1] == b':' && parts.is_empty() {
                    return unsafe_path(name, "the path names a drive");
                }
                if let Some(c) = part.chars().find(|&c| "<>:\"|?*".contains(c) || (c as u32) < 32) {
                    return unsafe_path(name, &format!("a name cannot contain {c:?} on Windows"));
                }
                if part.ends_with('.') || part.ends_with(' ') {
                    return unsafe_path(name, "a name cannot end with a dot or a space on Windows");
                }
                let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
                let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                    || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9'));
                if reserved {
                    return unsafe_path(name, "the name is reserved for a device on Windows");
                }
                parts.push(part.to_string());
            }
        }
    }
    if parts.is_empty() {
        return unsafe_path(name, "the name is empty");
    }
    Ok(parts)
}

// ── A listing, for browsing an archive as a folder ─────────────────────────

/// One thing in a folder of an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// The entry (None for a folder only implied by the paths in it).
    pub entry: Option<usize>,
}

/// An archive's entries as folders and files. Folders that entries'
/// paths imply are there without entries of their own; names match
/// without regard to case, as on Windows. Unsafe paths are left out
/// (`skipped`).
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// (path, is_dir, size, entry), by path.
    items: Vec<(Vec<String>, bool, u64, Option<usize>)>,
    /// Item by its path in lower case.
    index: std::collections::HashMap<String, usize>,
    pub skipped: Vec<String>,
}

fn key(path: &[String]) -> String {
    path.join("/").to_lowercase()
}

fn same(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn starts_with(path: &[String], prefix: &[String]) -> bool {
    path.len() >= prefix.len() && same(&path[..prefix.len()], prefix)
}

impl Listing {
    pub fn new(entries: &[Entry]) -> Self {
        let mut listing = Self::default();
        for (index, entry) in entries.iter().enumerate() {
            // A symbolic link is neither listed nor extracted.
            if entry.symlink() {
                listing.skipped.push(format!("{}: it is a symbolic link", entry.name));
                continue;
            }
            let path = match safe_path(&entry.name) {
                Ok(path) => path,
                Err(why) => {
                    listing.skipped.push(why);
                    continue;
                }
            };
            for depth in 1..path.len() {
                listing.add(&path[..depth], true, 0, None);
            }
            listing.add(&path, entry.is_dir, entry.size, Some(index));
        }
        listing
    }

    fn add(&mut self, path: &[String], is_dir: bool, size: u64, entry: Option<usize>) {
        if let Some(item) = self.index.get(&key(path)).map(|&i| &mut self.items[i]) {
            // A folder's own entry, after files in it named it.
            if is_dir && item.1 && item.3.is_none() {
                item.3 = entry;
            } else if !is_dir && !item.1 {
                // The same file twice: the later one wins, as unzip does.
                item.2 = size;
                item.3 = entry;
            }
            return;
        }
        self.index.insert(key(path), self.items.len());
        self.items.push((path.to_vec(), is_dir, size, entry));
    }

    /// Whether `path` is a folder of the archive (the root is).
    pub fn is_dir(&self, path: &[String]) -> bool {
        path.is_empty() || self.index.get(&key(path)).is_some_and(|&i| self.items[i].1)
    }

    /// What a folder holds: folders first, then files, each by name.
    pub fn list(&self, dir: &[String]) -> Vec<Item> {
        let mut out: Vec<Item> = self
            .items
            .iter()
            .filter(|item| item.0.len() == dir.len() + 1 && starts_with(&item.0, dir))
            .map(|item| Item { name: item.0[dir.len()].clone(), is_dir: item.1, size: item.2, entry: item.3 })
            .collect();
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
        out
    }

    /// Everything at or under `path`: (path, is_dir, entry).
    pub fn under(&self, path: &[String]) -> Vec<(Vec<String>, bool, Option<usize>)> {
        self.items.iter().filter(|item| starts_with(&item.0, path)).map(|item| (item.0.clone(), item.1, item.3)).collect()
    }

    /// Every file and folder: (path, is_dir, entry).
    pub fn all(&self) -> Vec<(Vec<String>, bool, Option<usize>)> {
        self.under(&[])
    }

    /// The size of the files at or under `path`.
    pub fn size_under(&self, path: &[String]) -> u64 {
        self.items.iter().filter(|item| !item.1 && starts_with(&item.0, path)).map(|item| item.2).sum()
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
    fn names_decode_by_the_utf8_flag() {
        assert_eq!(decode_name("Zażółć.txt".as_bytes(), FLAG_UTF8), "Zażółć.txt");
        // 0x81 is ü, 0x94 ö in code page 437.
        assert_eq!(decode_name(&[b'M', 0x81, b'l', 0x94], 0), "Mülö");
        assert_eq!(to_cp437("Mülö"), Some(vec![b'M', 0x81, b'l', 0x94]));
        assert_eq!(to_cp437("Zażółć"), None);
        // Info-ZIP on Unix: UTF-8 without the flag.
        assert_eq!(decode_name_from("café".as_bytes(), 0, 3), "café");
        // A Windows-made archive's name is code page 437 whatever it looks like.
        assert_eq!(decode_name_from("café".as_bytes(), 0, 0), "caf├⌐");
        // Not UTF-8 from Unix: code page 437 after all.
        assert_eq!(decode_name_from(&[0x81], 0, 3), "ü");
    }

    #[test]
    fn dos_times_round_trip_to_two_seconds() {
        // 2024-02-29 13:45:58 UTC.
        let unix = days_from_civil(2024, 2, 29) as u64 * 86_400 + 13 * 3600 + 45 * 60 + 58;
        let dos = dos_time(unix);
        assert_eq!(dos >> 16, (44 << 9) | (2 << 5) | 29);
        assert_eq!(dos & 0xFFFF, (13 << 11) | (45 << 5) | 29);
        assert_eq!(unix_time(dos), unix);
        assert_eq!(unix_time(dos_time(unix + 1)), unix);
        // Before 1980: the first DOS day.
        assert_eq!(dos_time(0), (1 << 5 | 1) << 16);
        assert_eq!(unix_time(dos_time(0)), 315_532_800);
        assert_eq!(filetime_to_unix(116_444_736_000_000_000 + 10_000_000), 1);
    }

    #[test]
    fn unsafe_paths_are_refused() {
        assert_eq!(safe_path("a/b/c.txt").unwrap(), ["a", "b", "c.txt"]);
        assert_eq!(safe_path("./a//b/").unwrap(), ["a", "b"]);
        assert_eq!(safe_path("dir\\file.txt").unwrap(), ["dir", "file.txt"]);
        for bad in [
            "../evil.txt",
            "a/../../evil.txt",
            "a\\..\\evil",
            "/etc/passwd",
            "\\Windows\\evil.dll",
            "C:/Windows/evil.dll",
            "C:evil.dll",
            "a/b:stream",
            "what?.txt",
            "pipe|name",
            "tab\tname",
            "trailing.",
            "trailing ",
            "CON",
            "aux.txt",
            "dir/LPT1.log",
            "com9",
            "",
            "/",
            "./",
        ] {
            assert!(safe_path(bad).is_err(), "{bad:?} should be refused");
        }
        // Names that only look like devices are fine.
        assert!(safe_path("CONSOLE.txt").is_ok());
        assert!(safe_path("COM0").is_ok());
        assert!(safe_path("LPT10").is_ok());
    }

    fn entry(name: &str, size: u64) -> Entry {
        Entry { name: name.into(), is_dir: name.ends_with('/'), size, ..Entry::default() }
    }

    #[test]
    fn a_listing_has_implied_folders_and_skips_unsafe_paths() {
        let entries = [entry("docs/readme.txt", 10), entry("docs/img/a.png", 20), entry("top.txt", 5), entry("Docs/", 0), entry("../evil", 1), entry("empty/", 0)];
        let listing = Listing::new(&entries);
        let root = listing.list(&[]);
        let names: Vec<&str> = root.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["docs", "empty", "top.txt"]);
        assert!(root[0].is_dir && root[0].entry == Some(3), "the folder's own entry is found");
        let docs = listing.list(&["DOCS".to_string()]);
        assert_eq!(docs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["img", "readme.txt"]);
        assert!(listing.is_dir(&["docs".to_string(), "img".to_string()]));
        assert!(!listing.is_dir(&["top.txt".to_string()]));
        assert_eq!(listing.size_under(&["docs".to_string()]), 30);
        assert_eq!(listing.under(&["docs".to_string()]).len(), 4);
        assert_eq!(listing.skipped.len(), 1);
    }

    /// #2442: a symbolic link (a Unix mode of type S_IFLNK in the
    /// external attributes) is neither listed nor extracted, whatever it
    /// points at; a file and a folder with Unix modes are.
    #[test]
    fn a_symbolic_link_is_left_out_of_a_listing_and_said() {
        let mode = |name: &str, mode: u32| Entry { external_attributes: mode << 16, ..entry(name, 11) };
        let entries = [mode("bin/tool", 0o100755), mode("bin/link", 0o120777), mode("escape", 0o120777), mode("lib/", 0o040755), entry("dos.txt", 3)];
        assert_eq!(entries.iter().map(Entry::symlink).collect::<Vec<_>>(), [false, true, true, false, false]);
        let listing = Listing::new(&entries);
        assert_eq!(listing.list(&[]).iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["bin", "lib", "dos.txt"]);
        assert_eq!(listing.list(&["bin".to_string()]).iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["tool"]);
        assert_eq!(listing.skipped, ["bin/link: it is a symbolic link", "escape: it is a symbolic link"]);
        assert!(listing.all().iter().all(|(path, _, _)| path.last().is_some_and(|n| n != "link" && n != "escape")));
    }
}
