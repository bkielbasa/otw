//! The Components page (#3051) in the Get started window: its layout,
//! what a press or a key on it means, and its drawing. What it shows is
//! the [`Model`]'s; it keeps only which of its parts has the keyboard and
//! whose terms address it spells out.
//!
//! The rows shrink with the window, so that the whole page, Skip
//! included, is there on a 1024x768 screen at 200 %.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::model::{List, Model, Row, RowState};
use crate::shell::form::{self, BUTTON_H};
use crate::shell::get_started::window::{Window, TITLE};
use crate::shell::icons::Art;
use crate::shell::{about::size_text, fit, Key, Mods, Shell, CAPTION};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// The window's size for this page, at 100 %.
pub const WIDTH: i32 = 660;
pub const HEIGHT: i32 = 3 + CAPTION + INTRO + 5 * ROW + GAP + FOOT + 10 + BUTTON_H + 12 + 3;
/// The lines above the rows.
const INTRO: i32 = 50;
/// A row at its tallest, and at its shortest (two lines of text).
pub const ROW: i32 = 44;
pub const ROW_LEAST: i32 = 32;
const GAP: i32 = 6;
/// A line under the rows, and how many there are: the room, the two
/// sentences, and what happened.
const LINE: i32 = 17;
const FOOT: i32 = 4 * LINE;
const MARGIN: i32 = 14;
const CHECK: i32 = 14;
/// Where a row says its size or how it is doing.
const STATE: i32 = 190;
/// A row's link to its publisher's terms, where the address has no room,
/// and the space before it.
const TERMS: &str = "Licence terms";
const LINK_GAP: i32 = 12;
const RETRY: i32 = 64;
const SKIP: i32 = 80;
const INSTALL: i32 = 110;

/// What Settings' About page calls its row for this page.
pub const ROW_TITLE: &str = "Components";
pub const NO_NETWORK: &str = "No network connection: connect, then press Install. This page stays in Get started and Settings.";

/// A part that can be pressed, or have the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Close,
    Caption,
    /// A row's tick.
    Check(usize),
    /// A row's link to its publisher's terms.
    Terms(usize),
    /// A failed row's Retry.
    Retry(usize),
    /// Ask the helper again.
    RetryList,
    Install,
    Cancel,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// The window goes (its close box, Esc); what installs goes on.
    Close,
    /// Skip, or Close once something was asked for: on to what the page
    /// was opened before.
    Skip,
    Toggle(usize),
    /// Open a row's terms.
    Terms(usize),
    Retry(usize),
    RetryList,
    Install,
    Cancel,
}

#[derive(Debug, Default)]
pub struct Page {
    /// The part with the keyboard.
    pub focus: Option<Target>,
    /// The row whose terms address the page spells out whole.
    pub terms: Option<usize>,
}

/// "12 of 60 MiB (20%)", or the bytes so far.
fn progress_text(done: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => format!("{} of {} ({}%)", size_text(done).trim_end_matches(" MiB"), size_text(total), (done.min(total) * 100 / total)),
        _ => size_text(done),
    }
}

/// What a row says where its size is.
pub fn state_text(row: &Row) -> String {
    match &row.state {
        RowState::NotInstalled => format!("about {}", size_text(row.download)),
        RowState::Waiting => String::from("Waiting for its turn"),
        RowState::Downloading { done, total } => format!("Downloading {}", progress_text(*done, *total)),
        RowState::Checking => String::from("Checking its signature..."),
        RowState::Installing => String::from("Installing..."),
        RowState::Installed => String::from("Installed"),
        RowState::Failed(_) => String::from("Not installed"),
        RowState::Cancelled => String::from("Cancelled"),
    }
}

/// How far a row's bar is filled, in thousandths; `None`: no bar.
pub fn bar(state: &RowState) -> Option<u32> {
    match state {
        RowState::Downloading { done, total: Some(total) } if *total > 0 => Some(((*done).min(*total) * 1000 / total) as u32),
        RowState::Downloading { .. } | RowState::Waiting => Some(0),
        RowState::Checking | RowState::Installing => Some(1000),
        _ => None,
    }
}

/// The line that says how much the ticked rows need and how much is free.
pub fn room_text(model: &Model) -> String {
    let needed = format!("Needed for the ticked rows: {}.", size_text(model.needed()));
    match model.free {
        Some(free) if model.room() => format!("{needed} Free on drive C: {}.", size_text(free)),
        Some(free) => format!("{needed} Drive C: has only {} free: untick a row.", size_text(free)),
        None => needed,
    }
}

/// Whether Install can be pressed: something ticked that fits, a network
/// to fetch it over, and nothing running.
pub fn can_install(model: &Model, online: bool) -> bool {
    model.list == List::Ready && !model.busy() && online && !model.selected().is_empty() && model.room()
}

impl Page {
    // ── Layout (in the window's 100 % layout) ────────────────────────────

    pub fn skip_rect(&self, window: &Window) -> Rect {
        let b = window.body();
        Rect::sized(b.right - MARGIN - SKIP, b.bottom - 12 - BUTTON_H, SKIP, BUTTON_H)
    }

    /// Install; Cancel while it works; Retry when the helper did not say.
    pub fn install_rect(&self, window: &Window) -> Rect {
        let skip = self.skip_rect(window);
        Rect::sized(skip.left - 8 - INSTALL, skip.top, INSTALL, BUTTON_H)
    }

    /// The lines under the rows.
    pub fn foot_rect(&self, window: &Window) -> Rect {
        let b = window.body();
        let bottom = self.skip_rect(window).top - 10;
        Rect::new(b.left + MARGIN, bottom - FOOT, b.right - MARGIN, bottom)
    }

    /// A row's height: all of [`ROW`] where the window has the room.
    pub fn row_height(&self, window: &Window, rows: usize) -> i32 {
        let room = self.foot_rect(window).top - GAP - (window.body().top + INTRO);
        (room / rows.max(1) as i32).clamp(ROW_LEAST, ROW)
    }

    pub fn row_rect(&self, window: &Window, index: usize, rows: usize) -> Rect {
        let b = window.body();
        let height = self.row_height(window, rows);
        Rect::sized(b.left + MARGIN, b.top + INTRO + index as i32 * height, b.width() - 2 * MARGIN, height)
    }

    pub fn check_rect(&self, window: &Window, index: usize, rows: usize) -> Rect {
        let r = self.row_rect(window, index, rows);
        Rect::sized(r.left, r.top + (r.height() - CHECK) / 2, CHECK, CHECK)
    }

    /// Where a row says its size or how it is doing, at its right.
    pub fn state_rect(&self, window: &Window, index: usize, rows: usize) -> Rect {
        let r = self.row_rect(window, index, rows);
        Rect::new(r.right - STATE, r.top, r.right, r.bottom)
    }

    pub fn retry_rect(&self, window: &Window, index: usize, rows: usize) -> Rect {
        let r = self.row_rect(window, index, rows);
        Rect::sized(r.right - RETRY, r.top + (r.height() - BUTTON_H) / 2, RETRY, BUTTON_H)
    }

    /// The two lines of a row's text: where each starts.
    fn lines(&self, row: Rect) -> (i32, i32) {
        let top = row.top + (row.height() - 30) / 2;
        (top, top + 16)
    }

    /// A row's link to its terms: after where it comes from, as much of
    /// the address as the row has room for.
    pub fn terms_rect(&self, window: &Window, model: &Model, index: usize) -> Rect {
        let r = self.row_rect(window, index, model.rows.len());
        let (from, link) = self.second_line(window, model, index);
        let left = r.left + CHECK + 10 + glyphs::width(&from) + LINK_GAP;
        Rect::sized(left, self.lines(r).1, glyphs::width(&link).max(1), 14)
    }

    /// A row's second line: where it is downloaded from, and its link to
    /// the terms. The address itself where the row has the room for it
    /// whole, else the word (the address is spelled out under the rows
    /// while the link has the keyboard or was pressed).
    pub fn second_line(&self, window: &Window, model: &Model, index: usize) -> (String, String) {
        let r = self.row_rect(window, index, model.rows.len());
        let row = &model.rows[index];
        let room = self.state_rect(window, index, model.rows.len()).left - 8 - (r.left + CHECK + 10);
        let from = format!("From {}", row.site);
        let fits = |from: &str, link: &str| glyphs::width(from) + LINK_GAP + glyphs::width(link) <= room;
        if fits(&from, &row.terms) {
            (from, row.terms.clone())
        } else if fits(&from, TERMS) {
            (from, TERMS.into())
        } else {
            (fit(&row.site, (room - LINK_GAP - glyphs::width(TERMS)).max(0)), TERMS.into())
        }
    }

    fn target_rect(&self, window: &Window, model: &Model, target: Target) -> Rect {
        let rows = model.rows.len();
        match target {
            Target::Close => window.close_rect(),
            Target::Caption => window.caption_rect(),
            Target::Check(i) => self.check_rect(window, i, rows),
            Target::Terms(i) => self.terms_rect(window, model, i),
            Target::Retry(i) => self.retry_rect(window, i, rows),
            Target::RetryList | Target::Install | Target::Cancel => self.install_rect(window),
            Target::Skip => self.skip_rect(window),
        }
    }

    /// The parts that can be pressed now, in the order Tab goes through
    /// them: each row's tick (while it can be installed and nothing
    /// installs), its terms, its Retry when it failed; then Install,
    /// Cancel or Retry; and always Skip.
    pub fn targets(&self, model: &Model, online: bool) -> Vec<Target> {
        let mut out = Vec::new();
        match model.list {
            List::Failed(_) => out.push(Target::RetryList),
            List::Ready => {
                for (i, row) in model.rows.iter().enumerate() {
                    if row.installable() && !model.installing() {
                        out.push(Target::Check(i));
                    }
                    // (A failed row says why where its link was.)
                    match row.state {
                        RowState::Failed(_) if !model.busy() && online => out.push(Target::Retry(i)),
                        RowState::Failed(_) => {}
                        _ => out.push(Target::Terms(i)),
                    }
                }
                if model.installing() {
                    if !model.cancelling() {
                        out.push(Target::Cancel);
                    }
                } else if can_install(model, online) {
                    out.push(Target::Install);
                }
            }
            List::NotAsked | List::Asking => {}
        }
        out.push(Target::Skip);
        out
    }

    /// What is at (x, y) on the screen; `None`: nothing to press.
    pub fn hit(&self, window: &Window, x: i32, y: i32, model: &Model, online: bool) -> Option<Target> {
        if !window.rect.contains(x, y) {
            return None;
        }
        let (x, y) = window.point(x, y);
        [Target::Close, Target::Caption].into_iter().chain(self.targets(model, online)).find(|&t| self.target_rect(window, model, t).contains(x, y))
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    fn activate(&mut self, target: Target) -> Outcome {
        match target {
            Target::Close => Outcome::Close,
            Target::Skip => Outcome::Skip,
            Target::Caption => Outcome::Nothing,
            Target::Check(i) => Outcome::Toggle(i),
            Target::Terms(i) => {
                self.terms = Some(i);
                Outcome::Terms(i)
            }
            Target::Retry(i) => Outcome::Retry(i),
            Target::RetryList => Outcome::RetryList,
            Target::Install => Outcome::Install,
            Target::Cancel => Outcome::Cancel,
        }
    }

    /// A press of the left button at (x, y) on the screen.
    pub fn click(&mut self, window: &mut Window, x: i32, y: i32, model: &Model, online: bool) -> Outcome {
        match self.hit(window, x, y, model, online) {
            None => Outcome::Nothing,
            Some(Target::Caption) => {
                window.drag = Some((x - window.rect.left, y - window.rect.top));
                Outcome::Nothing
            }
            Some(target) => {
                if !matches!(target, Target::Close) {
                    self.focus = Some(target);
                }
                self.activate(target)
            }
        }
    }

    /// The part the keyboard is on: the one chosen while it can still be
    /// pressed, else Install (Retry), else Skip. Never Cancel by itself.
    pub fn focused(&self, model: &Model, online: bool) -> Target {
        let targets = self.targets(model, online);
        match self.focus.filter(|f| targets.contains(f)) {
            Some(focus) => focus,
            None => *targets.iter().find(|t| matches!(t, Target::Install | Target::RetryList)).unwrap_or(&Target::Skip),
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods, model: &Model, online: bool) -> Outcome {
        let step = match key {
            Key::Escape => return Outcome::Close,
            Key::F4 if mods.alt => return Outcome::Close,
            Key::Enter | Key::Char(' ') => {
                let target = self.focused(model, online);
                return self.activate(target);
            }
            Key::Tab if mods.shift => -1,
            Key::Tab | Key::Down => 1,
            Key::Up => -1,
            _ => return Outcome::Nothing,
        };
        let targets = self.targets(model, online);
        let at = targets.iter().position(|&t| t == self.focused(model, online)).unwrap_or(0) as i32;
        self.focus = Some(targets[(at + step).rem_euclid(targets.len() as i32) as usize]);
        Outcome::Redraw
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    /// The line that says what happened, and whether it is a failure.
    pub fn note(&self, model: &Model, online: bool) -> Option<(String, bool)> {
        let on_link = match self.focus {
            Some(Target::Terms(i)) => Some(i),
            _ => self.terms,
        };
        if let Some(row) = on_link.and_then(|i| model.rows.get(i)) {
            return Some((format!("Terms: {}", row.terms), false));
        }
        if let Some(why) = &model.message {
            return Some((why.clone(), true));
        }
        if model.cancelling() {
            return Some((String::from("Stopping: what is being installed now ends first."), false));
        }
        if !online && model.list == List::Ready && !model.installing() {
            return Some((String::from(NO_NETWORK), true));
        }
        None
    }

    pub fn paint(&self, p: &mut Painter<'_>, window: &Window, model: &Model, online: bool, active: bool) {
        p.zoomed(window.zoom(), |p| self.paint_zoomed(p, window, model, online, active));
    }

    fn paint_zoomed(&self, p: &mut Painter<'_>, window: &Window, model: &Model, online: bool, active: bool) {
        Shell::paint_frame(p, window.area(), window.caption_rect(), TITLE, Some(Art::AppCenter), active, &[(window.close_rect(), theme::GLYPH_CLOSE)]);
        let b = window.body();
        p.fill(b, theme::surface());
        let left = b.left + MARGIN;
        let width = b.width() - 2 * MARGIN;
        p.utext(left, b.top + 12, "Components many programs need", theme::text(), true);
        p.utext(left, b.top + 30, &fit("Each is downloaded from its publisher when you press Install, and checked before it runs.", width), theme::text_dim(), false);
        let top = b.top + INTRO;
        match &model.list {
            List::NotAsked | List::Asking => {
                p.utext(left, top + 8, "Looking at what is installed...", theme::text_dim(), false);
            }
            List::Failed(why) => {
                p.utext(left, top + 4, &fit("The App Center could not say what is installed.", width), theme::text(), false);
                form::note(p, left, top + 22, width, why, true);
            }
            List::Ready => {
                for index in 0..model.rows.len() {
                    self.paint_row(p, window, model, online, index);
                }
                let foot = self.foot_rect(window);
                form::note(p, foot.left, foot.top + 2, foot.width(), &room_text(model), !model.room());
                form::note(p, foot.left, foot.top + 2 + LINE, foot.width(), "A cleared box skips that component.", false);
                form::note(p, foot.left, foot.top + 2 + 2 * LINE, foot.width(), "Installing accepts each publisher's terms: the link in its row.", false);
                if let Some((text, failed)) = self.note(model, online) {
                    form::note(p, foot.left, foot.top + 2 + 3 * LINE, foot.width(), &text, failed);
                }
            }
        }
        let main = self.install_rect(window);
        match &model.list {
            List::Failed(_) => form::button(p, main, "Retry", true, true),
            List::Ready if model.installing() => form::button(p, main, "Cancel", false, !model.cancelling()),
            List::Ready => form::button(p, main, "Install", true, can_install(model, online)),
            _ => {}
        }
        form::button(p, self.skip_rect(window), if model.started() { "Close" } else { "Skip" }, false, true);
        if active {
            let r = self.target_rect(window, model, self.focused(model, online));
            theme::outline(p, Rect::new(r.left - 2, r.top - 2, r.right + 2, r.bottom + 2), theme::accent_strong());
        }
    }

    fn paint_row(&self, p: &mut Painter<'_>, window: &Window, model: &Model, online: bool, index: usize) {
        let rows = model.rows.len();
        let row = &model.rows[index];
        let r = self.row_rect(window, index, rows);
        if index > 0 {
            p.fill(Rect::new(r.left, r.top, r.right, r.top + 1), theme::border());
        }
        if row.installable() {
            let check = self.check_rect(window, index, rows);
            theme::rounded_box(p, check, 3, theme::well(), theme::border());
            if row.selected {
                theme::rounded(p, Rect::new(check.left + 3, check.top + 3, check.right - 3, check.bottom - 3), 2, theme::accent_strong());
            }
        }
        let text_left = r.left + CHECK + 10;
        let state = self.state_rect(window, index, rows);
        let (first, second) = self.lines(r);
        p.utext(text_left, first, &fit(&row.name, state.left - text_left - 8), theme::text(), true);
        let retry = matches!(row.state, RowState::Failed(_)) && !model.busy() && online;
        if let RowState::Failed(why) = &row.state {
            // Why, where the row says where it comes from.
            let right = if retry { r.right - RETRY - 8 } else { r.right };
            form::note(p, text_left, second, right - text_left, &format!("Failed: {why}"), true);
        } else {
            let (from, link) = self.second_line(window, model, index);
            p.utext(text_left, second, &from, theme::text_dim(), false);
            let terms = self.terms_rect(window, model, index);
            p.utext(terms.left, terms.top, &link, theme::accent_strong(), false);
            p.fill(Rect::new(terms.left, terms.bottom - 1, terms.right, terms.bottom), theme::accent_strong());
        }
        if retry {
            form::button(p, self.retry_rect(window, index, rows), "Retry", false, true);
            return;
        }
        let said = state_text(row);
        let text = fit(&said, state.width());
        match bar(&row.state) {
            Some(filled) => {
                p.utext(state.left, first, &text, theme::text_dim(), false);
                let track = Rect::sized(state.left, second + 4, state.width(), 6);
                theme::rounded(p, track, 3, theme::well());
                let w = (track.width() as i64 * filled as i64 / 1000) as i32;
                if w >= 6 {
                    theme::rounded(p, Rect::sized(track.left, track.top, w, 6), 3, theme::accent_strong());
                }
            }
            None => {
                p.utext(r.right - glyphs::width(&text), first, &text, theme::text_dim(), false);
            }
        }
    }
}
