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
//! changes the volume, a click opens the quick settings (`quick`), with
//! the volume's slider and the way to this page. The master volume and mute are kept in the registry
//! (`SAVED`) whenever they change and set again when the desktop starts,
//! so a restart keeps them.
//!
//! Where sound plays (#501): each output keeps a volume and mute of its
//! own, and the one the user chose, whether headphones take the sound
//! when plugged in, and the microphone's level and mute are kept the
//! same way. A microphone shows in the notification area while a program
//! records (naming it) or while the microphone is muted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::icons::{self, Builtin};
use super::{fit, Key, Mods, Shell, TRAY_SLOT};
use crate::audio::mixer::{self, Mixer};
use crate::win32::gfx::Rect;
use crate::win32::registry;
use crate::win32::theme;
use crate::win32::user::Painter;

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
        let (rows, output, current) = mixer::with(|m| (rows(m), m.hardware().map(str::to_owned), m.outputs.current().map(|o| o.label())));
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (r.left + 18, r.top + 14);
        p.utext(left, top, "Sound", theme::text(), true);
        p.utext(left, top + 18, &fit("How loud the computer and each program play.", r.right - 18 - left), theme::text_dim(), false);
        let output = match (current, output) {
            (Some(label), _) => format!("Output: {label}"),
            (None, Some(card)) => format!("Output: speakers on the {card} sound card"),
            (None, None) => "Output: no sound card this computer drives (sound plays silently)".to_owned(),
        };
        p.utext(left, top + 44, &fit(&output, r.right - 18 - left), theme::text(), false);
        for (index, row) in rows.iter().enumerate() {
            if index == 1 {
                p.utext(left, self.row_top(1) - 26, "Programs", theme::text(), true);
            }
            let y = self.row_top(index);
            if y + ROW > r.bottom {
                break;
            }
            let color = if row.playing { theme::text() } else { theme::text_dim() };
            p.utext(left, y + 2, &fit(&row.label, 140), color, index == self.focus);
            let slider = self.slider_rect(index);
            paint_slider(p, slider, row.volume, row.muted, index == self.focus);
            p.utext(slider.right + 10, y + 2, &percent(row.volume), theme::text_dim(), false);
            let mute = self.mute_rect(index);
            theme::rounded_box(p, mute, 4, if row.muted { theme::accent_strong() } else { theme::raised() }, theme::border());
            let label = if row.muted { "Muted" } else { "Mute" };
            p.utext(mute.left + (mute.width() - glyphs::width(label)) / 2, mute.top + (mute.height() - 13) / 2, label, theme::text(), false);
        }
        if rows.len() == 1 {
            p.utext(left, self.row_top(1), "No program is playing sound.", theme::text_dim(), false);
        }
    }
}

/// A slider: a track, filled to the level, and a knob.
fn paint_slider(p: &mut Painter<'_>, rect: Rect, level: f32, muted: bool, focused: bool) {
    let track = Rect::new(rect.left, rect.top + rect.height() / 2 - 2, rect.right, rect.top + rect.height() / 2 + 2);
    theme::rounded(p, track, 2, theme::scroll_track());
    let at = rect.left + (level * (rect.width() - 1) as f32) as i32;
    let filled = Rect::new(track.left, track.top, at.max(track.left + 1), track.bottom);
    theme::rounded(p, filled, 2, if muted { theme::text_disabled() } else { theme::accent() });
    let knob = Rect::sized(at - 5, rect.top, 10, rect.height());
    theme::rounded_box(p, knob, 4, theme::text(), if focused { theme::accent() } else { theme::border() });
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

/// Where each output's volume and mute are kept (#501): a DWORD each,
/// named by the output's id, the percent in the low word and the mute in
/// bit 16; and beside them the output the user chose (`Chosen`).
pub const OUTPUTS: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW\\Audio\\Outputs";

/// A level as kept: the percent, and the mute in bit 16.
pub fn level_word(volume: f32, muted: bool) -> u32 {
    (volume.clamp(0.0, 1.0) * 100.0 + 0.5) as u32 | u32::from(muted) << 16
}

pub fn word_level(word: u32) -> (f32, bool) {
    ((word & 0xFFFF).min(100) as f32 / 100.0, word & 1 << 16 != 0)
}

/// Each output's level, the output chosen, whether headphones take the
/// sound, and the microphone's level, as kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub levels: Vec<(String, f32, bool)>,
    pub chosen: Option<String>,
    pub auto_switch: Option<bool>,
    pub mic: Option<(f32, bool)>,
}

/// What was kept of the outputs and the microphone.
pub fn kept() -> Kept {
    let levels = registry::values(OUTPUTS)
        .into_iter()
        .filter(|(name, kind, _)| *kind == REG_DWORD && !name.eq_ignore_ascii_case("Chosen"))
        .filter_map(|(name, _, data)| {
            let word = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
            let (volume, muted) = word_level(word);
            Some((name, volume, muted))
        })
        .collect();
    let chosen = registry::query(OUTPUTS, "Chosen").map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').to_owned()).filter(|c| !c.is_empty());
    let auto_switch = dword("SwitchToHeadphones").map(|v| v != 0);
    let mic = dword("Microphone").map(word_level);
    Kept { levels, chosen, auto_switch, mic }
}

/// Keep every output's level, the one chosen, the headphones' rule and
/// the microphone's level (written to drive C: at once).
pub fn save_outputs(mixer: &Mixer, mic: (f32, bool)) {
    for (id, (volume, muted)) in mixer.outputs.levels() {
        registry::set(OUTPUTS, id, REG_DWORD, &level_word(*volume, *muted).to_le_bytes());
    }
    if let Some(chosen) = mixer.outputs.preferred() {
        registry::set_string(OUTPUTS, "Chosen", chosen.as_bytes());
    }
    registry::set(SAVED, "SwitchToHeadphones", REG_DWORD, &u32::from(mixer.outputs.auto_switch).to_le_bytes());
    registry::set(SAVED, "Microphone", REG_DWORD, &level_word(mic.0, mic.1).to_le_bytes());
    registry::flush();
}

/// Set the mixer to what was kept: whether anything was. (The
/// microphone's level is the recorder's: `Kept::mic`.) The master volume first (kept before outputs were), then each
/// output's own, which win.
pub fn restore_in(mixer: &mut Mixer) -> bool {
    let master = saved();
    if let Some((volume, muted)) = master {
        mixer.set_master(volume, muted);
    }
    let kept = kept();
    if let Some(on) = kept.auto_switch {
        mixer.outputs.auto_switch = on;
    }
    if !kept.levels.is_empty() || kept.chosen.is_some() {
        mixer.restore_outputs(&kept.levels, kept.chosen.as_deref());
    }
    master.is_some() || !kept.levels.is_empty()
}

/// How long the volume stays still before it is kept (a turn of the wheel
/// is many changes, each of which would write the registry).
pub const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// What keeping the volume remembers: the mixer's master-volume
/// generation (and the recorder's) last kept, and since when it has been
/// different.
#[derive(Clone, Copy, Debug, Default)]
pub struct Saver {
    pub generation: u32,
    pub mic_generation: u32,
    pub changed: Option<std::time::Instant>,
}

impl Saver {
    /// Starting from the mixer and the recorder (its generation) as they
    /// are now (nothing to keep).
    pub fn now(mixer: &Mixer, mic_generation: u32) -> Self {
        Self { generation: mixer.generation, mic_generation, changed: None }
    }

    /// Keep the volume once it has stayed still for `SAVE_AFTER`: what was
    /// kept, if anything. (Each output's level, the output chosen and the
    /// microphone's level with it.)
    /// `mic`: the recorder's generation, level and mute (read before the
    /// mixer is: the two are never held at once).
    pub fn tick(&mut self, mixer: &Mixer, mic: (u32, f32, bool), now: std::time::Instant) -> Option<(f32, bool)> {
        let (mic_generation, mic) = (mic.0, (mic.1, mic.2));
        if mixer.generation == self.generation && mic_generation == self.mic_generation {
            self.changed = None;
            return None;
        }
        let since = *self.changed.get_or_insert(now);
        if now.duration_since(since) < SAVE_AFTER {
            return None;
        }
        self.generation = mixer.generation;
        self.mic_generation = mic_generation;
        self.changed = None;
        save(mixer.volume, mixer.muted);
        save_outputs(mixer, mic);
        Some((mixer.volume, mixer.muted))
    }
}

// ── The speaker in the notification area ──────────────────────────────

/// The hover target of the speaker (`Shell::hover_target`).
pub const TRAY_HOVER: usize = usize::MAX - 17;

/// The volume a notch of the mouse wheel moves (as Windows' flyout does).
pub const WHEEL_STEP: f32 = 0.02;

/// The microphone's hover target (`Shell::hover_target`).
pub const MIC_HOVER: usize = usize::MAX - 30;

/// The microphone as the notification area shows it: whether a card
/// records (there is a microphone to mute), its mute, and who records.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mic {
    pub present: bool,
    pub muted: bool,
    pub recording: Vec<(u32, String)>,
}

impl Mic {
    /// The microphone now.
    pub fn now() -> Self {
        crate::audio::input::with(|r| Mic { present: r.hardware().is_some(), muted: r.muted, recording: r.recording() })
    }

    /// Whether its icon shows: while a program records, or while the
    /// microphone is muted.
    pub fn shown(&self) -> bool {
        !self.recording.is_empty() || (self.present && self.muted)
    }

    /// Its picture: struck through while muted.
    pub fn icon(&self) -> Builtin {
        if self.muted {
            Builtin::MicrophoneMuted
        } else {
            Builtin::Microphone
        }
    }

    /// Its tip: who is using it, and that it is muted.
    pub fn tip(&self) -> String {
        let using = super::quick::recording_words(&self.recording);
        match (using, self.muted) {
            (Some(using), true) => format!("{using}\nMicrophone muted"),
            (Some(using), false) => using,
            (None, _) => "Microphone muted".to_owned(),
        }
    }
}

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
        let slot = self.chevron_slots() + i32::from(self.update_icon_rect().is_some()) + i32::from(self.network_icon_rect().is_some()) + i32::from(self.bluetooth_icon_rect().is_some());
        Some(Rect::sized(tray.left + 6 + slot * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16))
    }

    pub(super) fn paint_speaker_icon(&self, p: &mut Painter<'_>) {
        if let Some(rect) = self.speaker_icon_rect() {
            let (volume, muted) = mixer::with(|m| (m.volume, m.muted));
            icons::draw(p, &icons::builtin(tray_icon(volume, muted)), rect.left, rect.top, 16, false);
        }
    }

    /// Whether the microphone shows (on the desktop, while used or muted).
    pub(super) fn microphone_icon(&self) -> bool {
        self.login.is_none() && self.mic_seen.shown()
    }

    /// The microphone, after the speaker.
    pub(super) fn microphone_icon_rect(&self) -> Option<Rect> {
        if !self.microphone_icon() {
            return None;
        }
        let speaker = self.speaker_icon_rect()?;
        Some(Rect::sized(speaker.left + TRAY_SLOT, speaker.top, 16, 16))
    }

    pub(super) fn paint_microphone_icon(&self, p: &mut Painter<'_>) {
        if let Some(rect) = self.microphone_icon_rect() {
            icons::draw(p, &icons::builtin(self.mic_seen.icon()), rect.left, rect.top, 16, false);
        }
    }

    /// Look at the microphone: whether its icon changed (shows, goes,
    /// muted, someone else records).
    pub(super) fn tick_microphone(&mut self) -> bool {
        let now = Mic::now();
        if now == self.mic_seen {
            return false;
        }
        self.mic_seen = now;
        // The panel about it, if open, follows.
        self.refresh_panel();
        true
    }

    /// The wheel over the speaker or its panel: the master volume.
    pub(super) fn speaker_wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        let over_icon = self.speaker_icon_rect().is_some_and(|r| r.contains(x, y));
        let over_panel = self.quick.as_ref().is_some_and(|q| q.over_volume(x, y));
        if !over_icon && !over_panel {
            return false;
        }
        mixer::with(|m| wheel_in(m, lines));
        self.refresh_panel();
        true
    }

    /// Keep the master volume once it has stayed still a moment (whatever
    /// changed it: the panel, the wheel, the Sound page, a program's
    /// `IAudioEndpointVolume`).
    pub(super) fn keep_volume(&mut self, now: std::time::Instant) -> Option<(f32, bool)> {
        let mut saver = self.volume_saver;
        let mic = crate::audio::input::with(|r| (r.generation, r.volume, r.muted));
        let kept = mixer::with(|m| saver.tick(m, mic, now));
        self.volume_saver = saver;
        kept
    }

    /// At start: the master volume and mute kept before the restart.
    pub(super) fn restore_volume(&mut self) {
        mixer::with(|m| restore_in(m));
        if let Some((volume, muted)) = kept().mic {
            crate::audio::input::with(|r| r.set_level(volume, muted));
        }
        let mic = crate::audio::input::with(|r| r.generation);
        self.volume_saver = mixer::with(|m| Saver::now(m, mic));
        self.mic_seen = Mic::now();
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
    fn percentages() {
        assert_eq!(percent(0.754), "75 %");
        assert_eq!(percent(1.0), "100 %");
        assert_eq!(level_at(Rect::sized(10, 0, 101, 10), 60), 0.5);
        assert_eq!(level_at(Rect::sized(10, 0, 101, 10), -5), 0.0);
    }

    #[test]
    fn levels_are_kept_as_a_percent_and_a_mute_bit() {
        assert_eq!(level_word(0.42, false), 42);
        assert_eq!(level_word(1.0, true), 100 | 1 << 16);
        assert_eq!(word_level(42), (0.42, false));
        assert_eq!(word_level(100 | 1 << 16), (1.0, true));
        assert_eq!(word_level(0xFFFF), (1.0, false), "no louder than full");
    }

    #[test]
    fn the_microphone_shows_while_a_program_records_or_while_muted_and_names_who() {
        let idle = Mic { present: true, muted: false, recording: vec![] };
        assert!(!idle.shown());
        let muted = Mic { muted: true, ..idle.clone() };
        assert!(muted.shown());
        assert_eq!((muted.icon(), muted.tip()), (Builtin::MicrophoneMuted, "Microphone muted".to_owned()));
        // No card: nothing to mute, so muted alone shows nothing.
        assert!(!Mic { present: false, ..muted.clone() }.shown());
        let one = Mic { recording: vec![(7, "firefox.exe".into())], ..idle.clone() };
        assert!(one.shown());
        assert_eq!((one.icon(), one.tip()), (Builtin::Microphone, "firefox.exe is using your microphone".to_owned()));
        let two = Mic { muted: true, recording: vec![(7, "firefox.exe".into()), (9, "SNDREC32.EXE".into())], ..idle.clone() };
        assert_eq!(two.tip(), "firefox.exe and SNDREC32.EXE are using your microphone\nMicrophone muted");
        let three = Mic { recording: vec![(1, "a".into()), (2, "b".into()), (3, "c".into())], ..idle };
        assert_eq!(three.tip(), "3 programs are using your microphone");
    }

}
