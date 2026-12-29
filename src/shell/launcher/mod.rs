//! The launcher (Alt+Space), like Raycast on the Mac or PowerToys Run:
//! one shortcut, a few letters, Enter. It finds programs, files and
//! folders, Settings pages, running windows, the shell's commands and the
//! user's quicklinks; it answers sums, unit conversions, dates and the
//! time elsewhere; and it searches the web or runs a command when nothing
//! else fits.
//!
//! - `fuzzy`, `history`, `rank`: matching, what is learned from use, the
//!   sections;
//! - `calc`, `units`, `dates`, `answers`: what is worked out;
//! - `commands`: the registry of commands, the Settings pages, quicklinks;
//!   `bin`: the Recycle Bin's commands and its `bin` listing (#586);
//! - `prefs`, `hotkeys`, `page`: the search engine, the parts shown, which
//!   keys can be the shortcut, and Settings, Launcher (#589);
//! - `files`: the index of the user's folders;
//! - `model`: results and their actions; `view`: the window and its keys.
//!
//! This file ties them to the shell: what is gathered when it opens, what
//! each action does, where the user's choices are kept.
//!
//! **The shortcut.** Alt+Space, as Raycast's Option+Space. Windows gives
//! Alt+Space to a window's system menu (Move, Size, Close), so while the
//! launcher holds it Alt+Shift+Space opens that menu instead, in programs
//! and in the shell's own windows; and "Launcher shortcut" in the launcher
//! moves it to Ctrl+Space, Win+Space or Ctrl+Alt+Space, or turns it off,
//! for whoever needs Alt+Space itself. It is kept in the user's
//! `Software\OTW\Launcher`, with the learned ranking and the quicklinks;
//! nothing typed leaves the computer unless "Search the web" is picked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod answers;
pub mod bin;
pub mod calc;
pub mod commands;
pub mod dates;
pub mod files;
pub mod fuzzy;
pub mod history;
pub mod hotkeys;
pub mod model;
pub mod page;
pub mod prefs;
pub mod rank;
pub mod units;
pub mod view;

use super::icons::{self, Art};
use super::popup::Command;
use super::search::Source;
use super::volume::{extension, parse_path, path_text, VolPath, Volume};
use super::{stem, Button, Key, Mods, Place, PointerOutcome, Shell};
use crate::win32::registry;
use crate::win32::user::Painter;
use history::History;
use model::{Action, Do, Entry, Hotkey, Icon, Kind, System};
use rank::Shown;

/// Where the user's choices are, under their own key.
pub const SAVED: &str = "Software\\OTW\\Launcher";
const REG_SZ: u32 = 1;
/// Folders of the file index scanned each tick: more while the launcher
/// is open, a few otherwise (in the background).
const SCAN_OPEN: usize = 48;
const SCAN_IDLE: usize = 4;
/// How old the file index may get before it is scanned again (on the
/// next opening; the old one answers meanwhile).
const STALE: std::time::Duration = std::time::Duration::from_secs(120);

/// The launcher's part of the shell.
#[derive(Default)]
pub struct State {
    pub open: Option<view::Launcher>,
    /// What can be found, gathered as it opens (programs, settings,
    /// commands, windows).
    entries: Vec<Entry>,
    /// The user's files, once first opened (for whom).
    index: Option<files::Index>,
    index_user: String,
    indexed_at: Option<std::time::Instant>,
    history: History,
    zones: Vec<crate::win32::clock::zone::Zone>,
    /// A window to bring forward, for the desktop (`take_switch`).
    switch: Option<(u32, u32)>,
}

/// Put `text` on the session's clipboard, as a program's SetClipboardData
/// of CF_UNICODETEXT and CF_TEXT would, and tell the programs watching
/// it (#614).
pub fn copy_text(text: &str) {
    use crate::win32::clipboard::ClipFormat;
    let mut unicode: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    unicode.extend([0, 0]);
    let mut ansi = crate::win32::unicode::string_to_cp(text);
    ansi.push(0);
    // One whole change (clipboard history keeps it).
    super::clipboard().replace_from_shell(vec![(ClipFormat::Standard(13), unicode), (ClipFormat::Standard(1), ansi)]);
}

/// What is on the session's clipboard as text, if anything: its
/// CF_UNICODETEXT, else its CF_TEXT.
pub fn clipboard_text() -> Option<String> {
    use crate::win32::clipboard::ClipFormat;
    super::clipboard().with(|clip| {
        let format = |cf: u32| clip.entries.iter().find(|(f, _)| *f == ClipFormat::Standard(cf)).map(|(_, data)| data);
        if let Some(data) = format(13) {
            let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            return Some(String::from_utf16_lossy(&units));
        }
        let data = format(1)?;
        let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
        Some(crate::win32::unicode::ansi_to_string(&data[..end]))
    })
}

/// The key events a program gets when the launcher's shortcut takes the
/// keyboard from it, as `(virtual key, down)`: it saw the modifiers go
/// down but will not see them come up (the launcher has the keyboard
/// then), so they come up now; and first an unassigned key (0xE8) goes
/// down and up between, so Alt coming up alone does not open the
/// program's menu bar (Windows' rule: Alt pressed and released with no key
/// between opens it). AutoHotkey calls this the menu mask key.
pub fn keys_for_program(mods: Mods) -> Vec<(u32, bool)> {
    const MASK: u32 = 0xE8;
    let mut keys = vec![(MASK, true), (MASK, false)];
    if mods.alt {
        keys.push((0x12, false));
    }
    if mods.ctrl {
        keys.push((0x11, false));
    }
    if mods.shift {
        keys.push((0x10, false));
    }
    keys
}

/// The key events a program gets when a shortcut of the shell's (Print
/// Screen, Win+Shift+S, Win+Shift+V, #504) is pressed while it has the
/// keyboard. If the shell has the keyboard afterwards (an overlay or
/// cards), as for the launcher's shortcut: the program will not see the
/// modifiers come up, so they come up now (else Shift stays down for it
/// and its next Ctrl+V is Ctrl+Shift+V). If not, only the key between, so
/// Alt coming up does not open its menu bar; the modifiers still come up
/// for it themselves.
///
/// None when a window of the shell's takes the foreground from the program
/// (`shell_has_foreground`: Task Manager after Ctrl+Shift+Esc, the Run
/// dialog after Win+R, the security screen after Ctrl+Alt+Del), as on
/// Windows: there the program saw the modifiers (and the Win key) go
/// down, is deactivated, gets no key-up and no key between, and its
/// thread's key state is the keyboard's when it is activated again
/// (measured, windows-oracle keys2058.c round 2077, #2077; OTW's
/// `keystate::held`).
pub fn keys_after_shortcut(mods: Mods, shell_has_keyboard: bool, shell_has_foreground: bool) -> Vec<(u32, bool)> {
    if shell_has_foreground {
        return Vec::new();
    }
    let mut keys = keys_for_program(mods);
    if !shell_has_keyboard {
        keys.truncate(2);
    }
    keys
}

/// What follows the `clip` keyword, when the search starts with it
/// ("clipboard" stays a word to search: it finds the command and the
/// Settings page).
pub fn clip_keyword(query: &str) -> Option<&str> {
    let q = query.trim_start();
    let (word, rest) = q.split_once(' ').unwrap_or((q, ""));
    word.eq_ignore_ascii_case("clip").then_some(rest.trim())
}

/// The window name and extra search words of a built-in program file whose
/// file name differs from what its window shows (#2566).
pub fn builtin_program(file: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match file.to_ascii_uppercase().as_str() {
        "CMD.EXE" => ("Command Prompt", &["cmd", "terminal"]),
        "NOTEPAD.EXE" => ("Notepad", &[]),
        "CALC.EXE" => ("Calculator", &["calc"]),
        "MSPAINT.EXE" => ("Paint", &["mspaint"]),
        "APP-CENTER-GUI.EXE" => ("App Center", &["app-center-gui"]),
        _ => return None,
    })
}

/// [`builtin_program`] of the file at `path`, when it is one: in a folder
/// OTW's own programs are in. Another program's `calc.exe`
/// (`C:\Tools\calc.exe`) goes by its own name.
pub fn builtin_at(path: &[String]) -> Option<(&'static str, &'static [&'static str])> {
    let (file, folder) = path.split_last()?;
    let own = match folder {
        [windows] => windows.eq_ignore_ascii_case("WINDOWS"),
        [windows, system] if windows.eq_ignore_ascii_case("WINDOWS") => ["SYSTEM", "SYSTEM32", "SYSWOW64"].iter().any(|s| system.eq_ignore_ascii_case(s)),
        _ => path_text(folder).eq_ignore_ascii_case(&path_text(&parse_path(super::updates::APP_CENTER_DIR))),
    };
    builtin_program(file).filter(|_| own)
}

/// The entry of the program or shortcut at `path`, `name` in the search;
/// `link`: what the shortcut starts, and with what arguments.
fn program_entry(volume: &Volume, installed: &[String], path: &VolPath, name: &str, link: Option<&(VolPath, String)>) -> Entry {
    let is_exe = |path: &&VolPath| path.last().is_some_and(|file| extension(file) == "EXE");
    let (title, exe) = if path.last().is_some_and(|file| extension(file) == "LNK") {
        let exe = link
            .filter(|(_, args)| args.trim().is_empty())
            .map(|(target, _)| target)
            .filter(is_exe)
            .filter(|target| builtin_at(target).is_none_or(|(n, _)| name.eq_ignore_ascii_case(n)));
        (name.to_string(), exe)
    } else {
        (builtin_at(path).map_or(name, |(n, _)| n).to_string(), Some(path).filter(is_exe))
    };
    let mut keywords: Vec<String> = Vec::new();
    let mut add_keyword = |word: &str| {
        let lower = word.to_ascii_lowercase();
        if !lower.is_empty() && !lower.eq_ignore_ascii_case(&title) && !keywords.contains(&lower) {
            keywords.push(lower);
        }
    };
    if let Some(exe) = exe {
        add_keyword(exe.last().map_or("", |file| stem(file)));
        for word in builtin_at(exe).map_or(&[][..], |(_, extra)| extra) {
            add_keyword(word);
        }
    }
    let shown = volume.guest_path(path);
    // Uninstall: when a program installed goes by this name.
    let uninstall = installed.iter().find(|n| n.to_ascii_lowercase().contains(&title.to_ascii_lowercase())).map(String::as_str);
    let mut entry = Entry::new(format!("program:{}", path_text(path).to_ascii_lowercase()), Kind::Program, title.clone(), Icon::Path { path: path.clone(), dir: false })
        .subtitle(shown.clone());
    entry.keywords = keywords;
    entry.actions = model::file_actions(path, &shown, Kind::Program, uninstall.or(Some(title.as_str())));
    entry
}

fn now_secs() -> i64 {
    crate::win32::clock::now_us() / 1_000_000
}

impl Shell {
    /// A shortcut of the shell's (`open`: Ctrl+Shift+Esc, Ctrl+Alt+Del,
    /// Win+R), whoever has the keyboard; `programs`: some run. What `open`
    /// answered, and the keys to type the program that had the keyboard
    /// (`keys_after_shortcut`; none when the shell had it already).
    pub fn take_for_shortcut(&mut self, programs: bool, mods: Mods, open: impl FnOnce(&mut Shell) -> bool) -> (bool, Vec<(u32, bool)>) {
        let program_had_it = programs && !self.wants_keyboard();
        let handled = open(self);
        let keys = if program_had_it { keys_after_shortcut(mods, self.wants_keyboard(), self.has_focus()) } else { Vec::new() };
        (handled, keys)
    }

    // ── The user's choices ───────────────────────────────────────────────

    fn launcher_key(&self) -> String {
        format!("{}\\{SAVED}", self.user_hkcu())
    }

    fn launcher_text(&self, value: &str) -> Option<String> {
        let (_, data) = registry::query(&self.launcher_key(), value)?;
        Some(String::from_utf8_lossy(&data).trim_end_matches('\0').to_string())
    }

    fn save_launcher_text(&self, value: &str, text: &str) {
        registry::set(&self.launcher_key(), value, REG_SZ, text.as_bytes());
        registry::flush();
    }

    /// The keys that open the launcher.
    pub fn launcher_hotkey(&self) -> Hotkey {
        self.launcher_text("Hotkey").map(|t| Hotkey::from_name(&t)).unwrap_or_default()
    }

    /// The search engine: its name and its address with `{query}`.
    fn search_engine(&self) -> (String, String) {
        prefs::engine(&self.launcher_text("SearchEngine").unwrap_or_default(), &self.launcher_text("SearchUrl").unwrap_or_default())
    }

    /// The parts of the results the user turned off.
    fn hidden_parts(&self) -> Vec<prefs::Part> {
        prefs::hidden(&self.launcher_text("Hidden").unwrap_or_default())
    }

    /// "Search the web" as the fallbacks take it, None when hidden.
    fn web_engine(&self) -> Option<(String, String)> {
        (!self.hidden_parts().contains(&prefs::Part::Web)).then(|| self.search_engine())
    }

    fn quicklink_list(&self) -> Vec<commands::Quicklink> {
        commands::parse_quicklinks(&self.launcher_text("Quicklinks").unwrap_or_default())
    }

    fn save_history(&self) {
        self.save_launcher_text("History", &self.launcher.history.to_text());
    }

    /// Whether `key` with `mods` opens (or closes) the launcher: its
    /// shortcut, with nobody's secure screen up. The desktop asks before
    /// giving the key to a program.
    pub fn is_launcher_key(&self, key: Key, mods: Mods) -> bool {
        !self.secure_shown() && !self.recording_hotkey() && self.launcher_hotkey().matches(key, mods)
    }

    pub fn launcher_open(&self) -> bool {
        self.launcher.open.is_some()
    }

    /// The launcher, when open (for tests and screen readers).
    pub fn launcher(&self) -> Option<&view::Launcher> {
        self.launcher.open.as_ref()
    }

    /// A window the launcher switched to, for the desktop to bring
    /// forward: its process and its window.
    pub fn take_switch(&mut self) -> Option<(u32, u32)> {
        self.launcher.switch.take()
    }

    /// Bring program `pid` to the front (the microphone's panel, #501):
    /// the desktop picks its window (0: its first on the taskbar).
    pub(in crate::shell) fn open_program(&mut self, pid: u32) {
        self.launcher.switch = Some((pid, 0));
    }

    /// Bring window `hwnd` of program `pid` to the front (the taskbar's
    /// lists and Win+N, #1797).
    pub(in crate::shell) fn switch_to_window(&mut self, pid: u32, hwnd: u32) {
        self.launcher.switch = Some((pid, hwnd));
    }

    // ── Opening and closing ─────────────────────────────────────────────

    pub fn toggle_launcher(&mut self) {
        if self.launcher_open() {
            self.close_launcher();
        } else {
            self.open_launcher();
        }
    }

    /// Open the launcher: over everything, the keyboard in its box, with
    /// what was used lately listed.
    pub fn open_launcher(&mut self) {
        if self.secure_shown() || self.login.is_some() {
            return;
        }
        // Only one thing at a time has the keyboard: menus and panels go.
        self.menu = None;
        self.quick = None;
        self.tray_focus = None;
        self.commit_rename();
        let started = std::time::Instant::now();
        self.launcher.history = History::from_text(&self.launcher_text("History").unwrap_or_default());
        if self.launcher.zones.is_empty() {
            self.launcher.zones = crate::win32::clock::zone::zones();
        }
        if !self.hidden_parts().contains(&prefs::Part::Files) {
            self.start_index();
        }
        // (Shortcuts put in the Start Menu meanwhile, #1820.)
        self.search_index_check();
        self.launcher.entries = self.gather_entries();
        let mut launcher = view::Launcher::new(self.screen, self.panel_scale(), &self.launcher_hotkey().label());
        launcher.took_us = started.elapsed().as_micros() as u64;
        self.launcher.open = Some(launcher);
        self.relist();
    }

    pub fn close_launcher(&mut self) {
        self.launcher.open = None;
        self.launcher.entries.clear();
    }

    /// The file index: made for the user on first opening (or when
    /// another logs on), scanned again when stale.
    fn start_index(&mut self) {
        let user = self.user_hkcu();
        let stale = self.launcher.indexed_at.is_some_and(|at| crate::shell::now().saturating_duration_since(at) > STALE);
        if self.launcher.index.is_none() || self.launcher.index_user != user {
            let roots = self.index_roots();
            self.launcher.index = Some(files::Index::new(roots));
            self.launcher.index_user = user;
            self.launcher.indexed_at = Some(crate::shell::now());
        } else if stale {
            if let Some(index) = self.launcher.index.as_mut() {
                index.rescan();
            }
            self.launcher.indexed_at = Some(crate::shell::now());
        }
        // A first slice at once: the user's top folders answer straight away.
        self.scan_index(SCAN_OPEN);
    }

    /// The folders indexed: the user's profile (the legacy user's
    /// Documents and Desktop).
    fn index_roots(&self) -> Vec<VolPath> {
        match &self.user {
            Some(token) if !token.is_legacy() => vec![parse_path(&crate::win32::security::profile::Folders::of(token).profile)],
            _ => {
                let mut roots = vec![self.places.documents.clone(), self.places.desktop.clone()];
                roots.dedup();
                roots
            }
        }
    }

    fn scan_index(&mut self, folders: usize) -> bool {
        let (Some(index), Some(volume)) = (self.launcher.index.as_mut(), self.volume.as_ref()) else {
            return false;
        };
        index.step(folders, &mut |path| volume.list(path).ok().map(|list| list.into_iter().map(|e| (e.name, e.is_dir)).collect()))
    }

    /// Time passed: the file index goes on (a little in the background,
    /// more while the launcher is open). Whether the launcher changed.
    pub(super) fn tick_launcher(&mut self) -> bool {
        if !self.launcher.index.as_ref().is_some_and(|i| i.scanning()) {
            return false;
        }
        let open = self.launcher_open();
        let before = self.launcher.index.as_ref().map_or(0, |i| i.len());
        self.scan_index(if open { SCAN_OPEN } else { SCAN_IDLE });
        let grew = self.launcher.index.as_ref().map_or(0, |i| i.len()) != before;
        if open && grew && !self.launcher.open.as_ref().is_some_and(|l| l.query().trim().is_empty()) {
            self.relist();
            return true;
        }
        false
    }

    // ── What can be found ────────────────────────────────────────────────

    fn command_context(&self) -> commands::Context {
        let bluetooth = crate::platform::bluetooth::status();
        let present = bluetooth.present;
        commands::Context {
            user: self.user.is_some(),
            can_sleep: self.can_sleep,
            accounts: self.accounts.is_some(),
            bluetooth: present.then_some(bluetooth.powered),
            airplane: present.then(|| self.airplane_saved().0),
            wifi: crate::platform::wifi::status().present.then(|| crate::platform::wifi::status().powered),
            dnd: (self.user.is_some() && self.login.is_none()).then(|| self.quiet_now().is_some()),
            running: self.running.clone(),
            hotkey: self.launcher_hotkey(),
            staged: self.updates.staged.clone(),
            engine: self.search_engine().0,
            clipboard: self.clip_history_on(),
            bin: self.volume.as_ref().is_some_and(super::volume::Volume::writable).then(|| bin::Summary::of(&self.bin_items())),
        }
    }

    /// Programs (the Start menu's, the desktop's and those on drive C:),
    /// Settings pages, commands and running windows.
    fn gather_entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        let installed: Vec<String> = super::apps::installed(&self.user_hkcu()).into_iter().map(|a| a.name).collect();
        if let Some(volume) = &self.volume {
            for candidate in self.search_candidates() {
                let (Command::Open(path), Some(_)) = (&candidate.command, &candidate.path) else { continue };
                if candidate.source == Source::Shell {
                    continue;
                }
                out.push(program_entry(volume, &installed, path, &candidate.name, candidate.link.as_ref()));
            }
            // OTW's own programs in `C:\WINDOWS` when no shortcut in the
            // Start Menu already named them (`search` leaves their copies
            // in the system folders out of `Source::Drive`).
            for program in crate::win32::apps::PROGRAMS {
                let leaf = program.files[0].rsplit('/').next().unwrap_or(program.files[0]).to_ascii_uppercase();
                let found = std::iter::once(leaf.as_str())
                    .chain(program.files.iter().copied())
                    .map(|rel| parse_path(&format!("\\WINDOWS\\{}", rel.replace('/', "\\"))))
                    .find(|p| volume.exists(p));
                if let Some(path) = found {
                    let path = volume.canonical(&path);
                    out.push(program_entry(volume, &installed, &path, program.name, None));
                }
            }
        }
        let mut out = rank::first_of_each_program(out);
        out.extend(commands::settings(&self.settings_sections()));
        let context = self.command_context();
        out.extend(commands::commands(&context));
        out.extend(bin::commands(context.bin.as_ref()));
        out.extend(self.window_entries());
        // The parts the user turned off (#589); Settings, Launcher always
        // stays, to turn them on again.
        let hidden = self.hidden_parts();
        out.retain(|e| e.id == "settings:launcher" || prefs::Part::of(e.kind).is_none_or(|part| !hidden.contains(&part)));
        out
    }

    /// The running programs' windows (those with a title, shown).
    fn window_entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for info in crate::win32::procs::snapshot() {
            if info.exit.is_some() {
                continue;
            }
            let exe = super::volume::from_guest(&info.path);
            let windows: Vec<&crate::win32::procs::Window> = info.windows.iter().filter(|w| w.visible && !w.title.trim().is_empty()).collect();
            for window in &windows {
                let program = info.name().to_string();
                let icon = if exe.is_empty() { Icon::Art(Art::Program) } else { Icon::Path { path: exe.clone(), dir: false } };
                let mut entry = Entry::new(format!("window:{}", program.to_ascii_lowercase()), Kind::Window, window.title.clone(), icon).subtitle(format!("{program} - running"));
                entry.actions.push(Action::new("Switch to it", Do::SwitchTo { pid: info.pid, hwnd: window.hwnd }).keys("Enter"));
                entry.actions.push(Action::new("Close the window", Do::CloseWindow { pid: info.pid, hwnd: window.hwnd }).keys("Ctrl+Enter"));
                if windows.len() > 1 {
                    entry.actions.push(Action::new(&format!("Close all of {program}"), Do::CloseProgram(info.pid)));
                }
                if !exe.is_empty() {
                    entry.actions.push(Action::new("Open file location", Do::ShowInFolder(exe.clone())));
                }
                out.push(entry);
            }
        }
        out
    }

    fn file_shown(&self, found: &files::Found, query: &str, now: i64) -> Option<Shown> {
        let index = self.launcher.index.as_ref()?;
        let record = index.record(found.index)?;
        let path = index.path(found.index)?;
        let kind = if record.dir { Kind::Folder } else { Kind::File };
        let volume = self.volume.as_ref()?;
        let shown = volume.guest_path(&path);
        let parent = volume.guest_path(&path[..path.len().saturating_sub(1)]);
        let id = format!("file:{}", path_text(&path).to_ascii_lowercase());
        let mut entry = Entry::new(id, kind, record.name.clone(), Icon::Path { path: path.clone(), dir: record.dir }).subtitle(parent);
        entry.actions = model::file_actions(&path, &shown, kind, None);
        let learned = self.launcher.history.boost(query, &entry.id, now);
        Some(Shown { score: found.score + kind.weight() + learned, positions: found.positions.clone(), learned, entry })
    }

    /// List again for what is typed now.
    pub(super) fn relist(&mut self) {
        let Some(query) = self.launcher.open.as_ref().map(|l| l.query().to_string()) else { return };
        let started = std::time::Instant::now();
        let now = now_secs();
        let hidden = self.hidden_parts();
        let shows = |part: prefs::Part| !hidden.contains(&part);
        let listing = if query.trim().is_empty() {
            let running: Vec<Entry> = self.launcher.entries.iter().filter(|e| e.kind == Kind::Window).cloned().collect();
            let recent = if shows(prefs::Part::Recent) { self.launcher.history.recent(12) } else { Vec::new() };
            rank::empty(&recent, &self.launcher.entries, running)
        } else if let Some(rest) = clip_keyword(&query) {
            // `clip` and what follows: clipboard history's items (#585).
            self.clip_listing(rest)
        } else if let Some(rest) = bin::keyword(&query) {
            // `bin` and what follows: what is in the Recycle Bin (#586).
            let now = super::recycle::filetime(crate::win32::clock::now_us());
            bin::listing(&self.bin_items(), rest, &self.bin_dir(), now)
        } else if query.trim_start().starts_with('>') {
            rank::list(Vec::new(), Vec::new(), Vec::new(), answers::fallbacks(&query, None))
        } else {
            let own = crate::win32::clock::zone::current();
            let format = self.clock_format();
            let now_answers = answers::Now { utc_us: crate::win32::clock::now_us(), own: &own, zones: &self.launcher.zones, format: &format };
            let answers = if shows(prefs::Part::Answers) { answers::answers(&query, &now_answers) } else { Vec::new() };
            let mut extra = if shows(prefs::Part::Quicklinks) { commands::quicklinks(&self.quicklink_list(), &query) } else { Vec::new() };
            extra.extend(commands::quicklink_adder(&query));
            let mut results = rank::score(&query, &self.launcher.entries, &self.launcher.history, now);
            results.extend(rank::score(&query, &extra, &self.launcher.history, now));
            let found = match self.launcher.index.as_ref().filter(|_| shows(prefs::Part::Files)) {
                Some(index) => index.search(&query, rank::MAX_FILES * 2),
                None => Vec::new(),
            };
            let files: Vec<Shown> = found.iter().filter_map(|f| self.file_shown(f, &query, now)).collect();
            let engine = self.web_engine();
            let mut listing = rank::list(answers, results, files, answers::fallbacks(&query, engine.as_ref().map(|(n, u)| (n.as_str(), u.as_str()))));
            // What was copied and matches, a few, before the files.
            if query.trim().chars().count() >= 3 && shows(prefs::Part::Clipboard) {
                let clips: Vec<Shown> = self.clip_entries(&query, rank::MAX_CLIPS).into_iter().map(Shown::plain).collect();
                listing.insert_section("Clipboard", clips, &["Files and folders", "More"]);
            }
            listing
        };
        if let Some(launcher) = self.launcher.open.as_mut() {
            launcher.show(listing);
            launcher.took_us = started.elapsed().as_micros() as u64;
        }
    }

    // ── Input ────────────────────────────────────────────────────────────

    /// A key for the launcher: its shortcut (open or close), or any key
    /// while it is open. Whether it took the key.
    pub(super) fn launcher_takes_key(&mut self, key: Key, mods: Mods) -> bool {
        // (Over a dialog of the shell's too, a message box or Run: with
        // one open the shortcut did nothing, its text went nowhere and
        // Enter answered the box, so "shut down" never shut down, #2295.
        // The dialog stays under the launcher, as a message box stays
        // under Windows' Start menu, and goes when the session ends.)
        if self.is_launcher_key(key, mods) {
            self.toggle_launcher();
            return true;
        }
        // Win+V goes on to clipboard history, which takes the keyboard.
        if mods.logo && !mods.shift && matches!(key, Key::Char('v' | 'V')) {
            return false;
        }
        let Some(launcher) = self.launcher.open.as_mut() else {
            return false;
        };
        let outcome = launcher.key(key, mods);
        self.launcher_outcome(outcome);
        true
    }

    /// A button pressed with the launcher open: it takes every press (one
    /// outside it closes it).
    pub(super) fn launcher_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let launcher = self.launcher.open.as_mut()?;
        if button == Button::Left || !launcher.rect().contains(x, y) {
            let outcome = launcher.press(x, y);
            self.launcher_outcome(outcome);
        }
        Some(PointerOutcome::Handled)
    }

    pub(super) fn launcher_move(&mut self, x: i32, y: i32) -> bool {
        self.launcher.open.as_mut().is_some_and(|l| l.hover_at(x, y))
    }

    pub(super) fn launcher_wheel(&mut self, lines: i32) -> bool {
        match self.launcher.open.as_mut() {
            Some(l) => {
                l.wheel(lines);
                true
            }
            None => false,
        }
    }

    pub(super) fn paint_launcher(&self, p: &mut Painter<'_>) {
        if let Some(launcher) = &self.launcher.open {
            launcher.paint(p, &|icon| match icon {
                Icon::Art(art) => (icons::Picture::Art(*art), false),
                Icon::Path { path, dir } => self.icon_for(path, *dir, 32, 0),
                Icon::Bitmap(bitmap) => (icons::Picture::Bitmap(bitmap.clone()), false),
            });
        }
    }

    fn launcher_outcome(&mut self, outcome: view::Outcome) {
        match outcome {
            view::Outcome::Nothing | view::Outcome::Redraw => {}
            view::Outcome::Close => self.close_launcher(),
            view::Outcome::Query => self.relist(),
            view::Outcome::Run { action, id, query } => {
                let act = action.act.clone();
                // (Clipboard items come and go: nothing to learn.)
                // (Nor items of the Recycle Bin: each is restored once.)
                let learn = !matches!(act, Do::Type(_) | Do::ClearHistory | Do::OpenWith(_, None)) && !id.is_empty() && !id.starts_with("clip:") && !id.starts_with("bin:");
                if learn {
                    self.launcher.history.picked(&query, &id, now_secs());
                    self.save_history();
                }
                if !act.keeps_open() {
                    self.close_launcher();
                }
                self.launcher_do(act);
            }
        }
    }

    // ── Doing ────────────────────────────────────────────────────────────

    /// What Enter does on the launcher's own command for Windows' program
    /// `program` (`taskmgr`, `explorer`; `control`: all of Settings), for
    /// that name typed in Run (#2400).
    pub(super) fn run_launcher_command(&mut self, program: &str) {
        let id = if program == "control" { "settings:all".to_string() } else { format!("command:{program}") };
        let entry = commands::commands(&self.command_context()).into_iter().chain(commands::settings(&self.settings_sections())).find(|e| e.id == id);
        if let Some(action) = entry.and_then(|e| e.actions.into_iter().next()) {
            self.launcher_do(action.act);
        }
    }

    /// Carry out an action.
    pub(super) fn launcher_do(&mut self, act: Do) {
        match act {
            Do::Open(path) => self.open_path(path, 0),
            Do::OpenAsAdmin(path) => self.run_as_admin(path),
            Do::ShowInFolder(path) => self.show_in_folder(&path),
            Do::OpenWith(path, Some(prog_id)) => self.open_with(path, &prog_id),
            Do::OpenWith(path, None) => self.offer_open_with(&path),
            Do::Copy(text) => copy_text(&text),
            Do::Settings(section) => {
                self.open_settings(section);
                self.focus_settings();
            }
            Do::Uninstall(name) => {
                self.open_settings(super::settings::Section::Apps);
                self.focus_settings();
                if let Some(page) = self.apps_page() {
                    page.tab = super::apps::Tab::Installed;
                    page.search = super::Edit::new(&name, false);
                    page.scroll = 0;
                }
            }
            Do::System(what) => self.launcher_system(what),
            Do::Bluetooth(on) => self.panel_outcome(super::quick::Outcome::Bluetooth(crate::platform::bluetooth::Request::Power(on))),
            Do::Airplane(on) => self.panel_outcome(super::quick::Outcome::Airplane(on)),
            Do::Wifi(on) => self.panel_outcome(super::quick::Outcome::Net(super::net_panel::Ask::Radio(crate::platform::wifi::Request::Power(on)))),
            Do::DoNotDisturb(on) => self.set_dnd(on),
            Do::SwitchTo { pid, hwnd } => {
                self.launcher.switch = Some((pid, hwnd));
                self.focus_program();
            }
            Do::CloseWindow { pid, hwnd } => close_window(pid, hwnd),
            Do::CloseProgram(pid) => self.end_processes(vec![pid], false),
            Do::Url(url) | Do::Run(url) => self.run_command(&url, false),
            Do::CommandLine(line) => self.start_program(super::terminal_path(), format!("/k {line}")),
            Do::Type(text) => {
                if let Some(l) = self.launcher.open.as_mut() {
                    l.set_query(&text);
                }
                self.relist();
            }
            Do::SetHotkey(hotkey) => {
                self.set_launcher_hotkey(hotkey);
                self.refresh_launcher();
            }
            Do::SetEngine(name) => {
                self.save_launcher_text("SearchEngine", &name);
                self.refresh_launcher();
            }
            Do::ClearHistory => {
                self.launcher.history = History::default();
                self.save_history();
                self.refresh_launcher();
            }
            Do::Restore(key) => self.launcher_restore(&key, false),
            Do::RestoreAndShow(key) => self.launcher_restore(&key, true),
            Do::Purge(key) => {
                let name = self.bin_items().into_iter().find(|i| i.key == key).map(|i| i.name().to_string()).unwrap_or_default();
                let note = match self.purge_item(&key) {
                    Ok(()) => (format!("Deleted \"{name}\" for good."), false),
                    Err(error) => (format!("Could not delete \"{name}\": {error}"), true),
                };
                self.launcher_note(note);
            }
            Do::EmptyBin => {
                let (count, size) = self.empty_bin();
                let note = format!("Emptied the Recycle Bin: {} ({}) deleted for good.", super::recycle::count_text(count), super::recycle::size_text(size));
                self.launcher_note((note, false));
            }
            Do::RecordHotkey => {
                self.open_settings(super::settings::Section::Launcher);
                self.focus_settings();
                self.start_hotkey_recording();
            }
            Do::AddQuicklink(name, target) => {
                let text = commands::with_quicklink(&self.quicklink_list(), &name, &target);
                self.save_launcher_text("Quicklinks", &text);
                if let Some(l) = self.launcher.open.as_mut() {
                    l.set_query(&name);
                }
                self.relist();
            }
            Do::Screenshot(mode, delay) => self.start_capture(super::screenshots::launcher_after(Some(mode)), delay),
            Do::Paste { id, plain } => self.clip_paste(id, plain),
            Do::CopyClip(id) => {
                self.clip_put(id, false);
            }
            Do::PinClip(id, on) => {
                self.clip_pin(id, on);
                self.relist();
            }
            Do::DeleteClip(id) => {
                self.clip_delete(id);
                self.relist();
            }
            Do::ClipHistory => self.toggle_clip_history(),
            Do::RemoveQuicklink(name) => {
                let text = commands::without_quicklink(&self.quicklink_list(), &name);
                self.save_launcher_text("Quicklinks", &text);
                self.launcher.history.forget(&format!("quicklink:{}", name.to_ascii_lowercase()));
                self.save_history();
                self.relist();
            }
        }
    }

    /// The commands' results again (a setting changed), keeping what is
    /// typed.
    fn refresh_launcher(&mut self) {
        if self.launcher.open.is_none() {
            return;
        }
        let hotkey = self.launcher_hotkey().label();
        self.launcher.entries = self.gather_entries();
        if let Some(l) = self.launcher.open.as_mut() {
            l.hotkey = hotkey;
        }
        self.relist();
    }

    /// Say what an action did at the bottom of the launcher (and to a
    /// screen reader), the results listed again, the selection kept where
    /// it was.
    fn launcher_note(&mut self, note: (String, bool)) {
        let at = self.launcher.open.as_ref().and_then(|l| {
            let items = l.listing.items();
            l.selected.and_then(|s| items.iter().position(|&i| i == s))
        });
        self.refresh_launcher();
        if let Some(l) = self.launcher.open.as_mut() {
            l.note = Some(note);
            let items = l.listing.items();
            if let (Some(at), false) = (at, items.is_empty()) {
                l.selected = Some(items[at.min(items.len() - 1)]);
            }
        }
    }

    /// Restore an item of the Recycle Bin from the launcher; then, with
    /// `show`, its folder with it selected.
    fn launcher_restore(&mut self, key: &str, show: bool) {
        let item = self.bin_items().into_iter().find(|i| i.key == key);
        let name = item.as_ref().map(|i| i.name().to_string()).unwrap_or_default();
        match self.restore_item(key) {
            Ok(path) if show => self.show_in_folder(&path),
            Ok(path) => {
                let folder = self.volume.as_ref().map(|v| v.guest_path(&path[..path.len().saturating_sub(1)])).unwrap_or_default();
                let named = path.last().cloned().unwrap_or_default();
                let renamed = if named == name { String::new() } else { format!(" as \"{named}\"") };
                self.launcher_note((format!("Restored \"{name}\"{renamed} to {folder}."), false));
            }
            Err(error) if show => self.message("Restore", &error),
            Err(error) => self.launcher_note((format!("Could not restore \"{name}\": {error}"), true)),
        }
    }

    /// Keep a new shortcut (the open launcher's legend follows).
    pub(super) fn set_launcher_hotkey(&mut self, hotkey: Hotkey) {
        self.save_launcher_text("Hotkey", &hotkey.name());
    }

    /// Whether Settings, Launcher is recording a shortcut: every key is
    /// the page's then, the launcher's own shortcut too.
    pub fn recording_hotkey(&self) -> bool {
        self.focus == super::Focus::Settings
            && self.settings.as_ref().is_some_and(|w| w.section == super::settings::Section::Launcher && w.launcher.as_ref().is_some_and(|p| p.recording))
    }

    /// Start recording a shortcut on Settings, Launcher.
    fn start_hotkey_recording(&mut self) {
        if let Some(page) = self.settings.as_mut().and_then(|w| w.launcher.as_mut()) {
            page.record();
        }
    }

    // ── Settings, Launcher (#589) ────────────────────────────────────────

    /// The Launcher page, made when first shown, else brought up to date.
    pub(super) fn show_launcher_page(&mut self) {
        let hotkey = self.launcher_hotkey();
        let (engine, _) = self.search_engine();
        let saved_engine = self.launcher_text("SearchEngine").unwrap_or_default();
        // An address of one's own being typed stays Custom.
        let engine = if saved_engine.eq_ignore_ascii_case(prefs::CUSTOM) { String::from(prefs::CUSTOM) } else { engine };
        let url = self.launcher_text("SearchUrl").unwrap_or_default();
        let hidden = self.hidden_parts();
        let picks = History::from_text(&self.launcher_text("History").unwrap_or_default()).len();
        let Some(window) = self.settings.as_mut() else { return };
        match &mut window.launcher {
            Some(page) => {
                page.hotkey = hotkey;
                if page.engine != prefs::CUSTOM {
                    page.engine = engine;
                }
                page.hidden = hidden;
                page.picks = picks;
            }
            None => window.launcher = Some(page::Page::new(window.content_rect(), hotkey, &engine, &url, hidden, picks)),
        }
    }

    /// What the Launcher page asked for.
    pub(super) fn launcher_page_outcome(&mut self, outcome: page::Outcome) {
        match outcome {
            page::Outcome::Nothing | page::Outcome::Redraw | page::Outcome::Recording(_) => {}
            page::Outcome::SetHotkey(hotkey) => self.set_launcher_hotkey(hotkey),
            page::Outcome::SetEngine(name, url) => {
                self.save_launcher_text("SearchEngine", &name);
                if let Some(url) = url {
                    self.save_launcher_text("SearchUrl", &url);
                }
            }
            page::Outcome::Show(part, on) => {
                let mut hidden = self.hidden_parts();
                hidden.retain(|p| *p != part);
                if !on {
                    hidden.push(part);
                }
                self.save_launcher_text("Hidden", &prefs::hidden_text(&hidden));
            }
            page::Outcome::ClearHistory => {
                let saved = self.launcher_text("History").unwrap_or_default();
                let n = History::from_text(&saved).len();
                self.launcher.history = History::default();
                self.save_history();
                if let Some(page) = self.settings.as_mut().and_then(|w| w.launcher.as_mut()) {
                    page.undo = (n > 0).then_some(saved);
                    page.cleared = Some(format!("Forgot {}. Undo puts them back.", page::picks_text(n)));
                    if n > 0 {
                        page.focus = page::Focus::Undo;
                    }
                }
            }
            page::Outcome::UndoClear => {
                let saved = self.settings.as_mut().and_then(|w| w.launcher.as_mut()).and_then(|p| p.undo.take());
                let n = saved.as_deref().map_or(0, |saved| History::from_text(saved).len());
                if let Some(saved) = saved {
                    self.save_launcher_text("History", &saved);
                    self.launcher.history = History::from_text(&saved);
                }
                if let Some(page) = self.settings.as_mut().and_then(|w| w.launcher.as_mut()) {
                    page.cleared = Some(format!("Put back {}.", page::picks_text(n)));
                    page.focus = page::Focus::Clear;
                }
            }
        }
        self.show_launcher_page();
        self.refresh_launcher();
    }

    fn launcher_system(&mut self, what: System) {
        match what {
            System::Lock => self.lock(),
            System::LogOff => self.request_log_off(),
            // Asked already, in the launcher.
            System::Sleep => self.sleep = true,
            System::Restart => self.restart = true,
            System::ShutDown => self.quit = true,
            System::TaskManager => self.open_task_manager(),
            System::Run => self.execute(Command::Run, Place::Desktop),
            System::Explorer => self.execute(Command::Explore(Vec::new()), Place::Desktop),
            System::AllSettings => {
                self.open_settings_home();
                self.focus_settings();
            }
            System::Users => self.open_users(),
            System::Firewall => self.open_firewall(),
            System::StartupApps => self.execute(Command::AppsTab(crate::shell::apps::Tab::Startup), Place::Desktop),
            System::DefaultApps => self.execute(Command::AppsTab(crate::shell::apps::Tab::Defaults), Place::Desktop),
        }
    }

    /// The folder window on the folder `path` is in, with it selected.
    fn show_in_folder(&mut self, path: &VolPath) {
        let Some(volume) = &self.volume else { return };
        let Some((name, parent)) = path.split_last() else { return };
        let request = crate::win32::explorer::Request::Folder { path: volume.guest_path(parent), select: vec![name.clone()] };
        self.show_requested(request);
    }

    /// "Open with...": the programs that open the file's kind, as the
    /// result's actions, in the action panel.
    fn offer_open_with(&mut self, path: &VolPath) {
        let Some(name) = path.last() else { return };
        let Some(ext) = crate::win32::assoc::extension(name) else { return };
        let hkcu = self.user_hkcu();
        let mut actions: Vec<Action> = crate::win32::assoc::candidates(&ext, &hkcu)
            .into_iter()
            .filter(|h| self.program_on_drive(&h.program()).is_some())
            .map(|h| Action::new(&format!("Open with {}", h.name), Do::OpenWith(path.clone(), Some(h.prog_id.clone()))))
            .collect();
        actions.push(Action::new("Choose the default program...", Do::Settings(super::settings::Section::Apps)));
        let Some(launcher) = self.launcher.open.as_mut() else { return };
        let Some(row) = launcher.selected else { return };
        let Some(super::launcher::rank::Row::Item(i)) = launcher.listing.rows.get(row).cloned() else { return };
        launcher.listing.shown[i].entry.actions = actions;
        launcher.panel = Some(0);
    }
}

/// Ask a window to close: WM_CLOSE, as its close button does.
fn close_window(pid: u32, hwnd: u32) {
    use crate::win32::xmsg::{deliver_to, Kind as MessageKind, Message};
    const WM_CLOSE: u32 = 0x0010;
    deliver_to(pid, Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message: WM_CLOSE, wparam: 0, lparam: 0, wide: true, kind: MessageKind::Posted, data: None });
}

#[cfg(test)]
mod tests;
