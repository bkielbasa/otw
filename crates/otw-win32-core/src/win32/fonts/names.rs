//! The Windows family names a face of OTW's set stands in for, as the
//! font's own `name` table tells them (#2364, #2317).
//!
//! A program that finds a family by its Windows name and then reads the
//! names of the font it was given compares the two: Chromium (VS Code,
//! Electron) asks DirectWrite for "Consolas", loads the family's file in
//! its renderer through a font file loader of its own, reads that font's
//! `name` table and drops the font when no family name in it is the one
//! it asked for. Windows' Consolas says "Consolas" there; Inconsolata,
//! which stands in for it, says "Inconsolata", so every family OTW has a
//! stand-in for was dropped and the page drawn in the last font tried.
//! The table DirectWrite hands out therefore lists the Windows names
//! too, after the font's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{be16, FontDb};

impl FontDb {
    /// The Windows family names `face` stands in for (`ALIASES`): the
    /// families it is of other than its own, in the families' order.
    /// None for a face that is no stand-in, and in a database of a
    /// program's own files.
    pub fn windows_names(&self, face: usize) -> Vec<String> {
        let Some(info) = self.faces.get(face) else { return Vec::new() };
        let own = |name: &str| name.eq_ignore_ascii_case(&info.family) || name.eq_ignore_ascii_case(&info.win_family);
        self.families.iter().filter(|f| f.faces.contains(&face) && !own(&f.name)).map(|f| f.name.clone()).collect()
    }

    /// The face of this database that is face `index` of a file with
    /// exactly these bytes: a font file of OTW's set that a program read
    /// itself and handed back (a DirectWrite font file loader).
    pub fn face_of_bytes(&self, bytes: &[u8], index: u32) -> Option<usize> {
        let file = (0..self.files.len()).find(|&file| self.files[file].size == bytes.len() as u64 && self.file_data(file).as_slice() == bytes)?;
        self.faces.iter().position(|f| f.file == file && f.index == index)
    }
}

/// The key the records of a `name` table are sorted by, with the family
/// name's ID: Windows, Unicode BMP, English (United States), name 1.
const FAMILY_RECORD: (u16, u16, u16, u16) = (3, 1, 0x409, 1);

/// A `name` table with these family names added: `table`'s records and
/// strings as they are, and one more family name record (Windows,
/// English) for each of `families`, after the table's own. None when
/// there is nothing to add or the table is not one.
pub fn name_table_with_families(table: &[u8], families: &[String]) -> Option<Vec<u8>> {
    if families.is_empty() || table.len() < 6 {
        return None;
    }
    let (format, count, strings) = (be16(table, 0), be16(table, 2) as usize, be16(table, 4) as usize);
    let records_end = 6 + count * 12;
    // (Format 1's language tags lie between the records and the strings.)
    if records_end > strings || strings > table.len() {
        return None;
    }
    let key = |record: &[u8]| (be16(record, 0), be16(record, 2), be16(record, 4), be16(record, 6));
    let mut records: Vec<Vec<u8>> = table[6..records_end].chunks_exact(12).map(<[u8]>::to_vec).collect();
    let mut storage = table[strings..].to_vec();
    // After the last record that sorts no later: the font's own name
    // stays the first of its kind.
    let mut at = records.iter().rposition(|r| key(r) <= FAMILY_RECORD).map_or(0, |i| i + 1);
    for family in families {
        let text: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let (length, offset) = (u16::try_from(text.len()).ok()?, u16::try_from(storage.len()).ok()?);
        let mut record = Vec::with_capacity(12);
        for field in [FAMILY_RECORD.0, FAMILY_RECORD.1, FAMILY_RECORD.2, FAMILY_RECORD.3, length, offset] {
            record.extend_from_slice(&field.to_be_bytes());
        }
        records.insert(at, record);
        at += 1;
        storage.extend_from_slice(&text);
    }
    let between = &table[records_end..strings];
    let new_strings = u16::try_from(6 + records.len() * 12 + between.len()).ok()?;
    let mut out = Vec::with_capacity(new_strings as usize + storage.len());
    out.extend_from_slice(&format.to_be_bytes());
    out.extend_from_slice(&(records.len() as u16).to_be_bytes());
    out.extend_from_slice(&new_strings.to_be_bytes());
    for record in &records {
        out.extend_from_slice(record);
    }
    out.extend_from_slice(between);
    out.extend_from_slice(&storage);
    Some(out)
}
