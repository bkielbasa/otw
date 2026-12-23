//! Keyboard layouts in the shell (#505): the user's layouts and how they
//! switch, the input indicator in the notification area ("ENG", "POL")
//! with its panel, and the list Win+Space shows in the middle of the
//! screen while the logo key is held.
//!
//! - **Which:** the user's layouts, in their order, are Windows' own
//!   `HKCU\Keyboard Layout\Preload` ("1" = "00000409", "2" = "00000415");
//!   Settings → Keyboard adds, removes and orders them.
//! - **Switching:** Win+Space the next (Win+Shift+Space the one before),
//!   always; Left Alt+Shift and Ctrl+Shift as the user chooses (Alt+Shift
//!   on, as on Windows): on their release, and only when no other key
//!   went with them (Ctrl+Shift+Left selects words, never switches); a
//!   layout picked in the indicator's panel.
//! - **For whom:** the same layout everywhere (the default), or each
//!   program window its own (Windows 10's "Let me use a different input
//!   method for each app window").
//! - **Programs:** the shell asks; the desktop tells the programs
//!   (`take_layout_switch`: `WM_INPUTLANGCHANGEREQUEST`, then
//!   `WM_INPUTLANGCHANGE`) and types in the layout of whatever has the
//!   keyboard, which it reports back (`set_layout_shown`): the indicator
//!   always shows what the keys type now.
//! - **Log-on screen:** the last user's layouts, the last one on, so a
//!   password is typed in it; Win+Space and Alt+Shift work there too.
//!
//! The rules (the list, the chord, cycling) are plain functions and
//! types, tested here; the `impl Shell` part is the glue.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::panel::{self, Scale, TEXT};
use super::glyphs::{self, Draw};
use super::Shell;
use crate::win32::gfx::Rect;
use crate::win32::kbdlayout::{self, Layout};
use crate::win32::registry;
use crate::win32::theme;
use crate::win32::user::Painter;

/// Under the user's key: Windows' list of layouts.
pub const PRELOAD: &str = "Keyboard Layout\\Preload";
/// Under the user's key: Windows' switching keys (`Hotkey`: 1 Left
/// Alt+Shift, 2 Ctrl+Shift, 3 neither).
pub const TOGGLE: &str = "Keyboard Layout\\Toggle";
/// Under the user's key: OTW's own choices.
pub const SAVED: &str = "Software\\OTW\\Input";
/// The machine's: the last user's layouts, for the log-on screen.
pub const MACHINE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW\\Input";

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;

/// The indicator's width in the notification area.
pub const INDICATOR_W: i32 = 40;
/// Its hover id (`Shell::hover_target`).
pub const TRAY_HOVER: usize = usize::MAX - 29;

// ── The user's choices ───────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// HKLs, in the user's order; never empty.
    pub layouts: Vec<u32>,
    /// Left Alt+Shift switches.
    pub alt_shift: bool,
    /// Ctrl+Shift switches.
    pub ctrl_shift: bool,
    /// Each program window keeps its own layout.
    pub per_window: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { layouts: vec![kbdlayout::HKL_US], alt_shift: true, ctrl_shift: false, per_window: false }
    }
}

/// HKLs from KLIDs in order ("00000409"), those OTW has, each once.
pub fn hkls_of(klids: &[String]) -> Vec<u32> {
    let mut list = Vec::new();
    for klid in klids {
        if let Some(layout) = kbdlayout::parse_klid(klid).and_then(kbdlayout::by_klid) {
            if !list.contains(&layout.hkl()) {
                list.push(layout.hkl());
            }
        }
    }
    list
}

fn dword(path: &str, value: &str) -> Option<u32> {
    let (_, data) = registry::query(path, value)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

fn text(path: &str, value: &str) -> Option<String> {
    registry::query(path, value).map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
}

impl Prefs {
    /// The user's (`hkcu`: their key, "HKEY_USERS\\S-1-5-...").
    pub fn load(hkcu: &str) -> Self {
        let preload = format!("{hkcu}\\{PRELOAD}");
        let mut numbered: Vec<(u32, String)> = registry::values(&preload)
            .into_iter()
            .filter_map(|(name, _, data)| Some((name.parse::<u32>().ok()?, String::from_utf8_lossy(&data).into_owned())))
            .collect();
        numbered.sort();
        let klids: Vec<String> = numbered.into_iter().map(|(_, klid)| klid).collect();
        let mut prefs = Self::default();
        let layouts = hkls_of(&klids);
        if !layouts.is_empty() {
            prefs.layouts = layouts;
        }
        let saved = format!("{hkcu}\\{SAVED}");
        match text(&format!("{hkcu}\\{TOGGLE}"), "Hotkey").as_deref().map(str::trim) {
            Some("2") => (prefs.alt_shift, prefs.ctrl_shift) = (false, true),
            Some("3") => (prefs.alt_shift, prefs.ctrl_shift) = (false, false),
            _ => {}
        }
        // Both (Windows has one or the other).
        if dword(&saved, "AltShift") == Some(1) && dword(&saved, "CtrlShift") == Some(1) {
            (prefs.alt_shift, prefs.ctrl_shift) = (true, true);
        }
        prefs.per_window = dword(&saved, "PerWindow").unwrap_or(0) != 0;
        prefs
    }

    pub fn save(&self, hkcu: &str) {
        let preload = format!("{hkcu}\\{PRELOAD}");
        for (name, _, _) in registry::values(&preload) {
            registry::delete_value(&preload, &name);
        }
        for (n, hkl) in self.layouts.iter().enumerate() {
            registry::set(&preload, &(n + 1).to_string(), REG_SZ, kbdlayout::klid_text(kbdlayout::of(*hkl).klid).as_bytes());
        }
        let hotkey = match (self.alt_shift, self.ctrl_shift) {
            (true, _) => "1",
            (false, true) => "2",
            (false, false) => "3",
        };
        let toggle = format!("{hkcu}\\{TOGGLE}");
        registry::set(&toggle, "Hotkey", REG_SZ, hotkey.as_bytes());
        registry::set(&toggle, "Language Hotkey", REG_SZ, hotkey.as_bytes());
        let saved = format!("{hkcu}\\{SAVED}");
        registry::set(&saved, "AltShift", REG_DWORD, &u32::from(self.alt_shift).to_le_bytes());
        registry::set(&saved, "CtrlShift", REG_DWORD, &u32::from(self.ctrl_shift).to_le_bytes());
        registry::set(&saved, "PerWindow", REG_DWORD, &u32::from(self.per_window).to_le_bytes());
        registry::flush();
    }

    /// Add a layout at the end. Whether it was not there.
    pub fn add(&mut self, hkl: u32) -> bool {
        if self.layouts.contains(&hkl) || kbdlayout::by_hkl(hkl).is_none() {
            return false;
        }
        self.layouts.push(hkl);
        true
    }

    /// Remove a layout, never the last one.
    pub fn remove(&mut self, hkl: u32) -> bool {
        if self.layouts.len() < 2 {
            return false;
        }
        let before = self.layouts.len();
        self.layouts.retain(|&h| h != hkl);
        self.layouts.len() != before
    }

    /// Move a layout `by` places (-1 up, +1 down). Whether it moved.
    pub fn shift(&mut self, hkl: u32, by: i32) -> bool {
        let Some(at) = self.layouts.iter().position(|&h| h == hkl) else {
            return false;
        };
        let to = at as i32 + by;
        if to < 0 || to >= self.layouts.len() as i32 {
            return false;
        }
        self.layouts.swap(at, to as usize);
        true
    }

    /// The layouts OTW has that the user has not.
    pub fn others(&self) -> Vec<&'static Layout> {
        kbdlayout::LAYOUTS.iter().copied().filter(|l| !self.layouts.contains(&l.hkl())).collect()
    }
}

/// The last user's layouts and the one they had on (the log-on screen's).
pub fn last() -> (Vec<u32>, Option<u32>) {
    let list = text(MACHINE, "Layouts").map(|t| hkls_of(&t.split(',').map(str::to_owned).collect::<Vec<_>>())).unwrap_or_default();
    let on = text(MACHINE, "Layout").and_then(|t| kbdlayout::parse_klid(&t)).and_then(kbdlayout::by_klid).map(|l| l.hkl());
    (list, on)
}

fn save_last(list: &[u32], on: u32) {
    let klids: Vec<String> = list.iter().map(|h| kbdlayout::klid_text(kbdlayout::of(*h).klid)).collect();
    registry::set(MACHINE, "Layouts", REG_SZ, klids.join(",").as_bytes());
    registry::set(MACHINE, "Layout", REG_SZ, kbdlayout::klid_text(kbdlayout::of(on).klid).as_bytes());
}

// ── Words ────────────────────────────────────────────────────────────────

/// What the indicator shows for `hkl` among `list`: the language's three
/// letters, or, when two of the list share them (US and UK English), the
/// layout's own ("US", "UK").
pub fn indicator_text(list: &[u32], hkl: u32) -> &'static str {
    let layout = kbdlayout::of(hkl);
    let shared = list.iter().filter(|&&h| kbdlayout::of(h).short == layout.short).count() > 1;
    if shared {
        layout.tag
    } else {
        layout.short
    }
}

/// The indicator's tip (and what a screen reader says for it).
pub fn tip(hkl: u32) -> String {
    let layout = kbdlayout::of(hkl);
    format!("{}, {} keyboard\nWin+Space to switch", layout.language, layout.name)
}

// ── The keys ─────────────────────────────────────────────────────────────

/// A key as the switching chords see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordKey {
    /// The left Alt key (the right one is AltGr in many layouts).
    Alt,
    Ctrl,
    Shift,
    /// Any other key, the right Alt and the logo key included.
    Other,
}

/// Left Alt+Shift and Ctrl+Shift, as Windows has them: the switch comes
/// when one of the two is let go, and only if no other key went down
/// while they were held (Ctrl+Shift+Left selects a word, Alt+Shift+Tab
/// goes back through windows). Holding Alt and pressing Shift again
/// switches again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chord {
    alt: bool,
    ctrl: bool,
    shift: bool,
    /// The two keys of a chord are down, nothing else since.
    ready: bool,
    /// Another key went down with the modifiers.
    spoiled: bool,
}

impl Chord {
    /// A key went down or up. Whether that switches.
    pub fn key(&mut self, key: ChordKey, down: bool, alt_shift: bool, ctrl_shift: bool) -> bool {
        let held = |c: &Chord| c.alt || c.ctrl || c.shift;
        if down {
            match key {
                ChordKey::Alt => self.alt = true,
                ChordKey::Ctrl => self.ctrl = true,
                ChordKey::Shift => self.shift = true,
                ChordKey::Other => {
                    if held(self) {
                        self.spoiled = true;
                    }
                }
            }
            if self.alt && self.ctrl {
                self.spoiled = true;
            }
            let chord = self.shift && ((self.alt && alt_shift) || (self.ctrl && ctrl_shift));
            self.ready = chord && !self.spoiled;
            return false;
        }
        match key {
            ChordKey::Alt => self.alt = false,
            ChordKey::Ctrl => self.ctrl = false,
            ChordKey::Shift => self.shift = false,
            ChordKey::Other => return false,
        }
        let fire = core::mem::take(&mut self.ready);
        if !held(self) {
            self.spoiled = false;
        }
        fire
    }
}

// ── The state ────────────────────────────────────────────────────────────

/// Which programs a switch is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every program, and the shell (the same layout everywhere).
    Everywhere,
    /// Whatever has the keyboard: the program with it, else the shell.
    Keyboard,
}

/// A switch for the desktop to carry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub hkl: u32,
    /// Backwards through the list (Win+Shift+Space): the request's flag.
    pub back: bool,
    pub scope: Scope,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub prefs: Prefs,
    /// What the keys type in now (0 until known: the first of the list).
    pub active: u32,
    switch: Option<Switch>,
    pub chord: Chord,
    /// Win+Space's list shows (until the logo key is let go).
    pub switcher: bool,
}

impl State {
    pub fn active(&self) -> u32 {
        if self.active != 0 {
            self.active
        } else {
            self.prefs.layouts[0]
        }
    }

    /// Whether the indicator shows: two layouts or more.
    pub fn shown(&self) -> bool {
        self.prefs.layouts.len() > 1
    }

    /// Switch to `hkl` (one of the list). Whether it changed.
    pub fn switch_to(&mut self, hkl: u32, back: bool) -> bool {
        if hkl == self.active() {
            return false;
        }
        self.active = hkl;
        let scope = if self.prefs.per_window { Scope::Keyboard } else { Scope::Everywhere };
        self.switch = Some(Switch { hkl, back, scope });
        true
    }

    /// The next layout (or the one before).
    pub fn cycle(&mut self, back: bool) -> bool {
        match kbdlayout::step(&self.prefs.layouts, self.active(), back) {
            Some(hkl) => self.switch_to(hkl, back),
            None => false,
        }
    }

    pub fn take_switch(&mut self) -> Option<Switch> {
        self.switch.take()
    }
}

// ── Win+Space's list ─────────────────────────────────────────────────────

const ROW_H: i32 = 36;
const SWITCHER_W: i32 = 320;
const PAD: i32 = 10;

/// Where Win+Space's list is: in the middle of the screen, above the
/// taskbar.
pub fn switcher_rect(count: usize, screen: (i32, i32), taskbar: i32, s: Scale) -> Rect {
    let (w, h) = (s.px(SWITCHER_W).min(screen.0 - 16), s.px(PAD) * 2 + count as i32 * s.px(ROW_H));
    Rect::sized((screen.0 - w) / 2, ((screen.1 - taskbar - h) / 2).max(0), w, h)
}

/// The row of layout `index` in the list at `rect`.
pub fn switcher_row(rect: Rect, index: usize, s: Scale) -> Rect {
    Rect::sized(rect.left + s.px(PAD), rect.top + s.px(PAD) + index as i32 * s.px(ROW_H), rect.width() - 2 * s.px(PAD), s.px(ROW_H))
}

/// A layout's row: its short code in a box, its name, its language; the
/// one on marked (the accent and a bar, not colour alone: bold too).
pub fn paint_row(p: &mut Painter<'_>, row: Rect, list: &[u32], hkl: u32, on: bool, s: Scale) {
    let layout = kbdlayout::of(hkl);
    if on {
        theme::rounded(p, row, s.px(6), theme::selection());
        p.fill(Rect::sized(row.left, row.top + s.px(8), s.px(3), row.height() - s.px(16)), theme::on_accent());
    }
    let code = Rect::sized(row.left + s.px(10), row.top + (row.height() - s.px(24)) / 2, s.px(40), s.px(24));
    theme::rounded_box(p, code, s.px(4), theme::well(), if on { theme::on_accent() } else { theme::border() });
    let label = indicator_text(list, hkl);
    let w = panel::width(label, true, TEXT, s);
    panel::text_in(p, code, code.left + (code.width() - w) / 2, label, theme::text(), true, s);
    let left = code.right + s.px(10);
    let room = row.right - s.px(8) - left;
    let height = crate::win32::user::face_height(s.text(TEXT), true);
    let top = row.top + (row.height() - 2 * height) / 2;
    panel::text(p, left, top, &panel::fit(layout.name, room, true, TEXT, s), if on { theme::on_accent() } else { theme::text() }, on, TEXT, s);
    panel::text(p, left, top + height, &panel::fit(layout.language, room, false, TEXT, s), if on { theme::on_accent() } else { theme::text_secondary() }, false, TEXT, s);
}

// ── The shell's part ─────────────────────────────────────────────────────

impl Shell {
    /// The layouts for who is at the computer: the user's at log-on, the
    /// last user's on the log-on screen. The one on stays on if they have
    /// it, else their first (the last one they had at log-on).
    pub(super) fn load_layouts(&mut self) {
        let before = self.layouts.active();
        let (last, last_on) = last();
        if self.user.is_some() {
            self.layouts.prefs = Prefs::load(&self.user_key());
        } else {
            self.layouts.prefs = Prefs { layouts: if last.is_empty() { vec![kbdlayout::HKL_US] } else { last }, ..Prefs::default() };
        }
        let list = &self.layouts.prefs.layouts;
        let on = [Some(before), last_on].into_iter().flatten().find(|h| list.contains(h)).unwrap_or(list[0]);
        if on != before {
            self.layouts.switch_to(on, false);
            // (Everyone has it: the user just came.)
            if let Some(switch) = &mut self.layouts.switch {
                switch.scope = Scope::Everywhere;
            }
        }
        self.layouts.active = on;
        self.publish_layouts();
    }

    /// Tell the session (programs, the desktop) the user's layouts and
    /// the one new programs get, and keep them for the log-on screen.
    /// (The session's are the whole process's: not set in the shell's
    /// unit tests, where other tests type.)
    fn publish_layouts(&self) {
        let state = &self.layouts;
        if !cfg!(test) {
            kbdlayout::set_loaded(&state.prefs.layouts);
            kbdlayout::set_current(state.active());
        }
        if self.user.is_some() {
            save_last(&state.prefs.layouts, state.active());
        }
    }

    /// The user's layouts and choices changed (Settings): kept, and in
    /// force at once.
    pub(super) fn set_layout_prefs(&mut self, prefs: Prefs) {
        prefs.save(&self.user_key());
        let active = self.layouts.active();
        self.layouts.prefs = prefs;
        if !self.layouts.prefs.layouts.contains(&active) {
            let first = self.layouts.prefs.layouts[0];
            self.layouts.switch_to(first, false);
        }
        self.publish_layouts();
        self.refresh_panel();
    }

    /// The layout the keys type in now, as the shell shows it.
    pub fn keyboard_layout(&self) -> u32 {
        self.layouts.active()
    }

    /// The desktop says what the keys type in now (the program with the
    /// keyboard has its own, or switched itself). Whether the
    /// notification area changed.
    pub fn set_layout_shown(&mut self, hkl: u32) -> bool {
        if hkl == 0 || hkl == self.layouts.active() {
            return false;
        }
        self.layouts.active = hkl;
        self.refresh_panel();
        self.layouts.shown()
    }

    /// The switch the desktop is to carry out, if the user asked for one
    /// (it sets the system's layout, `kbdlayout::set_current`, when the
    /// switch is for everyone or nothing but the shell has the keyboard).
    pub fn take_layout_switch(&mut self) -> Option<Switch> {
        let switch = self.layouts.take_switch()?;
        if !cfg!(test) && self.user.is_some() {
            save_last(&self.layouts.prefs.layouts, switch.hkl);
        }
        Some(switch)
    }

    /// Switch to the next layout (or the one before): Win+Space and the
    /// chords. With one layout, nothing.
    pub(super) fn cycle_layout(&mut self, back: bool) -> bool {
        let changed = self.layouts.cycle(back);
        if changed {
            self.refresh_panel();
        }
        changed
    }

    /// A key for the chords (the desktop gives every key, down and up,
    /// whoever has the keyboard). Whether it switched.
    pub fn layout_chord(&mut self, key: ChordKey, down: bool) -> bool {
        let (alt_shift, ctrl_shift) = (self.layouts.prefs.alt_shift, self.layouts.prefs.ctrl_shift);
        self.layouts.chord.key(key, down, alt_shift, ctrl_shift) && self.cycle_layout(false)
    }

    /// Win+Space (Win+Shift+Space: back): the next layout, and its list
    /// shows until the logo key is let go.
    pub(super) fn layout_hotkey(&mut self, back: bool) -> bool {
        if self.layouts.prefs.layouts.len() < 2 {
            return false;
        }
        self.layouts.switcher = true;
        self.cycle_layout(back);
        true
    }

    /// The logo key was let go: Win+Space's list goes. Whether it was up.
    pub fn logo_released(&mut self) -> bool {
        core::mem::take(&mut self.layouts.switcher)
    }

    /// What a screen reader says while Win+Space's list shows.
    pub fn layout_switcher_spoken(&self) -> Option<String> {
        if !self.layouts.switcher {
            return None;
        }
        let list = &self.layouts.prefs.layouts;
        let hkl = self.layouts.active();
        let at = list.iter().position(|&h| h == hkl).map_or(0, |i| i + 1);
        Some(format!("{}, {} keyboard, {at} of {}", kbdlayout::of(hkl).language, kbdlayout::of(hkl).name, list.len()))
    }

    pub(super) fn paint_layout_switcher(&self, p: &mut Painter<'_>) {
        if !self.layouts.switcher {
            return;
        }
        let s = self.panel_scale();
        let list = &self.layouts.prefs.layouts;
        let rect = switcher_rect(list.len(), self.screen, super::taskbar_height(), s);
        panel::frame(p, rect, s);
        for (index, &hkl) in list.iter().enumerate() {
            paint_row(p, switcher_row(rect, index, s), list, hkl, hkl == self.layouts.active(), s);
        }
    }

    // ── The indicator ────────────────────────────────────────────────────

    /// Its room in the notification area (none with one layout).
    pub(super) fn layout_indicator_width(&self) -> i32 {
        if self.layouts.shown() && self.login.is_none() {
            self.bar_scale().px(INDICATOR_W)
        } else {
            0
        }
    }

    /// The indicator: left of the clock.
    pub(super) fn layout_icon_rect(&self) -> Option<Rect> {
        let w = self.layout_indicator_width();
        (w > 0).then(|| {
            let clock = self.clock_rect();
            Rect::new(clock.left - w, clock.top, clock.left, clock.bottom)
        })
    }

    pub(super) fn paint_layout_icon(&self, p: &mut Painter<'_>) {
        let Some(rect) = self.layout_icon_rect() else {
            return;
        };
        let s = self.bar_scale();
        if self.quick.as_ref().is_some_and(|q| q.view == super::quick::View::Keyboard) {
            theme::rounded(p, rect.inflate(-1, -1), s.px(4), theme::raised());
        }
        paint_indicator_label(p, rect, indicator_text(&self.layouts.prefs.layouts, self.layouts.active()), s);
    }

    /// On the log-on screen: the layout in its bottom right corner, which
    /// a click (or Win+Space, Alt+Shift) changes. Its rectangle.
    pub fn login_layout_rect(&self) -> Option<Rect> {
        // Left of the Shut down button, as tall.
        let login = self.login.as_ref()?;
        let s = login.scale();
        let shut_down = login.layout(self.screen).shut_down;
        self.layouts.shown().then(|| Rect::sized(shut_down.left - s.px(8 + 56), shut_down.top, s.px(56), shut_down.height()))
    }

    pub(super) fn paint_login_layout(&self, p: &mut Painter<'_>) {
        let (Some(rect), Some(login)) = (self.login_layout_rect(), &self.login) else {
            return;
        };
        let s = login.scale();
        theme::rounded_box(p, rect, s.px(6), theme::raised(), theme::border());
        paint_indicator_label(p, rect, indicator_text(&self.layouts.prefs.layouts, self.layouts.active()), s);
    }
}

/// The layout's short name, bold, centred in `rect`, at the scale `s`.
fn paint_indicator_label(p: &mut Painter<'_>, rect: Rect, label: &str, s: Scale) {
    let size = s.text(13);
    let height = crate::win32::user::face_height(size, true);
    p.utext_sized(rect.left + (rect.width() - glyphs::width_sized(label, true, size)) / 2, rect.top + (rect.height() - height) / 2, label, theme::text(), true, size);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use kbdlayout::{GERMAN, HKL_US, POLISH, UK};

    fn state(list: &[u32], per_window: bool) -> State {
        State { prefs: Prefs { layouts: list.to_vec(), per_window, ..Prefs::default() }, ..State::default() }
    }

    #[test]
    fn cycling_goes_through_the_users_layouts_in_order_and_round() {
        let mut s = state(&[HKL_US, POLISH.hkl(), GERMAN.hkl()], false);
        assert_eq!(s.active(), HKL_US, "the first until told");
        assert!(s.cycle(false));
        assert_eq!(s.take_switch(), Some(Switch { hkl: POLISH.hkl(), back: false, scope: Scope::Everywhere }));
        s.cycle(false);
        s.cycle(false);
        assert_eq!(s.active(), HKL_US, "round");
        s.cycle(true);
        assert_eq!(s.take_switch(), Some(Switch { hkl: GERMAN.hkl(), back: true, scope: Scope::Everywhere }));
        assert_eq!(s.take_switch(), None, "taken once");
        // Per window: the switch is for what has the keyboard.
        let mut s = state(&[HKL_US, POLISH.hkl()], true);
        s.cycle(false);
        assert_eq!(s.take_switch().map(|w| w.scope), Some(Scope::Keyboard));
        // One layout: nothing to switch to.
        let mut s = state(&[HKL_US], false);
        assert!(!s.cycle(false));
        assert!(!s.shown(), "and no indicator");
        // A layout picked that is on already: nothing.
        let mut s = state(&[HKL_US, POLISH.hkl()], false);
        assert!(!s.switch_to(HKL_US, false));
    }

    #[test]
    fn alt_shift_switches_on_release_and_only_alone() {
        let mut c = Chord::default();
        let (alt_shift, ctrl_shift) = (true, false);
        let k = |c: &mut Chord, key: ChordKey, down: bool| c.key(key, down, alt_shift, ctrl_shift);
        // Alt, Shift, let go: one switch, on the release.
        assert!(!k(&mut c, ChordKey::Alt, true));
        assert!(!k(&mut c, ChordKey::Shift, true));
        assert!(!k(&mut c, ChordKey::Shift, true), "a held key repeats");
        assert!(k(&mut c, ChordKey::Shift, false));
        // Alt still held: Shift again switches again.
        assert!(!k(&mut c, ChordKey::Shift, true));
        assert!(k(&mut c, ChordKey::Alt, false), "either key's release");
        assert!(!k(&mut c, ChordKey::Shift, false), "once");
        // Shift first, then Alt: the same.
        k(&mut c, ChordKey::Shift, true);
        k(&mut c, ChordKey::Alt, true);
        assert!(k(&mut c, ChordKey::Alt, false));
        k(&mut c, ChordKey::Shift, false);
        // Alt+Shift+Tab: another key with them, no switch.
        k(&mut c, ChordKey::Alt, true);
        k(&mut c, ChordKey::Shift, true);
        k(&mut c, ChordKey::Other, true);
        k(&mut c, ChordKey::Other, false);
        assert!(!k(&mut c, ChordKey::Shift, false));
        assert!(!k(&mut c, ChordKey::Alt, false));
        // All let go: the next chord works again.
        k(&mut c, ChordKey::Alt, true);
        k(&mut c, ChordKey::Shift, true);
        assert!(k(&mut c, ChordKey::Shift, false));
        k(&mut c, ChordKey::Alt, false);
        // Ctrl+Shift is not on: no switch; Ctrl+Alt+Shift never.
        k(&mut c, ChordKey::Ctrl, true);
        k(&mut c, ChordKey::Shift, true);
        assert!(!k(&mut c, ChordKey::Shift, false));
        k(&mut c, ChordKey::Ctrl, false);
        k(&mut c, ChordKey::Ctrl, true);
        k(&mut c, ChordKey::Alt, true);
        k(&mut c, ChordKey::Shift, true);
        assert!(!k(&mut c, ChordKey::Shift, false));
        k(&mut c, ChordKey::Alt, false);
        k(&mut c, ChordKey::Ctrl, false);
        // A key pressed before the modifiers does not spoil them.
        k(&mut c, ChordKey::Other, true);
        k(&mut c, ChordKey::Alt, true);
        k(&mut c, ChordKey::Shift, true);
        assert!(k(&mut c, ChordKey::Shift, false));
    }

    #[test]
    fn ctrl_shift_switches_when_chosen_and_ctrl_shift_arrow_never() {
        let mut c = Chord::default();
        let k = |c: &mut Chord, key: ChordKey, down: bool| c.key(key, down, false, true);
        k(&mut c, ChordKey::Ctrl, true);
        k(&mut c, ChordKey::Shift, true);
        assert!(k(&mut c, ChordKey::Ctrl, false));
        k(&mut c, ChordKey::Shift, false);
        // Ctrl+Shift+Left: selecting a word.
        k(&mut c, ChordKey::Ctrl, true);
        k(&mut c, ChordKey::Shift, true);
        k(&mut c, ChordKey::Other, true);
        assert!(!k(&mut c, ChordKey::Shift, false));
        assert!(!k(&mut c, ChordKey::Ctrl, false));
        // Alt+Shift is not on now.
        k(&mut c, ChordKey::Alt, true);
        k(&mut c, ChordKey::Shift, true);
        assert!(!k(&mut c, ChordKey::Shift, false));
    }

    #[test]
    fn the_indicator_names_the_language_and_tells_english_layouts_apart() {
        assert_eq!(indicator_text(&[HKL_US, POLISH.hkl()], POLISH.hkl()), "POL");
        assert_eq!(indicator_text(&[HKL_US, POLISH.hkl()], HKL_US), "ENG");
        assert_eq!(indicator_text(&[HKL_US, UK.hkl()], UK.hkl()), "UK");
        assert_eq!(indicator_text(&[HKL_US, UK.hkl(), GERMAN.hkl()], GERMAN.hkl()), "DEU");
        assert_eq!(tip(POLISH.hkl()), "Polish, Polish (Programmers) keyboard\nWin+Space to switch");
    }

    #[test]
    fn the_list_is_edited_but_never_left_empty() {
        let mut p = Prefs::default();
        assert!(p.add(POLISH.hkl()));
        assert!(!p.add(POLISH.hkl()), "once");
        assert!(!p.add(0x0422_0422), "a layout OTW lacks (Ukrainian)");
        assert!(p.add(GERMAN.hkl()));
        assert!(p.shift(GERMAN.hkl(), -1));
        assert_eq!(p.layouts, vec![HKL_US, GERMAN.hkl(), POLISH.hkl()]);
        assert!(!p.shift(HKL_US, -1), "the first stays first");
        assert!(!p.shift(POLISH.hkl(), 1), "the last stays last");
        assert!(p.remove(HKL_US));
        assert!(p.remove(GERMAN.hkl()));
        assert!(!p.remove(POLISH.hkl()), "the last one stays");
        assert_eq!(p.layouts, vec![POLISH.hkl()]);
        assert!(p.others().iter().all(|l| l.hkl() != POLISH.hkl()));
        assert_eq!(p.others().len(), kbdlayout::LAYOUTS.len() - 1);
        assert_eq!(hkls_of(&["00000415".into(), "junk".into(), "00000415".into(), "00000407".into()]), vec![POLISH.hkl(), GERMAN.hkl()]);
    }

    #[test]
    fn win_space_list_sits_in_the_middle_and_grows_with_the_scale() {
        let r = switcher_rect(3, (1024, 768), 30, Scale::NORMAL);
        assert_eq!(r.width(), SWITCHER_W);
        assert_eq!(r.left + r.width() / 2, 512);
        assert_eq!(r.height(), 2 * PAD + 3 * ROW_H);
        let big = switcher_rect(3, (1024, 768), 30, Scale(150));
        assert_eq!(big.width(), SWITCHER_W * 3 / 2);
        assert!(switcher_row(big, 2, Scale(150)).bottom <= big.bottom);
        let small = switcher_rect(3, (300, 400), 30, Scale(200));
        assert!(small.left >= 0 && small.right <= 300);
    }
}
