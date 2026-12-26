//! The Run dialog's memory and suggestions, as Windows keeps them: what
//! was run is remembered (`RunMRU`, most recent first), and what is typed
//! is completed from that history and from the programs registered under
//! `App Paths` (`firefox`, `vlc`, `notepad++`). Finding what a typed name
//! starts is `assoc::find_program` (shared with ShellExecute and the
//! launcher).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{assoc, registry};

/// Where Explorer keeps the Run dialog's history, under the user's key.
pub const RUN_MRU: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\RunMRU";
/// How many commands it keeps: one per letter.
const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
/// How many suggestions the dialog lists.
pub const MAX_SUGGESTIONS: usize = 8;

/// The commands run from the Run dialog, the most recent first. Each
/// value `a`..`z` holds a command with `\1` after it (as Windows writes
/// them); `MRUList` gives their order by letter.
pub fn history(hkcu: &str) -> Vec<String> {
    let key = format!("{hkcu}\\{RUN_MRU}");
    let order = text(&key, "MRUList").unwrap_or_default();
    order
        .chars()
        .filter_map(|letter| text(&key, &letter.to_string()))
        .map(|command| command.strip_suffix("\\1").unwrap_or(&command).to_string())
        .filter(|command| !command.is_empty())
        .collect()
}

fn text(key: &str, value: &str) -> Option<String> {
    let (kind, data) = registry::query(key, value)?;
    (kind == 1 || kind == 2).then(|| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string())
}

/// Remember `command` as the most recent: moved to the front when it is
/// there already (whatever its case), else in a free letter, else in
/// the oldest one's.
pub fn remember(hkcu: &str, command: &str) {
    let command = command.trim();
    if command.is_empty() {
        return;
    }
    let key = format!("{hkcu}\\{RUN_MRU}");
    let order: Vec<char> = text(&key, "MRUList").unwrap_or_default().chars().filter(|c| c.is_ascii_lowercase()).collect();
    let same = order.iter().copied().find(|letter| {
        text(&key, &letter.to_string()).is_some_and(|old| old.strip_suffix("\\1").unwrap_or(&old).eq_ignore_ascii_case(command))
    });
    let letter = same
        .or_else(|| LETTERS.iter().map(|&b| b as char).find(|letter| !order.contains(letter)))
        .or_else(|| order.last().copied())
        .unwrap_or('a');
    registry::set_string(&key, &letter.to_string(), format!("{command}\\1").as_bytes());
    let mut new_order = vec![letter];
    new_order.extend(order.into_iter().filter(|&c| c != letter));
    let list: String = new_order.into_iter().collect();
    registry::set_string(&key, "MRUList", list.as_bytes());
    registry::flush();
}

/// What the dialog suggests for `typed`: the commands of the history that
/// start with it, then the `App Paths` names that do (case ignored),
/// none twice, at most [`MAX_SUGGESTIONS`]. Nothing for nothing typed.
pub fn suggestions(typed: &str, history: &[String], app_names: &[String]) -> Vec<String> {
    let typed = typed.trim_start().to_ascii_lowercase();
    if typed.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for candidate in history.iter().chain(app_names) {
        if out.len() == MAX_SUGGESTIONS {
            break;
        }
        let lower = candidate.to_ascii_lowercase();
        if lower.starts_with(&typed) && lower != typed && !out.iter().any(|o| o.eq_ignore_ascii_case(candidate)) {
            out.push(candidate.clone());
        }
    }
    out
}

/// The Run dialog's box: the command and the suggestions listed under it.
#[derive(Clone, Debug, Default)]
pub struct RunBox {
    pub edit: super::Edit,
    /// The suggestions listed (empty: no list).
    pub list: Vec<String>,
    /// The one highlighted with the arrow keys.
    pub picked: Option<usize>,
    /// The history, the most recent first.
    pub history: Vec<String>,
    /// The `App Paths` names.
    pub app_names: Vec<String>,
}

impl RunBox {
    /// The box as the dialog opens: the last command run, selected.
    pub fn new(history: Vec<String>, app_names: Vec<String>) -> Self {
        let edit = super::Edit::new(history.first().map(String::as_str).unwrap_or(""), true);
        Self { edit, list: Vec::new(), picked: None, history, app_names }
    }

    /// A key typed in the box: Down and Up go through the suggestions (the
    /// whole history when none is listed, as the box's drop-down has
    /// it), Escape closes the list; others edit the command and list what
    /// completes it. Returns whether the key was taken (Escape without a
    /// list is not: it closes the dialog).
    pub fn key(&mut self, key: super::Key, mods: super::Mods) -> bool {
        use super::Key;
        match key {
            Key::Down | Key::Up => {
                if self.list.is_empty() {
                    self.list = self.history.iter().take(MAX_SUGGESTIONS * 2).cloned().collect();
                    self.picked = None;
                }
                if self.list.is_empty() {
                    return true;
                }
                let last = self.list.len() - 1;
                self.picked = Some(match (self.picked, key) {
                    (None, Key::Down) => 0,
                    (None, _) => last,
                    (Some(i), Key::Down) => (i + 1).min(last),
                    (Some(i), _) => i.saturating_sub(1),
                });
                let text = self.list[self.picked.unwrap_or(0)].clone();
                self.edit = super::Edit::new(&text, false);
                true
            }
            Key::Escape if !self.list.is_empty() => {
                self.list.clear();
                self.picked = None;
                true
            }
            Key::Escape => false,
            key => {
                if self.edit.key(key, mods) {
                    self.edited();
                }
                true
            }
        }
    }

    /// Its text changed (typed, pasted, cut): the suggestions follow it.
    pub fn edited(&mut self) {
        self.list = suggestions(&self.edit.text, &self.history, &self.app_names);
        self.picked = None;
    }

    /// Take suggestion `index` (clicked).
    pub fn pick(&mut self, index: usize) {
        if let Some(text) = self.list.get(index).cloned() {
            self.edit = super::Edit::new(&text, false);
            self.list.clear();
            self.picked = None;
        }
    }
}

/// A command typed in the Run dialog split into what it opens and the
/// arguments: a quoted first word, else up to the first space.
pub fn split(text: &str) -> (&str, &str) {
    let text = text.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        return quoted.split_once('"').map(|(a, b)| (a, b.trim())).unwrap_or((quoted, ""));
    }
    text.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((text, ""))
}

/// The folders the Run dialog looks for a bare name in, as guest paths, in
/// ShellExecute's order (`assoc::search_order`): drive C:'s root (the
/// shell's current folder), the system folders, the Windows folder, then
/// `PATH` (the user's environment, with the folders installers add to the
/// machine's and the user's `Path`). None twice.
pub fn search_dirs(path: &str, hkcu: &str) -> Vec<String> {
    let machine = text("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment", "Path").unwrap_or_default();
    let user = text(&format!("{hkcu}\\Environment"), "Path").unwrap_or_default();
    let mut dirs: Vec<String> = Vec::new();
    for dir in assoc::search_order("C:\\", &["C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSTEM"], &format!("{path};{machine};{user}")) {
        let dir = dir.trim().trim_matches('"');
        let same = |other: &String| other.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\'));
        if !dir.is_empty() && !dir.contains('%') && !dirs.iter().any(same) {
            dirs.push(dir.to_string());
        }
    }
    dirs
}

/// `assoc::app_path_names`, for the dialog's suggestions.
pub fn app_names(hkcu: &str) -> Vec<String> {
    assoc::app_path_names(hkcu)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::shell::{Key, Mods};

    const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("run-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        root
    }

    #[test]
    fn the_history_is_kept_as_windows_keeps_run_mru() {
        let root = drive("mru");
        assert!(history(HKCU).is_empty());
        remember(HKCU, "notepad");
        remember(HKCU, "cmd /k dir");
        assert_eq!(history(HKCU), ["cmd /k dir", "notepad"]);
        // As Windows writes it: a letter per command, `\1` after it,
        // MRUList most recent first.
        let key = format!("{HKCU}\\{RUN_MRU}");
        assert_eq!(registry::query(&key, "a").unwrap().1, b"notepad\\1");
        assert_eq!(registry::query(&key, "MRUList").unwrap().1, b"ba");
        // Run again (another case): moved to the front, not twice.
        remember(HKCU, "NOTEPAD");
        assert_eq!(history(HKCU), ["NOTEPAD", "cmd /k dir"]);
        assert_eq!(registry::query(&key, "MRUList").unwrap().1, b"ab");
        // Full: the oldest one's letter is reused.
        for i in 0..30 {
            remember(HKCU, &format!("prog{i}"));
        }
        let all = history(HKCU);
        assert_eq!(all.len(), 26);
        assert_eq!(all[0], "prog29");
        assert!(!all.iter().any(|c| c == "NOTEPAD"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn suggestions_come_from_the_history_then_app_paths() {
        let history = vec!["notepad C:\\a.txt".to_string(), "firefox https://x/".to_string()];
        let apps = vec!["firefox".to_string(), "notepad++".to_string(), "vlc".to_string()];
        assert_eq!(suggestions("no", &history, &apps), ["notepad C:\\a.txt", "notepad++"]);
        assert_eq!(suggestions("FI", &history, &apps), ["firefox https://x/", "firefox"]);
        assert_eq!(suggestions("vlc", &history, &apps), Vec::<String>::new(), "what is typed in full is no suggestion");
        assert!(suggestions("", &history, &apps).is_empty());
        let many: Vec<String> = (0..20).map(|i| format!("p{i}")).collect();
        assert_eq!(suggestions("p", &many, &[]).len(), MAX_SUGGESTIONS);
    }

    #[test]
    fn the_box_opens_with_the_last_command_and_arrows_go_through_suggestions() {
        let history = vec!["vlc".to_string(), "notepad".to_string()];
        let mut run = RunBox::new(history, vec!["notepad++".to_string()]);
        assert_eq!(run.edit.text, "vlc", "the last command, selected");
        // Typing replaces it and lists what completes it.
        assert!(run.key(Key::Char('n'), Mods::default()));
        assert_eq!(run.edit.text, "n");
        assert_eq!(run.list, ["notepad", "notepad++"]);
        run.key(Key::Down, Mods::default());
        run.key(Key::Down, Mods::default());
        assert_eq!(run.edit.text, "notepad++");
        run.key(Key::Up, Mods::default());
        assert_eq!(run.edit.text, "notepad");
        // Escape closes the list first, then (not taken) the dialog.
        assert!(run.key(Key::Escape, Mods::default()));
        assert!(run.list.is_empty());
        assert!(!run.key(Key::Escape, Mods::default()));
        // Down with no list: the history, as the drop-down shows it.
        run.key(Key::Down, Mods::default());
        assert_eq!(run.list, ["vlc", "notepad"]);
        assert_eq!(run.edit.text, "vlc");
        run.pick(1);
        assert_eq!(run.edit.text, "notepad");
        assert!(run.list.is_empty());
    }

    #[test]
    fn commands_split_into_what_they_open_and_arguments() {
        assert_eq!(split("notepad C:\\a.txt"), ("notepad", "C:\\a.txt"));
        assert_eq!(split("\"C:\\Program Files\\VLC\\vlc.exe\" --fullscreen"), ("C:\\Program Files\\VLC\\vlc.exe", "--fullscreen"));
        assert_eq!(split("  vlc  "), ("vlc", ""));
    }

    #[test]
    fn the_folders_looked_in_end_with_path_and_what_installers_added() {
        let root = drive("dirs");
        registry::set_string("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment", "Path", b"C:\\WINDOWS;C:\\Tools\\bin");
        registry::set_string(&format!("{HKCU}\\Environment"), "Path", b"C:\\Users\\ann\\bin;%USERPROFILE%\\x");
        let dirs = search_dirs("C:\\WINDOWS\\SYSTEM;C:\\WINDOWS;C:\\WINDOWS\\COMMAND", HKCU);
        assert_eq!(dirs, ["C:\\", "C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS", "C:\\WINDOWS\\COMMAND", "C:\\Tools\\bin", "C:\\Users\\ann\\bin"]);
        let _ = std::fs::remove_dir_all(root);
    }
}
