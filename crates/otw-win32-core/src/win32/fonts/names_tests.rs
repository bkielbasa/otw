//! A stand-in's `name` table lists the Windows families it stands for
//! (#2364, #2317): VS Code 1.151.1's renderer (Chromium) dropped
//! Inconsolata, loaded for "Consolas", and Liberation Mono, loaded for
//! "Courier New", because neither name was in the font's `name` table,
//! and drew its terminal in the last font it tried, a proportional one,
//! in cells as wide as its widest letter.

use super::names::name_table_with_families;
use super::*;

/// A `name` table of these records (platform, encoding, language, name
/// ID, text), Unicode ones in UTF-16BE, with `tags` bytes of format 1's
/// language tags between the records and the strings.
fn table(format: u16, records: &[(u16, u16, u16, u16, &str)], tags: &[u8]) -> Vec<u8> {
    let mut storage = Vec::new();
    let mut out = Vec::new();
    out.extend_from_slice(&format.to_be_bytes());
    out.extend_from_slice(&(records.len() as u16).to_be_bytes());
    out.extend_from_slice(&((6 + records.len() * 12 + tags.len()) as u16).to_be_bytes());
    for &(platform, encoding, language, id, text) in records {
        let bytes: Vec<u8> = if platform == 1 { text.bytes().collect() } else { text.encode_utf16().flat_map(u16::to_be_bytes).collect() };
        for field in [platform, encoding, language, id, bytes.len() as u16, storage.len() as u16] {
            out.extend_from_slice(&field.to_be_bytes());
        }
        storage.extend_from_slice(&bytes);
    }
    out.extend_from_slice(tags);
    out.extend_from_slice(&storage);
    out
}

/// Every record of a `name` table, in the table's order.
fn records(table: &[u8]) -> Vec<(u16, u16, u16, u16, String)> {
    let strings = be16(table, 4) as usize;
    (0..be16(table, 2) as usize)
        .map(|i| {
            let r = 6 + i * 12;
            let (platform, length, offset) = (be16(table, r), be16(table, r + 8) as usize, be16(table, r + 10) as usize);
            let bytes = &table[strings + offset..strings + offset + length];
            let text = if platform == 1 {
                bytes.iter().map(|&b| b as char).collect()
            } else {
                String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<u16>>())
            };
            (platform, be16(table, r + 2), be16(table, r + 4), be16(table, r + 6), text)
        })
        .collect()
}

/// The family names (name ID 1) of a table, in its order.
fn families(table: &[u8]) -> Vec<String> {
    records(table).into_iter().filter(|r| r.3 == 1).map(|r| r.4).collect()
}

#[test]
fn family_names_are_added_after_the_fonts_own_and_every_record_stays() {
    let own = [(1, 0, 0, 1, "Own"), (1, 0, 0, 4, "Own Regular"), (3, 1, 0x409, 1, "Own"), (3, 1, 0x409, 2, "Regular"), (3, 1, 0x409, 4, "Own Regular"), (3, 1, 0x415, 1, "Wlasny")];
    let before = table(0, &own, &[]);
    let after = name_table_with_families(&before, &["Consolas".to_string(), "Lucida Console".to_string()]).unwrap();
    let text = |r: &(u16, u16, u16, u16, &str)| (r.0, r.1, r.2, r.3, r.4.to_string());
    let mut expected: Vec<_> = own.iter().map(text).collect();
    // After the font's own English family name, before its subfamily:
    // the records stay sorted by platform, encoding, language and ID.
    expected.insert(3, (3, 1, 0x409, 1, "Consolas".to_string()));
    expected.insert(4, (3, 1, 0x409, 1, "Lucida Console".to_string()));
    assert_eq!(records(&after), expected);
    let keys: Vec<_> = records(&after).into_iter().map(|r| (r.0, r.1, r.2, r.3)).collect();
    assert!(keys.windows(2).all(|w| w[0] <= w[1]), "{keys:?}");
    // The best English name is still the font's own.
    assert_eq!(name_string(&after, (0, after.len()), 1).as_deref(), Some("Own"));
    assert_eq!(name_string(&after, (0, after.len()), 4).as_deref(), Some("Own Regular"));
}

#[test]
fn a_table_without_a_windows_family_name_gets_them_in_their_sorted_place() {
    // Only Macintosh records, and only later Windows ones.
    let after = name_table_with_families(&table(0, &[(1, 0, 0, 1, "Own")], &[]), &["Arial".to_string()]).unwrap();
    assert_eq!(records(&after), [(1, 0, 0, 1, "Own".to_string()), (3, 1, 0x409, 1, "Arial".to_string())]);
    let after = name_table_with_families(&table(0, &[(3, 1, 0x409, 4, "Own Regular")], &[]), &["Arial".to_string()]).unwrap();
    assert_eq!(records(&after), [(3, 1, 0x409, 1, "Arial".to_string()), (3, 1, 0x409, 4, "Own Regular".to_string())]);
}

#[test]
fn format_1s_language_tags_stay_between_the_records_and_the_strings() {
    // One language tag record (count 1; length 4, offset 6 into the strings).
    let tags = [0, 1, 0, 4, 0, 6];
    let before = table(1, &[(3, 1, 0x409, 1, "Own"), (3, 1, 0x8000, 1, "Eigen")], &tags);
    let after = name_table_with_families(&before, &["Arial".to_string()]).unwrap();
    assert_eq!(be16(&after, 0), 1);
    assert_eq!(families(&after), ["Own", "Arial", "Eigen"]);
    let strings = be16(&after, 4) as usize;
    assert_eq!(strings, 6 + 3 * 12 + tags.len());
    assert_eq!(after[strings - tags.len()..strings], tags);
    // The strings the old records and tags point at have not moved.
    let old_strings = be16(&before, 4) as usize;
    assert_eq!(after[strings..strings + before.len() - old_strings], before[old_strings..]);
}

#[test]
fn nothing_to_add_or_no_table_is_none() {
    let own = table(0, &[(3, 1, 0x409, 1, "Own")], &[]);
    assert_eq!(name_table_with_families(&own, &[]), None);
    assert_eq!(name_table_with_families(&[0, 0, 0], &["Arial".to_string()]), None);
    // More records than the table has room for before its strings.
    let mut cut = own.clone();
    cut[3] = 9;
    assert_eq!(name_table_with_families(&cut, &["Arial".to_string()]), None);
    // Strings that begin past the table's end.
    let mut far = own;
    far[4] = 0x7f;
    assert_eq!(name_table_with_families(&far, &["Arial".to_string()]), None);
}

/// The face of OTW's set with this full name.
fn face(db: &FontDb, full_name: &str) -> usize {
    db.faces.iter().position(|f| f.full_name == full_name).unwrap_or_else(|| panic!("{full_name} is in OTW's set"))
}

#[test]
fn a_stand_in_knows_the_windows_families_it_stands_for() {
    let db = db();
    assert_eq!(db.windows_names(face(db, "Inconsolata SemiExpanded")), ["Consolas"]);
    assert_eq!(db.windows_names(face(db, "Inconsolata SemiExpanded Bold")), ["Consolas"]);
    assert!(db.windows_names(face(db, "Liberation Mono")).contains(&"Courier New".to_string()));
    assert!(db.windows_names(face(db, "Liberation Sans")).contains(&"Arial".to_string()));
    assert!(db.windows_names(face(db, "Liberation Serif")).contains(&"Times New Roman".to_string()));
    assert!(db.windows_names(face(db, "Selawik")).contains(&"Segoe UI".to_string()));
    // Wine's Tahoma is Tahoma itself: its own family is no stand-in name.
    let tahoma = db.windows_names(face(db, "Tahoma"));
    assert!(!tahoma.iter().any(|n| n == "Tahoma"), "{tahoma:?}");
    // No such face; and a program's own files stand for nothing.
    assert!(db.windows_names(usize::MAX).is_empty());
    let bytes = std::fs::read(own_fonts_dir().join("Inconsolata-SemiExpanded.ttf")).unwrap();
    let own = FontDb::from_bytes(vec![("FONT0.TTF".into(), Arc::new(bytes))]);
    assert!(own.windows_names(0).is_empty());
}

#[test]
fn the_font_files_own_name_table_gains_the_windows_family() {
    let db = db();
    let mono = face(db, "Inconsolata SemiExpanded");
    let (_, name) = db.table(mono, b"name").unwrap();
    let own = families(&name);
    assert!(!own.iter().any(|n| n == "Consolas"), "{own:?}");
    let with = name_table_with_families(&name, &db.windows_names(mono)).unwrap();
    let mut expected = own.clone();
    let at = records(&with).iter().filter(|r| r.3 == 1).position(|r| r.4 == "Consolas").unwrap();
    expected.insert(at, "Consolas".to_string());
    assert_eq!(families(&with), expected);
    // Its own names are the best ones still.
    for id in [1, 2, 4, 6] {
        assert_eq!(name_string(&with, (0, with.len()), id), name_string(&name, (0, name.len()), id), "name {id}");
    }
}

#[test]
fn a_file_of_the_set_is_found_again_by_its_bytes() {
    let db = db();
    let bytes = std::fs::read(own_fonts_dir().join("LiberationMono-Regular.ttf")).unwrap();
    assert_eq!(db.face_of_bytes(&bytes, 0), Some(face(db, "Liberation Mono")));
    // No such face in it; other bytes of the same length; another length.
    assert_eq!(db.face_of_bytes(&bytes, 1), None);
    let mut other = bytes.clone();
    let last = other.len() - 1;
    other[last] ^= 1;
    assert_eq!(db.face_of_bytes(&other, 0), None);
    assert_eq!(db.face_of_bytes(&bytes[..last], 0), None);
    assert_eq!(db.face_of_bytes(&[], 0), None);
}
