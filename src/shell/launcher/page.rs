//! Settings → Launcher (#589): everything the launcher's own commands set
//! ("Launcher shortcut", "Launcher search engine", "Clear launcher
//! history"), where people look for settings, and more:
//!
//! - **Shortcut**: Enter on the field, then any keys (Ctrl+Alt+K,
//!   Win+Space...). The shell's own keys (Win+V) are refused; keys
//!   programs use (Ctrl+C, Alt+F, Ctrl+Alt+E with AltGr) are explained,
//!   then taken only after "Use anyway" ([`super::hotkeys`]). "Alt+Space"
//!   puts the default back; "Turn off" frees the keys.
//! - **Search the web with**: Google, DuckDuckGo, Bing, Brave, Ecosia,
//!   Startpage, or an address of one's own with `{query}`.
//! - **Show in the results**: each part (programs, files, answers...) on
//!   or off.
//! - **What it learned**: how many picks, Clear, and Undo after it.
//!
//! Keys: Tab and Shift+Tab go through the controls; Enter or Space
//! presses or turns the one with the keyboard; Left and Right choose the
//! search engine; while the shortcut records, every key is the new
//! shortcut's (Esc cancels). Up and Down are the window's (the sections).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::panel::{self, Scale};
use super::super::{fit, form, Edit, Key, Mods};
use super::hotkeys::{self, Verdict};
use super::model::Hotkey;
use super::prefs::{self, Part, CUSTOM, ENGINES, PARTS};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::shell::glyphs::{self, Draw};
use crate::win32::user::Painter;

/// What has the keyboard on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Shortcut,
    Reset,
    Off,
    /// "Use anyway", after a warning.
    Anyway,
    Engine,
    Url,
    Part(usize),
    Clear,
    Undo,
}

/// What the page asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// The shortcut is being recorded (the shell keeps every key for the
    /// page), or no longer.
    Recording(bool),
    SetHotkey(Hotkey),
    /// An engine by name, or Custom with its address.
    SetEngine(String, Option<String>),
    /// A part of the results shown or not.
    Show(Part, bool),
    ClearHistory,
    /// Put back the picks Clear forgot.
    UndoClear,
}

pub struct Page {
    pub rect: Rect,
    pub hotkey: Hotkey,
    pub recording: bool,
    /// Keys warned about, waiting for "Use anyway".
    pub pending: Option<Hotkey>,
    /// What happened, or why not (red when `failed`).
    pub note: Option<(String, bool)>,
    /// The engine's name (Custom for an address of one's own).
    pub engine: String,
    pub url: Edit,
    pub url_error: Option<String>,
    pub hidden: Vec<Part>,
    /// Learned picks kept now.
    pub picks: usize,
    /// The history Clear forgot, for Undo (as saved).
    pub undo: Option<String>,
    pub cleared: Option<String>,
    pub focus: Focus,
}

/// The choices of the engine row: the engines, then Custom.
fn engine_names() -> Vec<&'static str> {
    ENGINES.iter().map(|(n, _)| *n).chain(core::iter::once(CUSTOM)).collect()
}

/// An engine's name on its button ("Brave" for Brave Search).
fn short(name: &str) -> &str {
    name.split(' ').next().unwrap_or(name)
}

impl Page {
    pub fn new(rect: Rect, hotkey: Hotkey, engine: &str, url: &str, hidden: Vec<Part>, picks: usize) -> Self {
        Self { rect, hotkey, recording: false, pending: None, note: None, engine: engine.to_string(), url: Edit::new(url, false), url_error: None, hidden, picks, undo: None, cleared: None, focus: Focus::Shortcut }
    }

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn right(&self) -> i32 {
        self.rect.right - 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    // ── Layout ───────────────────────────────────────────────────────────

    pub fn off_rect(&self) -> Rect {
        Rect::sized(self.right() - 80, self.top() + 56, 80, form::BUTTON_H)
    }

    pub fn reset_rect(&self) -> Rect {
        let off = self.off_rect();
        Rect::sized(off.left - 8 - 90, off.top, 90, form::BUTTON_H)
    }

    pub fn shortcut_rect(&self) -> Rect {
        let reset = self.reset_rect();
        Rect::sized(reset.left - 8 - 170, reset.top, 170, form::FIELD_H)
    }

    pub fn anyway_rect(&self) -> Rect {
        Rect::sized(self.right() - 110, self.top() + 86, 110, form::BUTTON_H)
    }

    fn engine_top(&self) -> i32 {
        self.top() + 126
    }

    /// The engine row's buttons, one for each choice.
    /// One button per engine, each as wide as its name in bold (the
    /// chosen one is drawn bold) and the room left shared out evenly.
    pub fn engine_rects(&self) -> Vec<Rect> {
        let names = engine_names();
        let gap = 6;
        let n = names.len() as i32;
        let needs: Vec<i32> = names.iter().map(|name| glyphs::width_sized(short(name), true, 13) + 16).collect();
        let spare = ((self.right() - self.left()) - gap * (n - 1) - needs.iter().sum::<i32>()).max(0) / n;
        let mut x = self.left();
        needs
            .iter()
            .map(|need| {
                let rect = Rect::sized(x, self.engine_top() + 36, need + spare, form::BUTTON_H);
                x = rect.right + gap;
                rect
            })
            .collect()
    }

    pub fn url_rect(&self) -> Rect {
        Rect::sized(self.left(), self.engine_top() + 66, self.right() - self.left(), form::FIELD_H)
    }

    fn parts_top(&self) -> i32 {
        self.engine_top() + (if self.engine == CUSTOM { 118 } else { 74 })
    }

    /// Each part's switch (its track and its label).
    pub fn part_rects(&self) -> Vec<Rect> {
        let column = (self.right() - self.left()) / 2;
        PARTS
            .iter()
            .enumerate()
            .map(|(i, (_, _, title, _))| {
                let (col, row) = ((i % 2) as i32, (i / 2) as i32);
                form::switch_rect(self.left() + col * column, self.parts_top() + 38 + row * 26, title)
            })
            .collect()
    }

    fn history_top(&self) -> i32 {
        self.parts_top() + 38 + 5 * 26 + 12
    }

    pub fn clear_rect(&self) -> Rect {
        Rect::sized(self.right() - 120, self.history_top() + 4, 120, form::BUTTON_H)
    }

    pub fn undo_rect(&self) -> Rect {
        let clear = self.clear_rect();
        Rect::sized(clear.left - 8 - 70, clear.top, 70, form::BUTTON_H)
    }

    /// The controls in Tab's order, as they are now.
    pub fn stops(&self) -> Vec<Focus> {
        let mut out = vec![Focus::Shortcut, Focus::Reset, Focus::Off];
        if self.pending.is_some() {
            out.push(Focus::Anyway);
        }
        out.push(Focus::Engine);
        if self.engine == CUSTOM {
            out.push(Focus::Url);
        }
        out.extend((0..PARTS.len()).map(Focus::Part));
        if self.undo.is_some() {
            out.push(Focus::Undo);
        }
        out.push(Focus::Clear);
        out
    }

    /// The text box with the keyboard: the search address.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        (self.focus == Focus::Url && self.engine == CUSTOM).then(|| (&self.url, self.url_rect()))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        (self.focus == Focus::Url && self.engine == CUSTOM).then_some(&mut self.url)
    }

    // ── Doing ────────────────────────────────────────────────────────────

    fn start_recording(&mut self) -> Outcome {
        self.focus = Focus::Shortcut;
        self.recording = true;
        self.pending = None;
        self.note = Some((String::from("Press the new keys, such as Ctrl+Alt+K. Esc cancels."), false));
        Outcome::Recording(true)
    }

    /// Record the shortcut: what is asked of the shell starts it.
    pub fn record(&mut self) -> Outcome {
        self.start_recording()
    }

    fn stop_recording(&mut self) {
        self.recording = false;
    }

    /// A key while recording: the new shortcut, or why not.
    fn recorded(&mut self, key: Key, mods: Mods) -> Outcome {
        if key == Key::Escape && mods == Mods::default() {
            self.stop_recording();
            self.note = None;
            return Outcome::Recording(false);
        }
        if key == Key::Logo {
            return Outcome::Redraw;
        }
        let Some(hotkey) = Hotkey::from_keys(key, mods) else {
            self.note = Some((String::from("Use a letter, a digit, a sign or Space, with Ctrl, Alt or the Windows logo key."), true));
            return Outcome::Redraw;
        };
        if hotkey == self.hotkey {
            self.stop_recording();
            self.note = Some((format!("{} opens the launcher already.", hotkey.label()), false));
            return Outcome::Recording(false);
        }
        match hotkeys::check(hotkey) {
            Verdict::Refuse(why) => {
                self.note = Some((why, true));
                Outcome::Redraw
            }
            Verdict::Warn(why) => {
                self.stop_recording();
                self.pending = Some(hotkey);
                self.focus = Focus::Anyway;
                self.note = Some((format!("{why} Enter uses it anyway; Esc chooses other keys."), true));
                Outcome::Recording(false)
            }
            Verdict::Free => {
                self.stop_recording();
                self.set(hotkey)
            }
        }
    }

    /// Choose `hotkey`: the note says so.
    fn set(&mut self, hotkey: Hotkey) -> Outcome {
        self.pending = None;
        if self.focus == Focus::Anyway {
            self.focus = Focus::Shortcut;
        }
        self.note = Some((
            if hotkey.is_off() { String::from("The shortcut is off: open the launcher from the Start menu's search, or turn it on here.") } else { format!("The launcher opens with {} now.", hotkey.label()) },
            false,
        ));
        Outcome::SetHotkey(hotkey)
    }

    fn choose_engine(&mut self, index: usize) -> Outcome {
        let names = engine_names();
        let Some(name) = names.get(index) else { return Outcome::Nothing };
        if *name == CUSTOM {
            self.engine = CUSTOM.to_string();
            self.focus = Focus::Url;
            self.url.caret_to_end();
            // Kept only once the address is right.
            return match prefs::check_url(&self.url.text) {
                Ok(()) => Outcome::SetEngine(CUSTOM.to_string(), Some(self.url.text.trim().to_string())),
                Err(_) => Outcome::Redraw,
            };
        }
        self.engine = name.to_string();
        self.url_error = None;
        Outcome::SetEngine(name.to_string(), None)
    }

    fn engine_index(&self) -> usize {
        engine_names().iter().position(|n| n.eq_ignore_ascii_case(&self.engine)).unwrap_or(0)
    }

    fn save_url(&mut self) -> Outcome {
        match prefs::check_url(&self.url.text) {
            Ok(()) => {
                self.url_error = None;
                Outcome::SetEngine(CUSTOM.to_string(), Some(self.url.text.trim().to_string()))
            }
            Err(why) => {
                self.url_error = Some(why);
                Outcome::Redraw
            }
        }
    }

    fn toggle(&mut self, index: usize) -> Outcome {
        let Some(&(part, ..)) = PARTS.get(index) else { return Outcome::Nothing };
        let shown = self.hidden.contains(&part);
        Outcome::Show(part, shown)
    }

    fn press(&mut self, focus: Focus) -> Outcome {
        self.focus = focus;
        match focus {
            Focus::Shortcut => self.start_recording(),
            Focus::Reset => self.set(Hotkey::ALT_SPACE),
            Focus::Off => self.set(Hotkey::OFF),
            Focus::Anyway => match self.pending {
                Some(hotkey) => self.set(hotkey),
                None => Outcome::Nothing,
            },
            Focus::Engine => Outcome::Redraw,
            Focus::Url => self.save_url(),
            Focus::Part(i) => self.toggle(i),
            Focus::Clear => Outcome::ClearHistory,
            Focus::Undo => Outcome::UndoClear,
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        if self.recording {
            // A click elsewhere ends recording.
            self.stop_recording();
            self.note = None;
            if !self.shortcut_rect().contains(x, y) {
                return Outcome::Recording(false);
            }
        }
        let mut hits = vec![(Focus::Shortcut, self.shortcut_rect()), (Focus::Reset, self.reset_rect()), (Focus::Off, self.off_rect())];
        if self.pending.is_some() {
            hits.push((Focus::Anyway, self.anyway_rect()));
        }
        if self.engine == CUSTOM {
            hits.push((Focus::Url, self.url_rect()));
        }
        hits.extend(self.part_rects().into_iter().enumerate().map(|(i, r)| (Focus::Part(i), r)));
        hits.push((Focus::Clear, self.clear_rect()));
        if self.undo.is_some() {
            hits.push((Focus::Undo, self.undo_rect()));
        }
        if let Some(i) = self.engine_rects().iter().position(|r| r.contains(x, y)) {
            self.focus = Focus::Engine;
            return self.choose_engine(i);
        }
        match hits.into_iter().find(|(_, r)| r.contains(x, y)) {
            Some((Focus::Url, _)) => {
                self.focus = Focus::Url;
                Outcome::Redraw
            }
            Some((focus, _)) => self.press(focus),
            None => Outcome::Nothing,
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if self.recording {
            return self.recorded(key, mods);
        }
        if key == Key::Tab && !mods.ctrl {
            let stops = self.stops();
            let at = stops.iter().position(|f| *f == self.focus).unwrap_or(0) as i32;
            let step = if mods.shift { -1 } else { 1 };
            self.focus = stops[(at + step).rem_euclid(stops.len() as i32) as usize];
            return Outcome::Redraw;
        }
        match (self.focus, key) {
            (Focus::Anyway, Key::Escape) => self.start_recording(),
            (Focus::Engine, Key::Left | Key::Right) => {
                let n = engine_names().len() as i32;
                let at = self.engine_index() as i32 + if key == Key::Left { -1 } else { 1 };
                self.choose_engine(at.clamp(0, n - 1) as usize)
            }
            (Focus::Url, Key::Enter) => self.save_url(),
            (Focus::Url, Key::Escape | Key::Up | Key::Down) => Outcome::Nothing,
            (Focus::Url, key) => {
                if self.url.key(key, mods) {
                    self.url_error = None;
                    Outcome::Redraw
                } else {
                    Outcome::Nothing
                }
            }
            (focus, Key::Enter | Key::Char(' ')) if !mods.ctrl && !mods.alt => self.press(focus),
            _ => Outcome::Nothing,
        }
    }

    // ── Speaking ─────────────────────────────────────────────────────────

    /// What a screen reader says for what has the keyboard.
    pub fn spoken(&self) -> String {
        let note = self.note.as_ref().map(|(n, _)| format!(" {n}")).unwrap_or_default();
        match self.focus {
            Focus::Shortcut if self.recording => format!("Launcher shortcut, recording.{note}"),
            Focus::Shortcut => format!("Launcher shortcut, {}, button. Press Enter, then the new keys.{note}", self.hotkey.spoken()),
            Focus::Reset => format!("Use Alt plus Space, button.{note}"),
            Focus::Off => format!("Turn the shortcut off, button.{note}"),
            Focus::Anyway => format!("Use {} anyway, button.{note}", self.pending.map(Hotkey::spoken).unwrap_or_default()),
            Focus::Engine => {
                let names = engine_names();
                format!("Search the web with, {}, {} of {}. Left and right arrows choose.", names[self.engine_index()], self.engine_index() + 1, names.len())
            }
            Focus::Url => {
                let error = self.url_error.as_ref().map(|e| format!(" {e}")).unwrap_or_default();
                format!("Search address, with {{query}} where the words go, edit, {}.{error}", self.url.text)
            }
            Focus::Part(i) => {
                let (part, _, title, about) = PARTS[i];
                format!("Show {title} ({about}), switch, {}", if self.hidden.contains(&part) { "Off" } else { "On" })
            }
            Focus::Clear => {
                let done = self.cleared.as_ref().map(|c| format!(" {c}")).unwrap_or_default();
                format!("Clear launcher history, button, {}.{done}", picks_text(self.picks))
            }
            Focus::Undo => String::from("Undo clearing, button"),
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, right, top) = (self.left(), self.right(), self.top());
        let width = right - left;
        let ring = |p: &mut Painter<'_>, rect: Rect, on: bool| {
            if on {
                panel::ring(p, rect, Scale::NORMAL);
            }
        };
        p.utext(left, top, "Launcher", theme::text(), true);
        p.utext(left, top + 18, &fit("Search programs, files, settings and more from any program, like Raycast.", width), theme::text_dim(), false);

        // The shortcut.
        let field = self.shortcut_rect();
        let words = field.left - 10 - left;
        p.utext(left, field.top - 4, "Shortcut", theme::text(), false);
        p.utext(left, field.top + 12, &fit("Opens the launcher from anywhere.", words), theme::text_dim(), false);
        if self.recording {
            theme::rounded_box(p, field, 4, theme::selection(), theme::accent());
            p.utext(field.left + 8, field.top + 5, &fit("Press the new keys...", field.width() - 16), theme::text(), false);
        } else {
            theme::rounded_box(p, field, 4, theme::well(), theme::border());
            p.utext(field.left + 8, field.top + 5, &fit(&self.hotkey.label(), field.width() - 16), theme::text(), true);
        }
        ring(p, field, self.focus == Focus::Shortcut);
        form::button(p, self.reset_rect(), "Alt+Space", false, self.hotkey != Hotkey::ALT_SPACE);
        ring(p, self.reset_rect(), self.focus == Focus::Reset);
        form::button(p, self.off_rect(), "Turn off", false, !self.hotkey.is_off());
        ring(p, self.off_rect(), self.focus == Focus::Off);
        if let Some((note, failed)) = &self.note {
            let room = if self.pending.is_some() { self.anyway_rect().left - 10 - left } else { width };
            for (i, line) in panel::wrap(note, room, panel::TEXT, Scale::NORMAL).iter().take(2).enumerate() {
                form::note(p, left, top + 84 + i as i32 * 15, room, line, *failed);
            }
        }
        if self.pending.is_some() {
            form::button(p, self.anyway_rect(), "Use anyway", true, true);
            ring(p, self.anyway_rect(), self.focus == Focus::Anyway);
        }

        // The search engine.
        let et = self.engine_top();
        p.hline(left, right, et - 6, theme::border());
        p.utext(left, et + 2, "Search the web with", theme::text(), false);
        p.utext(left, et + 18, &fit("The launcher's last row, for anything; nothing is sent until you pick it.", width), theme::text_dim(), false);
        let chosen = self.engine_index();
        for (i, (rect, name)) in self.engine_rects().into_iter().zip(engine_names()).enumerate() {
            form::choice(p, rect, short(name), i == chosen, true);
        }
        if self.focus == Focus::Engine {
            if let Some(rect) = self.engine_rects().get(chosen) {
                panel::ring(p, *rect, Scale::NORMAL);
            }
        }
        if self.engine == CUSTOM {
            let url = self.url_rect();
            form::field(p, url, &self.url, self.focus == Focus::Url, true);
            ring(p, url, self.focus == Focus::Url);
            let (text, failed) = match &self.url_error {
                Some(error) => (error.clone(), true),
                None => (String::from("With {query} where the words go, e.g. https://kagi.com/search?q={query}. Enter keeps it."), false),
            };
            form::note(p, left, url.bottom + 6, width, &text, failed);
        }

        // The parts of the results.
        let pt = self.parts_top();
        p.hline(left, right, pt - 6, theme::border());
        p.utext(left, pt + 2, "Show in the results", theme::text(), false);
        p.utext(left, pt + 18, &fit("Turn off what you never look for there; \"bin\" and \"clip\" always work.", width), theme::text_dim(), false);
        for (i, rect) in self.part_rects().into_iter().enumerate() {
            let (part, _, title, _) = PARTS[i];
            form::switch(p, rect, !self.hidden.contains(&part), true, title);
            ring(p, rect, self.focus == Focus::Part(i));
        }

        // What it learned.
        let ht = self.history_top();
        p.hline(left, right, ht - 6, theme::border());
        let clear = self.clear_rect();
        let words = if self.undo.is_some() { self.undo_rect().left } else { clear.left } - 10 - left;
        p.utext(left, ht + 2, "What it learned", theme::text(), false);
        let about = match &self.cleared {
            Some(done) => done.clone(),
            None => format!("{}: what you chose for what you typed, put first next time.", picks_text(self.picks)),
        };
        p.utext(left, ht + 18, &fit(&about, words), theme::text_dim(), false);
        form::button(p, clear, "Clear history", false, self.picks > 0);
        ring(p, clear, self.focus == Focus::Clear);
        if self.undo.is_some() {
            form::button(p, self.undo_rect(), "Undo", true, true);
            ring(p, self.undo_rect(), self.focus == Focus::Undo);
        }
    }
}

/// "1 learned pick", "12 learned picks".
pub fn picks_text(n: usize) -> String {
    format!("{n} learned pick{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn page() -> Page {
        Page::new(Rect::sized(203, 30, 634, 527), Hotkey::ALT_SPACE, "Google", "", Vec::new(), 3)
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn mods(ctrl: bool, alt: bool, shift: bool, logo: bool) -> Mods {
        Mods { ctrl, alt, shift, logo }
    }

    fn none() -> Mods {
        Mods::default()
    }

    #[test]
    fn enter_on_the_shortcut_records_the_next_keys() {
        let mut page = page();
        assert_eq!(page.spoken(), "Launcher shortcut, Alt plus Space, button. Press Enter, then the new keys.");
        assert_eq!(page.key(Key::Enter, none()), Outcome::Recording(true));
        assert!(page.recording);
        assert!(page.spoken().starts_with("Launcher shortcut, recording. Press the new keys"));
        // Modifiers alone, the logo key, Enter: not a shortcut; still recording.
        assert_eq!(page.key(Key::Logo, mods(false, false, false, true)), Outcome::Redraw);
        assert_eq!(page.key(Key::Enter, mods(true, false, false, false)), Outcome::Redraw);
        assert!(page.recording && page.note.as_ref().unwrap().1, "said why, in red");
        // Free keys: taken at once.
        assert_eq!(page.key(Key::Char('K'), mods(true, true, true, false)), Outcome::SetHotkey(Hotkey::from_name("ctrl+alt+shift+k")));
        assert!(!page.recording);
        assert_eq!(page.note.as_ref().unwrap().0, "The launcher opens with Ctrl+Alt+Shift+K now.");
    }

    #[test]
    fn the_shells_own_keys_are_refused_and_programs_keys_need_use_anyway() {
        let mut page = page();
        page.key(Key::Enter, none());
        // Win+V: clipboard history's; refused, still recording.
        assert_eq!(page.key(Key::Char('v'), mods(false, false, false, true)), Outcome::Redraw);
        assert!(page.recording);
        assert_eq!(page.note.clone().unwrap(), (String::from("Win+V opens clipboard history: choose other keys."), true));
        // A letter alone is typed.
        page.key(Key::Char('k'), none());
        assert!(page.note.as_ref().unwrap().0.contains("typed in every program"));
        // Ctrl+C: explained, then Use anyway (Enter) takes it.
        assert_eq!(page.key(Key::Char('c'), mods(true, false, false, false)), Outcome::Recording(false));
        assert_eq!(page.focus, Focus::Anyway);
        assert!(page.spoken().starts_with("Use Control plus C anyway, button. Programs use Ctrl+C to copy"));
        assert!(page.stops().contains(&Focus::Anyway));
        assert_eq!(page.key(Key::Enter, none()), Outcome::SetHotkey(Hotkey::from_name("ctrl+c")));
        assert_eq!(page.pending, None);
        // Esc at the warning records again instead.
        page.hotkey = Hotkey::from_name("ctrl+c");
        page.key(Key::Enter, none());
        page.key(Key::Char('f'), mods(false, true, false, false));
        assert_eq!(page.key(Key::Escape, none()), Outcome::Recording(true));
        assert!(page.recording && page.pending.is_none());
        // Esc while recording cancels; the shortcut stays.
        assert_eq!(page.key(Key::Escape, none()), Outcome::Recording(false));
        assert!(!page.recording && page.note.is_none());
        // The keys it has already.
        page.key(Key::Enter, none());
        assert_eq!(page.key(Key::Char('c'), mods(true, false, false, false)), Outcome::Recording(false));
        assert_eq!(page.note.as_ref().unwrap().0, "Ctrl+C opens the launcher already.");
    }

    #[test]
    fn alt_space_and_turn_off_by_tab_and_by_click() {
        let mut page = page();
        page.hotkey = Hotkey::CTRL_SPACE;
        page.key(Key::Tab, none());
        assert_eq!(page.spoken(), "Use Alt plus Space, button.");
        assert_eq!(page.key(Key::Char(' '), none()), Outcome::SetHotkey(Hotkey::ALT_SPACE));
        let (x, y) = center(page.off_rect());
        assert_eq!(page.click(x, y), Outcome::SetHotkey(Hotkey::OFF));
        assert!(page.note.as_ref().unwrap().0.contains("Start menu"));
        let (x, y) = center(page.shortcut_rect());
        assert_eq!(page.click(x, y), Outcome::Recording(true));
        // A click elsewhere ends it.
        let (x, y) = center(page.clear_rect());
        assert_eq!(page.click(x, y), Outcome::Recording(false));
        assert!(!page.recording);
    }

    #[test]
    fn the_engine_by_arrows_or_click_and_an_address_of_ones_own() {
        let mut page = page();
        page.focus = Focus::Engine;
        assert_eq!(page.spoken(), "Search the web with, Google, 1 of 7. Left and right arrows choose.");
        assert_eq!(page.key(Key::Right, none()), Outcome::SetEngine("DuckDuckGo".into(), None));
        assert_eq!(page.key(Key::Left, none()), Outcome::SetEngine("Google".into(), None));
        assert_eq!(page.key(Key::Left, none()), Outcome::SetEngine("Google".into(), None), "stays at the first");
        let rects = page.engine_rects();
        assert_eq!(rects.len(), 7);
        let (x, y) = center(rects[3]);
        assert_eq!(page.click(x, y), Outcome::SetEngine("Brave Search".into(), None));
        // Custom: the address field, kept only once it is right.
        let (x, y) = center(rects[6]);
        assert_eq!(page.click(x, y), Outcome::Redraw);
        assert_eq!((page.engine.as_str(), page.focus), (CUSTOM, Focus::Url));
        assert!(page.text_box().is_some());
        for ch in "kagi.com/search".chars() {
            page.key(Key::Char(ch), none());
        }
        assert_eq!(page.key(Key::Enter, none()), Outcome::Redraw);
        assert!(page.url_error.as_ref().unwrap().contains("https://"));
        assert!(page.spoken().contains("The address starts with https://"));
        page.url = Edit::new("https://kagi.com/search?q={query}", false);
        assert_eq!(page.key(Key::Enter, none()), Outcome::SetEngine("Custom".into(), Some("https://kagi.com/search?q={query}".into())));
        assert_eq!(page.url_error, None);
        // Up and Down are the window's even in the field.
        assert_eq!(page.key(Key::Down, none()), Outcome::Nothing);
    }

    #[test]
    fn parts_switch_on_and_off_and_history_clears_with_undo() {
        let mut page = page();
        page.hidden = vec![Part::Files];
        page.focus = Focus::Part(1);
        assert_eq!(page.spoken(), "Show Files and folders (In your own folders), switch, Off");
        assert_eq!(page.key(Key::Char(' '), none()), Outcome::Show(Part::Files, true));
        let (x, y) = center(page.part_rects()[0]);
        assert_eq!(page.click(x, y), Outcome::Show(Part::Programs, false));
        // Tab goes through every control, round.
        let stops = page.stops();
        assert_eq!(stops.len(), 3 + 1 + PARTS.len() + 1);
        page.focus = Focus::Clear;
        assert_eq!(page.spoken(), "Clear launcher history, button, 3 learned picks.");
        assert_eq!(page.key(Key::Enter, none()), Outcome::ClearHistory);
        page.undo = Some(String::from("saved"));
        page.focus = Focus::Undo;
        assert_eq!(page.key(Key::Enter, none()), Outcome::UndoClear);
        assert!(page.stops().contains(&Focus::Undo));
        page.key(Key::Tab, none());
        assert_eq!(page.focus, Focus::Clear);
        page.key(Key::Tab, none());
        assert_eq!(page.focus, Focus::Shortcut, "round to the first");
        page.key(Key::Tab, mods(false, false, true, false));
        assert_eq!(page.focus, Focus::Clear);
    }

    #[test]
    fn everything_fits_on_the_page_and_is_painted() {
        for engine in ["Google", CUSTOM] {
            let mut page = page();
            page.engine = engine.to_string();
            page.note = Some((String::from("Programs open their menus with Alt and a letter (Alt+F for File): Alt+F would no longer reach them. Enter uses it anyway; Esc chooses other keys."), true));
            page.pending = Some(Hotkey::from_name("alt+f"));
            page.undo = Some(String::new());
            let bottom = page.rect.bottom;
            assert!(page.clear_rect().bottom <= bottom, "{engine}: {:?} in {:?}", page.clear_rect(), page.rect);
            for r in page.part_rects().iter().chain(page.engine_rects().iter()) {
                assert!(r.right <= page.rect.right - 18 + 1 && r.left >= page.rect.left, "{r:?}");
            }
            // The chosen engine is drawn bold: DuckDuckGo's name was clipped.
            for (rect, name) in page.engine_rects().iter().zip(engine_names()) {
                assert!(glyphs::width_sized(short(name), true, 13) + 8 <= rect.width(), "{name} in {rect:?}");
            }
            let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
            let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
            page.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
            assert_eq!(surface.get(page.rect.left + 2, page.rect.top + 2), Some(theme::surface()));
        }
    }
}
