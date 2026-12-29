//! Searching programs from the Menu button's menu: what can be found
//! (desktop shortcuts, the Start Menu's Programs, programs and shortcuts
//! anywhere on drive C:, and a few of the shell's own commands), and how
//! matches are ranked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashSet;

use super::{
    fold::{self, Fold},
    icons::{self, Art, Picture},
    popup::{Command, Item},
    volume::{extension, join, path_text, VolPath},
    stem, Shell, Target,
};

/// How many matches the menu shows.
pub const MAX_RESULTS: usize = 10;
/// How deep and how wide the scan of drive C: goes.
const SCAN_DEPTH: usize = 6;
const SCAN_DIRS: usize = 800;

/// Where a candidate comes from; earlier sources rank first among equally
/// good matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// Desktop shortcuts and the Start Menu's Programs.
    Shortcut,
    /// The shell's own commands (Run..., Windows Explorer, ...).
    Shell,
    /// A program or shortcut found on drive C:.
    Drive,
}

/// What the search can find, with what the Start Menu's folders held when
/// it was gathered (#1820): a shortcut a program puts there during the
/// session is found the next time the Menu or the launcher opens.
pub struct Index {
    start_menu: Vec<(String, bool, u64)>,
    candidates: Vec<Candidate>,
}

/// How many entries of the Start Menu's folders are compared when the Menu
/// or the launcher opens (a bound on the look; more than that and the
/// index is gathered again each time).
const START_MENU_ENTRIES: usize = 4000;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub command: Command,
    /// The file it opens, for its icon.
    pub path: Option<VolPath>,
    /// What it starts and with what arguments, when it is a shortcut that
    /// says (read once: the launcher asks each time it opens).
    pub link: Option<(VolPath, String)>,
    pub icon: Option<Art>,
    pub source: Source,
}

/// How well `name` matches what was typed, lower is better: the whole
/// name, its start, the start of a later word, anywhere, every typed word
/// somewhere, the typed letters in order (0, 2, ... 10); each just below
/// itself without accents (1, 3, ... 11: "zolw" for "Żółw" is 1). Case is
/// ignored for all of Unicode (`fold`). `None` when it does not match.
pub fn match_rank(query: &str, name: &str) -> Option<u32> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    let strict = (fold::key(query, Fold::Case), fold::key(name, Fold::Case));
    if let Some(rank) = rank_folded(&strict.0, &strict.1) {
        return Some(2 * rank);
    }
    let loose = (fold::key(query, Fold::Loose), fold::key(name, Fold::Loose));
    if loose == strict {
        return None;
    }
    rank_folded(&loose.0, &loose.1).map(|rank| 2 * rank + 1)
}

fn rank_folded(query: &str, name: &str) -> Option<u32> {
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    if name
        .match_indices(query)
        .any(|(at, _)| name[..at].chars().next_back().is_some_and(|c| !c.is_alphanumeric()))
    {
        return Some(2);
    }
    if name.contains(query) {
        return Some(3);
    }
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.len() > 1 && words.iter().all(|word| name.contains(word)) {
        return Some(4);
    }
    if query.chars().count() >= 2 && !query.contains(' ') {
        let mut letters = name.chars();
        if query.chars().all(|c| letters.any(|n| n == c)) {
            return Some(5);
        }
    }
    None
}

/// The candidates matching `query`, best first, at most [`MAX_RESULTS`]:
/// by how well they match, then by source, then shorter names first.
pub fn find<'a>(candidates: &'a [Candidate], query: &str) -> Vec<&'a Candidate> {
    let mut found: Vec<(u32, &Candidate)> = candidates
        .iter()
        .filter_map(|c| match_rank(query, &c.name).map(|rank| (rank, c)))
        .collect();
    found.sort_by(|(ra, a), (rb, b)| {
        (ra, a.source, a.name.len()).cmp(&(rb, b.source, b.name.len())).then_with(|| crate::win32::collate::compare(&a.name, &b.name))
    });
    found
        .into_iter()
        .map(|(_, c)| c)
        .take(MAX_RESULTS)
        .collect()
}

/// A program's name as the menu shows it: without `.exe` or `.lnk`.
fn display_name(file: &str) -> String {
    if matches!(extension(file).as_str(), "LNK" | "EXE") {
        stem(file).to_string()
    } else {
        file.to_string()
    }
}

impl Shell {
    /// Everything the search can find, gathered once and kept until the
    /// files change (`refresh`).
    pub(super) fn search_candidates(&self) -> Vec<Candidate> {
        if let Some(cached) = self.search_index.borrow().as_ref() {
            return cached.candidates.clone();
        }
        let start_menu = self.start_menu_listing();
        let candidates = self.gather_candidates();
        *self.search_index.borrow_mut() = Some(Index { start_menu, candidates: candidates.clone() });
        candidates
    }

    /// The Menu or the launcher opens: the index goes when the Start Menu's
    /// folders (the user's and everyone's, as deep as they are searched)
    /// changed since it was gathered: a shortcut added, removed, renamed or
    /// rewritten. There is no change notification from the file layer to
    /// wait for, so they are listed again here, bounded; the expensive part,
    /// the scan of the drive, is only made again when they changed.
    pub(super) fn search_index_check(&self) {
        let same = self.search_index.borrow().as_ref().is_none_or(|index| index.start_menu.len() < START_MENU_ENTRIES && index.start_menu == self.start_menu_listing());
        if !same {
            self.search_index.borrow_mut().take();
        }
    }

    /// Every entry of the Start Menu's folders, as deep as the search
    /// looks: its path, whether a folder, its size; at most
    /// `START_MENU_ENTRIES`.
    fn start_menu_listing(&self) -> Vec<(String, bool, u64)> {
        let mut out = Vec::new();
        let Some(volume) = &self.volume else { return out };
        let mut pending: Vec<(VolPath, usize)> = self.places.programs.iter().map(|dir| (dir.clone(), 0)).collect();
        while let Some((dir, depth)) = pending.pop() {
            for entry in volume.list(&dir).unwrap_or_default() {
                if out.len() >= START_MENU_ENTRIES {
                    return out;
                }
                let path = join(&dir, &entry.name);
                out.push((path_text(&path), entry.is_dir, entry.size));
                if entry.is_dir && depth < SCAN_DEPTH {
                    pending.push((path, depth + 1));
                }
            }
        }
        out
    }

    fn gather_candidates(&self) -> Vec<Candidate> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        // What a file starts: a shortcut's target, else the file itself.
        let mut add = |shell: &Shell, out: &mut Vec<Candidate>, path: VolPath, source: Source| {
            let name = path.last().cloned().unwrap_or_default();
            let link = if extension(&name) == "LNK" { shell.resolve_link(&path) } else { None };
            let key = match &link {
                Some((target, arguments)) => format!("{} {arguments}", path_text(target)).trim_end().to_string(),
                None => path_text(&path),
            }
            .to_ascii_lowercase();
            if !seen.insert(key) {
                return;
            }
            out.push(Candidate {
                name: display_name(&name),
                command: Command::Open(path.clone()),
                path: Some(path),
                link,
                icon: None,
                source,
            });
        };
        for icon in &self.icons {
            if let (Target::Path(path), false) = (&icon.target, icon.is_dir) {
                add(self, &mut out, path.clone(), Source::Shortcut);
            }
        }
        for (_, path) in &self.programs {
            add(self, &mut out, path.clone(), Source::Shortcut);
        }
        if let Some(volume) = &self.volume {
            // The Start Menu's Programs (the user's and everyone's),
            // folders and all.
            let mut pending: Vec<(VolPath, usize)> = self.places.programs.iter().map(|dir| (dir.clone(), 0)).collect();
            while let Some((dir, depth)) = pending.pop() {
                for entry in volume.list(&dir).unwrap_or_default() {
                    let path = join(&dir, &entry.name);
                    if entry.is_dir {
                        if depth < SCAN_DEPTH {
                            pending.push((path, depth + 1));
                        }
                    } else {
                        add(self, &mut out, path, Source::Shortcut);
                    }
                }
            }
        }
        // The shell's own commands, as the Menu button's menu has them.
        let mut builtins = vec![
            ("Run...", Command::Run, Art::Run),
            ("Settings", Command::Settings(None), Art::Settings),
            ("Task Manager", Command::TaskManager, Art::TaskManager),
            // OTW's own programs (#2412), started by name as Run does.
            ("Notepad", Command::RunText("notepad".into()), Art::Notepad),
            ("Calculator", Command::RunText("calc".into()), Art::Calculator),
            ("Apps", Command::Settings(Some(super::settings::Section::Apps)), Art::Program),
            ("Uninstall a program", Command::Settings(Some(super::settings::Section::Apps)), Art::Program),
            ("Default apps", Command::AppsTab(super::apps::Tab::Defaults), Art::Page(icons::Page::Apps)),
            ("Startup apps", Command::AppsTab(super::apps::Tab::Startup), Art::Page(icons::Page::Apps)),
            ("Firewall", Command::Firewall, Art::Page(icons::Page::Firewall)),
            ("Display settings", Command::Settings(Some(super::settings::Section::Display)), Art::Display),
            ("Personalisation", Command::Settings(Some(super::settings::Section::Personalise)), Art::Picture),
            ("Desktop background", Command::Settings(Some(super::settings::Section::Personalise)), Art::Picture),
            ("Screen resolution", Command::Settings(Some(super::settings::Section::Display)), Art::Display),
            // #597: Settings → Taskbar, by the words people use for it.
            ("Taskbar settings", Command::Settings(Some(super::settings::Section::Taskbar)), Art::Display),
            ("Notification area icons", Command::Settings(Some(super::settings::Section::Taskbar)), Art::Display),
            ("System tray icons", Command::Settings(Some(super::settings::Section::Taskbar)), Art::Display),
            ("Show hidden icons", Command::Settings(Some(super::settings::Section::Taskbar)), Art::Display),
            // #505: Settings → Keyboard, by the words people use for it.
            ("Keyboard layouts", Command::Settings(Some(super::settings::Section::Keyboard)), Art::Keyboard),
            ("Keyboard settings", Command::Settings(Some(super::settings::Section::Keyboard)), Art::Keyboard),
            ("Input language", Command::Settings(Some(super::settings::Section::Keyboard)), Art::Keyboard),
            ("Language and region", Command::Settings(Some(super::settings::Section::Keyboard)), Art::Keyboard),
            ("Sound", Command::Settings(Some(super::settings::Section::Sound)), Art::Speaker),
            ("Volume", Command::Settings(Some(super::settings::Section::Sound)), Art::Speaker),
            ("Date and time", Command::Settings(Some(super::settings::Section::DateTime)), Art::Clock),
            ("Time zone", Command::Settings(Some(super::settings::Section::DateTime)), Art::Clock),
            ("Network", Command::Settings(Some(super::settings::Section::Network)), Art::Network),
            ("Proxy settings", Command::Settings(Some(super::settings::Section::Network)), Art::Network),
            ("Bluetooth", Command::Settings(Some(super::settings::Section::Bluetooth)), Art::Bluetooth),
            ("About this computer", Command::Settings(Some(super::settings::Section::About)), Art::Computer),
            ("Updates", Command::Settings(Some(super::settings::Section::Updates)), Art::Update),
            ("Check for updates", Command::Settings(Some(super::settings::Section::Updates)), Art::Update),
            ("Restart...", Command::Restart, Art::Power),
            ("Shut Down...", Command::ShutDown, Art::Power),
            ("Help", Command::About, Art::Help),
        ];
        if self.accounts.is_some() {
            builtins.push(("User Accounts", Command::Users, Art::Page(icons::Page::Users)));
        }
        if self.accounts.is_some() && self.user.is_some() {
            let account = Command::Settings(Some(super::settings::Section::Account));
            builtins.push(("Your account", account.clone(), Art::User));
            builtins.push(("Change your password", account, Art::User));
        }
        if self.user.is_some() {
            builtins.push(("Lock", Command::Lock, Art::Lock));
            builtins.push(("Log Off", Command::LogOff, Art::Run));
        }
        if self.volume.is_some() {
            builtins.insert(0, ("Windows Explorer", Command::Explore(Vec::new()), Art::Computer));
        }
        for (name, command, icon) in builtins {
            // A page of Settings shows by its page's icon.
            let icon = match &command {
                Command::Settings(Some(section)) => section.icon(),
                _ => icon,
            };
            // (A shortcut of a program's name is already the way to it.)
            if matches!(command, Command::RunText(_)) && out.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
                continue;
            }
            out.push(Candidate {
                name: name.into(),
                command,
                path: None,
                link: None,
                icon: Some(icon),
                source: Source::Shell,
            });
        }
        if let Some(volume) = &self.volume {
            // Programs and shortcuts anywhere on the drive, breadth first.
            let token = self.acting_token();
            let mut pending = std::collections::VecDeque::from([(Vec::new(), 0)]);
            let mut visited = 0;
            while let Some((dir, depth)) = pending.pop_front() {
                visited += 1;
                if visited > SCAN_DIRS {
                    break;
                }
                // Not into other users' profiles (nor the system's own files).
                let guest = volume.guest_path(&dir);
                if crate::win32::security::access::file(&token, crate::win32::security::FileOp::List, &guest, &|_| false) == crate::win32::security::Decision::Deny {
                    continue;
                }
                for entry in volume.list(&dir).unwrap_or_default() {
                    let path = join(&dir, &entry.name);
                    if entry.is_dir {
                        if depth < SCAN_DEPTH {
                            pending.push_back((path, depth + 1));
                        }
                    } else if dir.first().is_some_and(|top| top.eq_ignore_ascii_case("WINDOWS")) && icons::own_program(&entry.name).is_some() {
                        // Notepad's and Calculator's files in the system
                        // folders: found by their names, above.
                    } else if matches!(extension(&entry.name).as_str(), "EXE" | "LNK") {
                        add(self, &mut out, path, Source::Drive);
                    }
                }
            }
        }
        out
    }

    /// The menu items for what was typed: the best matches, or a note that
    /// nothing matches.
    pub(super) fn search_items(&self, query: &str) -> Vec<Item> {
        let candidates = self.search_candidates();
        let found = find(&candidates, query);
        // What Run would open (`vlc` by its App Paths key, a path, a URL):
        // offered to run as typed, as Windows' search runs a command.
        let run = self.runnable(query).then(|| {
            let typed = query.trim();
            Item::command(&format!("Run \"{}\"", typed.replace('&', "&&")), Command::RunText(typed.to_string())).art(Art::Run)
        });
        if found.is_empty() {
            return vec![run.unwrap_or_else(|| Item::command("No programs found", Command::Refresh).enabled(false))];
        }
        let mut items: Vec<Item> = found
            .into_iter()
            .map(|c| {
                let (icon, overlay) = match (&c.path, c.icon) {
                    (Some(path), _) => self.icon_for(path, false, self.menu_icon_size(), 0),
                    (None, Some(art)) => (Picture::Art(art), false),
                    (None, None) => (Picture::Art(Art::Program), false),
                };
                let item = Item::command(&c.name.replace('&', "&&"), c.command.clone())
                    .icon(icon, overlay);
                match (&c.path, c.source) {
                    // Where a program found on the drive lives.
                    (Some(path), Source::Drive) if path.len() > 1 => {
                        let folder = &path[path.len() - 2];
                        let s = self.bar_scale();
                        item.accel(&super::glyphs::fit_by(folder, s.px(90), |t| super::glyphs::width_sized(t, false, s.text(13))))
                    }
                    _ => item,
                }
            })
            .collect();
        items.extend(run);
        items
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn candidate(name: &str, source: Source) -> Candidate {
        Candidate {
            name: name.into(),
            command: Command::Refresh,
            path: None,
            link: None,
            icon: None,
            source,
        }
    }

    #[test]
    fn ranks_whole_names_then_starts_then_words_then_anywhere() {
        assert_eq!(match_rank("notepad", "Notepad"), Some(0));
        assert_eq!(match_rank("note", "Notepad"), Some(2));
        assert_eq!(match_rank("pad", "Word Pad"), Some(4));
        assert_eq!(match_rank("explorer", "Internet-Explorer"), Some(4));
        assert_eq!(match_rank("pad", "Notepad"), Some(6));
        assert_eq!(match_rank("paint brush", "Brush Paint"), Some(8));
        assert_eq!(match_rank("ffx", "Firefox"), Some(10));
        assert_eq!(match_rank("zz", "Firefox"), None);
        assert_eq!(match_rank("  ", "Firefox"), None);
        assert_eq!(match_rank(" FIRE ", "firefox"), Some(2));
        // A single letter does not match letters scattered in a name.
        assert_eq!(match_rank("x", "Paint"), None);
    }

    #[test]
    fn case_is_ignored_for_all_of_unicode_and_accents_rank_below() {
        assert_eq!(match_rank("żółw", "Żółw ąę"), Some(2));
        assert_eq!(match_rank("ŁÓDŹ", "Łódź"), Some(0));
        assert_eq!(match_rank("strasse", "Straße"), Some(0));
        assert_eq!(match_rank("école", "ÉCOLE"), Some(0));
        assert_eq!(match_rank("ąę", "Żółw ąę"), Some(4));
        // Without accents: each class just below itself.
        assert_eq!(match_rank("zolw", "Żółw ąę"), Some(3));
        assert_eq!(match_rank("lodz", "Łódź"), Some(1));
        assert_eq!(match_rank("zl", "Żółw"), Some(11));
        let candidates = vec![candidate("Zolwik", Source::Drive), candidate("Żółw", Source::Drive)];
        let names: Vec<&str> = find(&candidates, "żółw").iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Żółw", "Zolwik"]);
        let names: Vec<&str> = find(&candidates, "zolw").iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Żółw", "Zolwik"], "the whole name without accents beats a start");
        let candidates = vec![candidate("Żółwik", Source::Drive), candidate("Zolwik", Source::Drive)];
        let names: Vec<&str> = find(&candidates, "zolw").iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Zolwik", "Żółwik"], "a start beats the same start without accents");
    }

    #[test]
    fn best_matches_come_first() {
        let candidates = vec![
            candidate("Uninstall Firefox", Source::Drive),
            candidate("firefox", Source::Drive),
            candidate("Firefox", Source::Shortcut),
            candidate("Notepad", Source::Shortcut),
            candidate("Fire Starter", Source::Shortcut),
        ];
        let names: Vec<&str> = find(&candidates, "firef")
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        // Starts of names first (the shortcut before the drive's copy), then
        // a later word.
        assert_eq!(names, vec!["Firefox", "firefox", "Uninstall Firefox"]);
        assert!(find(&candidates, "").is_empty());
        let fire: Vec<&str> = find(&candidates, "fire")
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(fire[0], "Firefox", "shorter names first: {fire:?}");
        assert_eq!(fire[1], "Fire Starter");
    }

    #[test]
    fn results_are_capped() {
        let candidates: Vec<Candidate> = (0..30)
            .map(|i| candidate(&format!("Tool {i}"), Source::Drive))
            .collect();
        assert_eq!(find(&candidates, "tool").len(), MAX_RESULTS);
        assert_eq!(find(&candidates, "tool")[0].name, "Tool 0");
    }

    #[test]
    fn names_lose_program_extensions() {
        assert_eq!(display_name("Notepad.lnk"), "Notepad");
        assert_eq!(display_name("FIREFOX.EXE"), "FIREFOX");
        assert_eq!(display_name("README.TXT"), "README.TXT");
    }
}
