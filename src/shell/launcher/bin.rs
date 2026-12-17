//! The Recycle Bin in the launcher (#586): the commands ("Recycle Bin",
//! "Empty Recycle Bin", "Restore last deleted") and, after the `bin`
//! keyword, what is in it, each item with Restore, Restore and show,
//! Delete for good and Copy original location.
//!
//! Emptying and deleting for good ask first, saying how much goes; a
//! restore needs no question (it is the undo). Pure: the shell gives the
//! items ([`super::super::recycle::Item`]) and the time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::icons::Builtin;
use super::super::recycle::{self, Item};
use super::super::volume::{join, VolPath};
use super::fuzzy;
use super::model::{Action, Do, Entry, Icon, Kind};
use super::rank::{Listing, Shown};

/// What the commands need to know of the bin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub count: usize,
    pub size: u64,
    /// The item deleted last: its key, name and folder.
    pub last: Option<(String, String, String)>,
}

impl Summary {
    pub fn of(items: &[Item]) -> Self {
        let (count, size) = recycle::totals(items);
        Self { count, size, last: items.first().map(|i| (i.key.clone(), i.name().to_string(), i.folder().to_string())) }
    }

    /// "3 items, 12 KB", "Empty".
    pub fn text(&self) -> String {
        if self.count == 0 {
            String::from("Empty")
        } else {
            format!("{}, {}", recycle::count_text(self.count), recycle::size_text(self.size))
        }
    }

    /// The question before emptying it.
    pub fn empty_question(&self) -> String {
        let what = if self.count == 1 { String::from("the item") } else { format!("all {} items", self.count) };
        format!("Permanently delete {what} in the Recycle Bin ({})? This cannot be undone.", recycle::size_text(self.size))
    }
}

/// The keyword that lists what is in the bin, and what follows it.
pub fn keyword(query: &str) -> Option<&str> {
    let q = query.trim_start();
    let (word, rest) = q.split_once(' ').unwrap_or((q, ""));
    word.eq_ignore_ascii_case("bin").then_some(rest.trim())
}

fn empty_action(summary: &Summary) -> Action {
    Action::new("Empty Recycle Bin", Do::EmptyBin).confirm(&summary.empty_question())
}

/// The bin's commands, for what is in it now (`None`: no bin here, a
/// read-only disk).
pub fn commands(summary: Option<&Summary>) -> Vec<Entry> {
    let Some(summary) = summary else { return Vec::new() };
    let icon = Icon::Builtin(Builtin::RecycleBin);
    let mut bin = Entry::new("command:recycle-bin", Kind::Command, "Recycle Bin", icon.clone())
        .subtitle(if summary.count == 0 { "What you delete waits here; it is empty now" } else { "What you deleted: restore it, or empty the bin" })
        .keywords(&["trash", "wastebasket", "deleted files", "undelete", "recycle"])
        .accessory(summary.text())
        .action(Action::new("Show what is in it", Do::Type(String::from("bin "))).keys("Enter"));
    let mut out = Vec::new();
    if let Some((key, name, folder)) = &summary.last {
        bin.actions.push(Action::new(&format!("Restore \"{name}\""), Do::Restore(key.clone())).keys("Ctrl+Enter"));
        bin.actions.push(empty_action(summary));
        out.push(bin);
        out.push(
            Entry::new("command:empty-bin", Kind::Command, "Empty Recycle Bin", icon.clone())
                .subtitle(format!("Delete {} for good ({})", recycle::count_text(summary.count), recycle::size_text(summary.size)))
                .keywords(&["empty trash", "clear recycle bin", "free space", "delete for good"])
                .action(empty_action(summary).keys("Enter"))
                .action(Action::new("Show what is in it", Do::Type(String::from("bin "))).keys("Ctrl+Enter")),
        );
        let to = if folder.is_empty() { String::new() } else { format!(", back to {folder}") };
        out.push(
            Entry::new("command:restore-last", Kind::Command, "Restore last deleted", icon)
                .subtitle(format!("{name}{to}"))
                .keywords(&["undo delete", "undelete", "put back", "recover deleted file"])
                .action(Action::new(&format!("Restore \"{name}\""), Do::Restore(key.clone())).keys("Enter"))
                .action(Action::new("Restore and show it", Do::RestoreAndShow(key.clone())).keys("Ctrl+Enter")),
        );
    } else {
        out.push(bin);
    }
    out
}

/// What is in the bin as results, for what follows the keyword
/// (matched against the name, then where it was). `bin`: the bin's
/// folder, for the items' icons. `now`: a FILETIME.
pub fn listing(items: &[Item], query: &str, bin: &VolPath, now: i64) -> Listing {
    let mut listing = Listing::default();
    let summary = Summary::of(items);
    let mut found: Vec<Shown> = items
        .iter()
        .filter_map(|item| {
            let (score, positions) = if query.is_empty() {
                (0, Vec::new())
            } else if let Some(m) = fuzzy::score(query, item.name()) {
                (m.score, m.positions)
            } else if item.folder().to_lowercase().contains(&query.to_lowercase()) {
                // Where it was: the words as typed (letters in order would
                // find most paths).
                (0, Vec::new())
            } else {
                return None;
            };
            let size = if item.dir { String::new() } else { format!(", {}", recycle::size_text(item.size)) };
            let mut entry = Entry::new(format!("bin:{}", item.key), Kind::Deleted, item.name(), Icon::Path { path: join(bin, &format!("$R{}", item.key)), dir: item.dir })
                .subtitle(format!("From {}, deleted {}{size}", item.folder(), recycle::ago_text(item.deleted, now)))
                .accessory(recycle::ago_text(item.deleted, now));
            entry.actions = vec![
                Action::new("Restore", Do::Restore(item.key.clone())).keys("Enter"),
                Action::new("Restore and show it", Do::RestoreAndShow(item.key.clone())).keys("Ctrl+Enter"),
                Action::new("Delete for good", Do::Purge(item.key.clone())).confirm(&format!("Permanently delete \"{}\"? This cannot be undone.", item.name())),
                Action::new("Copy original location", Do::Copy(item.original.clone())).keys("Ctrl+Shift+C"),
            ];
            Some(Shown { entry, score, positions, learned: 0 })
        })
        .collect();
    // Newest first with nothing typed; best match first otherwise.
    if !query.is_empty() {
        found.sort_by(|a, b| b.score.cmp(&a.score));
    }
    let heading = if summary.count == 0 { String::from("Recycle Bin (empty)") } else { format!("Recycle Bin ({})", summary.text()) };
    if found.is_empty() {
        let title = if items.is_empty() { String::from("The Recycle Bin is empty") } else { format!("Nothing in the Recycle Bin matches \"{query}\"") };
        let note = Entry::new("bin:none", Kind::Command, title, Icon::Builtin(Builtin::RecycleBin)).subtitle("What you delete in the folder window or on the desktop goes there");
        listing.insert_section(&heading, vec![Shown::plain(note)], &[]);
    } else {
        listing.insert_section(&heading, found, &[]);
    }
    if summary.count > 0 {
        let empty = Entry::new("command:empty-bin", Kind::Command, "Empty Recycle Bin", Icon::Builtin(Builtin::RecycleBin))
            .subtitle(format!("Delete {} for good ({})", recycle::count_text(summary.count), recycle::size_text(summary.size)))
            .action(empty_action(&summary).keys("Enter"));
        listing.insert_section("More", vec![Shown::plain(empty)], &[]);
    }
    listing
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const MINUTE: i64 = 600_000_000;

    fn item(key: &str, original: &str, size: u64, minutes_ago: i64) -> Item {
        Item { key: key.into(), original: original.into(), size, deleted: 1_000 * MINUTE - minutes_ago * MINUTE, dir: false }
    }

    fn items() -> Vec<Item> {
        vec![item("AAAAAA.txt", "C:\\Users\\ann\\Documents\\report.txt", 3482, 5), item("BBBBBB.png", "C:\\Users\\ann\\Pictures\\cat.png", 2 * 1024 * 1024, 90)]
    }

    #[test]
    fn the_commands_say_what_is_in_the_bin() {
        assert!(commands(None).is_empty(), "no bin on a read-only disk");
        let empty = commands(Some(&Summary::default()));
        assert_eq!(empty.len(), 1, "nothing to empty or restore");
        assert_eq!((empty[0].title.as_str(), empty[0].accessory.as_str()), ("Recycle Bin", "Empty"));
        assert_eq!(empty[0].actions.len(), 1);
        let summary = Summary::of(&items());
        let all = commands(Some(&summary));
        let ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["command:recycle-bin", "command:empty-bin", "command:restore-last"]);
        assert_eq!(all[0].accessory, "2 items, 2 MB");
        assert_eq!(all[0].actions[0].act, Do::Type("bin ".into()));
        assert_eq!((all[0].actions[1].label.as_str(), all[0].actions[1].keys), ("Restore \"report.txt\"", "Ctrl+Enter"));
        // Emptying asks, with the count and the size; restoring does not.
        let empty_it = &all[1].actions[0];
        assert_eq!(empty_it.act, Do::EmptyBin);
        assert_eq!(empty_it.confirm.as_deref(), Some("Permanently delete all 2 items in the Recycle Bin (2 MB)? This cannot be undone."));
        assert_eq!(all[2].subtitle, "report.txt, back to C:\\Users\\ann\\Documents");
        assert_eq!(all[2].actions[0].act, Do::Restore("AAAAAA.txt".into()));
        assert!(all[2].actions[0].confirm.is_none());
        assert_eq!(all[2].actions[1].act, Do::RestoreAndShow("AAAAAA.txt".into()));
        let one = Summary::of(&items()[..1]);
        assert_eq!(one.empty_question(), "Permanently delete the item in the Recycle Bin (3.4 KB)? This cannot be undone.");
    }

    #[test]
    fn the_commands_are_found_by_the_words_people_use() {
        let all = commands(Some(&Summary::of(&items())));
        let found = |q: &str| -> Vec<String> { all.iter().filter(|e| super::super::rank::match_entry(q, e).is_some()).map(|e| e.title.clone()).collect() };
        assert!(found("trash").contains(&"Recycle Bin".to_string()));
        assert!(found("empty").contains(&"Empty Recycle Bin".to_string()));
        assert!(found("undo delete").contains(&"Restore last deleted".to_string()));
        assert!(found("undelete").contains(&"Restore last deleted".to_string()));
        assert!(found("recycle").contains(&"Recycle Bin".to_string()));
    }

    #[test]
    fn bin_lists_the_items_newest_first_with_their_actions() {
        assert_eq!(keyword("bin"), Some(""));
        assert_eq!(keyword("BIN  cat "), Some("cat"));
        assert_eq!(keyword("binary"), None);
        assert_eq!(keyword("recycle bin"), None);
        let bin: VolPath = vec!["$Recycle.Bin".into(), "S-1".into()];
        let listing = listing(&items(), "", &bin, 1_000 * MINUTE);
        let rows: Vec<String> = listing.rows.iter().map(|r| match r {
            super::super::rank::Row::Header(h) => format!("# {h}"),
            super::super::rank::Row::Item(i) => listing.shown[*i].entry.title.clone(),
        }).collect();
        assert_eq!(rows, ["# Recycle Bin (2 items, 2 MB)", "report.txt", "cat.png", "# More", "Empty Recycle Bin"]);
        let report = &listing.shown[0].entry;
        assert_eq!(report.kind, Kind::Deleted);
        assert_eq!(report.subtitle, "From C:\\Users\\ann\\Documents, deleted 5 minutes ago, 3.4 KB");
        assert_eq!(report.icon, Icon::Path { path: join(&bin, "$RAAAAAA.txt"), dir: false }, "its own kind's icon");
        let acts: Vec<(&str, &str)> = report.actions.iter().map(|a| (a.label.as_str(), a.keys)).collect();
        assert_eq!(acts, [("Restore", "Enter"), ("Restore and show it", "Ctrl+Enter"), ("Delete for good", ""), ("Copy original location", "Ctrl+Shift+C")]);
        assert!(report.actions[2].confirm.as_deref().unwrap().contains("cannot be undone"));
        assert_eq!(report.actions[3].act, Do::Copy("C:\\Users\\ann\\Documents\\report.txt".into()));
    }

    #[test]
    fn bin_finds_an_item_by_name_or_where_it_was() {
        let bin: VolPath = vec!["$Recycle.Bin".into()];
        let by_name = listing(&items(), "cat", &bin, 1_000 * MINUTE);
        assert_eq!(by_name.shown[0].entry.title, "cat.png");
        assert_eq!(by_name.shown.iter().filter(|s| s.entry.kind == Kind::Deleted).count(), 1);
        let by_folder = listing(&items(), "pictures", &bin, 1_000 * MINUTE);
        assert_eq!(by_folder.shown[0].entry.title, "cat.png");
        let none = listing(&items(), "zzz", &bin, 1_000 * MINUTE);
        assert_eq!(none.shown[0].entry.title, "Nothing in the Recycle Bin matches \"zzz\"");
        let empty = listing(&[], "", &bin, 0);
        assert_eq!(empty.shown.len(), 1);
        assert_eq!(empty.shown[0].entry.title, "The Recycle Bin is empty");
        assert!(empty.shown[0].entry.actions.is_empty(), "nothing to empty");
    }
}
