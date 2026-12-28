//! A PE file's resources taken out of it and put back changed: what
//! UpdateResource does to the file (#2260). No state of the process's:
//! bytes in, bytes out.
//!
//! Measured on Windows Server 2025 and 2022 with files the probe built
//! (`scripts/windows-oracle/kern2260.c`, section `upd`;
//! `testdata/kern2260-windows.txt`, replayed byte for byte by the tests):
//!
//! - The resources are written anew: the directory's root, every type's
//!   directory, every name's, the data entries, the strings (each type's
//!   and then its names'), then the data, each on 4 bytes. Names before
//!   numbers, each sorted; every directory is version 4.0 with no time,
//!   every data entry has the ANSI code page. What is left over behind a
//!   piece of data and behind the last is `PADDINGXXPADDING`, begun
//!   afresh.
//! - `.rsrc` keeps its place and grows or shrinks; what follows it in the
//!   file moves. `.reloc` behind it moves in memory too, its directory
//!   entry, SizeOfImage and SizeOfInitializedData following.
//! - A file with no `.rsrc` gets one before `.reloc`. No room for another
//!   section header: the headers grow by the file's alignment and every
//!   section's bytes move.
//! - Another section behind `.rsrc` (code or data the program's own code
//!   points at) stays where it is in memory: the resources that do not
//!   fit before it go to a new section `.rsrc1` before `.reloc`.
//! - What was appended to the file (an overlay, a certificate table) is
//!   gone; the certificate directory entry, the symbol table's pointer and
//!   the checksum stay as they were (Windows' loader looks at the
//!   checksum of drivers only).
//!
//! Where OTW differs, so that the file still runs: Windows moves sections
//! behind `.rsrc` in memory when the resources shrink below a page, when
//! there is no `.reloc` behind them, and puts a new `.rsrc` before a
//! `.reloc` that is not the last section; the code's addresses are then
//! wrong, and Windows itself no longer loads two of the three. OTW leaves
//! every section but a last `.reloc` where it was. Windows also takes a
//! `.rsrc` that holds something else too (a packer's import table) for
//! resources only; OTW leaves such a section alone and adds one. And of
//! resources inside another section Windows reads the data at the wrong
//! place in it (as far from the section's start as it is from the
//! directory's); OTW keeps the data. Of a `.rsrc1` written again Windows
//! takes the old size off SizeOfInitializedData twice, and it leaves the
//! debug directory pointing at where data in a section that moved in the
//! file was; OTW writes the size and the place there are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

pub const ERROR_BAD_EXE_FORMAT: u32 = 193;
/// The code page the data entries name (ACP 1252).
const CODE_PAGE: u32 = 1252;
const PADDING: &[u8; 16] = b"PADDINGXXPADDING";
const SECTION_HEADER: usize = 40;
/// Initialized data, readable: a new resource section's flags.
const RESOURCE_FLAGS: u32 = 0x4000_0040;
/// Directory entries.
const RESOURCE: usize = 2;
const RELOCATIONS: usize = 5;
const DEBUG: usize = 6;
const BOUND_IMPORTS: usize = 11;
const DEBUG_ENTRY: u32 = 28;
/// The deepest a resource directory goes: type, name, language.
const MOST_ENTRIES: usize = 0x1_0000;

/// A type or a name: a string (before every number, as the file has them)
/// or a number.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Id {
    Name(Vec<u16>),
    Number(u16),
}

type Languages = BTreeMap<u16, Vec<u8>>;
type Names = BTreeMap<Id, Languages>;

/// A file's resources, by type, name and language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resources(BTreeMap<Id, Names>);

impl Resources {
    pub fn set(&mut self, kind: Id, name: Id, language: u16, data: Vec<u8>) {
        self.0.entry(kind).or_default().entry(name).or_default().insert(language, data);
    }

    /// The resource's data in every language it has.
    pub fn languages(&self, kind: &Id, name: &Id) -> impl Iterator<Item = &Vec<u8>> {
        self.0.get(kind).and_then(|names| names.get(name)).into_iter().flat_map(|languages| languages.values())
    }

    /// Whether it was there.
    pub fn remove(&mut self, kind: &Id, name: &Id, language: u16) -> bool {
        let Some(names) = self.0.get_mut(kind) else { return false };
        let Some(languages) = names.get_mut(name) else { return false };
        let there = languages.remove(&language).is_some();
        if languages.is_empty() {
            names.remove(name);
        }
        if names.is_empty() {
            self.0.remove(kind);
        }
        there
    }

    /// The data, in the directory's order.
    fn data(&self) -> impl Iterator<Item = &Vec<u8>> {
        self.0.values().flat_map(|names| names.values().flat_map(|languages| languages.values()))
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn put(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// `value` on `alignment` (0 and 1: as it is), or an error past 4 GiB.
fn up(value: u32, alignment: u32) -> Result<u32, u32> {
    value.checked_next_multiple_of(alignment.max(1)).ok_or(ERROR_BAD_EXE_FORMAT)
}

fn sum(a: u32, b: u32) -> Result<u32, u32> {
    a.checked_add(b).ok_or(ERROR_BAD_EXE_FORMAT)
}

// ── The headers ──────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
struct Section {
    /// Its 40 bytes, as they are written back but for the four below.
    header: [u8; SECTION_HEADER],
    virtual_size: u32,
    address: u32,
    raw_size: u32,
    raw: u32,
}

impl Section {
    fn new(name: &[u8]) -> Section {
        let mut header = [0; SECTION_HEADER];
        header[..name.len()].copy_from_slice(name);
        put(&mut header, 36, RESOURCE_FLAGS);
        Section { header, virtual_size: 0, address: 0, raw_size: 0, raw: 0 }
    }

    fn is(&self, name: &[u8]) -> bool {
        let end = self.header[..8].iter().position(|&b| b == 0).unwrap_or(8);
        &self.header[..end] == name
    }

    /// How much of the image it takes.
    fn extent(&self) -> u32 {
        if self.virtual_size == 0 { self.raw_size } else { self.virtual_size }
    }

    fn holds(&self, address: u32) -> bool {
        address >= self.address && address - self.address < self.virtual_size.max(self.raw_size)
    }
}

/// What the update reads and writes of a file's headers.
struct Headers {
    /// The optional header's and the data directories' offsets.
    optional: usize,
    directories: usize,
    directory_count: usize,
    table: usize,
    section_alignment: u32,
    file_alignment: u32,
    sections: Vec<Section>,
}

impl Headers {
    fn read(file: &[u8]) -> Option<Headers> {
        if !file.starts_with(b"MZ") {
            return None;
        }
        let pe = u32_at(file, 0x3C)? as usize;
        if file.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let optional = pe + 24;
        let directories = optional + if u16_at(file, optional)? == 0x20B { 112 } else { 96 };
        let table = optional + usize::from(u16_at(file, pe + 20)?);
        // (No more directories than the optional header has room for.)
        let directory_count = (u32_at(file, directories - 4)? as usize).min(table.saturating_sub(directories) / 8).min(16);
        let mut sections = Vec::new();
        for index in 0..usize::from(u16_at(file, pe + 6)?) {
            let at = table + index * SECTION_HEADER;
            let header: [u8; SECTION_HEADER] = file.get(at..at + SECTION_HEADER)?.try_into().ok()?;
            let field = |offset| u32_at(&header, offset).unwrap_or(0);
            sections.push(Section { virtual_size: field(8), address: field(12), raw_size: field(16), raw: field(20), header });
        }
        Some(Headers {
            optional,
            directories,
            directory_count,
            table,
            section_alignment: u32_at(file, optional + 32)?,
            file_alignment: u32_at(file, optional + 36)?,
            sections,
        })
    }

    /// A data directory's address and size (0, 0: none).
    fn directory(&self, file: &[u8], index: usize) -> (u32, u32) {
        if index >= self.directory_count {
            return (0, 0);
        }
        let at = self.directories + index * 8;
        (u32_at(file, at).unwrap_or(0), u32_at(file, at + 4).unwrap_or(0))
    }

    /// The file offset of an address in a section.
    fn offset(&self, address: u32) -> Option<usize> {
        let section = self.sections.iter().find(|s| s.holds(address))?;
        let inside = address - section.address;
        (inside < section.raw_size).then(|| section.raw as usize + inside as usize)
    }

    /// Where the image ends: the last section's end, on a page.
    fn image_end(&self) -> Result<u32, u32> {
        let mut end = 0;
        for section in &self.sections {
            end = end.max(up(sum(section.address, section.extent())?, self.section_alignment)?);
        }
        Ok(end)
    }
}

// ── Reading ──────────────────────────────────────────────────────────

/// Whether `file` is a PE file UpdateResource takes.
pub fn is_image(file: &[u8]) -> bool {
    file.starts_with(b"MZ") && u32_at(file, 0x3C).and_then(|pe| file.get(pe as usize..(pe as usize).checked_add(4)?)).is_some_and(|sign| sign == b"PE\0\0")
}

/// One directory's entries: the identifier and the value (with its high
/// bit: another directory's offset).
fn entries(file: &[u8], root: usize, at: usize) -> Option<Vec<(Id, u32)>> {
    let count = usize::from(u16_at(file, root.checked_add(at)? + 12)?) + usize::from(u16_at(file, root + at + 14)?);
    let mut list = Vec::new();
    for index in 0..count.min(MOST_ENTRIES) {
        let entry = root + at + 16 + index * 8;
        let (id, value) = (u32_at(file, entry)?, u32_at(file, entry + 4)?);
        let id = if id & 0x8000_0000 == 0 {
            Id::Number(id as u16)
        } else {
            let string = root + (id & 0x7FFF_FFFF) as usize;
            let length = usize::from(u16_at(file, string)?);
            Id::Name((0..length).map(|unit| u16_at(file, string + 2 + unit * 2)).collect::<Option<_>>()?)
        };
        list.push((id, value));
    }
    Some(list)
}

/// The resources `file` has (none: no resource directory), or
/// ERROR_BAD_EXE_FORMAT where its directory leads out of it.
pub fn read(file: &[u8]) -> Result<Resources, u32> {
    let mut resources = Resources::default();
    let Some(headers) = Headers::read(file) else { return Ok(resources) };
    let (address, _) = headers.directory(file, RESOURCE);
    if address == 0 {
        return Ok(resources);
    }
    let root = headers.offset(address).ok_or(ERROR_BAD_EXE_FORMAT)?;
    read_tree(file, &headers, root, &mut resources).ok_or(ERROR_BAD_EXE_FORMAT)?;
    Ok(resources)
}

fn read_tree(file: &[u8], headers: &Headers, root: usize, resources: &mut Resources) -> Option<()> {
    const DIRECTORY: u32 = 0x8000_0000;
    // (Directories that point at one another would never end: as many
    // entries as the file has room for.)
    let mut left = file.len() / 8;
    for (kind, names) in entries(file, root, 0)? {
        for (name, languages) in entries(file, root, (names & !DIRECTORY) as usize).filter(|_| names & DIRECTORY != 0)? {
            for (language, data) in entries(file, root, (languages & !DIRECTORY) as usize).filter(|_| languages & DIRECTORY != 0)? {
                left = left.checked_sub(1)?;
                let (Id::Number(language), 0) = (language, data & DIRECTORY) else { return None };
                let entry = root + data as usize;
                let (address, size) = (u32_at(file, entry)?, u32_at(file, entry + 4)? as usize);
                let at = if size == 0 { 0 } else { headers.offset(address)? };
                resources.set(kind.clone(), name.clone(), language, file.get(at..at.checked_add(size)?)?.to_vec());
            }
        }
    }
    Some(())
}

// ── Writing ──────────────────────────────────────────────────────────

/// Bytes of the directory: what is before the data.
fn directory_size(resources: &Resources) -> usize {
    let mut size = 16 + 8 * resources.0.len();
    let string = |id: &Id| if let Id::Name(units) = id { 2 + 2 * units.len() } else { 0 };
    for (kind, names) in &resources.0 {
        size += string(kind) + 16 + 8 * names.len();
        for (name, languages) in names {
            size += string(name) + 16 + (8 + 16) * languages.len();
        }
    }
    size.next_multiple_of(4)
}

/// Where the data goes: offsets from the resources' start, in the first
/// section while it is below `room`, from there on in the second one.
struct Places {
    /// Each piece's section (false: the first) and offset in it.
    data: Vec<(bool, usize)>,
    /// How much of each section is taken.
    first: usize,
    second: usize,
}

fn places(resources: &Resources, room: usize) -> Option<Places> {
    let mut places = Places { data: Vec::new(), first: directory_size(resources), second: 0 };
    if places.first > room {
        return None;
    }
    for data in resources.data() {
        let size = data.len().next_multiple_of(4);
        // (Once one did not fit, those after it follow it.)
        if places.second == 0 && places.first + size <= room {
            places.data.push((false, places.first));
            places.first += size;
        } else {
            places.data.push((true, places.second));
            places.second += size;
        }
    }
    Some(places)
}

/// `bytes` up to `size` with the padding, begun afresh.
fn pad(bytes: &mut Vec<u8>, size: usize) {
    let missing = size.saturating_sub(bytes.len());
    bytes.extend(PADDING.iter().cycle().take(missing));
}

/// The two sections' bytes, at the addresses given.
fn written(resources: &Resources, places: &Places, first_at: u32, second_at: u32) -> (Vec<u8>, Vec<u8>) {
    let mut out: Vec<u8> = Vec::with_capacity(places.first);
    let types = &resources.0;
    let names: Vec<(&Id, &Languages)> = types.values().flatten().collect();
    // Where each level begins.
    let type_directories = 16 + 8 * types.len();
    let name_directories = type_directories + types.values().map(|names| 16 + 8 * names.len()).sum::<usize>();
    let data_entries = name_directories + names.iter().map(|(_, languages)| 16 + 8 * languages.len()).sum::<usize>();
    let strings = data_entries + 16 * places.data.len();

    // The strings, and where each identifier's is.
    let mut text: Vec<u8> = Vec::new();
    let mut identifier = |id: &Id| match id {
        Id::Number(number) => u32::from(*number),
        Id::Name(units) => {
            let at = strings + text.len();
            text.extend_from_slice(&(units.len() as u16).to_le_bytes());
            text.extend(units.iter().flat_map(|u| u.to_le_bytes()));
            at as u32 | 0x8000_0000
        }
    };
    let ids: Vec<(u32, Vec<u32>)> = types.iter().map(|(kind, names)| (identifier(kind), names.keys().map(&mut identifier).collect())).collect();

    let directory = |out: &mut Vec<u8>, ids: &[u32]| {
        let named = ids.iter().filter(|&&id| id & 0x8000_0000 != 0).count();
        out.extend_from_slice(&[0; 8]);
        for half in [4, 0, named as u16, (ids.len() - named) as u16] {
            out.extend_from_slice(&half.to_le_bytes());
        }
    };
    let entry = |out: &mut Vec<u8>, id: u32, to: u32| {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&to.to_le_bytes());
    };
    let subdirectory = |at: &mut usize, entries: usize| {
        let to = *at as u32 | 0x8000_0000;
        *at += 16 + 8 * entries;
        to
    };
    directory(&mut out, &ids.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    let mut at = type_directories;
    for (id, names) in &ids {
        entry(&mut out, *id, subdirectory(&mut at, names.len()));
    }
    let mut languages = names.iter();
    for (_, name_ids) in &ids {
        directory(&mut out, name_ids);
        for id in name_ids {
            let count = languages.next().map_or(0, |(_, languages)| languages.len());
            entry(&mut out, *id, subdirectory(&mut at, count));
        }
    }
    for (_, languages) in &names {
        directory(&mut out, &languages.keys().map(|&l| u32::from(l)).collect::<Vec<_>>());
        for &language in languages.keys() {
            entry(&mut out, u32::from(language), at as u32);
            at += 16;
        }
    }
    for (data, &(second, offset)) in resources.data().zip(&places.data) {
        let address = if second { second_at } else { first_at } + offset as u32;
        for value in [address, data.len() as u32, CODE_PAGE, 0] {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    out.extend_from_slice(&text);
    out.resize(directory_size(resources), 0);
    let mut more = Vec::with_capacity(places.second);
    for (data, &(second, _)) in resources.data().zip(&places.data) {
        let to = if second { &mut more } else { &mut out };
        to.extend_from_slice(data);
        let end = to.len().next_multiple_of(4);
        pad(to, end);
    }
    (out, more)
}

/// `file` with `resources` in the place of those it has.
pub fn write(file: &[u8], resources: &Resources) -> Result<Vec<u8>, u32> {
    let mut headers = Headers::read(file).ok_or(ERROR_BAD_EXE_FORMAT)?;
    if headers.directory_count <= RESOURCE || headers.sections.is_empty() {
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    let alignment = headers.section_alignment;
    let old_end = headers.image_end()?;
    let (root, _) = headers.directory(file, RESOURCE);
    // Every section's bytes, each with its header from here on.
    let mut bytes: Vec<Vec<u8>> = headers
        .sections
        .iter()
        .map(|s| {
            let start = (s.raw as usize).min(file.len());
            let mut own = file[start..(start + s.raw_size as usize).min(file.len())].to_vec();
            own.resize(s.raw_size as usize, 0);
            own
        })
        .collect();
    let old_raw: Vec<(u32, u32)> = headers.sections.iter().map(|s| (s.raw, s.raw_size)).collect();
    // (The sections there are, by their index before.)
    let mut before: Vec<Option<usize>> = (0..headers.sections.len()).map(Some).collect();

    // The section the resources are alone in.
    let own = headers.sections.iter().position(|s| s.is(b".rsrc") && root != 0 && s.address == root).filter(|&index| {
        let section = &headers.sections[index];
        !(0..headers.directory_count).any(|d| {
            let (address, size) = headers.directory(file, d);
            // (The certificate table's is a file offset.)
            !matches!(d, RESOURCE | 4) && size != 0 && section.holds(address)
        })
    });
    let last_is_relocations = headers.sections.last().is_some_and(|s| s.is(b".reloc") && s.address == headers.directory(file, RELOCATIONS).0);
    // Where a new section goes: before a last `.reloc`, else last.
    let new_place = |headers: &Headers| headers.sections.len() - usize::from(last_is_relocations);
    let mut added = 0;
    let first = match own {
        Some(index) => index,
        None => {
            let index = new_place(&headers);
            headers.sections.insert(index, Section::new(b".rsrc"));
            bytes.insert(index, Vec::new());
            before.insert(index, None);
            added += 1;
            index
        }
    };
    let next_free = |headers: &Headers, index: usize| -> Result<u32, u32> {
        let last = &headers.sections[index - 1];
        up(sum(last.address, last.extent())?, alignment)
    };
    if own.is_none() {
        headers.sections[first].address = next_free(&headers, first)?;
    }
    // A section behind it that has to stay leaves it the room before that
    // one; a second one takes the rest.
    let stays = first + 1 < new_place(&headers);
    let room = if stays { (headers.sections[first + 1].address - headers.sections[first].address) as usize } else { usize::MAX };
    let second = headers.sections.iter().position(|s| s.is(b".rsrc1")).filter(|&index| stays && index + 1 == new_place(&headers));
    let places = places(resources, room).ok_or(ERROR_BAD_EXE_FORMAT)?;
    let second = match second {
        _ if !stays => None,
        // (Nothing in it any more: it goes.)
        Some(index) if places.second == 0 => {
            headers.sections.remove(index);
            bytes.remove(index);
            before.remove(index);
            added -= 1;
            None
        }
        None if places.second != 0 => {
            let index = new_place(&headers);
            headers.sections.insert(index, Section::new(b".rsrc1"));
            headers.sections[index].address = next_free(&headers, index)?;
            bytes.insert(index, Vec::new());
            before.insert(index, None);
            added += 1;
            Some(index)
        }
        other => other,
    };
    let first_at = headers.sections[first].address;
    let second_at = second.map_or(0, |index| headers.sections[index].address);
    let (mut one, mut two) = written(resources, &places, first_at, second_at);
    let mut size = one.len() as u32;
    {
        let section = &mut headers.sections[first];
        section.virtual_size = one.len() as u32;
        // (Sections have to follow one another in the image without a gap.)
        if stays && up(section.virtual_size, alignment)? as usize != room {
            section.virtual_size = room as u32;
        }
        section.raw_size = up(one.len() as u32, headers.file_alignment)?;
        pad(&mut one, section.raw_size as usize);
        bytes[first] = one;
    }
    if let Some(index) = second {
        size = sum(second_at - first_at, two.len() as u32)?;
        let section = &mut headers.sections[index];
        section.raw_size = up(two.len() as u32, headers.file_alignment)?;
        section.virtual_size = section.raw_size;
        pad(&mut two, section.raw_size as usize);
        bytes[index] = two;
    }
    // (All sections': only the resources' have changed.)
    let old_initialized = old_raw.iter().fold(0u32, |sum, (_, size)| sum.wrapping_add(*size));
    let new_initialized = headers.sections.iter().fold(0u32, |sum, s| sum.wrapping_add(s.raw_size));

    // The headers, with room for the sections there are now.
    let headers_size = u32_at(file, headers.optional + 60).unwrap_or(0) as usize;
    let table_end = headers.table + headers.sections.len() * SECTION_HEADER;
    let grown = if table_end > headers_size { up(table_end as u32, headers.file_alignment)? as usize } else { headers_size };
    if headers.sections.iter().any(|s| grown > s.address as usize) {
        return Err(ERROR_BAD_EXE_FORMAT);
    }
    let mut out = file.get(..headers_size.min(file.len())).unwrap_or_default().to_vec();
    out.resize(grown, 0);

    // The relocations follow what is before them in the image.
    if last_is_relocations {
        let index = headers.sections.len() - 1;
        let address = next_free(&headers, index)?;
        headers.sections[index].address = address;
        put(&mut out, headers.directories + RELOCATIONS * 8, address);
    }
    // Every section's bytes one after another, from where the first was.
    let first_raw = old_raw.iter().filter(|(_, size)| *size != 0).map(|(raw, _)| *raw as usize).min().unwrap_or(headers_size);
    out.resize(out.len().max(first_raw + (grown - headers_size)), 0);
    for (section, own) in headers.sections.iter_mut().zip(&bytes) {
        if section.raw_size == 0 {
            continue;
        }
        section.raw = u32::try_from(out.len()).map_err(|_| ERROR_BAD_EXE_FORMAT)?;
        out.extend_from_slice(own);
    }

    for (index, section) in headers.sections.iter_mut().enumerate() {
        put(&mut section.header, 8, section.virtual_size);
        put(&mut section.header, 12, section.address);
        put(&mut section.header, 16, section.raw_size);
        put(&mut section.header, 20, section.raw);
        let at = headers.table + index * SECTION_HEADER;
        out[at..at + SECTION_HEADER].copy_from_slice(&section.header);
    }
    if added < 0 {
        out[table_end..table_end + SECTION_HEADER].fill(0);
    }
    let pe = headers.optional - 24;
    out[pe + 6..pe + 8].copy_from_slice(&(headers.sections.len() as u16).to_le_bytes());
    let grow = |out: &mut [u8], at: usize, by: u32| {
        let value = u32_at(out, at).unwrap_or(0).wrapping_add(by);
        put(out, at, value);
    };
    grow(&mut out, headers.optional + 8, new_initialized.wrapping_sub(old_initialized));
    let new_end = headers.image_end()?;
    grow(&mut out, headers.optional + 56, new_end.wrapping_sub(old_end));
    put(&mut out, headers.optional + 60, grown as u32);
    put(&mut out, headers.directories + RESOURCE * 8, first_at);
    put(&mut out, headers.directories + RESOURCE * 8 + 4, size);
    // Bound imports are kept behind the section headers: a new header may
    // be over them now. They only save the loader time.
    if added > 0 && headers.directory_count > BOUND_IMPORTS {
        let (address, _) = headers.directory(file, BOUND_IMPORTS);
        if address != 0 && (address as usize) < headers_size {
            out[headers.directories + BOUND_IMPORTS * 8..][..8].fill(0);
        }
    }
    move_debug_data(file, &headers, &before, &old_raw, &mut out);
    Ok(out)
}

/// The debug directory's file offsets follow the bytes they name.
fn move_debug_data(file: &[u8], headers: &Headers, before: &[Option<usize>], old_raw: &[(u32, u32)], out: &mut Vec<u8>) {
    let (address, size) = headers.directory(file, DEBUG);
    if address == 0 {
        return;
    }
    let old_end = old_raw.iter().map(|&(raw, size)| raw.saturating_add(size)).max().unwrap_or(0);
    let Some(at) = headers.offset(address) else { return };
    // Behind the sections: kept there, with all that follows it (what else
    // is behind the sections goes).
    let fields: Vec<usize> = (0..size / DEBUG_ENTRY).map(|index| at + (index * DEBUG_ENTRY) as usize + 24).collect();
    let behind = fields.iter().filter_map(|&field| u32_at(out, field)).filter(|&pointer| pointer >= old_end && (pointer as usize) < file.len()).min();
    let kept_at = out.len() as u32;
    if let Some(from) = behind {
        out.extend_from_slice(&file[from as usize..]);
    }
    for field in fields {
        let Some(pointer) = u32_at(out, field).filter(|&pointer| pointer != 0) else { continue };
        let moved = before.iter().zip(&headers.sections).find_map(|(old, section)| {
            let (raw, size) = old_raw[(*old)?];
            (pointer >= raw && pointer - raw < size).then(|| section.raw + (pointer - raw))
        });
        if let Some(moved) = moved {
            put(out, field, moved);
        } else if let Some(from) = behind.filter(|&from| pointer >= from) {
            put(out, field, kept_at + (pointer - from));
        }
    }
}

#[cfg(test)]
#[path = "peresources_tests.rs"]
pub(super) mod tests;
