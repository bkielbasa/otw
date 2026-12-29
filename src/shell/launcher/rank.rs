//! Ranking and sections: every result scored for what was typed (its
//! fuzzy match, its kind, what the user picked before), then laid out in
//! sections, best first:
//!
//! - **Answer**: a sum, a conversion, a date, a time somewhere, first of
//!   all when there is one (Enter copies it);
//! - **Results**: programs, running windows, settings, commands and
//!   quicklinks ranked together (a file the user picked for these letters
//!   before joins them);
//! - **Files and folders**: from the index of the user's folders;
//! - **Use "..." with**: search the web, run it as a command.
//!
//! With nothing typed: what was used lately, and the running windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fuzzy;
use super::history::History;
use super::model::{Entry, Kind};

/// The most rows of each section.
pub const MAX_RESULTS: usize = 9;
pub const MAX_FILES: usize = 6;
pub const MAX_RECENT: usize = 6;
pub const MAX_RUNNING: usize = 6;
/// Clipboard items among what else is found (#585).
pub const MAX_CLIPS: usize = 3;
/// A keyword match counts a little less than one of the name.
const KEYWORD: i32 = 40;

/// A result as listed: its score and the letters of its title that
/// matched.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub entry: Entry,
    pub score: i32,
    pub positions: Vec<usize>,
    /// What the history added (a learned pick).
    pub learned: i32,
}

impl Shown {
    /// As it is, not scored (an answer, a clipboard item).
    pub fn plain(entry: Entry) -> Self {
        Shown { entry, score: 0, positions: Vec::new(), learned: 0 }
    }
}

/// A row: a section's heading, or a result (an index into `shown`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Header(String),
    Item(usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub rows: Vec<Row>,
    pub shown: Vec<Shown>,
}

impl Listing {
    fn section(&mut self, title: &str, items: Vec<Shown>) {
        if items.is_empty() {
            return;
        }
        self.rows.push(Row::Header(title.to_string()));
        for item in items {
            self.rows.push(Row::Item(self.shown.len()));
            self.shown.push(item);
        }
    }

    /// The rows that are results, in order (what the arrows and Ctrl+1..9
    /// go through).
    pub fn items(&self) -> Vec<usize> {
        self.rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Item(_))).map(|(i, _)| i).collect()
    }

    /// A section put before the one titled `before` (at the end when
    /// there is none): clipboard items before the files.
    pub fn insert_section(&mut self, title: &str, items: Vec<Shown>, before: &[&str]) {
        if items.is_empty() {
            return;
        }
        let at = self.rows.iter().position(|r| matches!(r, Row::Header(h) if before.contains(&h.as_str()))).unwrap_or(self.rows.len());
        let mut rows = vec![Row::Header(title.to_string())];
        for item in items {
            rows.push(Row::Item(self.shown.len()));
            self.shown.push(item);
        }
        self.rows.splice(at..at, rows);
    }

    /// The result on row `row`.
    pub fn at(&self, row: usize) -> Option<&Shown> {
        match self.rows.get(row)? {
            Row::Item(i) => self.shown.get(*i),
            Row::Header(_) => None,
        }
    }
}

/// How `entry` matches `query`: by its title (with the letters that
/// matched) or one of its keywords. None when neither does.
/// One program per name, the first (Start menu shortcuts come before the
/// drive's own files): CMD in SYSTEM and cmd in SysWOW64 are one result.
pub fn first_of_each_program(entries: Vec<Entry>) -> Vec<Entry> {
    let mut names: Vec<String> = Vec::new();
    entries
        .into_iter()
        .filter(|e| {
            if e.kind != Kind::Program {
                return true;
            }
            let name = e.title.to_ascii_lowercase();
            let new = !names.contains(&name);
            names.push(name);
            new
        })
        .collect()
}

pub fn match_entry(query: &str, entry: &Entry) -> Option<(i32, Vec<usize>)> {
    match_text(query, entry).or_else(|| {
        let stem = exe_stem(query).filter(|_| matches_exe(entry))?;
        match_text(stem, entry)
    })
}

fn match_text(query: &str, entry: &Entry) -> Option<(i32, Vec<usize>)> {
    let title = fuzzy::score(query, &entry.title);
    let keyword = entry.keywords.iter().filter_map(|k| fuzzy::score(query, k)).map(|m| m.score - KEYWORD).max();
    match (title, keyword) {
        (Some(t), Some(k)) if k > t.score => {
            let positions = if t.score >= fuzzy::PREFIX - fuzzy::LOOSE { t.positions } else { Vec::new() };
            Some((k, positions))
        }
        (Some(t), _) => Some((t.score, t.positions)),
        (None, Some(k)) => Some((k, Vec::new())),
        (None, None) => None,
    }
}

/// A `.exe` file name typed (`cmd.exe`, `NOTEPAD.EXE`) without `.exe`.
fn exe_stem(query: &str) -> Option<&str> {
    let q = query.trim();
    let stem = q.get(..q.len().checked_sub(4)?)?;
    let trimmed = stem.trim();
    (q[stem.len()..].eq_ignore_ascii_case(".exe") && !trimmed.is_empty()).then_some(trimmed)
}

fn matches_exe(entry: &Entry) -> bool {
    entry.kind == Kind::Program || matches!(entry.id.as_str(), "command:taskmgr" | "command:explorer" | "settings:all")
}

/// Score each entry for `query`; those that match.
pub fn score(query: &str, entries: &[Entry], history: &History, now: i64) -> Vec<Shown> {
    entries
        .iter()
        .filter_map(|entry| {
            let (points, positions) = match_entry(query, entry)?;
            let learned = history.boost(query, &entry.id, now);
            Some(Shown { entry: entry.clone(), score: points + entry.kind.weight() + learned, positions, learned })
        })
        .collect()
}

fn sort(items: &mut [Shown]) {
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(a.entry.kind.cmp(&b.entry.kind))
            .then(a.entry.title.len().cmp(&b.entry.title.len()))
            .then_with(|| crate::win32::collate::compare(&a.entry.title, &b.entry.title))
    });
}

/// The listing for `query`: `answers` (already worked out), `results`
/// and `files` (already scored), and `fallbacks`.
pub fn list(answers: Vec<Entry>, mut results: Vec<Shown>, mut files: Vec<Shown>, fallbacks: Vec<Entry>) -> Listing {
    let mut listing = Listing::default();
    let plain = |entry: Entry| Shown { entry, score: 0, positions: Vec::new(), learned: 0 };
    listing.section("Answer", answers.into_iter().map(plain).collect());
    // A file picked for these letters before joins the results.
    let (learned, rest): (Vec<Shown>, Vec<Shown>) = files.drain(..).partition(|f| f.learned > 0);
    results.extend(learned);
    files = rest;
    sort(&mut results);
    // The same thing twice (a program's shortcut and its file): once.
    let mut seen: Vec<String> = Vec::new();
    results.retain(|r| {
        let key = r.entry.id.to_ascii_lowercase();
        let new = !seen.contains(&key);
        seen.push(key);
        new
    });
    results.truncate(MAX_RESULTS);
    sort(&mut files);
    files.retain(|f| !seen.contains(&f.entry.id.to_ascii_lowercase()));
    files.truncate(MAX_FILES);
    listing.section("Results", results);
    listing.section("Files and folders", files);
    listing.section("More", fallbacks.into_iter().map(plain).collect());
    listing
}

/// The listing with nothing typed: what was used lately (by `recent`,
/// the history's ids, latest first, as found among `entries`), then the
/// running windows.
pub fn empty(recent: &[String], entries: &[Entry], running: Vec<Entry>) -> Listing {
    let mut listing = Listing::default();
    let plain = |entry: Entry| Shown { entry, score: 0, positions: Vec::new(), learned: 0 };
    let used: Vec<Shown> = recent
        .iter()
        .filter_map(|id| entries.iter().find(|e| &e.id == id).cloned())
        .filter(|e| e.kind != Kind::Window)
        .take(MAX_RECENT)
        .map(plain)
        .collect();
    listing.section("Recent", used);
    listing.section("Running", running.into_iter().take(MAX_RUNNING).map(plain).collect());
    listing
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::super::icons::Art;
    use super::super::model::Icon;
    use super::*;

    fn entry(kind: Kind, title: &str) -> Entry {
        Entry::new(format!("{kind:?}:{title}"), kind, title, Icon::Art(Art::Program))
    }

    fn titles(listing: &Listing) -> Vec<String> {
        listing
            .rows
            .iter()
            .map(|r| match r {
                Row::Header(h) => format!("# {h}"),
                Row::Item(i) => listing.shown[*i].entry.title.clone(),
            })
            .collect()
    }

    #[test]
    fn programs_come_before_files_and_exact_names_before_partial_ones() {
        let history = History::default();
        let entries = vec![entry(Kind::Setting, "Notepad settings"), entry(Kind::Program, "Notepad"), entry(Kind::Program, "Notepad++"), entry(Kind::Command, "Lock")];
        let files = vec![entry(Kind::File, "notepad.txt")];
        let results = score("notepad", &entries, &history, 0);
        let files = score("notepad", &files, &history, 0);
        let listing = list(Vec::new(), results, files, vec![entry(Kind::Fallback, "Search the web for \"notepad\"")]);
        assert_eq!(titles(&listing), ["# Results", "Notepad", "Notepad++", "Notepad settings", "# Files and folders", "notepad.txt", "# More", "Search the web for \"notepad\""]);
        assert_eq!(listing.items(), vec![1, 2, 3, 5, 7]);
        assert_eq!(listing.at(1).unwrap().positions, (0..7).collect::<Vec<_>>());
        assert!(listing.at(0).is_none());
    }

    #[test]
    fn a_learned_pick_comes_first_for_its_letters() {
        let mut history = History::default();
        let entries = vec![entry(Kind::Program, "Firefox"), entry(Kind::Program, "FileZilla"), entry(Kind::Setting, "Firewall")];
        let first = |history: &History, query: &str| {
            let listing = list(Vec::new(), score(query, &entries, history, 100), Vec::new(), Vec::new());
            listing.at(listing.items()[0]).unwrap().entry.title.clone()
        };
        assert_eq!(first(&history, "fi"), "Firefox", "shorter of two starts... then by length");
        history.picked("fi", "Setting:Firewall", 50);
        history.picked("fi", "Setting:Firewall", 60);
        assert_eq!(first(&history, "fi"), "Firewall");
        // And for letters that start the same way.
        assert_eq!(first(&history, "fir"), "Firewall");
        // Not for other letters.
        assert_eq!(first(&history, "fz"), "FileZilla");
    }

    #[test]
    fn a_file_picked_before_joins_the_results() {
        let mut history = History::default();
        history.picked("rep", "File:report.txt", 0);
        let entries = vec![entry(Kind::Program, "Repair tool")];
        let files = vec![entry(Kind::File, "report.txt"), entry(Kind::File, "reply.txt")];
        let listing = list(Vec::new(), score("rep", &entries, &history, 0), score("rep", &files, &history, 0), Vec::new());
        assert_eq!(titles(&listing), ["# Results", "report.txt", "Repair tool", "# Files and folders", "reply.txt"]);
    }

    #[test]
    fn keywords_find_entries_a_little_below_names() {
        let history = History::default();
        let personalise = entry(Kind::Setting, "Personalisation").keywords(&["wallpaper", "background", "dark mode"]);
        let wall = entry(Kind::Program, "Wall Street");
        let shown = score("wall", &[personalise.clone(), wall], &history, 0);
        let listing = list(Vec::new(), shown, Vec::new(), Vec::new());
        assert_eq!(titles(&listing), ["# Results", "Wall Street", "Personalisation"]);
        let dark = score("dark", &[personalise], &history, 0);
        assert_eq!(dark.len(), 1);
        assert!(dark[0].positions.is_empty(), "the title did not match");
    }

    #[test]
    fn programs_match_with_exe_and_keep_title_prefix_highlights() {
        let cmd = entry(Kind::Program, "Command Prompt").keywords(&["cmd", "terminal"]);
        assert!(match_entry("command", &cmd).is_some());
        assert!(match_entry("cmd", &cmd).is_some());
        assert!(match_entry("cmd.exe", &cmd).is_some());
        assert!(match_entry("CMD.EXE", &cmd).is_some());
        assert_eq!(match_entry("exe", &cmd), None);
        assert_eq!(match_entry(".exe", &cmd), None);
        // A non-program command does not strip `.exe`, except the shell's own
        // Windows programs (`taskmgr`, `explorer`, `control`).
        let lock = Entry::new("command:lock", Kind::Command, "Lock", Icon::Art(Art::Program));
        assert_eq!(match_entry("lock.exe", &lock), None);
        let taskmgr = Entry::new("command:taskmgr", Kind::Command, "Task Manager", Icon::Art(Art::Program)).keywords(&["taskmgr"]);
        assert!(match_entry("taskmgr.exe", &taskmgr).is_some());
        // Prefix of the title keeps its highlighted letters even when a
        // shorter keyword scores higher.
        let calc = entry(Kind::Program, "Calculator").keywords(&["calc"]);
        assert_eq!(match_entry("calc", &calc).unwrap().1, vec![0, 1, 2, 3]);
    }

    #[test]
    fn a_program_found_twice_under_one_name_is_one_result() {
        let entries = vec![entry(Kind::Program, "CMD"), entry(Kind::Program, "cmd"), entry(Kind::Window, "cmd"), entry(Kind::Program, "Paint")];
        let kept: Vec<String> = first_of_each_program(entries).into_iter().map(|e| e.title).collect();
        assert_eq!(kept, ["CMD", "cmd", "Paint"]);
        assert_eq!(first_of_each_program(vec![entry(Kind::Program, "cmd"), entry(Kind::Program, "CMD")])[0].title, "cmd");
    }

    #[test]
    fn answers_go_first_and_sections_are_capped_and_deduplicated() {
        let history = History::default();
        let entries: Vec<Entry> = (0..20).map(|i| entry(Kind::Program, &format!("Tool {i:02}"))).collect();
        let mut doubled = entries.clone();
        doubled.push(entries[0].clone());
        let files: Vec<Entry> = (0..20).map(|i| entry(Kind::File, &format!("tool{i:02}.txt"))).collect();
        let listing = list(vec![entry(Kind::Answer, "87")], score("tool", &doubled, &history, 0), score("tool", &files, &history, 0), Vec::new());
        let t = titles(&listing);
        assert_eq!(&t[..3], ["# Answer", "87", "# Results"]);
        assert_eq!(t.iter().filter(|s| s.starts_with("Tool")).count(), MAX_RESULTS);
        assert_eq!(t.iter().filter(|s| s.starts_with("tool")).count(), MAX_FILES);
        assert_eq!(t.iter().filter(|s| *s == "Tool 00").count(), 1);
    }

    #[test]
    fn a_section_goes_in_before_the_one_named() {
        let history = History::default();
        let mut listing = list(Vec::new(), score("note", &[entry(Kind::Program, "Notepad")], &history, 0), score("note", &[entry(Kind::File, "notes.txt")], &history, 0), vec![entry(Kind::Fallback, "Search the web")]);
        let clip = |t: &str| Shown { entry: entry(Kind::Clipping, t), score: 0, positions: Vec::new(), learned: 0 };
        listing.insert_section("Clipboard", vec![clip("meeting notes")], &["Files and folders", "More"]);
        assert_eq!(titles(&listing), ["# Results", "Notepad", "# Clipboard", "meeting notes", "# Files and folders", "notes.txt", "# More", "Search the web"]);
        assert_eq!(listing.at(3).unwrap().entry.title, "meeting notes");
        listing.insert_section("Empty", Vec::new(), &[]);
        let mut alone = Listing::default();
        alone.insert_section("Clipboard", vec![clip("a")], &["More"]);
        assert_eq!(titles(&alone), ["# Clipboard", "a"]);
    }

    #[test]
    fn with_nothing_typed_recent_then_running() {
        let entries = vec![entry(Kind::Program, "Firefox"), entry(Kind::Command, "Lock"), entry(Kind::Program, "Paint")];
        let recent = vec!["Command:Lock".to_string(), "Gone:old".to_string(), "Program:Firefox".to_string()];
        let listing = empty(&recent, &entries, vec![entry(Kind::Window, "Untitled - Notepad")]);
        assert_eq!(titles(&listing), ["# Recent", "Lock", "Firefox", "# Running", "Untitled - Notepad"]);
    }
}
