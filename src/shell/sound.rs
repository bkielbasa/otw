//! The Sound page of the Settings window: where sound goes (the sound
//! card, or none), the master volume and mute, and each program playing
//! sound with a volume and mute of its own — the system's mixer
//! (`crate::audio::mixer`) as it is.
//!
//! A click on a slider sets the volume there; the keyboard moves between
//! the rows (Tab), changes the volume (Left and Right by 5 %, Home and
//! End) and mutes (M or Space). Layout and behaviour are plain functions
//! of the page and a mixer; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{bytes, fit, Key, Mods, Shell};
use crate::audio::mixer::{self, Mixer};
use crate::win32::gfx::Rect;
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
    fn percentages() {
        assert_eq!(percent(0.754), "75 %");
        assert_eq!(percent(1.0), "100 %");
        assert_eq!(level_at(Rect::sized(10, 0, 101, 10), 60), 0.5);
        assert_eq!(level_at(Rect::sized(10, 0, 101, 10), -5), 0.0);
    }
}
