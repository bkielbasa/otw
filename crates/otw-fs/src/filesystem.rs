//! What a drive's file system offers the kernel, whichever it is: FAT32
//! or NTFS, found on a volume by `mount`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};

use crate::fat32::{Fat32Error, Fat32FileSystem, Volume};
use crate::ntfs::{NtfsError, NtfsFileSystem};

/// Whether two file names are one name to Windows, which compares them in
/// any case: of every letter, not only ASCII ("ŻÓŁW.TXT" names
/// "żółw.txt"), a UTF-16 unit at a time as NTFS's upcase table does
/// ([`upcase_unit`]: `ı` and `I`, `ß` and `ẞ` are two names).
pub fn same_name(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if a.is_ascii() && b.is_ascii() {
        return false;
    }
    a.encode_utf16().map(upcase_unit).eq(b.encode_utf16().map(upcase_unit))
}

/// A UTF-16 unit as NTFS's upcase table has it, as measured on Windows
/// (#1587, lbdir1566.c round 5, the `mk` lines: a name whose upcased form
/// is one there already is refused): its capital when that is one unit
/// whose small letter is the unit again (`ÿ` is `Ÿ`, `ａ` `Ａ`, `ⓐ` `Ⓐ`;
/// `ı`, `ſ`, `µ`, `ς`, `ǅ` are their own, and `ß`, whose capital is two
/// letters), but for Georgian's and Cherokee's small letters, whose
/// capitals came to Unicode after the table (`ა`, `ᏸ` are their own). A
/// surrogate is itself: no letter outside the BMP has a capital there.
pub fn upcase_unit(unit: u16) -> u16 {
    if matches!(unit, 0x10D0..=0x10FF | 0x13F8..=0x13FD | 0xAB70..=0xABBF) {
        return unit;
    }
    let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
    let mut upper = c.to_uppercase();
    let (Some(capital), None) = (upper.next(), upper.next()) else { return unit };
    let mut lower = capital.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(back), None) if back == c && (capital as u32) < 0x1_0000 => capital as u16,
        _ => unit,
    }
}

/// The order NTFS lists a folder's names in, as FindFirstFile and
/// NtQueryDirectoryFile give them: the names' UTF-16 units compared a unit
/// at a time, each upcased ([`upcase_unit`]); no locale's collation, so
/// `_` (0x5F) comes after the letters and `B` before `_a` (#1587). Names
/// one to NTFS but not to the host (`a`, `A` on a case-sensitive host)
/// go by their units as they are.
pub fn name_order(a: &str, b: &str) -> core::cmp::Ordering {
    let upper = |s: &str| s.encode_utf16().map(upcase_unit).collect::<alloc::vec::Vec<u16>>();
    upper(a).cmp(&upper(b)).then_with(|| a.encode_utf16().cmp(b.encode_utf16()))
}

/// The characters an 8.3 name may hold besides letters and digits.
const SHORT_EXTRA: &str = "$%'-_@~`!(){}^#&";

/// Whether `name` is an 8.3 name itself (a name of up to eight
/// characters, a dot and up to three, of letters, digits and
/// `$%'-_@~`!(){}^#&`, in any case): NTFS gives it no other.
pub fn fits_short(name: &str) -> bool {
    let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || SHORT_EXTRA.contains(c));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem, ext),
        None => (name, ""),
    };
    !stem.is_empty() && stem.len() <= 8 && ext.len() <= 3 && plain(stem) && plain(ext) && !(name.ends_with('.'))
}

/// A character as an 8.3 name holds it: capitals, a letter with a
/// diacritic its base letter (as a code page's best fit gives it: Ż is
/// Z), a space or a dot none, anything else not allowed `_`.
pub(crate) fn short_char(c: char) -> Option<char> {
    let base = match c.to_lowercase().next().unwrap_or(c) {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ą' | 'ă' | 'ā' => 'a',
        'ć' | 'č' | 'ç' => 'c',
        'ď' | 'đ' => 'd',
        'é' | 'è' | 'ê' | 'ë' | 'ę' | 'ě' | 'ē' => 'e',
        'ğ' => 'g',
        'í' | 'ì' | 'î' | 'ï' | 'ı' | 'ī' => 'i',
        'ł' | 'ľ' | 'ĺ' => 'l',
        'ń' | 'ñ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ő' | 'ō' => 'o',
        'ř' | 'ŕ' => 'r',
        'ś' | 'š' | 'ş' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ú' | 'ù' | 'û' | 'ü' | 'ů' | 'ű' | 'ū' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => c,
    };
    match base {
        ' ' | '.' => None,
        c if c.is_ascii_alphanumeric() || SHORT_EXTRA.contains(c) => Some(c.to_ascii_uppercase()),
        _ => Some('_'),
    }
}

/// What an 8.3 name of the long name `name` is made of: its name's
/// characters and up to three of its extension's, as 8.3 names hold them
/// ([`short_char`]); a name with no extension (or only a leading dot,
/// `.hidden`) is all name.
pub fn short_basis(name: &str) -> (String, String) {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.trim_start_matches('.').is_empty() => (stem, ext),
        _ => (name, ""),
    };
    (stem.chars().filter_map(short_char).collect(), ext.chars().filter_map(short_char).take(3).collect())
}

/// The `n`th 8.3 name of a basis ([`short_basis`]): up to six of its
/// name's characters (fewer as the number grows), `~n`, its extension.
pub fn numbered_short_name(stem: &str, ext: &str, n: u32) -> String {
    let tail = format!("~{n}");
    let keep = 8usize.saturating_sub(tail.len()).min(6);
    let base: String = stem.chars().take(keep).collect();
    if ext.is_empty() { format!("{base}{tail}") } else { format!("{base}{tail}.{ext}") }
}

/// The 8.3 names NTFS gives the names of one folder, in their order:
/// None for a name that is one itself ([`fits_short`]); else up to six
/// characters of its name, `~` and a number, and up to three of its
/// extension (`Zażółć gęślą.txt` is `ZAZOLC~1.TXT`), the number the
/// first not taken, counted in the names' order without case (NTFS
/// counts in the order the files were made, which a drive kept on
/// another file system does not know).
pub fn short_names(names: &[&str]) -> Vec<Option<String>> {
    short_names_beside(names, &[])
}

/// [`short_names`] for a folder whose drive keeps some 8.3 names itself
/// (FAT's, NTFS's DOS names): `kept[i]` is the one the drive keeps for
/// `names[i]` (empty, or missing: none). A kept name other than the long
/// one is the entry's; the others are made as [`short_names`] makes
/// them, around the kept ones.
pub fn short_names_beside(names: &[&str], kept: &[&str]) -> Vec<Option<String>> {
    let kept_of = |i: usize| kept.get(i).copied().filter(|k| !k.is_empty());
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by_cached_key(|&i| names[i].to_lowercase());
    let mut taken: Vec<String> = names.iter().filter(|n| fits_short(n)).map(|n| n.to_ascii_uppercase()).collect();
    taken.extend((0..names.len()).filter_map(kept_of).map(str::to_ascii_uppercase));
    let mut out = vec![None; names.len()];
    for i in order {
        let name = names[i];
        if fits_short(name) {
            continue;
        }
        if let Some(own) = kept_of(i) {
            out[i] = Some(own.to_string());
            continue;
        }
        let (stem, ext) = short_basis(name);
        for n in 1u32.. {
            let alias = numbered_short_name(&stem, &ext, n);
            if !taken.contains(&alias) {
                taken.push(alias.clone());
                out[i] = Some(alias);
                break;
            }
        }
    }
    out
}

/// A file or directory as a drive lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FsEntry {
    pub name: String,
    /// The 8.3 name beside a long one (empty if none).
    pub short_name: String,
    pub directory: bool,
    pub size: u64,
    /// When it was made, last opened and last written: FILETIMEs (100 ns
    /// since 1601, `platform::filetime`; 0: not known), as exact as the
    /// file system keeps them (NTFS: the 100 ns; FAT: 10 ms, a day, 2
    /// seconds).
    pub created: u64,
    pub accessed: u64,
    pub written: u64,
    /// FILE_ATTRIBUTE_* flags as the file system keeps them (FAT's
    /// attribute byte, NTFS's $STANDARD_INFORMATION): read-only, hidden,
    /// system, archive; 0: none kept.
    pub attributes: u32,
    /// The file itself on its volume, whatever name reached it: NTFS's
    /// MFT record, the same for every hard link of a file (#1183). None
    /// where a file has one name only (FAT: its path tells it).
    pub file: Option<u64>,
    /// How many names (hard links) the file has (0: not kept, one).
    pub links: u32,
}

/// What went wrong, as far as a program can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsErrorKind {
    NotFound,
    AlreadyExists,
    DirectoryNotEmpty,
    IsADirectory,
    NotADirectory,
    InvalidName,
    ReadOnly,
    /// A value the file system cannot keep (FAT: a time before 1980;
    /// Windows' ERROR_INVALID_PARAMETER, #784).
    InvalidParameter,
    /// What the file system cannot do at all (FAT: a hard link; Windows'
    /// STATUS_INVALID_DEVICE_REQUEST, #1657).
    Unsupported,
    /// The volume, or something it holds that is not handled.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsError {
    pub kind: FsErrorKind,
    pub message: String,
}

impl FsError {
    /// What programs try and expect to fail (not worth a log line).
    pub fn expected(&self) -> bool {
        !matches!(self.kind, FsErrorKind::Other | FsErrorKind::ReadOnly)
    }
}

impl core::fmt::Display for FsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<Fat32Error> for FsError {
    fn from(error: Fat32Error) -> Self {
        use Fat32Error as E;
        let kind = match &error {
            E::NotFound(_) => FsErrorKind::NotFound,
            E::AlreadyExists(_) => FsErrorKind::AlreadyExists,
            E::DirectoryNotEmpty(_) => FsErrorKind::DirectoryNotEmpty,
            E::IsADirectory(_) => FsErrorKind::IsADirectory,
            E::NotADirectory(_) => FsErrorKind::NotADirectory,
            E::InvalidName(_) => FsErrorKind::InvalidName,
            E::ReadOnly => FsErrorKind::ReadOnly,
            E::TimeOutOfRange(_) => FsErrorKind::InvalidParameter,
            _ => FsErrorKind::Other,
        };
        Self { kind, message: error.to_string() }
    }
}

impl From<NtfsError> for FsError {
    fn from(error: NtfsError) -> Self {
        use NtfsError as E;
        let kind = match &error {
            E::NotFound(_) => FsErrorKind::NotFound,
            E::AlreadyExists(_) => FsErrorKind::AlreadyExists,
            E::DirectoryNotEmpty(_) => FsErrorKind::DirectoryNotEmpty,
            E::IsADirectory(_) => FsErrorKind::IsADirectory,
            E::NotADirectory(_) => FsErrorKind::NotADirectory,
            E::InvalidName(_) => FsErrorKind::InvalidName,
            E::ReadOnly(_) => FsErrorKind::ReadOnly,
            _ => FsErrorKind::Other,
        };
        Self { kind, message: error.to_string() }
    }
}

/// A mounted file system. Paths are within the drive, `/`-separated.
pub trait FileSystem: Send + Sync {
    /// "FAT32" or "NTFS".
    fn kind(&self) -> &'static str;
    fn label(&self) -> String;
    fn writable(&self) -> bool;
    /// Whether a file may have several names (hard links), told apart by
    /// `FsEntry::file`; else a file is its path.
    fn hard_links(&self) -> bool {
        false
    }
    /// A name the file `file` (`FsEntry::file`) has now, whichever of
    /// its hard links (`/folder/name`); None if it has none left.
    fn name_of(&self, _file: u64) -> Option<String> {
        None
    }
    /// Why it is read-only, when it is.
    fn read_only_reason(&self) -> Option<String> {
        None
    }
    fn set_clock(&mut self, clock: fn() -> u64);
    fn list(&self, path: &str) -> Result<Vec<FsEntry>, FsError>;
    /// The entry at `path` (the root: a directory with no name).
    fn info(&self, path: &str) -> Result<FsEntry, FsError>;
    fn read_file(&self, path: &str) -> Result<Vec<u8>, FsError>;
    /// Up to `buffer.len()` bytes of the file at `path` from `offset`:
    /// how many (0 at or past its end). Read whole and cut where a file
    /// system reads no parts.
    fn read_file_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Result<usize, FsError> {
        let data = self.read_file(path)?;
        let start = (offset.min(data.len() as u64)) as usize;
        let n = buffer.len().min(data.len() - start);
        buffer[..n].copy_from_slice(&data[start..start + n]);
        Ok(n)
    }
    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), FsError>;
    fn create_dir(&self, path: &str) -> Result<(), FsError>;
    fn remove(&self, path: &str) -> Result<(), FsError>;
    fn rename(&self, from: &str, to: &str) -> Result<(), FsError>;
    /// Give the file at `from` another name, `to` (a hard link, #1657),
    /// where the file system has them ([`FileSystem::hard_links`]);
    /// `Unsupported` where it has none (FAT).
    fn hard_link(&self, from: &str, _to: &str) -> Result<(), FsError> {
        Err(FsError { kind: FsErrorKind::Unsupported, message: format!("{from}: {} has no hard links", self.kind()) })
    }
    /// Set the entry's times (FILETIMEs: 100 ns since 1601; None leaves
    /// one), as far as the file system keeps them: NTFS to the 100 ns,
    /// FAT as Windows' FAT driver does (the creation time down to 10 ms,
    /// the access date, the write time up to 2 seconds).
    fn set_times(&self, path: &str, _created: Option<u64>, _accessed: Option<u64>, _written: Option<u64>) -> Result<(), FsError> {
        Err(FsError { kind: FsErrorKind::Other, message: format!("setting the times of {path} is not supported on {}", self.kind()) })
    }
    /// Set the entry's read-only, hidden, system and archive attributes
    /// (FILE_ATTRIBUTE_*; the others it has stay), as far as the file
    /// system keeps them.
    fn set_attributes(&self, path: &str, _attributes: u32) -> Result<(), FsError> {
        Err(FsError { kind: FsErrorKind::Other, message: format!("setting the attributes of {path} is not supported on {}", self.kind()) })
    }
}

impl FileSystem for Fat32FileSystem {
    fn kind(&self) -> &'static str {
        "FAT32"
    }

    fn label(&self) -> String {
        self.volume_label().into()
    }

    fn writable(&self) -> bool {
        Fat32FileSystem::writable(self)
    }

    fn set_clock(&mut self, clock: fn() -> u64) {
        Fat32FileSystem::set_clock(self, clock)
    }

    fn list(&self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        Ok(Fat32FileSystem::list(self, path)?
            .into_iter()
            .filter(|e| e.name != "." && e.name != "..")
            .map(fat32_entry)
            .collect())
    }

    fn info(&self, path: &str) -> Result<FsEntry, FsError> {
        let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
        if parts.is_empty() {
            return Ok(FsEntry { directory: true, ..FsEntry::default() });
        }
        Ok(fat32_entry(self.entry(path)?))
    }

    fn read_file(&self, path: &str) -> Result<Vec<u8>, FsError> {
        Ok(Fat32FileSystem::read_file(self, path)?)
    }

    fn read_file_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Result<usize, FsError> {
        Ok(Fat32FileSystem::read_at(self, path, offset, buffer)?)
    }

    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        Ok(Fat32FileSystem::write_file(self, path, data)?)
    }

    fn create_dir(&self, path: &str) -> Result<(), FsError> {
        Ok(Fat32FileSystem::create_dir(self, path)?)
    }

    fn remove(&self, path: &str) -> Result<(), FsError> {
        Ok(Fat32FileSystem::remove(self, path)?)
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), FsError> {
        Ok(Fat32FileSystem::rename(self, from, to)?)
    }

    fn set_times(&self, path: &str, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> Result<(), FsError> {
        Ok(Fat32FileSystem::set_times(self, path, created, accessed, written)?)
    }

    fn set_attributes(&self, path: &str, attributes: u32) -> Result<(), FsError> {
        Ok(Fat32FileSystem::set_attributes(self, path, attributes as u8)?)
    }
}

fn fat32_entry(e: crate::fat32::Fat32Entry) -> FsEntry {
    let (created, accessed, written) = e.file_times();
    FsEntry {
        directory: e.is_directory(),
        size: e.size as u64,
        created,
        accessed,
        written,
        name: e.name,
        short_name: e.short_name,
        attributes: u32::from(e.attributes & crate::fat32::KEPT_ATTRIBUTES),
        file: None,
        links: 1,
    }
}

fn ntfs_entry(e: crate::ntfs::NtfsEntry) -> FsEntry {
    FsEntry {
        directory: e.directory,
        size: e.size,
        created: e.nt_times[0],
        written: e.nt_times[1],
        accessed: e.nt_times[3],
        attributes: e.attributes & crate::ntfs::SETTABLE_ATTRIBUTES,
        name: e.name,
        short_name: e.short_name,
        file: Some(e.record),
        links: u32::from(e.links).max(1),
    }
}

impl FileSystem for NtfsFileSystem {
    fn kind(&self) -> &'static str {
        "NTFS"
    }

    fn label(&self) -> String {
        self.volume_label().into()
    }

    fn writable(&self) -> bool {
        NtfsFileSystem::writable(self)
    }

    fn hard_links(&self) -> bool {
        true
    }

    fn name_of(&self, file: u64) -> Option<String> {
        NtfsFileSystem::name_of(self, file).ok().flatten()
    }

    fn read_only_reason(&self) -> Option<String> {
        NtfsFileSystem::read_only_reason(self).map(Into::into)
    }

    fn set_clock(&mut self, clock: fn() -> u64) {
        NtfsFileSystem::set_clock(self, clock)
    }

    fn list(&self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        Ok(NtfsFileSystem::list(self, path)?.into_iter().map(ntfs_entry).collect())
    }

    fn info(&self, path: &str) -> Result<FsEntry, FsError> {
        Ok(ntfs_entry(self.entry(path)?))
    }

    fn read_file(&self, path: &str) -> Result<Vec<u8>, FsError> {
        Ok(NtfsFileSystem::read_file(self, path)?)
    }

    fn read_file_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Result<usize, FsError> {
        let data = NtfsFileSystem::read_file_at(self, path, offset, buffer.len())?;
        buffer[..data.len()].copy_from_slice(&data);
        Ok(data.len())
    }

    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        Ok(NtfsFileSystem::write_file(self, path, data)?)
    }

    fn create_dir(&self, path: &str) -> Result<(), FsError> {
        Ok(NtfsFileSystem::create_dir(self, path)?)
    }

    fn remove(&self, path: &str) -> Result<(), FsError> {
        Ok(NtfsFileSystem::remove(self, path)?)
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), FsError> {
        Ok(NtfsFileSystem::rename(self, from, to)?)
    }

    fn hard_link(&self, from: &str, to: &str) -> Result<(), FsError> {
        Ok(NtfsFileSystem::hard_link(self, from, to)?)
    }

    fn set_attributes(&self, path: &str, attributes: u32) -> Result<(), FsError> {
        Ok(NtfsFileSystem::set_attributes(self, path, attributes)?)
    }

    fn set_times(&self, path: &str, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> Result<(), FsError> {
        Ok(NtfsFileSystem::set_times(self, path, created, written, accessed)?)
    }
}

/// A partition an MBR lists: its type, first sector and sector count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MbrEntry {
    pub kind: u8,
    pub start: u64,
    pub count: u64,
}

/// MBR partition types: NTFS (and exFAT), extended partitions, a GPT's
/// protective entry.
pub const MBR_NTFS: u8 = 0x07;
pub const MBR_GPT_PROTECTIVE: u8 = 0xee;

pub fn is_extended(kind: u8) -> bool {
    matches!(kind, 0x05 | 0x0f | 0x85)
}

/// The entries of a master (or extended) boot record: none when the
/// sector is not one.
pub fn mbr_entries(sector: &[u8]) -> Vec<MbrEntry> {
    if sector.len() < 512 || sector[510] != 0x55 || sector[511] != 0xaa {
        return Vec::new();
    }
    (0..4)
        .map(|i| {
            let e = &sector[446 + i * 16..462 + i * 16];
            MbrEntry {
                kind: e[4],
                start: u32::from_le_bytes(e[8..12].try_into().unwrap()) as u64,
                count: u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64,
            }
        })
        .filter(|e| e.kind != 0 && e.start != 0 && e.count != 0)
        .collect()
}

/// The file system on a volume: NTFS or FAT32, by its boot sector.
pub fn mount(volume: Arc<dyn Volume>) -> Result<Box<dyn FileSystem>, String> {
    let mut boot = [0u8; 512];
    if volume.size() < 512 {
        return Err("smaller than a boot sector".into());
    }
    volume.read_at(0, &mut boot).map_err(|e| e.to_string())?;
    if crate::ntfs::is_ntfs_boot_sector(&boot) {
        return NtfsFileSystem::from_volume(volume).map(|fs| Box::new(fs) as Box<dyn FileSystem>).map_err(|e| e.to_string());
    }
    Fat32FileSystem::from_volume(volume).map(|fs| Box::new(fs) as Box<dyn FileSystem>).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::fat32::MemoryVolume;
    use alloc::sync::Arc;

    /// NTFS's order and upcase table, as measured on Windows (#1587,
    /// lbdir1566.c round 5; the whole of its lines is replayed by
    /// otw-win32-core's `controls/dir_list_round5_tests.rs`).
    #[test]
    fn names_order_by_their_upcased_units() {
        let mut names = ["_a", "b.dat", "Plain.txt", "a_", "aZ", "[a", "B", "\u{e9}", "\u{c8}", "\u{1f600}", "\u{e000}", "\u{ff41}", "0", " a"];
        names.sort_by(|a, b| name_order(a, b));
        assert_eq!(names, [" a", "0", "aZ", "a_", "B", "b.dat", "Plain.txt", "[a", "_a", "\u{c8}", "\u{e9}", "\u{1f600}", "\u{e000}", "\u{ff41}"]);
        for (unit, upper) in [(0xFF, 0x178), (0xFF41, 0xFF21), (0x24D0, 0x24B6), (0x1C6, 0x1C4), (0x61, 0x41), (0x131, 0x131), (0x17F, 0x17F), (0xB5, 0xB5), (0x3C2, 0x3C2), (0x1C5, 0x1C5), (0xDF, 0xDF), (0x10D0, 0x10D0), (0x13F8, 0x13F8), (0x212A, 0x212A), (0xD801, 0xD801)] {
            assert_eq!(upcase_unit(unit), upper, "{unit:04x}");
        }
        assert!(same_name("\u{17c}\u{f3}\u{142}w.dat", "\u{17b}\u{d3}\u{141}W.DAT"));
        assert!(!same_name("\u{131}x", "Ix") && !same_name("\u{10428}", "\u{10400}") && !same_name("\u{df}", "\u{1e9e}"));
    }

    /// A drive that keeps 8.3 names (FAT's, NTFS's DOS names) has them
    /// taken as they are (#772); the names it keeps none for are made
    /// around them, as `short_names` makes them.
    #[test]
    fn kept_8_3_names_are_the_entries_own() {
        let names = ["Long File Name.txt", "Long File Other.txt", "Program Files", "readme.txt"];
        let kept = ["LONGFI~2.TXT", "", "PROGRA~1", "README.TXT"];
        let short = short_names_beside(&names, &kept);
        let short: Vec<Option<&str>> = short.iter().map(|s| s.as_deref()).collect();
        assert_eq!(short, [Some("LONGFI~2.TXT"), Some("LONGFI~1.TXT"), Some("PROGRA~1"), None]);
        // `short_basis` and `numbered_short_name`, which FAT makes its own
        // with: past ~9 a character gives way.
        assert_eq!(short_basis(".profile settings"), ("PROFILESETTINGS".into(), String::new()));
        assert_eq!(short_basis("archive.tar.gz"), ("ARCHIVETAR".into(), "GZ".into()));
        assert_eq!(numbered_short_name("ARCHIVETAR", "GZ", 12), "ARCHI~12.GZ");
    }

    /// 8.3 names (#748): a name that is one keeps it; a long one gets six
    /// characters, ~N and three of its extension, capitals, diacritics
    /// their base letters, the number counted in the names' order.
    #[test]
    fn long_names_get_8_3_names_numbered_in_order() {
        let names = ["Zażółć gęślą.txt", "notatki.TXT", "a b.txt", "Zażółć inne.txt", "README", "archive.tar.gz", "ab.txt", "x.htmlx"];
        let short = short_names(&names);
        let short: Vec<Option<&str>> = short.iter().map(|s| s.as_deref()).collect();
        assert_eq!(
            short,
            [Some("ZAZOLC~1.TXT"), None, Some("AB~1.TXT"), Some("ZAZOLC~2.TXT"), None, Some("ARCHIV~1.GZ"), None, Some("X~1.HTM")]
        );
        assert!(fits_short("notatki.TXT") && fits_short("README") && fits_short("a$b.c"));
        assert!(!fits_short("a b.txt") && !fits_short("toolongname.txt") && !fits_short("a.b.c") && !fits_short("żaba.txt"));
        // Ten and more of one stem: five characters before ~10.
        let many: Vec<String> = (0..11).map(|i| format!("long name {i:02}.txt")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(short_names(&many)[10].as_deref(), Some("LONGN~11.TXT"));
        assert_eq!(short_names(&many)[8].as_deref(), Some("LONGNA~9.TXT"));
    }

    fn check(fs: &dyn FileSystem) {
        assert!(fs.writable());
        fs.create_dir("/Docs").unwrap();
        fs.write_file("/Docs/A long name.txt", b"hello").unwrap();
        assert_eq!(fs.read_file("/docs/a long name.txt").unwrap(), b"hello");
        let listed = fs.list("/Docs").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "A long name.txt");
        assert_eq!(listed[0].size, 5);
        assert!(fs.info("/Docs").unwrap().directory);
        assert!(fs.info("").unwrap().directory);
        assert_eq!(fs.info("/missing").unwrap_err().kind, FsErrorKind::NotFound);
        assert_eq!(fs.create_dir("/Docs").unwrap_err().kind, FsErrorKind::AlreadyExists);
        assert_eq!(fs.remove("/Docs").unwrap_err().kind, FsErrorKind::DirectoryNotEmpty);
        fs.rename("/Docs/A long name.txt", "/moved.txt").unwrap();
        assert_eq!(fs.read_file("/moved.txt").unwrap(), b"hello");
        fs.remove("/moved.txt").unwrap();
        fs.remove("/Docs").unwrap();
        assert!(fs.list("/").unwrap().iter().all(|e| e.name != "Docs" && e.name != "moved.txt"));
    }

    #[test]
    fn both_file_systems_mount_and_behave_alike() {
        let ntfs = crate::ntfs::tests::mounted(crate::ntfs::tests::Format::default()).0.image();
        let fs = mount(Arc::new(MemoryVolume::new(ntfs))).unwrap();
        assert_eq!(fs.kind(), "NTFS");
        assert_eq!(fs.label(), "OTW NTFS");
        assert!(fs.hard_links());
        check(fs.as_ref());
        assert!(mount(Arc::new(MemoryVolume::new(vec![0u8; 4096]))).is_err());
    }

    /// #1657: a hard link through the interface: NTFS makes it, FAT has
    /// none (Unsupported: Windows' FAT driver answers
    /// STATUS_INVALID_DEVICE_REQUEST, `ntfile1599.c link1657`).
    #[test]
    fn hard_links_are_ntfs_s_and_fat_has_none() {
        let fat = mount(Arc::new(MemoryVolume::new(crate::fat32::tests::test_image()))).unwrap();
        fat.write_file("/F.TXT", b"fat").unwrap();
        assert_eq!(fat.hard_link("/F.TXT", "/G.TXT").unwrap_err().kind, FsErrorKind::Unsupported);
        assert!(fat.info("/G.TXT").is_err());
        let ntfs = crate::ntfs::tests::mounted(crate::ntfs::tests::Format::default()).0.image();
        let ntfs = mount(Arc::new(MemoryVolume::new(ntfs))).unwrap();
        ntfs.write_file("/a.txt", b"a").unwrap();
        ntfs.hard_link("/a.txt", "/b.txt").unwrap();
        assert_eq!((ntfs.info("/b.txt").unwrap().file, ntfs.info("/b.txt").unwrap().links), (ntfs.info("/a.txt").unwrap().file, 2));
        assert_eq!(ntfs.hard_link("/a.txt", "/b.txt").unwrap_err().kind, FsErrorKind::AlreadyExists);
    }

    /// Times set through the interface (FILETIMEs) and listed back, as
    /// exact as each file system keeps them (#778): FAT to its 10 ms
    /// creation time, access date and 2-second write time; NTFS to the
    /// 100 ns, also through `list`.
    #[test]
    fn times_set_through_the_interface_are_listed_where_the_file_system_keeps_them() {
        use crate::platform::filetime::{from_unix_ms, from_unix_seconds};
        // 2001-02-03 04:05:07.8901234, 2002-03-04 13:13:20.0000567,
        // 2003-04-05 06:07:08.5000089.
        let created = from_unix_ms(981_173_107_890) + 1234;
        let accessed = from_unix_ms(1_015_250_000_000) + 567;
        let written = from_unix_ms(1_049_522_828_500) + 89;
        let fat = mount(Arc::new(MemoryVolume::new(crate::fat32::tests::test_image()))).unwrap();
        fat.write_file("/A.TXT", b"a").unwrap();
        fat.set_times("/A.TXT", Some(created), Some(accessed), Some(written)).unwrap();
        let entry = fat.info("/A.TXT").unwrap();
        assert_eq!(
            (entry.created, entry.accessed, entry.written),
            (from_unix_ms(981_173_107_890), from_unix_seconds(1_015_200_000), from_unix_seconds(1_049_522_830))
        );
        assert_eq!(fat.list("/").unwrap().into_iter().find(|e| e.name == "A.TXT").unwrap(), entry);
        let ntfs = crate::ntfs::tests::mounted(crate::ntfs::tests::Format::default()).0.image();
        let ntfs = mount(Arc::new(MemoryVolume::new(ntfs))).unwrap();
        ntfs.write_file("/a.txt", b"a").unwrap();
        ntfs.set_times("/a.txt", Some(created), Some(accessed), Some(written)).unwrap();
        let entry = ntfs.info("/a.txt").unwrap();
        assert_eq!((entry.created, entry.accessed, entry.written), (created, accessed, written));
        assert_eq!(ntfs.list("/").unwrap().into_iter().find(|e| e.name == "a.txt").unwrap(), entry);
        // One left stays as it was.
        ntfs.set_times("/a.txt", None, None, Some(written + 1)).unwrap();
        let again = ntfs.info("/a.txt").unwrap();
        assert_eq!((again.created, again.accessed, again.written), (created, accessed, written + 1));
    }

    #[test]
    fn master_boot_records_are_read() {
        let mut sector = vec![0u8; 512];
        assert!(mbr_entries(&sector).is_empty());
        sector[510] = 0x55;
        sector[511] = 0xaa;
        let mut put = |i: usize, kind: u8, start: u32, count: u32| {
            let e = 446 + i * 16;
            sector[e + 4] = kind;
            sector[e + 8..e + 12].copy_from_slice(&start.to_le_bytes());
            sector[e + 12..e + 16].copy_from_slice(&count.to_le_bytes());
        };
        put(0, MBR_NTFS, 2048, 100_000);
        put(1, 0x0f, 102_048, 50_000);
        put(3, 0x83, 0, 10); // starts nowhere: left out
        let entries = mbr_entries(&sector);
        assert_eq!(entries, vec![MbrEntry { kind: 7, start: 2048, count: 100_000 }, MbrEntry { kind: 0x0f, start: 102_048, count: 50_000 }]);
        assert!(is_extended(entries[1].kind) && !is_extended(entries[0].kind));
        assert!(mbr_entries(&sector[..100]).is_empty());
    }

    #[test]
    fn a_fat32_image_mounts_too() {
        let Some(image) = crate::test_binary("disks/OTWDISK.IMG") else { return };
        let fs = mount(Arc::new(image)).unwrap();
        assert_eq!(fs.kind(), "FAT32");
        assert!(!fs.writable());
        let listed = fs.list("/").unwrap();
        let notepad = listed.iter().find(|e| e.name.eq_ignore_ascii_case("NOTEPAD.EXE")).unwrap();
        assert_eq!(fs.info("/notepad.exe").unwrap().size, notepad.size);
        assert_eq!(fs.read_file("/NOTEPAD.EXE").unwrap().len() as u64, notepad.size);
        assert_eq!(fs.info("/nothing").unwrap_err().kind, FsErrorKind::NotFound);
    }
}

/// The GPT partition GUID a UEFI device path names (its hard drive media
/// node with a GUID signature): which partition a file such as the kernel
/// was loaded from. Nodes are (type, subtype, length) and data; the path
/// ends with type 0x7F.
pub fn device_path_partition(path: &[u8]) -> Option<[u8; 16]> {
    let mut at = 0;
    while at + 4 <= path.len() {
        let (kind, subtype) = (path[at], path[at + 1]);
        let length = u16::from_le_bytes([path[at + 2], path[at + 3]]) as usize;
        if kind == 0x7F || length < 4 || at + length > path.len() {
            return None;
        }
        // Media (4), hard drive (1): signature at 24, its type (2: GUID) at 41.
        if kind == 4 && subtype == 1 && length >= 42 && path[at + 41] == 2 {
            return path[at + 24..at + 40].try_into().ok();
        }
        at += length;
    }
    None
}

/// Whether a UEFI device path goes through a USB device (a messaging node
/// of the USB kinds: by port, by class, by serial number): the firmware
/// loaded the file from a USB stick or disk. None: no path to tell from.
pub fn device_path_usb(path: &[u8]) -> Option<bool> {
    let mut at = 0;
    let mut nodes = 0;
    while at + 4 <= path.len() {
        let (kind, subtype) = (path[at], path[at + 1]);
        let length = u16::from_le_bytes([path[at + 2], path[at + 3]]) as usize;
        if kind == 0x7F || length < 4 || at + length > path.len() {
            break;
        }
        // Messaging (3): USB (5), USB class (15), USB WWID (16).
        if kind == 3 && matches!(subtype, 5 | 15 | 16) {
            return Some(true);
        }
        nodes += 1;
        at += length;
    }
    (nodes > 0).then_some(false)
}

#[cfg(test)]
mod device_path_tests {
    use super::{device_path_partition, device_path_usb};

    #[test]
    fn a_path_through_a_usb_port_is_a_usb_boot() {
        let guid = [7u8; 16];
        // PciRoot/Pci/USB(port 2)/USB(port 1, behind a hub)/HD(...)/file.
        let mut stick = node(2, 1, &[0; 8]);
        stick.extend(node(1, 1, &[0, 0x14]));
        stick.extend(node(3, 5, &[2, 0]));
        stick.extend(node(3, 5, &[1, 0]));
        stick.extend(hard_drive(guid, 2));
        stick.extend(node(0x7F, 0xFF, &[]));
        assert_eq!(device_path_usb(&stick), Some(true));
        assert_eq!(device_path_partition(&stick), Some(guid));
        // By serial number (USB WWID), as some firmware names sticks.
        let mut named = node(1, 1, &[0, 0x14]);
        named.extend(node(3, 16, &[0; 10]));
        named.extend(node(0x7F, 0xFF, &[]));
        assert_eq!(device_path_usb(&named), Some(true));
        // NVMe and SATA: not USB.
        let mut nvme = node(1, 1, &[0, 3]);
        nvme.extend(node(3, 23, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        nvme.extend(hard_drive(guid, 2));
        nvme.extend(node(0x7F, 0xFF, &[]));
        assert_eq!(device_path_usb(&nvme), Some(false));
        let mut sata = node(1, 1, &[2, 0x1F]);
        sata.extend(node(3, 18, &[0; 6]));
        sata.extend(node(0x7F, 0xFF, &[]));
        assert_eq!(device_path_usb(&sata), Some(false));
        // Nothing to tell from: an empty path, a broken one.
        assert_eq!(device_path_usb(&node(0x7F, 0xFF, &[])), None);
        assert_eq!(device_path_usb(&[]), None);
        assert_eq!(device_path_usb(&[3, 5, 2, 0]), None);
    }

    fn node(kind: u8, subtype: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![kind, subtype];
        out.extend_from_slice(&((data.len() + 4) as u16).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    fn hard_drive(guid: [u8; 16], signature_type: u8) -> Vec<u8> {
        let mut data = vec![0u8; 38];
        data[0] = 1; // partition number
        data[20..36].copy_from_slice(&guid);
        data[36] = 2; // GPT
        data[37] = signature_type;
        node(4, 1, &data)
    }

    #[test]
    fn the_boot_partition_is_found_after_the_controller() {
        let guid = [7u8; 16];
        let mut path = node(2, 1, &[0; 8]); // ACPI
        path.extend(node(1, 1, &[0, 3])); // PCI
        path.extend(node(3, 23, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])); // NVMe
        path.extend(hard_drive(guid, 2));
        path.extend(node(4, 4, &[0x5C, 0])); // the file
        path.extend(node(0x7F, 0xFF, &[]));
        assert_eq!(device_path_partition(&path), Some(guid));
    }

    #[test]
    fn no_guid_no_partition() {
        // An MBR signature, a path ending early, a broken length.
        assert_eq!(device_path_partition(&hard_drive([7; 16], 1)), None);
        let mut ended = node(0x7F, 0xFF, &[]);
        ended.extend(hard_drive([7; 16], 2));
        assert_eq!(device_path_partition(&ended), None);
        assert_eq!(device_path_partition(&[4, 1, 2, 0]), None);
    }
}
