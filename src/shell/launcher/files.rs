//! The index of the user's files the launcher searches: their folders
//! (Desktop, Documents, Downloads, Pictures, Music, Videos and the rest of
//! the profile, not AppData), scanned a few folders at a time in the
//! background so the desktop never waits, and scanned again when it goes
//! stale (the old index answers meanwhile).
//!
//! Each name keeps its folded form (without case or accents,
//! `shell::fold`) and the letters it has (a 64-bit set),
//! so a query skips most names with one AND before any real matching:
//! 100,000 names answer well inside a frame.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::super::fold::{self, Fold};
use super::super::volume::VolPath;
use super::fuzzy;

/// The most names kept.
pub const MAX_ENTRIES: usize = 250_000;
/// How deep below a root it goes.
const MAX_DEPTH: usize = 12;

/// Folders never indexed: programs' own data, caches, the bin.
fn skipped(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.') || name.starts_with('$') || matches!(lower.as_str(), "appdata" | "application data" | "local settings" | "node_modules" | "cookies" | "temporary internet files" | "temp" | "cache" | "__pycache__" | "target")
}

#[derive(Clone, Debug)]
pub struct Record {
    pub name: String,
    /// The name without case or accents.
    loose: String,
    bits: u64,
    /// The folder it is in (an index into `dirs`).
    parent: u32,
    pub dir: bool,
}

#[derive(Clone, Debug, Default)]
struct Scan {
    records: Vec<Record>,
    dirs: Vec<VolPath>,
    pending: VecDeque<(u32, usize)>,
}

/// One match: which record, its score and the letters that matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub index: usize,
    pub score: i32,
    pub positions: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    /// The index searched (the last complete scan, or the first one as it
    /// goes).
    records: Vec<Record>,
    dirs: Vec<VolPath>,
    /// A scan under way, and whether it replaces `records` when done.
    scan: Option<Scan>,
    replacing: bool,
    roots: Vec<VolPath>,
    /// Scans finished.
    pub generation: u64,
}

impl Index {
    pub fn new(roots: Vec<VolPath>) -> Self {
        let mut index = Self { roots, ..Self::default() };
        index.start(false);
        index
    }

    /// The folders it covers.
    pub fn roots(&self) -> &[VolPath] {
        &self.roots
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Whether a scan is under way.
    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    /// Start again from the roots; the index answers as it was until the
    /// new scan is done.
    pub fn rescan(&mut self) {
        if !self.scanning() {
            self.start(true);
        }
    }

    /// A scan from the roots: into a scan of its own that replaces the
    /// index when done, or (the first) straight into the index.
    fn start(&mut self, replacing: bool) {
        let mut scan = Scan::default();
        if !replacing {
            self.records.clear();
            self.dirs.clear();
        }
        for root in self.roots.clone() {
            let dirs = if replacing { &mut scan.dirs } else { &mut self.dirs };
            scan.pending.push_back((dirs.len() as u32, 0));
            dirs.push(root);
        }
        self.scan = Some(scan);
        self.replacing = replacing;
    }

    /// Scan up to `folders` folders; `list` gives a folder's names and
    /// whether each is a folder (None: it cannot be read). Returns whether
    /// a scan is still under way.
    pub fn step(&mut self, folders: usize, list: &mut dyn FnMut(&VolPath) -> Option<Vec<(String, bool)>>) -> bool {
        let Some(scan) = self.scan.as_mut() else {
            return false;
        };
        let (records, dirs) = if self.replacing { (&mut scan.records, &mut scan.dirs) } else { (&mut self.records, &mut self.dirs) };
        for _ in 0..folders {
            let Some((dir, depth)) = scan.pending.pop_front() else { break };
            let path = dirs[dir as usize].clone();
            for (name, is_dir) in list(&path).unwrap_or_default() {
                if records.len() >= MAX_ENTRIES {
                    scan.pending.clear();
                    break;
                }
                if is_dir && skipped(&name) {
                    continue;
                }
                if is_dir && depth < MAX_DEPTH {
                    let mut child = path.clone();
                    child.push(name.clone());
                    scan.pending.push_back((dirs.len() as u32, depth + 1));
                    dirs.push(child);
                }
                let loose = fold::key(&name, Fold::Loose);
                let bits = fuzzy::letters(&loose);
                records.push(Record { name, loose, bits, parent: dir, dir: is_dir });
            }
        }
        if !scan.pending.is_empty() {
            return true;
        }
        let scan = self.scan.take().unwrap_or_default();
        if self.replacing {
            self.records = scan.records;
            self.dirs = scan.dirs;
        }
        self.generation += 1;
        false
    }

    /// A record's full path.
    pub fn path(&self, index: usize) -> Option<VolPath> {
        let record = self.records.get(index)?;
        let mut path = self.dirs.get(record.parent as usize)?.clone();
        path.push(record.name.clone());
        Some(path)
    }

    pub fn record(&self, index: usize) -> Option<&Record> {
        self.records.get(index)
    }

    /// The `limit` best matches for `query`, best first (then shorter
    /// names).
    pub fn search(&self, query: &str, limit: usize) -> Vec<Found> {
        let query = query.trim();
        let Some(first) = fold::key(query, Fold::Loose).chars().next() else { return Vec::new() };
        if limit == 0 {
            return Vec::new();
        }
        let need = fuzzy::letters(query);
        let mut best: Vec<Found> = Vec::new();
        let mut floor = i32::MIN;
        for (index, record) in self.records.iter().enumerate() {
            if record.bits & need != need {
                continue;
            }
            // Cheap: the first letter somewhere (true of every class,
            // with accents or without).
            if !record.loose.contains(first) {
                continue;
            }
            let Some(m) = fuzzy::score(query, &record.name) else { continue };
            if best.len() >= limit && m.score <= floor {
                continue;
            }
            best.push(Found { index, score: m.score, positions: m.positions });
            if best.len() > limit * 4 {
                self.trim(&mut best, limit);
                floor = best.last().map_or(i32::MIN, |f| f.score);
            }
        }
        self.trim(&mut best, limit);
        best
    }

    fn trim(&self, found: &mut Vec<Found>, limit: usize) {
        found.sort_by(|a, b| b.score.cmp(&a.score).then(self.records[a.index].name.len().cmp(&self.records[b.index].name.len())).then(a.index.cmp(&b.index)));
        found.truncate(limit);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::collections::BTreeMap;

    fn p(s: &str) -> VolPath {
        s.split('\\').filter(|c| !c.is_empty()).map(String::from).collect()
    }

    /// A pretend drive: folder path -> its names.
    fn tree() -> BTreeMap<VolPath, Vec<(String, bool)>> {
        let mut t = BTreeMap::new();
        let names = |list: &[(&str, bool)]| list.iter().map(|(n, d)| (n.to_string(), *d)).collect::<Vec<_>>();
        t.insert(p("Users\\ann"), names(&[("Documents", true), ("AppData", true), ("Desktop", true), (".git", true)]));
        t.insert(p("Users\\ann\\Documents"), names(&[("report.txt", false), ("Budget 2026.xls", false), ("Projects", true)]));
        t.insert(p("Users\\ann\\Documents\\Projects"), names(&[("otw-notes.md", false)]));
        t.insert(p("Users\\ann\\Desktop"), names(&[("Firefox.lnk", false)]));
        t.insert(p("Users\\ann\\AppData"), names(&[("secret.db", false)]));
        t
    }

    fn scan_all(index: &mut Index, t: &BTreeMap<VolPath, Vec<(String, bool)>>) {
        while index.step(2, &mut |path| t.get(path).cloned()) {}
    }

    #[test]
    fn it_indexes_the_users_folders_but_not_appdata_or_hidden_ones() {
        let t = tree();
        let mut index = Index::new(vec![p("Users\\ann")]);
        assert!(index.scanning());
        scan_all(&mut index, &t);
        assert!(!index.scanning());
        let names: Vec<&str> = (0..index.len()).map(|i| index.record(i).unwrap().name.as_str()).collect();
        assert!(names.contains(&"report.txt") && names.contains(&"otw-notes.md") && names.contains(&"Projects"));
        assert!(!names.contains(&"secret.db"), "{names:?}");
        assert!(!names.contains(&".git"));
        let found = index.search("report", 5);
        assert_eq!(index.path(found[0].index).unwrap(), p("Users\\ann\\Documents\\report.txt"));
        assert_eq!(found[0].positions, (0..6).collect::<Vec<_>>());
        let budget = index.search("bud", 5);
        assert_eq!(index.record(budget[0].index).unwrap().name, "Budget 2026.xls");
        assert!(index.search("zzz", 5).is_empty());
        assert!(index.search("", 5).is_empty());
    }

    #[test]
    fn the_first_scan_answers_as_it_goes_and_a_rescan_only_when_done() {
        let mut t = tree();
        let mut index = Index::new(vec![p("Users\\ann")]);
        index.step(2, &mut |path| t.get(path).cloned());
        assert!(index.scanning());
        assert!(!index.is_empty(), "answers during the first scan");
        scan_all(&mut index, &t);
        assert_eq!(index.generation, 1);
        let before = index.len();
        // A file added: the old index answers until the rescan is done.
        t.get_mut(&p("Users\\ann\\Documents")).unwrap().push(("new.txt".into(), false));
        index.rescan();
        index.step(1, &mut |path| t.get(path).cloned());
        assert_eq!(index.len(), before);
        assert!(index.search("new.txt", 1).is_empty());
        scan_all(&mut index, &t);
        assert_eq!(index.len(), before + 1);
        assert_eq!(index.search("new.txt", 1).len(), 1);
        assert_eq!(index.generation, 2);
    }

    #[test]
    fn polish_and_accented_names_are_found_without_case_or_accents() {
        let mut t = BTreeMap::new();
        let names = ["Żółw ąę.txt", "Straße.txt", "ÉCOLE.doc", "zolwik.txt", "report.txt"];
        t.insert(p("Users\\ann"), names.iter().map(|n| (n.to_string(), false)).collect::<Vec<_>>());
        let mut index = Index::new(vec![p("Users\\ann")]);
        scan_all(&mut index, &t);
        let first = |query: &str| index.search(query, 5).first().map(|f| (index.record(f.index).unwrap().name.clone(), f.positions.clone()));
        assert_eq!(first("żółw"), Some(("Żółw ąę.txt".into(), vec![0, 2, 4, 6])));
        assert_eq!(first("ŻÓŁW"), Some(("Żółw ąę.txt".into(), vec![0, 2, 4, 6])));
        // Without accents: found, just below the same start with them.
        let zolw: Vec<(String, Vec<usize>)> = index.search("zolw", 5).iter().map(|f| (index.record(f.index).unwrap().name.clone(), f.positions.clone())).collect();
        assert_eq!(zolw, [("zolwik.txt".into(), vec![0, 1, 2, 3]), ("Żółw ąę.txt".into(), vec![0, 2, 4, 6])]);
        assert_eq!(first("strasse").map(|f| f.0), Some("Straße.txt".into()));
        assert_eq!(first("école").map(|f| f.0), Some("ÉCOLE.doc".into()));
        assert_eq!(first("ecole").map(|f| f.0), Some("ÉCOLE.doc".into()));
        assert_eq!(first("ąę").map(|f| f.1), Some(vec![8, 10]));
        // "ż": Żółw first, a plain z only below it.
        let z: Vec<&str> = index.search("ż", 5).iter().map(|f| index.record(f.index).unwrap().name.as_str()).collect();
        assert_eq!(z, ["Żółw ąę.txt", "zolwik.txt"]);
    }

    /// How long this thread has worked: the processor time it was given,
    /// not the time that passed. A search timed by the clock took what the
    /// other tests' threads took too: on a loaded host (48 test threads on
    /// 20 cores, load 52) one of 421 ms failed the 400 ms bar, which is for
    /// the search's own work (#932).
    #[cfg(unix)]
    fn work_time() -> std::time::Duration {
        let mut spent = ::libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: the C library fills the timespec it is given.
        let ok = unsafe { ::libc::clock_gettime(::libc::CLOCK_THREAD_CPUTIME_ID, &mut spent) } == 0;
        assert!(ok, "the thread's processor time");
        std::time::Duration::new(spent.tv_sec as u64, spent.tv_nsec as u32)
    }

    /// (A host without a thread's processor time: the time that passed.)
    #[cfg(not(unix))]
    fn work_time() -> std::time::Duration {
        static START: ::std::sync::OnceLock<::std::time::Instant> = ::std::sync::OnceLock::new();
        START.get_or_init(::std::time::Instant::now).elapsed()
    }

    #[test]
    fn a_threads_work_time_does_not_count_its_waiting() {
        let started = work_time();
        ::std::thread::sleep(::std::time::Duration::from_millis(30));
        let waited = work_time().saturating_sub(started);
        if cfg!(unix) {
            assert!(waited.as_millis() < 20, "{waited:?}");
        }
    }

    /// The issue's bar: a key's results under 50 ms for a user folder of
    /// 100,000 files.
    #[test]
    fn a_hundred_thousand_names_answer_in_time() {
        let words = ["report", "budget", "holiday", "invoice", "photo", "notes", "draft", "final", "scan", "letter", "music", "track", "video", "clip", "backup"];
        let mut index = Index::new(Vec::new());
        index.scan = None;
        index.dirs.push(p("Users\\ann\\Documents"));
        for i in 0..100_000usize {
            let name = format!("{} {} {:05}.{}", words[i % words.len()], words[(i / 15) % words.len()], i, ["txt", "doc", "jpg", "mp3"][i % 4]);
            let loose = fold::key(&name, Fold::Loose);
            index.records.push(Record { bits: fuzzy::letters(&loose), name, loose, parent: 0, dir: false });
        }
        for query in ["rep", "invoice 0042", "hldy", "zz", "photo"] {
            let started = work_time();
            let found = index.search(query, 6);
            let took = work_time().saturating_sub(started);
            // Debug builds are several times slower than the desktop's.
            let limit = if cfg!(debug_assertions) { 400 } else { 50 };
            assert!(took.as_millis() < limit, "{query}: {took:?}");
            if query != "zz" {
                assert!(!found.is_empty(), "{query}");
            }
        }
    }
}
