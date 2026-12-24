//! What listing the fonts reads, through a file layer that counts (#1993).

use super::*;
use crate::platform::path::Path;

/// The drive's files, each read written down; written files kept in
/// memory (the face index).
#[derive(Default)]
struct Counting {
    reads: Mutex<Vec<(PathBuf, u64, usize, bool)>>,
    written: Mutex<HashMap<PathBuf, Vec<u8>>>,
    writes: Mutex<usize>,
}

impl Counting {
    /// The reads so far (path, offset, length, whole), and none after.
    fn take(&self) -> Vec<(PathBuf, u64, usize, bool)> {
        std::mem::take(&mut *self.reads.lock().unwrap())
    }
}

impl FontFiles for Counting {
    fn read_at(&self, path: &Path, offset: u64, out: &mut [u8]) -> Option<usize> {
        let n = Disk.read_at(path, offset, out)?;
        self.reads.lock().unwrap().push((path.to_path_buf(), offset, n, false));
        Some(n)
    }
    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        if let Some(bytes) = self.written.lock().unwrap().get(path) {
            return Some(bytes.clone());
        }
        let bytes = Disk.read(path)?;
        self.reads.lock().unwrap().push((path.to_path_buf(), 0, bytes.len(), true));
        Some(bytes)
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> bool {
        *self.writes.lock().unwrap() += 1;
        self.written.lock().unwrap().insert(path.to_path_buf(), bytes.to_vec());
        true
    }
}

fn own() -> Vec<PathBuf> {
    vec![own_fonts_dir()]
}

/// A database's faces and files, to compare two.
fn listed(db: &FontDb) -> (String, Vec<(String, u64)>, Vec<(String, Vec<usize>)>) {
    (
        format!("{:?}", db.faces),
        db.files.iter().map(|f| (f.guest_name.clone(), f.size)).collect(),
        db.families.iter().map(|f| (f.name.clone(), f.faces.clone())).collect(),
    )
}

#[test]
fn listing_the_fonts_reads_their_headers_not_the_files() {
    // A cold Firefox start read every font of the set whole, 20 MB, to
    // list them: Droid Sans Fallback's 3.8 MB in 985 reads.
    let io = Arc::new(Counting::default());
    let db = FontDb::load_with(&own(), io.clone(), None);
    let reads = io.take();
    assert!(db.files.len() > 40, "{} files", db.files.len());
    assert!(reads.iter().all(|r| !r.3), "a file read whole: {:?}", reads.iter().find(|r| r.3));
    let size: u64 = db.files.iter().map(|f| f.size).sum();
    let bytes: usize = reads.iter().map(|r| r.2).sum();
    // About 6 KiB a file (the `name` table, mostly) of 23 MB.
    assert!(bytes as u64 * 50 < size, "{bytes} bytes read of {size}");
    let mut by_file: HashMap<&Path, Vec<(u64, usize)>> = HashMap::new();
    for (path, offset, n, _) in &reads {
        by_file.entry(path).or_default().push((*offset, *n));
    }
    for (path, file) in &by_file {
        // The directory, then the tables (neighbours in one read), none
        // read twice.
        assert!(file.len() <= 6, "{}: {} reads", path.display(), file.len());
        let mut spans: Vec<(u64, u64)> = file.iter().map(|&(at, n)| (at, at + n as u64)).collect();
        spans.sort_unstable();
        assert!(spans.windows(2).all(|p| p[0].1 <= p[1].0), "{}: read twice: {spans:?}", path.display());
    }
    let droid = db.files.iter().find(|f| f.guest_name == "DROIDSANSFALLBACKFULL.TTF").expect("Droid Sans Fallback");
    let droid_bytes: usize = by_file[droid.path.as_path()].iter().map(|r| r.1).sum();
    assert!(droid_bytes < 16 << 10, "Droid Sans Fallback: {droid_bytes} bytes");
}

#[test]
fn the_faces_listed_from_the_headers_are_those_of_the_whole_files() {
    let db = FontDb::load(&own());
    let mut paths = Vec::new();
    walk(&own_fonts_dir(), &mut paths, 0);
    let mut want = Vec::new();
    for (path, _) in paths {
        let data = std::fs::read(&path).unwrap();
        let offsets: Vec<usize> = if data.starts_with(b"ttcf") { (0..be32(&data, 8) as usize).map(|i| be32(&data, 12 + i * 4) as usize).collect() } else { vec![0] };
        let file = want.iter().map(|f: &Face| f.file + 1).max().unwrap_or(0);
        for (index, offset) in offsets.into_iter().enumerate() {
            want.extend(describe_all(&data, file, offset, index as u32));
        }
    }
    let got: Vec<&Face> = db.faces.iter().filter(|f| db.files[f.file].embedded.is_none()).collect();
    assert_eq!(format!("{got:?}"), format!("{:?}", want.iter().collect::<Vec<_>>()));
}

#[test]
fn a_second_start_reads_no_font_file_to_list_them() {
    let io = Arc::new(Counting::default());
    let index = PathBuf::from("/index/OTWFONTS.IDX");
    let first = FontDb::load_with(&own(), io.clone(), Some(&index));
    assert!(!io.take().is_empty());
    assert_eq!(*io.writes.lock().unwrap(), 1);
    let second = FontDb::load_with(&own(), io.clone(), Some(&index));
    assert_eq!(io.take(), [], "font files read");
    // Unchanged, the index is not written again.
    assert_eq!(*io.writes.lock().unwrap(), 1);
    assert_eq!(listed(&second), listed(&first));
    // And a face's file is read when its glyphs are needed: whole, once.
    let face = second.families[second.family_index("DejaVu Sans").unwrap()].faces[0];
    let data = second.face_data(face);
    assert!(data.glyph_index('A' as u32) != 0);
    let _ = second.face_data(face);
    let reads = io.take();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(reads[0].3 && reads[0].2 as u64 == second.files[second.faces[face].file].size);
}

#[test]
fn a_file_changed_since_the_index_was_made_is_read_again_alone() {
    let own = own_fonts_dir();
    let dir = crate::win32::crt::TestDir::new("font-index");
    for file in ["DejaVuSans.ttf", "LiberationSans-Regular.ttf", "tahoma.ttf"] {
        std::fs::copy(own.join(file), dir.join(file)).unwrap();
    }
    let io = Arc::new(Counting::default());
    let index = dir.join("OTWFONTS.IDX");
    let dirs = vec![dir.to_path_buf()];
    let first = FontDb::load_with(&dirs, io.clone(), Some(&index));
    io.take();
    // Another size: a byte more at its end.
    let mut bytes = std::fs::read(dir.join("tahoma.ttf")).unwrap();
    bytes.push(0);
    std::fs::write(dir.join("tahoma.ttf"), &bytes).unwrap();
    std::fs::remove_file(dir.join("LiberationSans-Regular.ttf")).unwrap();
    let second = FontDb::load_with(&dirs, io.clone(), Some(&index));
    let read: std::collections::BTreeSet<PathBuf> = io.take().into_iter().map(|r| r.0).collect();
    assert_eq!(read, [dir.join("tahoma.ttf")].into());
    assert_eq!(*io.writes.lock().unwrap(), 2);
    assert_eq!(second.files.iter().map(|f| f.guest_name.as_str()).collect::<Vec<_>>(), ["DEJAVUSANS.TTF", "TAHOMA.TTF", "OTWCAPTION.TTF"]);
    assert_eq!(second.faces[1].file, 1);
    assert_eq!(format!("{:?}", Face { file: 0, ..second.faces[1].clone() }), format!("{:?}", Face { file: 0, ..first.faces[2].clone() }));
    // The index now says so: a third start reads nothing.
    FontDb::load_with(&dirs, io.clone(), Some(&index));
    assert_eq!(io.take(), []);
}

#[test]
fn the_index_keeps_every_field_of_a_face_and_refuses_what_it_did_not_write() {
    let face = Face {
        file: 3,
        index: 1,
        family: "Bahnschrift".into(),
        face_name: "SemiBold Condensed".into(),
        full_name: "Bahnschrift SemiBold Condensed".into(),
        postscript: "Bahnschrift-SemiBoldCondensed".into(),
        win_family: "Bahnschrift SemiBold Condensed".into(),
        win_subfamily: "標準".into(),
        weight: 600,
        stretch: 3,
        style: 1,
        symbol: true,
        units_per_em: 2048,
        ascent: 2000,
        descent: 500,
        win_ascent: 2100,
        win_descent: 600,
        line_gap: -7,
        cap_height: 1400,
        x_height: 1000,
        underline_position: -150,
        underline_thickness: 100,
        strikeout_position: 600,
        strikeout_thickness: 90,
        glyph_count: 65535,
        instance: vec![600.0, 75.5],
    };
    let stamp = index::Stamp { size: 123_456, written: 0x01DA_0000_1234_5678 };
    let kept: index::Index = [("C:\\WINDOWS\\FONTS\\BAHN.TTF".to_string(), (stamp, vec![face.clone()])), ("EMPTY.TTF".to_string(), (stamp, Vec::new()))].into();
    let bytes = index::encode(&kept);
    let back = index::decode(&bytes).expect("decoded");
    assert_eq!(back.len(), 2);
    let (got_stamp, faces) = &back["C:\\WINDOWS\\FONTS\\BAHN.TTF"];
    assert_eq!(*got_stamp, stamp);
    // The face's file is the database's to give.
    assert_eq!(format!("{:?}", faces[0]), format!("{:?}", Face { file: 0, ..face }));
    assert!(back["EMPTY.TTF"].1.is_empty());
    assert!(index::decode(&bytes[..bytes.len() - 1]).is_none(), "cut short");
    assert!(index::decode(&[bytes.as_slice(), &[0]].concat()).is_none(), "more after it");
    let mut other = bytes.clone();
    other[7] = 2;
    assert!(index::decode(&other).is_none(), "another version");
    assert!(index::decode(b"").is_none());
}

#[test]
fn a_faces_table_is_read_alone_until_its_file_is_read_whole() {
    // Firefox asks each face it lists for tables and HasVariations: that
    // read every font file whole at its start.
    let io = Arc::new(Counting::default());
    let db = FontDb::load_with(&own(), io.clone(), None);
    io.take();
    let face = db.families[db.family_index("DejaVu Sans").unwrap()].faces[0];
    let file = &db.files[db.faces[face].file];
    let whole = FaceData::parse(Arc::new(std::fs::read(&file.path).unwrap()), 0);
    for tag in [b"cmap", b"name", b"OS/2", b"hmtx"] {
        let (at, bytes) = db.table(face, tag).expect("a table");
        assert_eq!((at, bytes.as_slice()), (whole.tables[tag].0, whole.table(tag).unwrap()), "{}", String::from_utf8_lossy(tag));
    }
    assert!(db.table(face, b"fvar").is_none());
    assert!(!db.varies(face));
    let reads = io.take();
    assert!(reads.iter().all(|r| !r.3), "read whole");
    // The directory once, then each table once (fvar: none to read).
    assert_eq!(reads.len(), 5, "{reads:?}");
    let tables: usize = [b"cmap", b"name", b"OS/2", b"hmtx"].iter().map(|t| whole.tables[*t].1).sum();
    assert_eq!(reads.iter().map(|r| r.2).sum::<usize>(), 12 + 64 * 16 + tables);
    // Asked again: nothing read.
    let _ = db.table(face, b"cmap");
    assert!(!db.varies(face));
    assert_eq!(io.take(), []);
    // Once the file is read whole (its glyphs drawn), its tables come
    // from it.
    let _ = db.face_data(face);
    assert_eq!(io.take().len(), 1);
    assert_eq!(db.table(face, b"head").map(|(at, b)| (at, b.to_vec())), Some((whole.tables[b"head"].0, whole.table(b"head").unwrap().to_vec())));
    assert_eq!(io.take(), []);
}

#[test]
fn a_variable_fonts_axes_come_from_its_fvar_alone() {
    let io = Arc::new(Counting::default());
    let db = FontDb::load_with(&own(), io.clone(), None);
    io.take();
    let face = (0..db.faces.len()).find(|&f| db.files[db.faces[f].file].guest_name.starts_with("INCONSOLATA")).expect("Inconsolata");
    let whole = db.files[db.faces[face].file].path.clone();
    let parsed = FaceData::parse(Arc::new(std::fs::read(&whole).unwrap()), 0);
    assert_eq!(format!("{:?}", db.axes(face)), format!("{:?}", parsed.axes()));
    assert_eq!(db.varies(face), parsed.axes().iter().any(|a| a.min < a.max));
    assert!(io.take().iter().all(|r| !r.3));
}

#[test]
fn spans_close_together_are_read_at_once() {
    assert_eq!(files::merged(vec![(5000, 6000), (0, 100), (50, 200), (1100, 1200), (9000, 20000)], 10000), [(0, 1200), (5000, 6000), (9000, 10000)]);
    assert_eq!(files::merged(vec![(10, 10), (20000, 30000)], 10000), []);
    assert_eq!(files::unread((0, 100), &[(10, 20), (50, 60)]), [(0, 10), (20, 50), (60, 100)]);
    assert_eq!(files::unread((0, 100), &[(0, 1036)]), []);
    assert_eq!(files::unread((900, 2000), &[(0, 1036)]), [(1036, 2000)]);
}
