//! Clipboard history (Win+V, #503): what was copied lately, to paste any
//! of it again; pinned items kept across restarts; copies a program marks
//! private never kept. Windows 11's Win+V and Raycast's clipboard history
//! together (docs/clipboard-history.md has the choices).
//!
//! - `model`: what is kept and its rules (privacy, limits, pinning,
//!   search, the pinned items' file);
//! - `view`: the panel Win+V opens;
//! - `page`: Settings → Clipboard.
//!
//! This file ties them to the shell: watching the session's clipboard,
//! pasting into the window that had the keyboard (the desktop types
//! Ctrl+V into it, `take_paste`), the user's choice
//! (`HKCU\Software\Microsoft\Clipboard\EnableClipboardHistory`, Windows'
//! own value, off until turned on) and the pinned items' file in the
//! user's local application data.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod model;
pub mod page;
pub mod view;

use super::icons::{self, Art};
use super::settings::Section;
use super::volume::{parse_path, VolPath};
use super::{Button, Focus, Key, Mods, PointerOutcome, Shell};
use crate::win32::clipboard::{ClipFormat, ShellAsk, SystemClipboard};
use crate::win32::gfx::Rect;
use crate::win32::registry;
use crate::win32::user::Painter;
use super::launcher::model::{Action, Do, Entry, Icon, Kind as LauncherKind};
use super::launcher::rank::{Listing, Shown};
use model::{History, Item, Observed};

/// Windows' key and value for the switch.
pub const KEY: &str = "Software\\Microsoft\\Clipboard";
pub const VALUE: &str = "EnableClipboardHistory";
/// The pinned items' file, under the user's local application data.
pub const PINNED_FILE: &str = "Microsoft\\Windows\\Clipboard\\Pinned.otw";
const REG_DWORD: u32 = 4;

/// Clipboard history's part of the shell.
#[derive(Default)]
pub struct State {
    pub history: History,
    pub panel: Option<view::Panel>,
    /// Whose history it is (the user's HKCU), once looked.
    user: Option<String>,
    /// The user's switch.
    on: bool,
    /// The clipboard's last whole change looked at.
    seen: u32,
    /// The shell's own last change (a paste from the history): its
    /// sequence number and the item it put there.
    own: Option<(u32, u64)>,
    /// The last change kept: its sequence number and its item.
    last: Option<(u32, u64)>,
    /// A change of the shell's that replaces the item of an earlier one
    /// (its sequence number, the earlier one's): the markup window's
    /// picture following its edits is one item, not one per edit (#632).
    replaces: Option<(u32, u32)>,
    /// A paste for the desktop to type (Ctrl+V into the program that has
    /// the keyboard).
    paste: bool,
    /// Where the next panel opens (the caret, else the pointer).
    anchor: Option<Rect>,
    /// The clipboard watched: the session's, unless a test gave its own.
    clipboard: Option<SystemClipboard>,
    /// Programs' names, by their path, once read.
    names: Vec<(String, String)>,
    /// The owner asked to render what a change only promised (#670).
    asking: Option<Asking>,
    /// How long the owner has to answer (tests: their own).
    render_wait: Option<std::time::Duration>,
}

/// The formats a whole change only promised, asked of their owner: the
/// history keeps the change once the owner rendered them (or would not,
/// or its time is up), never waiting in the shell's own thread.
struct Asking {
    /// The change (`System::notified`).
    notified: u32,
    asks: Vec<ShellAsk>,
    since: std::time::Instant,
}

/// How long an owner has to render what the history asked for: a hung
/// program's copy is kept with what it rendered, or skipped.
const RENDER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl State {
    /// A history watching `clipboard` instead of the session's (tests).
    pub fn watching(clipboard: SystemClipboard) -> Self {
        Self { clipboard: Some(clipboard), ..Self::default() }
    }

    /// The owner has `wait` to render what the history asks for (tests).
    pub fn with_render_wait(mut self, wait: std::time::Duration) -> Self {
        self.render_wait = Some(wait);
        self
    }

    /// Whether the history waits for an owner to render a change (tests).
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Stop waiting for an owner.
    fn stop_asking(&mut self) {
        if let Some(asking) = self.asking.take() {
            for ask in &asking.asks {
                ask.give_up();
            }
        }
    }

    /// Change `notified` holds `entries` and promises `delayed` of
    /// `owner`: whether to wait for the owner before keeping it. The
    /// formats the history keeps are asked for once (WM_RENDERFORMAT,
    /// not waited for); the change is ready when each was rendered, the
    /// owner answered (rendering or not) or its process ended, or the
    /// time is up.
    fn wait_for_owner(&mut self, notified: u32, entries: &[(ClipFormat, Vec<u8>)], delayed: &[ClipFormat], owner: u32) -> bool {
        if let Some(asking) = self.asking.as_mut() {
            if asking.notified == notified {
                let mut waiting = false;
                for ask in asking.asks.iter_mut() {
                    if delayed.contains(&ask.format) && !ask.done() {
                        waiting = true;
                    }
                }
                if waiting && crate::shell::now().saturating_duration_since(asking.since) < self.render_wait.unwrap_or(RENDER_WAIT) {
                    return true;
                }
                // Done (or given up): kept with what is there.
                self.stop_asking();
                return false;
            }
            // A change since: that one is not kept.
            self.stop_asking();
        }
        let wanted = model::promised_wanted(entries, delayed);
        if wanted.is_empty() || owner == 0 {
            return false;
        }
        let asks: Vec<ShellAsk> = wanted.iter().filter_map(|format| ShellAsk::send(owner, format)).collect();
        if asks.is_empty() {
            return false;
        }
        self.asking = Some(Asking { notified, asks, since: crate::shell::now() });
        true
    }
}

/// The program a process runs, as people call it: the program's part of
/// its main window's title ("untitled - Paint"), else its description
/// when that is a name ("Firefox"), else its file name ("Notepad").
/// `names` keeps those found, by the program's path.
fn program_name(pid: u32, names: &mut Vec<(String, String)>) -> String {
    if pid == 0 {
        return String::new();
    }
    let Some(info) = crate::win32::procs::snapshot().into_iter().find(|i| i.pid == pid) else { return String::new() };
    if let Some((_, name)) = names.iter().find(|(path, _)| path.eq_ignore_ascii_case(&info.path)) {
        return name.clone();
    }
    if let Some(name) = info.title().and_then(title_program) {
        names.push((info.path.clone(), name.clone()));
        return name;
    }
    let described = crate::win32::crt::host_path(info.path.as_bytes())
        .and_then(|host| crate::win32::security::elevation::Program::read(&info.path, &host))
        .and_then(|program| described_name(&program.display_name()));
    let name = described.unwrap_or_else(|| crate::win32::assoc::friendly(info.name()));
    names.push((info.path.clone(), name.clone()));
    name
}

/// The program's part of a window title, Windows' "Document - Program"
/// ("Untitled - Notepad": "Notepad"); None when the title has no such part.
fn title_program(title: &str) -> Option<String> {
    let (_, program) = title.rsplit_once(" - ")?;
    let program = program.trim();
    (!program.is_empty() && program.len() <= 40).then(|| program.to_string())
}

/// A file description that is a name ("Mozilla Firefox"), without marks
/// ("Microsoft® Paint": "Microsoft Paint"); None for a sentence ("Windows
/// Notepad application file").
fn described_name(description: &str) -> Option<String> {
    let name = description.replace(['®', '™'], "").replace("(R)", "").replace("(TM)", "");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = name.to_ascii_lowercase();
    let sentence = name.split(' ').count() > 3 || [" application", " file", " executable", " program"].iter().any(|w| lower.contains(w));
    (!name.is_empty() && !sentence).then_some(name)
}

impl Shell {
    // ── The user's choices ───────────────────────────────────────────────

    fn clip_key(&self) -> String {
        format!("{}\\{KEY}", self.user_hkcu())
    }

    /// Whether clipboard history is on for the user (as saved).
    pub fn clip_history_on(&self) -> bool {
        registry::query(&self.clip_key(), VALUE).and_then(|(_, d)| d.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))).unwrap_or(0) != 0
    }

    /// Turn clipboard history on or off. Off, what was kept goes (the
    /// pinned items stay in their file for when it is on again).
    pub fn set_clip_history(&mut self, on: bool) {
        registry::set(&self.clip_key(), VALUE, REG_DWORD, &u32::from(on).to_le_bytes());
        registry::flush();
        self.clip_follow_user();
        self.cliphist.on = on;
        if on {
            self.cliphist.history = History::default();
            self.clip_load_pinned();
            // What is on the clipboard now is the first item.
            self.cliphist.seen = self.clip_system().with(|s| s.notified).wrapping_sub(1);
            self.tick_clipboard();
        } else {
            self.cliphist.history = History::default();
        }
        if let Some(panel) = self.cliphist.panel.as_mut() {
            panel.on = on;
            panel.list(&self.cliphist.history);
        }
        self.refresh_clip_page();
    }

    /// The clipboard the history watches: the session's (a test's own).
    pub(super) fn clip_system(&self) -> SystemClipboard {
        self.cliphist.clipboard.clone().unwrap_or_else(super::clipboard)
    }

    /// The history belongs to whoever is logged on: another user, another
    /// history (theirs pinned, nothing else).
    fn clip_follow_user(&mut self) {
        let user = self.user_hkcu();
        if self.cliphist.user.as_deref() == Some(user.as_str()) {
            return;
        }
        self.cliphist.user = Some(user);
        self.cliphist.history = History::default();
        self.cliphist.panel = None;
        self.cliphist.on = self.clip_history_on();
        self.cliphist.seen = self.clip_system().with(|s| s.notified);
        if self.cliphist.on {
            self.clip_load_pinned();
        }
    }

    /// Where the user's pinned items are kept.
    fn clip_pinned_path(&self) -> VolPath {
        let token = self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy);
        let local = crate::win32::security::profile::Folders::of(&token).local;
        parse_path(&format!("{local}\\{PINNED_FILE}"))
    }

    fn clip_load_pinned(&mut self) {
        let Some(volume) = &self.volume else { return };
        let Ok(bytes) = volume.read(&self.clip_pinned_path()) else { return };
        self.cliphist.history.restore(model::decode(&bytes));
    }

    /// Keep the pinned items (their file goes when there are none).
    fn clip_save_pinned(&self) {
        let Some(volume) = &self.volume else { return };
        let path = self.clip_pinned_path();
        let pinned: Vec<&Item> = self.cliphist.history.items.iter().filter(|i| i.pinned).collect();
        if pinned.is_empty() {
            let _ = volume.delete(&path);
            return;
        }
        if let Some((_, parent)) = path.split_last() {
            let _ = volume.create_dir(parent);
        }
        let _ = volume.write(&path, &model::encode(&pinned));
    }

    // ── Watching the clipboard ───────────────────────────────────────────

    /// Time passed: a whole change of the clipboard (it closed, every
    /// format there) is kept, or known again, or skipped if private.
    /// Whether the panel changed.
    pub(super) fn tick_clipboard(&mut self) -> bool {
        if self.login.is_some() {
            // Locked or logged off: the panel goes with the desktop.
            return self.cliphist.panel.take().is_some();
        }
        self.clip_follow_user();
        let seen = self.cliphist.seen;
        let system = self.clip_system();
        let Some((notified, mut entries, delayed, owner, by)) =
            system.with(|s| (s.notified != seen).then(|| (s.notified, s.entries.clone(), s.delayed.clone(), s.owner, s.changed_by)))
        else {
            return false;
        };
        if !self.cliphist.on {
            self.cliphist.seen = notified;
            self.cliphist.stop_asking();
            return false;
        }
        // Formats only promised: asked of their owner first, as Windows'
        // history does (#670); the shell looks again on a later tick.
        let own = matches!(self.cliphist.own, Some((sequence, _)) if sequence == notified);
        if !own && self.cliphist.wait_for_owner(notified, &entries, &delayed, owner) {
            return false;
        }
        self.cliphist.seen = notified;
        // What the owner rendered meanwhile (the same change: a render is
        // no new one), and the private markers still promised.
        let delayed = system.with(|s| {
            if s.notified == notified {
                entries = s.entries.clone();
                s.delayed.clone()
            } else {
                delayed
            }
        });
        let entries = model::with_promised_markers(&entries, &delayed);
        match self.cliphist.own {
            // Our own paste: that item is on top already.
            Some((sequence, id)) if sequence == notified => {
                self.cliphist.history.raise(id);
                self.cliphist.last = Some((notified, id));
            }
            _ => {
                let started = std::time::Instant::now();
                // The markup's newer picture: in place of the item of the
                // one it follows, while that is still the last change kept.
                let replaced = match (self.cliphist.replaces.take(), self.cliphist.last) {
                    (Some((sequence, earlier)), Some((last, id))) if sequence == notified && earlier == last => Some(id),
                    _ => None,
                };
                let replaced = replaced.filter(|&id| self.cliphist.history.get(id).is_some_and(|i| !i.pinned));
                if let Some(id) = replaced {
                    self.cliphist.history.delete(id);
                }
                let observed = self.cliphist.history.observe(&entries, &program_name(by, &mut self.cliphist.names), crate::win32::clock::now_secs());
                self.cliphist.last = match observed {
                    Observed::New(id) | Observed::Again(id) => Some((notified, id)),
                    Observed::Skipped(_) => None,
                };
                if let Observed::Again(id) = observed {
                    if self.cliphist.history.get(id).is_some_and(|i| i.pinned) {
                        self.clip_save_pinned();
                    }
                }
                // (What happened, never what was copied.)
                let (bytes, kept) = (entries.iter().map(|(_, d)| d.len()).sum::<usize>(), self.cliphist.history.items.first().map_or(0, |i| i.size));
                let instead = replaced.map(|id| format!(" in place of {id}")).unwrap_or_default();
                eprintln!("[clipboard history] change {notified} by pid {by}: {observed:?}{instead} ({bytes} bytes, {kept} kept, {} ms)", started.elapsed().as_millis());
            }
        }
        self.refresh_clip_page();
        self.clip_relist()
    }

    /// The shell's change `sequence` of the clipboard replaces `earlier`
    /// (one of its own): the item `earlier` was kept as gives way to it
    /// (unless pinned) rather than both being kept.
    pub(super) fn clip_replaces(&mut self, earlier: u32, sequence: u32) {
        // (Two before the history looked: the first was never kept.)
        let earlier = match self.cliphist.replaces {
            Some((between, first)) if between == earlier => first,
            _ => earlier,
        };
        self.cliphist.replaces = Some((sequence, earlier));
    }

    fn clip_relist(&mut self) -> bool {
        let now = crate::win32::clock::now_secs();
        match self.cliphist.panel.as_mut() {
            Some(panel) => {
                panel.now = now;
                panel.list(&self.cliphist.history);
                true
            }
            None => false,
        }
    }

    // ── The panel ────────────────────────────────────────────────────────

    pub fn clip_open(&self) -> bool {
        self.cliphist.panel.is_some()
    }

    /// The panel, when open (tests, screen readers).
    pub fn clip_panel(&self) -> Option<&view::Panel> {
        self.cliphist.panel.as_ref()
    }

    pub fn clip_history(&self) -> &History {
        &self.cliphist.history
    }

    /// Where the next panel opens: the text caret of the window that has
    /// the keyboard, else the pointer (the desktop says, before Win+V).
    pub fn set_clip_anchor(&mut self, anchor: Option<Rect>) {
        self.cliphist.anchor = anchor;
    }

    /// Win+V: open the panel (or close it again).
    pub fn toggle_clip_history(&mut self) {
        if self.clip_open() {
            self.cliphist.panel = None;
            return;
        }
        if self.secure_shown() || self.login.is_some() {
            return;
        }
        // One thing at a time has the keyboard.
        self.menu = None;
        self.quick = None;
        self.tray_focus = None;
        self.close_launcher();
        self.commit_rename();
        self.clip_follow_user();
        self.tick_clipboard();
        let now = crate::win32::clock::now_secs();
        let mut panel = view::Panel::new(self.screen, self.panel_scale(), self.cliphist.anchor.take(), self.cliphist.on, now);
        panel.list(&self.cliphist.history);
        self.cliphist.panel = Some(panel);
    }

    /// A key with the panel open (it takes every key). Whether it took it.
    pub(super) fn clip_takes_key(&mut self, key: Key, mods: Mods) -> bool {
        let Some(panel) = self.cliphist.panel.as_mut() else { return false };
        if mods.logo && matches!(key, Key::Char('v' | 'V')) && !mods.shift {
            self.cliphist.panel = None;
            return true;
        }
        let outcome = panel.key(key, mods, &self.cliphist.history);
        self.clip_outcome(outcome);
        true
    }

    /// A press with the panel open: it takes every one (outside it, the
    /// panel closes).
    pub(super) fn clip_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let panel = self.cliphist.panel.as_mut()?;
        let outcome = match button {
            Button::Left => panel.press(x, y, &self.cliphist.history),
            Button::Right => panel.context(x, y, &self.cliphist.history),
        };
        self.clip_outcome(outcome);
        Some(PointerOutcome::Handled)
    }

    pub(super) fn clip_move(&mut self, x: i32, y: i32) -> bool {
        self.cliphist.panel.as_mut().is_some_and(|p| p.hover_at(x, y))
    }

    pub(super) fn clip_wheel(&mut self, lines: i32) -> bool {
        match self.cliphist.panel.as_mut() {
            Some(p) => {
                p.wheel(lines);
                true
            }
            None => false,
        }
    }

    /// The item's little picture in the list: a file's own icon, else the
    /// kind's.
    fn clip_icon(&self, item: &Item) -> icons::Picture {
        match item.content {
            model::Content::Files => match item.files.first() {
                Some(path) => self.icon_for(&super::volume::from_guest(path), false, 32, 0).0,
                None => icons::Picture::Art(Art::File),
            },
            model::Content::Link => icons::Picture::Art(Art::Network),
            model::Content::Image => icons::Picture::Art(Art::Picture),
            model::Content::Text => icons::Picture::Art(Art::Document),
        }
    }

    pub(super) fn paint_clip_history(&self, p: &mut Painter<'_>) {
        if let Some(panel) = &self.cliphist.panel {
            panel.paint(p, &self.cliphist.history, &|item| self.clip_icon(item));
        }
    }

    /// What the screen reader says while the panel is open.
    pub fn clip_spoken(&self) -> Option<String> {
        self.cliphist.panel.as_ref().map(|p| p.spoken(&self.cliphist.history))
    }

    fn clip_outcome(&mut self, outcome: view::Outcome) {
        use view::Outcome;
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Close => self.cliphist.panel = None,
            Outcome::TurnOn => self.set_clip_history(true),
            Outcome::Paste { id, plain } => self.clip_paste(id, plain),
            Outcome::Copy(id) => {
                self.clip_put(id, false);
                self.cliphist.panel = None;
            }
            Outcome::Pin(id, on) => self.clip_pin(id, on),
            Outcome::Delete(id) => self.clip_delete(id),
            Outcome::ClearAll => {
                self.cliphist.history.clear();
                self.clip_relist();
                self.refresh_clip_page();
            }
            Outcome::Settings => {
                self.cliphist.panel = None;
                self.open_settings(Section::Clipboard);
                self.focus_settings();
            }
        }
    }

    pub(super) fn clip_pin(&mut self, id: u64, on: bool) {
        if let Err(why) = self.cliphist.history.pin(id, on) {
            if let Some(panel) = self.cliphist.panel.as_mut() {
                panel.note = Some(why);
            }
            return;
        }
        self.clip_save_pinned();
        self.clip_relist();
        self.refresh_clip_page();
    }

    pub(super) fn clip_delete(&mut self, id: u64) {
        if let Some(item) = self.cliphist.history.delete(id) {
            if item.pinned {
                self.clip_save_pinned();
            }
        }
        self.clip_relist();
        self.refresh_clip_page();
    }

    /// Put an item on the clipboard (whole, or as plain text) as the
    /// shell's own change; it is on top of the history now.
    pub(super) fn clip_put(&mut self, id: u64, plain: bool) -> bool {
        let Some(item) = self.cliphist.history.get(id) else { return false };
        let formats: Vec<(ClipFormat, Vec<u8>)> = match plain {
            true => match item.plain() {
                Some(formats) => formats,
                None => return false,
            },
            false => item.formats(),
        };
        let sequence = self.clip_system().replace_from_shell(formats);
        self.cliphist.own = Some((sequence, id));
        self.cliphist.history.raise(id);
        true
    }

    /// Paste an item into the window that had the keyboard: on the
    /// clipboard, the panel closed, then Ctrl+V for a program (the
    /// desktop types it); the shell's own Settings take it as a key.
    pub(super) fn clip_paste(&mut self, id: u64, plain: bool) {
        if !self.clip_put(id, plain) {
            return;
        }
        self.cliphist.panel = None;
        self.close_launcher();
        match self.focus {
            Focus::Program => self.cliphist.paste = true,
            Focus::Settings => {
                self.key(Key::Char('v'), Mods { ctrl: true, ..Mods::default() });
            }
            // The desktop and the folder window paste files of their own;
            // the item is on the clipboard for Ctrl+V.
            Focus::Desktop | Focus::Explorer | Focus::GetStarted => {}
        }
    }

    /// A paste for the desktop to type into the program with the keyboard
    /// (Ctrl+V), once.
    pub fn take_paste(&mut self) -> bool {
        std::mem::take(&mut self.cliphist.paste)
    }

    // ── In the launcher (#585) ────────────────────────────────────────────

    /// A clipboard item as a launcher result: Enter pastes into the
    /// program that had the keyboard, Ctrl+Enter copies.
    fn clip_entry(&self, item: &Item, now: i64) -> Entry {
        let icon = match &item.thumb {
            Some(thumb) => Icon::Bitmap(model::square(thumb)),
            None => Icon::Art(match item.content {
                model::Content::Link => Art::Network,
                model::Content::Files => Art::File,
                _ => Art::Document,
            }),
        };
        let when = model::ago(now, item.last);
        let subtitle = if item.source.is_empty() { format!("Copied {}", when.to_lowercase()) } else { format!("Copied from {}, {}", item.source, when.to_lowercase()) };
        let mut entry = Entry::new(format!("clip:{}", item.id), LauncherKind::Clipping, item.title(), icon)
            .subtitle(subtitle)
            .accessory(if item.pinned { "Pinned" } else { item.content.word() });
        let id = item.id;
        entry.actions.push(Action::new("Paste", Do::Paste { id, plain: false }).keys("Enter"));
        entry.actions.push(Action::new("Copy", Do::CopyClip(id)).keys("Ctrl+Enter"));
        if item.plain().is_some() && item.content != model::Content::Files {
            entry.actions.push(Action::new("Paste as plain text", Do::Paste { id, plain: true }));
        }
        entry.actions.push(Action::new(if item.pinned { "Unpin" } else { "Pin" }, Do::PinClip(id, !item.pinned)));
        entry.actions.push(Action::new("Delete from clipboard history", Do::DeleteClip(id)));
        entry.actions.push(Action::new("Open clipboard history", Do::ClipHistory));
        entry
    }

    /// The clipboard items matching `query` (pinned first, newest first),
    /// at most `limit`; none while the history is off.
    pub(super) fn clip_entries(&self, query: &str, limit: usize) -> Vec<Entry> {
        if !self.cliphist.on || self.login.is_some() {
            return Vec::new();
        }
        let now = crate::win32::clock::now_secs();
        let (pinned, rest) = self.cliphist.history.find(query, model::Filter::All);
        pinned.into_iter().chain(rest).take(limit).filter_map(|id| self.cliphist.history.get(id)).map(|item| self.clip_entry(item, now)).collect()
    }

    /// The launcher's listing for `clip ...`: the items matching, pinned
    /// first; then clipboard history itself.
    pub(super) fn clip_listing(&self, query: &str) -> Listing {
        let mut listing = Listing::default();
        let all = self.clip_entries(query, model::MAX_ITEMS + model::MAX_PINNED);
        let (pinned, rest): (Vec<Entry>, Vec<Entry>) = all.into_iter().partition(|e| e.accessory == "Pinned");
        listing.insert_section("Pinned", pinned.into_iter().map(Shown::plain).collect(), &[]);
        listing.insert_section("Clipboard history", rest.into_iter().map(Shown::plain).collect(), &[]);
        let on = self.cliphist.on;
        let open = Entry::new("command:clipboard", LauncherKind::Command, if on { "Open clipboard history" } else { "Clipboard history is off" }, Icon::Art(Art::Document))
            .subtitle(if on { "Win+V: every item, with previews" } else { "Turn it on to keep what you copy (Win+V)" })
            .action(Action::new(if on { "Open clipboard history" } else { "Turn on..." }, Do::ClipHistory).keys("Enter"))
            .action(Action::new("Clipboard settings", Do::Settings(Section::Clipboard)).keys("Ctrl+Enter"));
        listing.insert_section("More", vec![Shown::plain(open)], &[]);
        listing
    }

    // ── Settings → Clipboard ─────────────────────────────────────────────

    fn clip_kept(&self) -> (usize, usize) {
        (self.cliphist.history.items.len(), self.cliphist.history.pinned_count())
    }

    /// The Clipboard page, made when first shown.
    pub(super) fn show_clip_page(&mut self) {
        self.clip_follow_user();
        let (on, kept, shots) = (self.cliphist.on, self.clip_kept(), self.screenshot_prefs());
        let Some(window) = self.settings.as_mut() else { return };
        let rect = window.content_rect();
        let page = window.clipboard.get_or_insert_with(|| page::Page::new(rect, on, kept));
        (page.on, page.kept, page.shots) = (on, kept, shots);
    }

    fn refresh_clip_page(&mut self) {
        if self.settings.as_ref().is_some_and(|w| w.clipboard.is_some()) {
            self.show_clip_page();
        }
    }

    /// What the Clipboard page asked for.
    pub(super) fn clip_page_outcome(&mut self, outcome: page::Outcome) {
        match outcome {
            page::Outcome::Nothing | page::Outcome::Redraw => {}
            page::Outcome::Turn(on) => self.set_clip_history(on),
            page::Outcome::Screenshots(prefs) => {
                self.set_screenshot_prefs(prefs);
                self.show_clip_page();
            }
            page::Outcome::Clear => {
                // Windows' "Clear clipboard data": the clipboard and every
                // unpinned item.
                self.clip_system().replace_from_shell(Vec::new());
                self.cliphist.history.clear();
                self.clip_relist();
                self.show_clip_page();
                if let Some(page) = self.settings.as_mut().and_then(|w| w.clipboard.as_mut()) {
                    page.note = Some(String::from("Cleared."));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod names {
    #[test]
    fn a_program_is_named_as_its_window_calls_it() {
        // In the VM the file descriptions were "Windows Notepad
        // application file" and "Microsoft® Paint".
        assert_eq!(super::title_program("untitled - Paint").as_deref(), Some("Paint"));
        assert_eq!(super::title_program("Untitled - Notepad").as_deref(), Some("Notepad"));
        assert_eq!(super::title_program("Inbox - me@example.com - Thunderbird").as_deref(), Some("Thunderbird"));
        assert_eq!(super::title_program("Calculator"), None);
        assert_eq!(super::described_name("Microsoft® Paint").as_deref(), Some("Microsoft Paint"));
        assert_eq!(super::described_name("Firefox").as_deref(), Some("Firefox"));
        assert_eq!(super::described_name("Windows Notepad application file"), None);
    }
}
