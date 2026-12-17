//! A Windows Installer database: the tables inside a package's compound
//! file. Stream names are compressed (two name characters to one UTF-16
//! unit); strings live once in a string pool, cells refer to them by
//! number; each table is a stream of its columns one after another, with
//! integers biased so that 0 is NULL. `_Tables` and `_Columns` describe the
//! rest. The summary information stream holds the package's facts
//! (platform, languages, package code, source layout).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::cfb::{self, Cfb};

/// Column type bits.
const TYPE_VALID: u16 = 0x0100;
const TYPE_STRING: u16 = 0x0800;
const TYPE_NULLABLE: u16 = 0x1000;
const TYPE_KEY: u16 = 0x2000;
const TYPE_TEMPORARY: u16 = 0x4000;

const NAME_CHARS: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";

/// A stream name as stored: pairs of name characters in one unit each
/// (0x3800 + a + b*64), single ones as 0x4800 + a, a table's `!` prefix as
/// 0x4840. Other characters stay as they are.
pub fn encode_name(name: &str, table: bool) -> Vec<u16> {
    let index = |c: char| NAME_CHARS.iter().position(|&n| n as char == c).map(|i| i as u16);
    let chars: Vec<char> = name.chars().collect();
    let mut out = Vec::new();
    if table {
        out.push(0x4840);
    }
    let mut i = 0;
    while i < chars.len() {
        match (index(chars[i]), chars.get(i + 1).and_then(|&c| index(c))) {
            (Some(a), Some(b)) => {
                out.push(0x3800 + a + (b << 6));
                i += 2;
            }
            (Some(a), None) => {
                out.push(0x4800 + a);
                i += 1;
            }
            (None, _) => {
                let mut buffer = [0u16; 2];
                out.extend_from_slice(chars[i].encode_utf16(&mut buffer));
                i += 1;
            }
        }
    }
    out
}

pub fn decode_name(units: &[u16]) -> String {
    let mut out = String::new();
    for &unit in units {
        match unit {
            0x3800..=0x47FF => {
                let value = unit - 0x3800;
                out.push(NAME_CHARS[(value & 0x3F) as usize] as char);
                out.push(NAME_CHARS[((value >> 6) & 0x3F) as usize] as char);
            }
            0x4800..=0x483F => out.push(NAME_CHARS[(unit - 0x4800) as usize] as char),
            0x4840 => out.push('!'),
            _ => out.push(char::from_u32(unit as u32).unwrap_or('?')),
        }
    }
    out
}

/// A cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Null,
    Int(i32),
    Str(String),
    /// A binary column: the stream's name (`Table.Key`).
    Stream(String),
}

impl Value {
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i32> {
        match self {
            Value::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null) || matches!(self, Value::Str(s) if s.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub kind: u16,
}

impl Column {
    pub fn is_string(&self) -> bool {
        self.kind & TYPE_STRING != 0
    }

    pub fn is_binary(&self) -> bool {
        self.kind & !TYPE_NULLABLE & !TYPE_KEY == TYPE_STRING | TYPE_VALID
    }

    pub fn is_key(&self) -> bool {
        self.kind & TYPE_KEY != 0
    }

    pub fn nullable(&self) -> bool {
        self.kind & TYPE_NULLABLE != 0
    }

    /// Bytes per cell, with `string_size` bytes per string reference.
    fn width(&self, string_size: usize) -> usize {
        if self.is_binary() {
            2
        } else if self.is_string() {
            string_size
        } else if self.kind & 0xFF <= 2 {
            2
        } else {
            4
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    /// The rows as maps from column name to value.
    pub fn records(&self) -> impl Iterator<Item = Record<'_>> {
        self.rows.iter().map(move |row| Record { table: self, row })
    }
}

/// A row with its table's column names.
#[derive(Clone, Copy, Debug)]
pub struct Record<'a> {
    table: &'a Table,
    pub row: &'a [Value],
}

impl<'a> Record<'a> {
    pub fn get(&self, column: &str) -> &'a Value {
        static NULL: Value = Value::Null;
        self.table.column(column).and_then(|i| self.row.get(i)).unwrap_or(&NULL)
    }

    /// A string cell ("" for NULL).
    pub fn str(&self, column: &str) -> &'a str {
        self.get(column).text().unwrap_or("")
    }

    pub fn int(&self, column: &str) -> Option<i32> {
        self.get(column).int()
    }
}

/// The summary information: the properties of interest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    pub subject: String,
    pub author: String,
    /// Platform and languages: `x64;1033`.
    pub template: String,
    /// The package code.
    pub revision: String,
    /// The schema (installer version needed).
    pub pages: i32,
    /// Source flags: 1 short names, 2 compressed, 4 administrative image,
    /// 8 no elevation needed.
    pub words: i32,
}

impl Summary {
    /// Parse an OLE property set stream (only the first section).
    pub fn parse(data: &[u8]) -> Summary {
        let u32_at = |at: usize| data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let mut summary = Summary::default();
        let section = u32_at(44) as usize;
        let count = u32_at(section + 4) as usize;
        for index in 0..count.min(64) {
            let id = u32_at(section + 8 + index * 8);
            let at = section + u32_at(section + 12 + index * 8) as usize;
            let kind = u32_at(at);
            let text = || -> String {
                let length = u32_at(at + 4) as usize;
                let bytes = data.get(at + 8..at + 8 + length).unwrap_or(&[]);
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                bytes[..end].iter().map(|&b| b as char).collect()
            };
            let number = || match kind {
                2 => u32_at(at + 4) as u16 as i16 as i32,
                _ => u32_at(at + 4) as i32,
            };
            match (id, kind) {
                (2, 30) => summary.title = text(),
                (3, 30) => summary.subject = text(),
                (4, 30) => summary.author = text(),
                (7, 30) => summary.template = text(),
                (9, 30) => summary.revision = text(),
                (14, 2 | 3) => summary.pages = number(),
                (15, 2 | 3) => summary.words = number(),
                _ => {}
            }
        }
        summary
    }

    /// The platform the package installs for (`Intel`, `x64`, `Arm64`).
    pub fn platform(&self) -> &str {
        self.template.split(';').next().unwrap_or("")
    }

    /// Its languages.
    pub fn languages(&self) -> Vec<u32> {
        self.template.split(';').nth(1).unwrap_or("").split(',').filter_map(|l| l.trim().parse().ok()).collect()
    }
}

/// An open database.
#[derive(Debug)]
pub struct Database {
    file: Cfb,
    pub strings: Vec<String>,
    pub codepage: u32,
    /// Streams by decoded name.
    streams: HashMap<String, usize>,
    pub tables: HashMap<String, Table>,
    pub summary: Summary,
}

fn decode_string(bytes: &[u8], codepage: u32) -> String {
    match codepage {
        65001 => String::from_utf8_lossy(bytes).into_owned(),
        _ => match core::str::from_utf8(bytes) {
            Ok(text) if bytes.is_ascii() => text.into(),
            _ => crate::win32::unicode::ansi_to_wide(bytes).iter().map(|&u| char::from_u32(u as u32).unwrap_or('?')).collect(),
        },
    }
}

impl Database {
    pub fn open(bytes: Vec<u8>) -> Result<Self, String> {
        let file = Cfb::parse(bytes)?;
        let mut streams = HashMap::new();
        for index in file.children(0) {
            if file.entries[index].kind == cfb::STREAM {
                streams.insert(decode_name(&file.entries[index].name), index);
            }
        }
        let read = |name: &str| streams.get(name).and_then(|&i| file.read(i).ok());
        let pool = read("!_StringPool").ok_or("no string pool")?;
        let data = read("!_StringData").unwrap_or_default();
        let u16_at = |at: usize| pool.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) as usize;
        let header = u16_at(0) | u16_at(2) << 16;
        let codepage = (header & 0x7FFF_FFFF) as u32;
        let string_size = if header & 0x8000_0000 != 0 { 3 } else { 2 };
        // Entry 0 is the header; string i is entry i (a long string takes
        // two entries: a zero one whose count is the length's high word).
        let mut strings = vec![String::new()];
        let count = pool.len() / 4;
        let (mut entry, mut offset) = (1, 0usize);
        while entry < count {
            let (length, refs) = (u16_at(entry * 4), u16_at(entry * 4 + 2));
            let length = if length == 0 && refs != 0 && entry + 1 < count {
                entry += 1;
                u16_at(entry * 4) | refs << 16
            } else {
                length
            };
            let end = (offset + length).min(data.len());
            strings.push(decode_string(&data[offset.min(end)..end], codepage));
            offset = end;
            entry += 1;
        }
        let mut db = Database { strings, codepage, streams, tables: HashMap::new(), summary: Summary::default(), file };
        db.summary = Summary::parse(&db.raw_stream("\u{5}SummaryInformation").unwrap_or_default());
        let string_of = |db: &Database, index: u32| db.strings.get(index as usize).cloned().unwrap_or_default();
        // _Columns: Table, Number, Name, Type.
        let columns_meta = [
            Column { name: "Table".into(), kind: TYPE_STRING | TYPE_VALID | TYPE_KEY | 64 },
            Column { name: "Number".into(), kind: TYPE_VALID | TYPE_KEY | 2 },
            Column { name: "Name".into(), kind: TYPE_STRING | TYPE_VALID | 64 },
            Column { name: "Type".into(), kind: TYPE_VALID | 2 },
        ];
        let raw = db.raw_stream("!_Columns").unwrap_or_default();
        let cells = Self::cells(&raw, &columns_meta, string_size);
        let mut layouts: HashMap<String, Vec<(i32, Column)>> = HashMap::new();
        for row in cells {
            let table = string_of(&db, row[0]);
            let number = row[1] as i32 - 0x8000;
            let name = string_of(&db, row[2]);
            let kind = (row[3] ^ 0x8000) as u16;
            layouts.entry(table).or_default().push((number, Column { name, kind }));
        }
        // _Tables lists every table, even those without columns' rows.
        let table_names = Self::cells(&db.raw_stream("!_Tables").unwrap_or_default(), &columns_meta[..1], string_size);
        for row in table_names {
            layouts.entry(string_of(&db, row[0])).or_default();
        }
        for (name, mut layout) in layouts {
            layout.sort_by_key(|(n, _)| *n);
            let columns: Vec<Column> = layout.into_iter().map(|(_, c)| c).filter(|c| c.kind & TYPE_TEMPORARY == 0).collect();
            let raw = db.raw_stream(&format!("!{name}")).unwrap_or_default();
            let mut table = Table { columns: columns.clone(), rows: Vec::new() };
            for row in Self::cells(&raw, &columns, string_size) {
                let mut values = Vec::with_capacity(columns.len());
                for (column, &cell) in columns.iter().zip(&row) {
                    values.push(if cell == 0 {
                        Value::Null
                    } else if column.is_binary() {
                        Value::Stream(String::new())
                    } else if column.is_string() {
                        Value::Str(string_of(&db, cell))
                    } else if column.width(string_size) == 2 {
                        Value::Int((cell ^ 0x8000) as u16 as i16 as i32)
                    } else {
                        Value::Int((cell ^ 0x8000_0000) as i32)
                    });
                }
                // A binary cell's stream is named by the row's keys.
                let keys: Vec<String> = columns
                    .iter()
                    .zip(&values)
                    .filter(|(c, _)| c.is_key())
                    .map(|(_, v)| match v {
                        Value::Str(s) => s.clone(),
                        Value::Int(i) => i.to_string(),
                        _ => String::new(),
                    })
                    .collect();
                for value in values.iter_mut() {
                    if let Value::Stream(stream) = value {
                        *stream = format!("{name}.{}", keys.join("."));
                    }
                }
                table.rows.push(values);
            }
            db.tables.insert(name, table);
        }
        Ok(db)
    }

    /// The cells of a table stream, column after column, as raw numbers.
    fn cells(raw: &[u8], columns: &[Column], string_size: usize) -> Vec<Vec<u32>> {
        let row_size: usize = columns.iter().map(|c| c.width(string_size)).sum();
        if row_size == 0 {
            return Vec::new();
        }
        let rows = raw.len() / row_size;
        let mut out = vec![Vec::with_capacity(columns.len()); rows];
        let mut at = 0;
        for column in columns {
            let width = column.width(string_size);
            for row in out.iter_mut() {
                let mut value = 0u32;
                for byte in 0..width {
                    value |= (raw[at + byte] as u32) << (8 * byte);
                }
                row.push(value);
                at += width;
            }
        }
        out
    }

    /// A stream by its decoded name (`!Table`, `Binary.Name`, `cab1.cab`).
    pub fn raw_stream(&self, name: &str) -> Option<Vec<u8>> {
        let &index = self.streams.get(name)?;
        self.file.read(index).ok()
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    /// A table's records (none if the table is not there).
    pub fn records(&self, name: &str) -> Vec<Record<'_>> {
        self.tables.get(name).map(|t| t.records().collect()).unwrap_or_default()
    }

    /// The package without the root streams `skip` (by decoded name), as a
    /// compound file: what Windows Installer caches is the package without
    /// its embedded cabinets (#482: LibreOffice's 376 MB package is a
    /// database of a few MB, its language transforms (storages) and its
    /// cabinet).
    pub fn without_streams(&self, skip: &[String]) -> Option<Vec<u8>> {
        fn nodes(file: &Cfb, storage: usize, skip: &[String], depth: u32) -> Option<Vec<cfb::Node>> {
            // A storage inside itself (a corrupt file): given up.
            if depth > 16 {
                return None;
            }
            let mut out = Vec::new();
            for index in file.children(storage) {
                let entry = &file.entries[index];
                match entry.kind {
                    cfb::STREAM if storage == 0 && skip.iter().any(|name| *name == decode_name(&entry.name)) => {}
                    cfb::STREAM => out.push(cfb::Node::Stream(entry.name.clone(), file.read(index).ok()?)),
                    cfb::STORAGE => out.push(cfb::Node::Storage(entry.name.clone(), entry.meta(), nodes(file, index, &[], depth + 1)?)),
                    _ => return None,
                }
            }
            Some(out)
        }
        let root = nodes(&self.file, 0, skip, 0)?;
        Some(cfb::build_tree_with(&root, self.file.entries.first()?.meta()))
    }

    /// The embedded cabinets' stream names (`Media` rows' `#name`).
    pub fn embedded_cabinets(&self) -> Vec<String> {
        self.records("Media").iter().filter_map(|r| r.str("Cabinet").strip_prefix('#').map(String::from)).collect()
    }

    /// The names of the streams.
    pub fn stream_names(&self) -> impl Iterator<Item = &String> {
        self.streams.keys()
    }
}

/// Build a package: tables (name, columns, rows) and extra streams, for
/// tests and packages OTW makes.
pub fn build(tables: &[(&str, Vec<Column>, Vec<Vec<Value>>)], extra: &[(&str, Vec<u8>)], summary: Option<&Summary>) -> Vec<u8> {
    let mut strings: Vec<String> = vec![String::new()];
    let mut index = HashMap::new();
    let mut intern = |text: &str| -> u32 {
        if text.is_empty() {
            return 0;
        }
        *index.entry(text.to_string()).or_insert_with(|| {
            strings.push(text.to_string());
            strings.len() as u32 - 1
        })
    };
    let columns_meta = [
        Column { name: "Table".into(), kind: TYPE_STRING | TYPE_VALID | TYPE_KEY | 64 },
        Column { name: "Number".into(), kind: TYPE_VALID | TYPE_KEY | 2 },
        Column { name: "Name".into(), kind: TYPE_STRING | TYPE_VALID | 64 },
        Column { name: "Type".into(), kind: TYPE_VALID | 2 },
    ];
    let mut streams: Vec<(Vec<u16>, Vec<u8>)> = Vec::new();
    let encode = |rows: &[Vec<u32>], columns: &[Column]| -> Vec<u8> {
        let mut out = Vec::new();
        for (c, column) in columns.iter().enumerate() {
            for row in rows {
                out.extend_from_slice(&row[c].to_le_bytes()[..column.width(2)]);
            }
        }
        out
    };
    let mut column_rows = Vec::new();
    let mut table_rows = Vec::new();
    for (name, columns, rows) in tables {
        table_rows.push(vec![intern(name)]);
        for (number, column) in columns.iter().enumerate() {
            column_rows.push(vec![intern(name), number as u32 + 1 + 0x8000, intern(&column.name), (column.kind ^ 0x8000) as u32]);
        }
        let cells: Vec<Vec<u32>> = rows
            .iter()
            .map(|row| {
                columns
                    .iter()
                    .zip(row)
                    .map(|(column, value)| match value {
                        Value::Null | Value::Stream(_) => if column.is_binary() && matches!(value, Value::Stream(_)) { 1 } else { 0 },
                        Value::Str(text) => intern(text),
                        Value::Int(v) if column.width(2) == 2 => (*v as u32 ^ 0x8000) & 0xFFFF,
                        Value::Int(v) => *v as u32 ^ 0x8000_0000,
                    })
                    .collect()
            })
            .collect();
        streams.push((encode_name(name, true), encode(&cells, columns)));
    }
    streams.push((encode_name("_Tables", true), encode(&table_rows, &columns_meta[..1])));
    streams.push((encode_name("_Columns", true), encode(&column_rows, &columns_meta)));
    let mut pool = Vec::new();
    // UTF-8 strings (code page 65001).
    pool.extend_from_slice(&65001u32.to_le_bytes());
    let mut data = Vec::new();
    for text in strings.iter().skip(1) {
        pool.extend_from_slice(&(text.len() as u16).to_le_bytes());
        pool.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(text.as_bytes());
    }
    streams.push((encode_name("_StringPool", true), pool));
    streams.push((encode_name("_StringData", true), data));
    for (name, bytes) in extra {
        streams.push((encode_name(name, false), bytes.clone()));
    }
    if let Some(summary) = summary {
        streams.push(("\u{5}SummaryInformation".encode_utf16().collect(), summary_stream(summary)));
    }
    cfb::build(&streams)
}

/// An OLE property set holding a summary.
fn summary_stream(summary: &Summary) -> Vec<u8> {
    let mut properties: Vec<(u32, Vec<u8>)> = Vec::new();
    let text = |value: &str| {
        let mut bytes = 30u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&(value.len() as u32 + 1).to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
        bytes.push(0);
        bytes.resize(bytes.len().div_ceil(4) * 4, 0);
        bytes
    };
    let number = |value: i32| [3u32.to_le_bytes(), (value as u32).to_le_bytes()].concat();
    properties.push((2, text(&summary.title)));
    properties.push((7, text(&summary.template)));
    properties.push((9, text(&summary.revision)));
    properties.push((14, number(summary.pages)));
    properties.push((15, number(summary.words)));
    let mut section = Vec::new();
    let header = 8 + properties.len() * 8;
    let mut offset = header;
    let mut table = Vec::new();
    let mut body = Vec::new();
    for (id, bytes) in &properties {
        table.extend_from_slice(&id.to_le_bytes());
        table.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += bytes.len();
        body.extend_from_slice(bytes);
    }
    section.extend_from_slice(&(offset as u32).to_le_bytes());
    section.extend_from_slice(&(properties.len() as u32).to_le_bytes());
    section.extend_from_slice(&table);
    section.extend_from_slice(&body);
    let mut stream = vec![0xFE, 0xFF, 0, 0, 6, 2, 1, 0];
    stream.extend_from_slice(&[0; 16]);
    stream.extend_from_slice(&1u32.to_le_bytes());
    stream.extend_from_slice(&[0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9]);
    stream.extend_from_slice(&48u32.to_le_bytes());
    stream.extend_from_slice(&section);
    stream
}

/// Column kinds for building packages.
pub fn string_column(name: &str, key: bool, nullable: bool) -> Column {
    Column { name: name.into(), kind: TYPE_STRING | TYPE_VALID | 255 | if key { TYPE_KEY } else { 0 } | if nullable { TYPE_NULLABLE } else { 0 } }
}

pub fn int_column(name: &str, width: u16, key: bool, nullable: bool) -> Column {
    Column { name: name.into(), kind: TYPE_VALID | width | if key { TYPE_KEY } else { 0 } | if nullable { TYPE_NULLABLE } else { 0 } }
}

pub fn binary_column(name: &str) -> Column {
    Column { name: name.into(), kind: TYPE_STRING | TYPE_VALID | TYPE_NULLABLE }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn stream_names_round_trip() {
        assert_eq!(decode_name(&encode_name("_StringPool", true)), "!_StringPool");
        assert_eq!(decode_name(&encode_name("Binary.WixDepCA", false)), "Binary.WixDepCA");
        // Characters outside the name alphabet stay as they are.
        assert_eq!(decode_name(&encode_name("a b", false)), "a b");
        assert_eq!(encode_name("ab", false), [0x3800 + 36 + (37 << 6)]);
    }

    #[test]
    fn tables_round_trip_through_a_package() {
        let property = vec![string_column("Property", true, false), string_column("Value", false, false)];
        let component = vec![
            string_column("Component", true, false),
            int_column("Attributes", 2, false, false),
            int_column("Size", 4, false, true),
        ];
        let binary = vec![string_column("Name", true, false), binary_column("Data")];
        let summary = Summary { template: "x64;1033".into(), revision: "{1-2}".into(), words: 2, pages: 200, ..Default::default() };
        let package = build(
            &[
                ("Property", property, vec![
                    vec![Value::Str("ProductCode".into()), Value::Str("{ABC}".into())],
                    vec![Value::Str("Name".into()), Value::Str("Zażółć".into())],
                ]),
                ("Component", component, vec![vec![Value::Str("C1".into()), Value::Int(-2), Value::Null], vec![Value::Str("C2".into()), Value::Int(260), Value::Int(100_000)]]),
                ("Binary", binary, vec![vec![Value::Str("Dll".into()), Value::Stream(String::new())]]),
            ],
            &[("Binary.Dll", b"MZ...".to_vec())],
            Some(&summary),
        );
        let db = Database::open(package).unwrap();
        let properties = db.records("Property");
        assert_eq!(properties[0].str("Value"), "{ABC}");
        assert_eq!(properties[1].str("Value"), "Zażółć");
        let components = db.records("Component");
        assert_eq!((components[0].int("Attributes"), components[0].get("Size")), (Some(-2), &Value::Null));
        assert_eq!((components[1].int("Attributes"), components[1].int("Size")), (Some(260), Some(100_000)));
        let stream = db.records("Binary")[0].get("Data").clone();
        assert_eq!(stream, Value::Stream("Binary.Dll".into()));
        assert_eq!(db.raw_stream("Binary.Dll").unwrap(), b"MZ...");
        assert_eq!(db.summary.platform(), "x64");
        assert_eq!(db.summary.languages(), [1033]);
        assert_eq!((db.summary.words, db.summary.pages, db.summary.revision.as_str()), (2, 200, "{1-2}"));
        assert!(db.table("Missing").is_none());
    }
}
