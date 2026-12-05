//! The Sound page of the Settings window: where sound goes (the sound
//! card, or none), the master volume and mute, and each program playing
//! sound with a volume and mute of its own — the system's mixer
//! (`crate::audio::mixer`) as it is.
//!
//! A click on a slider sets the volume there; the keyboard moves between
//! the rows (Tab), changes the volume (Left and Right by 5 %, Home and
//! End) and mutes (M or Space). Layout and behaviour are plain functions
//! of the page and a mixer; drawing is last.
//!
//! Also the speaker in the taskbar's notification area: its picture
//! follows the master volume (muted, low, loud), the mouse wheel over it
//! changes the volume, a click opens a small panel with a slider (and the
//! way to this page). The master volume and mute are kept in the registry
//! (`SAVED`) whenever they change and set again when the desktop starts,
//! so a restart keeps them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icons::{self, Builtin};
use super::{bytes, fit, Key, Mods, Shell, TRAY_SLOT};
use crate::audio::mixer::{self, Mixer};
use crate::win32::gfx::Rect;
use crate::win32::registry;
use crate::win32::theme;
use crate::win32::user::{text_width, Painter};

const ROW: i32 = 40;
const SLIDER_W: i32 = 240;
const SLIDER_H: i32 = 16;
const MUTE_W: i32 = 64;

/// What a click or key asks the shell to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
}

/// A row of the page: the master volume, or a program's streams.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// None for the master volume; the process's id otherwise.
    pub owner: Option<u32>,
    pub label: String,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}

/// The rows a mixer has: the master volume, then each process with
/// streams (in the order they opened).
pub fn rows(mixer: &Mixer) -> Vec<Row> {
    let mut rows = vec![Row { owner: None, label: "Master volume".into(), volume: mixer.volume, muted: mixer.muted, playing: mixer.active() }];
    for stream in mixer.streams() {
        match rows.iter_mut().find(|r| r.owner == Some(stream.owner)) {
            Some(row) => row.playing |= stream.playing,
            None => rows.push(Row {
                owner: Some(stream.owner),
                label: stream.name.clone(),
                volume: stream.volume,
                muted: stream.muted,
                playing: stream.playing,
            }),
        }
    }
    rows
}

/// Set a row's volume (and mute) in the mixer: the master's, or every
/// stream of the process.
pub fn set(mixer: &mut Mixer, owner: Option<u32>, volume: f32, muted: bool) {
    let volume = volume.clamp(0.0, 1.0);
    match owner {
        None => mixer.set_master(volume, muted),
        Some(owner) => {
            let ids: Vec<u32> = mixer.streams().iter().filter(|s| s.owner == owner).map(|s| s.id).collect();
            for id in ids {
                if let Some(stream) = mixer.stream_mut(id) {
                    stream.volume = [volume; 2];
                    stream.muted = muted;
                }
            }
        }
    }
}

/// The volume a slider gives at `x`.
pub fn level_at(slider: Rect, x: i32) -> f32 {
    ((x - slider.left) as f32 / (slider.width() - 1).max(1) as f32).clamp(0.0, 1.0)
}

/// "75 %".
pub fn percent(volume: f32) -> String {
    format!("{} %", (volume * 100.0 + 0.5) as u32)
}

pub struct Page {
    pub rect: Rect,
    /// The row with the keyboard.
    pub focus: usize,
}

impl Page {
    pub fn new(rect: Rect) -> Self {
        Self { rect, focus: 0 }
    }

    /// Where row `index` is.
    fn row_top(&self, index: usize) -> i32 {
        let first = self.rect.top + 14 + 78;
        if index == 0 {
            first
        } else {
            // The programs under a heading of their own.
            first + ROW + 30 + (index as i32 - 1) * ROW
        }
    }

    pub fn slider_rect(&self, index: usize) -> Rect {
        let left = self.rect.left + 18 + 150;
        Rect::sized(left, self.row_top(index) + 2, SLIDER_W.min(self.rect.right - left - MUTE_W - 70).max(60), SLIDER_H)
    }

    pub fn mute_rect(&self, index: usize) -> Rect {
        let slider = self.slider_rect(index);
        Rect::sized(slider.right + 60, slider.top - 2, MUTE_W, SLIDER_H + 4)
    }

    /// A click, with `mixer` as it is.
    pub fn click_in(&mut self, mixer: &mut Mixer, x: i32, y: i32) -> Outcome {
        let rows = rows(mixer);
        for (index, row) in rows.iter().enumerate() {
            let slider = self.slider_rect(index);
            let grab = Rect::new(slider.left - 4, slider.top - 4, slider.right + 4, slider.bottom + 4);
            if grab.contains(x, y) {
                self.focus = index;
                set(mixer, row.owner, level_at(slider, x), row.muted);
                return Outcome::Redraw;
            }
            if self.mute_rect(index).contains(x, y) {
                self.focus = index;
                set(mixer, row.owner, row.volume, !row.muted);
                return Outcome::Redraw;
            }
        }
        Outcome::Nothing
    }

    /// A key, with `mixer` as it is. Up and Down are left to the window
    /// (they go through the sections).
    pub fn key_in(&mut self, mixer: &mut Mixer, key: Key, mods: Mods) -> Outcome {
        let rows = rows(mixer);
        self.focus = self.focus.min(rows.len() - 1);
        let row = &rows[self.focus];
        let step = |delta: f32| row.volume + delta;
        match key {
            Key::Tab => {
                let count = rows.len();
                self.focus = if mods.shift { (self.focus + count - 1) % count } else { (self.focus + 1) % count };
                Outcome::Redraw
            }
            Key::Left | Key::Right => {
                let volume = step(if key == Key::Left { -0.05 } else { 0.05 });
                set(mixer, row.owner, volume, row.muted);
                Outcome::Redraw
            }
            Key::Home | Key::End => {
                set(mixer, row.owner, if key == Key::Home { 0.0 } else { 1.0 }, row.muted);
                Outcome::Redraw
            }
            Key::Char('m' | 'M' | ' ') => {
                set(mixer, row.owner, row.volume, !row.muted);
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        mixer::with(|m| self.click_in(m, x, y))
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        mixer::with(|m| self.key_in(m, key, mods))
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let (rows, output) = mixer::with(|m| (rows(m), m.hardware().map(str::to_owned)));
        let r = self.rect;
        p.fill(r, theme::SURFACE);
        let (left, top) = (r.left + 18, r.top + 14);
        p.text(left, top, b"Sound", theme::TEXT, true);
        p.text(left, top + 18, &fit("How loud the computer and each program play.", r.right - 18 - left), theme::TEXT_DIM, false);
        let output = match output {
            Some(card) => format!("Output: speakers on the {card} sound card"),
            None => "Output: no sound card this computer drives (sound plays silently)".to_owned(),
        };
        p.text(left, top + 44, &fit(&output, r.right - 18 - left), theme::TEXT, false);
        for (index, row) in rows.iter().enumerate() {
            if index == 1 {
                p.text(left, self.row_top(1) - 26, b"Programs", theme::TEXT, true);
            }
            let y = self.row_top(index);
            if y + ROW > r.bottom {
                break;
            }
            let color = if row.playing { theme::TEXT } else { theme::TEXT_DIM };
            p.text(left, y + 2, &fit(&row.label, 140), color, index == self.focus);
            let slider = self.slider_rect(index);
            paint_slider(p, slider, row.volume, row.muted, index == self.focus);
            p.text(slider.right + 10, y + 2, &bytes(&percent(row.volume)), theme::TEXT_DIM, false);
            let mute = self.mute_rect(index);
            theme::rounded_box(p, mute, 4, if row.muted { theme::ACCENT_STRONG } else { theme::RAISED }, theme::BORDER);
            let label: &[u8] = if row.muted { b"Muted" } else { b"Mute" };
            p.text(mute.left + (mute.width() - text_width(label)) / 2, mute.top + (mute.height() - 13) / 2, label, theme::TEXT, false);
        }
        if rows.len() == 1 {
            p.text(left, self.row_top(1), b"No program is playing sound.", theme::TEXT_DIM, false);
        }
    }
}

/// A slider: a track, filled to the level, and a knob.
fn paint_slider(p: &mut Painter<'_>, rect: Rect, level: f32, muted: bool, focused: bool) {
    let track = Rect::new(rect.left, rect.top + rect.height() / 2 - 2, rect.right, rect.top + rect.height() / 2 + 2);
    theme::rounded(p, track, 2, theme::SCROLL_TRACK);
    let at = rect.left + (level * (rect.width() - 1) as f32) as i32;
    let filled = Rect::new(track.left, track.top, at.max(track.left + 1), track.bottom);
    theme::rounded(p, filled, 2, if muted { theme::TEXT_DISABLED } else { theme::ACCENT });
    let knob = Rect::sized(at - 5, rect.top, 10, rect.height());
    theme::rounded_box(p, knob, 4, theme::TEXT, if focused { theme::ACCENT } else { theme::BORDER });
}

// ── Kept across restarts ─────────────────────────────────────────────────

/// Where the master volume (`MasterVolume`, percent) and mute (`Muted`)
/// are kept.
pub const SAVED: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW\\Audio";
const REG_DWORD: u32 = 4;

fn dword(value: &str) -> Option<u32> {
    let (_, data) = registry::query(SAVED, value)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

/// The master volume and mute last kept, if they ever were.
pub fn saved() -> Option<(f32, bool)> {
    let volume = dword("MasterVolume")?.min(100) as f32 / 100.0;
    Some((volume, dword("Muted").unwrap_or(0) != 0))
}

/// Keep the master volume and mute (written to drive C: at once).
pub fn save(volume: f32, muted: bool) {
    let percent = (volume.clamp(0.0, 1.0) * 100.0 + 0.5) as u32;
    registry::set(SAVED, "MasterVolume", REG_DWORD, &percent.to_le_bytes());
    registry::set(SAVED, "Muted", REG_DWORD, &u32::from(muted).to_le_bytes());
    registry::flush();
}

/// Set the mixer's master volume and mute to what was kept: whether
/// anything was.
pub fn restore_in(mixer: &mut Mixer) -> bool {
    match saved() {
        Some((volume, muted)) => {
            mixer.set_master(volume, muted);
            true
        }
        None => false,
    }
}

/// How long the volume stays still before it is kept (a turn of the wheel
/// is many changes, each of which would write the registry).
pub const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// What keeping the volume remembers: the mixer's master-volume
/// generation last kept, and since when it has been different.
#[derive(Clone, Copy, Debug, Default)]
pub struct Saver {
    pub generation: u32,
    pub changed: Option<std::time::Instant>,
}

impl Saver {
    /// Starting from the mixer as it is now (nothing to keep).
    pub fn now(mixer: &Mixer) -> Self {
        Self { generation: mixer.generation, changed: None }
    }

    /// Keep the volume once it has stayed still for `SAVE_AFTER`: what was
    /// kept, if anything.
    pub fn tick(&mut self, mixer: &Mixer, now: std::time::Instant) -> Option<(f32, bool)> {
        if mixer.generation == self.generation {
            self.changed = None;
            return None;
        }
        let since = *self.changed.get_or_insert(now);
        if now.duration_since(since) < SAVE_AFTER {
            return None;
        }
        self.generation = mixer.generation;
        self.changed = None;
        save(mixer.volume, mixer.muted);
        Some((mixer.volume, mixer.muted))
    }
}

// ── The speaker in the notification area ──────────────────────────────

/// The hover target of the speaker (`Shell::hover_target`).
pub const TRAY_HOVER: usize = usize::MAX - 17;

/// The volume a notch of the mouse wheel moves (as Windows' flyout does).
pub const WHEEL_STEP: f32 = 0.02;

/// The speaker's picture for a master volume.
pub fn tray_icon(volume: f32, muted: bool) -> Builtin {
    if muted || volume <= 0.0 {
        Builtin::SpeakerMuted
    } else if volume < 0.5 {
        Builtin::SpeakerLow
    } else {
        Builtin::Speaker
    }
}

/// Its tooltip.
pub fn tray_tip(volume: f32, muted: bool) -> String {
    if muted {
        "Speakers: muted".to_owned()
    } else {
        format!("Speakers: {}", percent(volume))
    }
}

/// The wheel turned `lines` notches (up: louder): the master volume moves
/// by `WHEEL_STEP` a notch (to whole percents), and is no longer muted.
pub fn wheel_in(mixer: &mut Mixer, lines: i32) {
    let volume = (mixer.volume + lines as f32 * WHEEL_STEP).clamp(0.0, 1.0);
    mixer.set_master((volume * 100.0).round() / 100.0, false);
}

/// What a press in the volume panel asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyoutOutcome {
    Nothing,
    Redraw,
    /// The Sound page.
    OpenSettings,
}

/// The small panel over the speaker: mute, a slider for the master
/// volume, and a link to the Sound page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flyout {
    pub rect: Rect,
    /// The slider's knob is held.
    pub dragging: bool,
}

const FLYOUT_W: i32 = 300;
const FLYOUT_H: i32 = 84;

impl Flyout {
    /// Over the speaker's icon `icon`, inside the screen, above the
    /// taskbar.
    pub fn over(icon: Rect, screen: (i32, i32)) -> Self {
        let left = (icon.left + icon.width() / 2 - FLYOUT_W / 2).clamp(4, (screen.0 - FLYOUT_W - 4).max(4));
        let top = screen.1 - super::TASKBAR_HEIGHT - FLYOUT_H - 6;
        Self { rect: Rect::sized(left, top, FLYOUT_W, FLYOUT_H), dragging: false }
    }

    /// The speaker button that mutes.
    pub fn mute_rect(&self) -> Rect {
        Rect::sized(self.rect.left + 12, self.rect.top + 12, 28, 28)
    }

    pub fn slider_rect(&self) -> Rect {
        Rect::sized(self.rect.left + 52, self.rect.top + 18, self.rect.width() - 52 - 64, SLIDER_H)
    }

    /// "Sound settings".
    pub fn settings_rect(&self) -> Rect {
        Rect::sized(self.rect.left + 12, self.rect.bottom - 30, text_width(b"Sound settings") + 8, 20)
    }

    /// A press of the left button at (x, y), with `mixer` as it is.
    pub fn press_in(&mut self, mixer: &mut Mixer, x: i32, y: i32) -> FlyoutOutcome {
        let slider = self.slider_rect();
        let grab = Rect::new(slider.left - 6, slider.top - 6, slider.right + 6, slider.bottom + 6);
        if grab.contains(x, y) {
            self.dragging = true;
            mixer.set_master(level_at(slider, x), mixer.muted);
            return FlyoutOutcome::Redraw;
        }
        if self.mute_rect().contains(x, y) {
            mixer.set_master(mixer.volume, !mixer.muted);
            return FlyoutOutcome::Redraw;
        }
        if self.settings_rect().contains(x, y) {
            return FlyoutOutcome::OpenSettings;
        }
        FlyoutOutcome::Nothing
    }

    /// The pointer moved to `x` with the knob held: whether it was.
    pub fn drag_in(&mut self, mixer: &mut Mixer, x: i32) -> bool {
        if !self.dragging {
            return false;
        }
        mixer.set_master(level_at(self.slider_rect(), x), mixer.muted);
        true
    }

    pub fn paint(&self, p: &mut Painter<'_>, volume: f32, muted: bool) {
        let r = self.rect;
        theme::rounded_box(p, r, 6, theme::RAISED, theme::BORDER);
        let mute = self.mute_rect();
        theme::rounded(p, mute, 4, if muted { theme::ACCENT_STRONG } else { theme::SURFACE });
        icons::draw(p, &icons::builtin(tray_icon(volume, muted)), mute.left + 6, mute.top + 6, 16, false);
        let slider = self.slider_rect();
        paint_slider(p, slider, volume, muted, self.dragging);
        let label = if muted { "Muted".to_owned() } else { percent(volume) };
        p.text(slider.right + 12, slider.top + (slider.height() - 13) / 2, &bytes(&label), theme::TEXT, true);
        let link = self.settings_rect();
        p.text(link.left + 4, link.top + 3, b"Sound settings", theme::ACCENT, false);
    }
}

impl Shell {
    /// Whether the speaker shows (on the desktop, not at the log-on screen).
    pub(super) fn speaker_icon(&self) -> bool {
        self.login.is_none()
    }

    /// The speaker, after the update, network and Bluetooth icons.
    pub(super) fn speaker_icon_rect(&self) -> Option<Rect> {
        if !self.speaker_icon() {
            return None;
        }
        let tray = self.tray_rect();
        let slot = i32::from(self.update_icon_rect().is_some()) + i32::from(self.network_icon_rect().is_some()) + i32::from(self.bluetooth_icon_rect().is_some());
        Some(Rect::sized(tray.left + 6 + slot * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16))
    }

    pub(super) fn paint_speaker_icon(&self, p: &mut Painter<'_>) {
        if let Some(rect) = self.speaker_icon_rect() {
            let (volume, muted) = mixer::with(|m| (m.volume, m.muted));
            icons::draw(p, &icons::builtin(tray_icon(volume, muted)), rect.left, rect.top, 16, false);
        }
    }

    /// The volume panel, over everything else on the screen.
    pub(super) fn paint_volume_flyout(&self, p: &mut Painter<'_>) {
        if let Some(flyout) = &self.volume_flyout {
            let (volume, muted) = mixer::with(|m| (m.volume, m.muted));
            flyout.paint(p, volume, muted);
        }
    }

    /// A click on the speaker: the left button opens (or closes) the
    /// volume panel, the right one the Sound page.
    pub(super) fn speaker_click(&mut self, left: bool) {
        if !left {
            self.volume_flyout = None;
            self.open_settings(super::settings::Section::Sound);
            return;
        }
        if self.volume_flyout.take().is_none() {
            let Some(icon) = self.speaker_icon_rect() else { return };
            self.volume_flyout = Some(Flyout::over(icon, self.screen));
        }
    }

    /// A press while the volume panel is open: whether it was in the panel
    /// (a press elsewhere closes it, and goes on to what is there).
    pub(super) fn volume_flyout_down(&mut self, x: i32, y: i32, left: bool) -> bool {
        let Some(flyout) = self.volume_flyout.as_mut() else { return false };
        if !flyout.rect.contains(x, y) {
            // On the speaker itself, its click closes the panel.
            if !self.speaker_icon_rect().is_some_and(|r| r.contains(x, y)) {
                self.volume_flyout = None;
            }
            return false;
        }
        if left && mixer::with(|m| flyout.press_in(m, x, y)) == FlyoutOutcome::OpenSettings {
            self.volume_flyout = None;
            self.open_settings(super::settings::Section::Sound);
        }
        true
    }

    /// The pointer moved with the panel's knob held: whether it was.
    pub(super) fn volume_flyout_drag(&mut self, x: i32) -> bool {
        match self.volume_flyout.as_mut() {
            Some(flyout) => mixer::with(|m| flyout.drag_in(m, x)),
            None => false,
        }
    }

    /// The button let go: the knob too.
    pub(super) fn volume_flyout_up(&mut self) -> bool {
        self.volume_flyout.as_mut().is_some_and(|f| std::mem::take(&mut f.dragging))
    }

    /// The wheel over the speaker or its panel: the master volume.
    pub(super) fn speaker_wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        let over_icon = self.speaker_icon_rect().is_some_and(|r| r.contains(x, y));
        let over_flyout = self.volume_flyout.as_ref().is_some_and(|f| f.rect.contains(x, y));
        if !over_icon && !over_flyout {
            return false;
        }
        mixer::with(|m| wheel_in(m, lines));
        true
    }

    /// Keep the master volume once it has stayed still a moment (whatever
    /// changed it: the panel, the wheel, the Sound page, a program's
    /// `IAudioEndpointVolume`).
    pub(super) fn keep_volume(&mut self, now: std::time::Instant) -> Option<(f32, bool)> {
        let mut saver = self.volume_saver;
        let kept = mixer::with(|m| saver.tick(m, now));
        self.volume_saver = saver;
        kept
    }

    /// At start: the master volume and mute kept before the restart.
    pub(super) fn restore_volume(&mut self) {
        self.volume_saver = mixer::with(|m| {
            restore_in(m);
            Saver::now(m)
        });
    }
}

impl Shell {
    /// The Sound page, made when first shown (it reads the mixer as it
    /// paints).
    pub(super) fn show_sound(&mut self) {
        if let Some(window) = self.settings.as_mut() {
            if window.sound.is_none() {
                window.sound = Some(Page::new(window.content_rect()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        Page::new(Rect::sized(200, 30, 640, 520))
    }

    #[test]
    fn the_master_volume_comes_first_then_each_program_once() {
        let mut mixer = Mixer::new();
        let a = mixer.open(7, 48_000, "firefox.exe");
        mixer.open(7, 44_100, "firefox.exe");
        mixer.open(9, 22_050, "SOL.EXE");
        mixer.write(a, &[[0.0; 2]]);
        mixer.set_running(a, true);
        let rows = rows(&mixer);
        assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["Master volume", "firefox.exe", "SOL.EXE"]);
        assert!(rows[1].playing && !rows[2].playing);
    }

    #[test]
    fn a_click_on_a_slider_sets_the_volume_there() {
        let mut mixer = Mixer::new();
        let mut page = page();
        let slider = page.slider_rect(0);
        assert_eq!(page.click_in(&mut mixer, slider.left + (slider.width() - 1) / 4, slider.top + 5), Outcome::Redraw);
        assert!((mixer.volume - 0.25).abs() < 0.01, "{}", mixer.volume);
        // A program's slider sets every stream of it.
        let a = mixer.open(7, 48_000, "a");
        let b = mixer.open(7, 48_000, "a");
        let slider = page.slider_rect(1);
        page.click_in(&mut mixer, slider.right - 1, slider.top);
        assert_eq!(mixer.stream(a).unwrap().volume, [1.0; 2]);
        assert_eq!(mixer.stream(b).unwrap().volume, [1.0; 2]);
        assert_eq!(page.focus, 1);
        // Mute, and back.
        let mute = page.mute_rect(0);
        page.click_in(&mut mixer, mute.left + 2, mute.top + 2);
        assert!(mixer.muted);
        page.click_in(&mut mixer, mute.left + 2, mute.top + 2);
        assert!(!mixer.muted);
        assert_eq!(page.click_in(&mut mixer, page.rect.left + 2, page.rect.top + 2), Outcome::Nothing);
    }

    #[test]
    fn the_keyboard_moves_between_rows_and_changes_the_volume() {
        let mut mixer = Mixer::new();
        let a = mixer.open(3, 48_000, "a");
        let mut page = page();
        page.key_in(&mut mixer, Key::Left, Mods::default());
        assert!((mixer.volume - 0.95).abs() < 1e-6);
        page.key_in(&mut mixer, Key::Right, Mods::default());
        page.key_in(&mut mixer, Key::Right, Mods::default());
        assert_eq!(mixer.volume, 1.0, "no further than full");
        page.key_in(&mut mixer, Key::Tab, Mods::default());
        page.key_in(&mut mixer, Key::Home, Mods::default());
        assert_eq!(mixer.stream(a).unwrap().volume, [0.0; 2]);
        page.key_in(&mut mixer, Key::Char('m'), Mods::default());
        assert!(mixer.stream(a).unwrap().muted);
        page.key_in(&mut mixer, Key::Tab, Mods::default());
        assert_eq!(page.focus, 0, "round to the master volume");
        assert_eq!(page.key_in(&mut mixer, Key::Up, Mods::default()), Outcome::Nothing);
        // The program goes: the focus stays on a row there is.
        page.focus = 1;
        mixer.close(a);
        page.key_in(&mut mixer, Key::End, Mods::default());
        assert_eq!(page.focus, 0);
    }

    #[test]
    fn the_speaker_shows_the_volume() {
        assert_eq!(tray_icon(1.0, false), Builtin::Speaker);
        assert_eq!(tray_icon(0.5, false), Builtin::Speaker);
        assert_eq!(tray_icon(0.3, false), Builtin::SpeakerLow);
        assert_eq!(tray_icon(0.0, false), Builtin::SpeakerMuted);
        assert_eq!(tray_icon(0.8, true), Builtin::SpeakerMuted);
        assert_eq!(tray_tip(0.42, false), "Speakers: 42 %");
        assert_eq!(tray_tip(0.42, true), "Speakers: muted");
    }

    #[test]
    fn the_wheel_moves_the_volume_two_percent_a_notch_and_unmutes() {
        let mut mixer = Mixer::new();
        wheel_in(&mut mixer, -3);
        assert_eq!(mixer.volume, 0.94);
        mixer.set_master(0.5, true);
        wheel_in(&mut mixer, 1);
        assert_eq!((mixer.volume, mixer.muted), (0.52, false));
        wheel_in(&mut mixer, 100);
        assert_eq!(mixer.volume, 1.0, "no further than full");
        wheel_in(&mut mixer, -100);
        assert_eq!(mixer.volume, 0.0);
        let generation = mixer.generation;
        wheel_in(&mut mixer, 1);
        assert_ne!(mixer.generation, generation, "a change the saver sees");
    }

    #[test]
    fn the_panel_sets_mutes_and_leads_to_the_sound_page() {
        let mut mixer = Mixer::new();
        let icon = Rect::sized(900, 680, 16, 16);
        let mut flyout = Flyout::over(icon, (1024, 720));
        // Above the taskbar, inside the screen.
        assert!(flyout.rect.bottom <= 720 - super::super::TASKBAR_HEIGHT && flyout.rect.right <= 1024);
        let slider = flyout.slider_rect();
        assert_eq!(flyout.press_in(&mut mixer, slider.left + (slider.width() - 1) / 4, slider.top + 4), FlyoutOutcome::Redraw);
        assert!((mixer.volume - 0.25).abs() < 0.01, "{}", mixer.volume);
        // Dragged to the right end, and let go.
        assert!(flyout.drag_in(&mut mixer, slider.right + 40));
        assert_eq!(mixer.volume, 1.0);
        flyout.dragging = false;
        assert!(!flyout.drag_in(&mut mixer, slider.left));
        assert_eq!(mixer.volume, 1.0);
        let mute = flyout.mute_rect();
        flyout.press_in(&mut mixer, mute.left + 2, mute.top + 2);
        assert!(mixer.muted);
        flyout.press_in(&mut mixer, mute.left + 2, mute.top + 2);
        assert!(!mixer.muted);
        let link = flyout.settings_rect();
        assert_eq!(flyout.press_in(&mut mixer, link.left + 2, link.top + 2), FlyoutOutcome::OpenSettings);
        assert_eq!(flyout.press_in(&mut mixer, flyout.rect.right - 2, flyout.rect.bottom - 2), FlyoutOutcome::Nothing);
    }

    #[test]
    fn percentages() {
        assert_eq!(percent(0.754), "75 %");
        assert_eq!(percent(1.0), "100 %");
        assert_eq!(level_at(Rect::sized(10, 0, 101, 10), 60), 0.5);
        assert_eq!(level_at(Rect::sized(10, 0, 101, 10), -5), 0.0);
    }
}
