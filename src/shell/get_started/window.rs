//! The Get started window (#2439): its layout, what a press or a key in it
//! means, and its drawing. What it shows is the [`Model`]'s; it keeps only
//! where it is and which of its parts has the keyboard.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::model::{Catalogue, Model, RowState};
use super::status::Step;
use crate::shell::form::{self, BUTTON_H};
use crate::shell::icons::Art;
use crate::shell::panel::Scale;
use crate::shell::{about::size_text, fit, taskbar_height, Key, Mods, Shell, CAPTION, CAPTION_BUTTON};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::{Painter, Zoom};

pub const TITLE: &str = "Get started";
const WIDTH: i32 = 580;
/// The lines above the rows.
const INTRO: i32 = 50;
/// A row: the kind of program, and the program under it.
pub const ROW: i32 = 44;
/// The buttons under the rows.
const BOTTOM: i32 = 47;
const MARGIN: i32 = 14;
const CHECK: i32 = 14;
const ROW_BUTTON: i32 = 80;

/// A part that can be pressed, or have the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Close,
    Caption,
    /// A row's tick for "Install all selected".
    Check(usize),
    /// A row's Install or Retry.
    Button(usize),
    /// Ask the catalogue again.
    Retry,
    InstallAll,
    Skip,
    /// On to the Components page (#3051).
    Components,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Toggle(usize),
    Install(usize),
    InstallAll,
    Retry,
    Components,
}

pub struct Window {
    /// On the screen; laid out at 100 % in [`Self::area`] and drawn
    /// through [`Self::zoom`] (#1802).
    pub rect: Rect,
    pub scale: Scale,
    /// The caption is being dragged, grabbed at this offset.
    pub drag: Option<(i32, i32)>,
    /// The part with the keyboard.
    pub focus: Option<Target>,
    /// The rows it has room for.
    rows: usize,
}

/// "12 of 60 MiB (20%)", or the bytes so far.
fn progress_text(done: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => format!("{} of {} ({}%)", size_text(done).trim_end_matches(" MiB"), size_text(total), (done.min(total) * 100 / total)),
        _ => size_text(done),
    }
}

/// What a row says of its state, beside its button.
pub fn state_text(state: &RowState) -> String {
    match state {
        RowState::NotInstalled => String::new(),
        RowState::Waiting => String::from("Waiting for its turn"),
        RowState::Installing { step: None, .. } => String::from("Starting..."),
        RowState::Installing { step: Some(Step::Downloading), done, total } => format!("Downloading {}", progress_text(*done, *total)),
        RowState::Installing { step: Some(Step::Installing), .. } => String::from("Installing..."),
        RowState::Installed => String::from("Installed"),
        RowState::Failed(why) => format!("Failed: {why}"),
    }
}

/// How far a row's bar is filled, in thousandths; `None`: no bar.
pub fn bar(state: &RowState) -> Option<u32> {
    match state {
        RowState::Installing { step: Some(Step::Downloading), done, total: Some(total) } if *total > 0 => Some(((*done).min(*total) * 1000 / total) as u32),
        RowState::Installing { step: Some(Step::Installing), .. } => Some(1000),
        RowState::Installing { .. } => Some(0),
        _ => None,
    }
}

impl Window {
    /// In the middle of a screen of `screen`, with room for `rows` rows.
    pub fn new(screen: (i32, i32), scale: Scale, rows: usize) -> Self {
        let height = 3 + CAPTION + INTRO + rows as i32 * ROW + BOTTOM + 3;
        Self { rows, ..Self::sized(screen, scale, WIDTH, height) }
    }

    /// In the middle of a screen of `screen`, `width` by `height` at
    /// 100 % or as much of that as the screen has (the Components page's
    /// frame, #3051).
    pub fn sized(screen: (i32, i32), scale: Scale, width: i32, height: i32) -> Self {
        let (w, h) = (scale.px(width).min(screen.0), scale.px(height).min(screen.1 - taskbar_height()));
        let x = ((screen.0 - w) / 2).max(0);
        let y = ((screen.1 - taskbar_height() - h) / 2).max(0);
        Self { rect: Rect::sized(x, y, w, h), scale, drag: None, focus: None, rows: 0 }
    }

    /// The window as it is laid out, at 100 % (#1802).
    pub fn area(&self) -> Rect {
        self.scale.logical(self.rect)
    }

    /// What draws [`Self::area`] over `rect`; none at 100 %.
    pub fn zoom(&self) -> Zoom {
        self.scale.zoom(self.rect)
    }

    /// A point on the screen in the window's 100 % layout.
    pub fn point(&self, x: i32, y: i32) -> (i32, i32) {
        self.zoom().unmap((x, y))
    }

    // ── Layout ───────────────────────────────────────────────────────────

    pub fn caption_rect(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 3, r.top + 3, r.right - 3, r.top + 3 + CAPTION)
    }

    pub fn close_rect(&self) -> Rect {
        let r = self.area();
        Rect::sized(r.right - 3 - CAPTION_BUTTON, r.top + 3, CAPTION_BUTTON, CAPTION)
    }

    /// Inside the frame, under the caption.
    pub fn body(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 3, r.top + 3 + CAPTION, r.right - 3, r.bottom - 3)
    }

    pub fn row_rect(&self, index: usize) -> Rect {
        let b = self.body();
        Rect::sized(b.left + MARGIN, b.top + INTRO + index as i32 * ROW, b.width() - 2 * MARGIN, ROW)
    }

    pub fn check_rect(&self, index: usize) -> Rect {
        let r = self.row_rect(index);
        Rect::sized(r.left, r.top + (ROW - CHECK) / 2, CHECK, CHECK)
    }

    pub fn button_rect(&self, index: usize) -> Rect {
        let r = self.row_rect(index);
        Rect::sized(r.right - ROW_BUTTON, r.top + (ROW - BUTTON_H) / 2, ROW_BUTTON, BUTTON_H)
    }

    /// Where a row's state is written (and its bar drawn), left of its
    /// button.
    pub fn state_rect(&self, index: usize) -> Rect {
        let r = self.row_rect(index);
        Rect::new(r.left + 230, r.top, r.right - ROW_BUTTON - 10, r.bottom)
    }

    /// Retry, under the line that says the catalogue could not be read.
    pub fn retry_rect(&self) -> Rect {
        let r = self.row_rect(0);
        Rect::sized(r.left, r.top + 44, ROW_BUTTON, BUTTON_H)
    }

    pub fn skip_rect(&self) -> Rect {
        let b = self.body();
        Rect::sized(b.right - MARGIN - ROW_BUTTON, b.bottom - 12 - BUTTON_H, ROW_BUTTON, BUTTON_H)
    }

    pub fn install_all_rect(&self) -> Rect {
        let skip = self.skip_rect();
        Rect::sized(skip.left - 8 - 150, skip.top, 150, BUTTON_H)
    }

    /// "Components...", at the bottom's other end.
    pub fn components_rect(&self) -> Rect {
        let b = self.body();
        Rect::sized(b.left + MARGIN, self.skip_rect().top, 110, BUTTON_H)
    }

    fn target_rect(&self, target: Target) -> Rect {
        match target {
            Target::Close => self.close_rect(),
            Target::Caption => self.caption_rect(),
            Target::Check(i) => self.check_rect(i),
            Target::Button(i) => self.button_rect(i),
            Target::Retry => self.retry_rect(),
            Target::InstallAll => self.install_all_rect(),
            Target::Skip => self.skip_rect(),
            Target::Components => self.components_rect(),
        }
    }

    /// The parts that can be pressed now, in the order Tab goes through
    /// them: each row's tick and button while it can be installed, Retry
    /// when the catalogue could not be read, "Install all selected" when
    /// something is ticked, and Skip.
    pub fn targets(&self, model: &Model) -> Vec<Target> {
        let mut out = Vec::new();
        match model.catalogue {
            Catalogue::Failed(_) => out.extend([Target::Retry, Target::Components]),
            Catalogue::Ready => {
                for (i, row) in model.rows.iter().enumerate().take(self.rows) {
                    if row.installable() {
                        out.extend([Target::Check(i), Target::Button(i)]);
                    }
                }
                out.push(Target::Components);
                if !model.selected().is_empty() {
                    out.push(Target::InstallAll);
                }
            }
            Catalogue::NotAsked | Catalogue::Asking => out.push(Target::Components),
        }
        out.push(Target::Skip);
        out
    }

    /// What is at (x, y) on the screen; `None`: nothing to press.
    pub fn hit(&self, x: i32, y: i32, model: &Model) -> Option<Target> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let (x, y) = self.point(x, y);
        [Target::Close, Target::Caption].into_iter().chain(self.targets(model)).find(|&t| self.target_rect(t).contains(x, y))
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    fn activate(&mut self, target: Target) -> Outcome {
        match target {
            Target::Close | Target::Skip => Outcome::Close,
            Target::Caption => Outcome::Nothing,
            Target::Check(i) => Outcome::Toggle(i),
            Target::Button(i) => Outcome::Install(i),
            Target::Retry => Outcome::Retry,
            Target::InstallAll => Outcome::InstallAll,
            Target::Components => Outcome::Components,
        }
    }

    /// A press of the left button at (x, y) on the screen.
    pub fn click(&mut self, x: i32, y: i32, model: &Model) -> Outcome {
        match self.hit(x, y, model) {
            None => Outcome::Nothing,
            Some(Target::Caption) => {
                self.drag = Some((x - self.rect.left, y - self.rect.top));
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
    /// pressed, else the main one ("Install all selected", Retry, Skip).
    pub fn focused(&self, model: &Model) -> Target {
        let targets = self.targets(model);
        match self.focus.filter(|f| targets.contains(f)) {
            Some(focus) => focus,
            None => *targets.iter().find(|t| matches!(t, Target::InstallAll | Target::Retry)).unwrap_or(&Target::Skip),
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods, model: &Model) -> Outcome {
        let step = match key {
            Key::Escape => return Outcome::Close,
            Key::F4 if mods.alt => return Outcome::Close,
            Key::Enter | Key::Char(' ') => {
                let target = self.focused(model);
                return self.activate(target);
            }
            Key::Tab if mods.shift => -1,
            Key::Tab | Key::Down => 1,
            Key::Up => -1,
            _ => return Outcome::Nothing,
        };
        let targets = self.targets(model);
        let at = targets.iter().position(|&t| t == self.focused(model)).unwrap_or(0) as i32;
        self.focus = Some(targets[(at + step).rem_euclid(targets.len() as i32) as usize]);
        Outcome::Redraw
    }

    /// Move the window (its caption dragged) on a screen of `screen`.
    pub fn drag_to(&mut self, x: i32, y: i32, screen: (i32, i32)) -> bool {
        let Some((grab_x, grab_y)) = self.drag else {
            return false;
        };
        let (w, h) = (self.rect.width(), self.rect.height());
        let left = (x - grab_x).clamp(-w + 40, screen.0 - 40);
        let top = (y - grab_y).clamp(0, (screen.1 - taskbar_height() - self.scale.px(CAPTION)).max(0));
        self.rect = Rect::sized(left, top, w, h);
        true
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>, model: &Model, active: bool) {
        p.zoomed(self.zoom(), |p| self.paint_zoomed(p, model, active));
    }

    /// Drawn as laid out, at 100 % ([`Self::area`]).
    fn paint_zoomed(&self, p: &mut Painter<'_>, model: &Model, active: bool) {
        Shell::paint_frame(p, self.area(), self.caption_rect(), TITLE, Some(Art::AppCenter), active, &[(self.close_rect(), theme::GLYPH_CLOSE)]);
        let b = self.body();
        p.fill(b, theme::surface());
        let left = b.left + MARGIN;
        let width = b.width() - 2 * MARGIN;
        p.utext(left, b.top + 12, "Programs most people need", theme::text(), true);
        p.utext(left, b.top + 30, &fit("Each comes from its maker, through the App Center. Install them now, or later from the Menu.", width), theme::text_dim(), false);
        let focus = active.then(|| self.focused(model));
        let top = self.row_rect(0).top;
        match &model.catalogue {
            Catalogue::NotAsked | Catalogue::Asking => {
                p.utext(left, top + 8, "Looking in the catalogue...", theme::text_dim(), false);
            }
            Catalogue::Failed(why) => {
                p.utext(left, top + 4, &fit("The catalogue could not be read. Check the network connection, then try again.", width), theme::text(), false);
                form::note(p, left, top + 22, width, why, true);
                form::button(p, self.retry_rect(), "Retry", true, true);
            }
            Catalogue::Ready if model.rows.is_empty() => {
                p.utext(left, top + 8, &fit("The catalogue lists none of these programs yet. The App Center has others.", width), theme::text_dim(), false);
            }
            Catalogue::Ready => {
                for index in 0..model.rows.len().min(self.rows) {
                    self.paint_row(p, model, index);
                }
            }
        }
        if model.catalogue == Catalogue::Ready && !model.rows.is_empty() {
            form::button(p, self.install_all_rect(), "Install all selected", true, !model.selected().is_empty());
        }
        form::button(p, self.skip_rect(), if model.started() { "Close" } else { "Skip" }, false, true);
        form::button(p, self.components_rect(), "Components...", false, true);
        if let Some(focus) = focus {
            let r = self.target_rect(focus);
            theme::outline(p, Rect::new(r.left - 2, r.top - 2, r.right + 2, r.bottom + 2), theme::accent_strong());
        }
    }

    fn paint_row(&self, p: &mut Painter<'_>, model: &Model, index: usize) {
        let row = &model.rows[index];
        let r = self.row_rect(index);
        if index > 0 {
            p.fill(Rect::new(r.left, r.top, r.right, r.top + 1), theme::border());
        }
        if row.installable() {
            let check = self.check_rect(index);
            theme::rounded_box(p, check, 3, theme::well(), theme::border());
            if row.selected {
                theme::rounded(p, Rect::new(check.left + 3, check.top + 3, check.right - 3, check.bottom - 3), 2, theme::accent_strong());
            }
        }
        let text_left = r.left + CHECK + 10;
        let state = self.state_rect(index);
        p.utext(text_left, r.top + 7, &fit(row.category, state.left - text_left - 8), theme::text(), true);
        p.utext(text_left, r.top + 24, &fit(&format!("{} {}", row.name, row.version), state.left - text_left - 8), theme::text_dim(), false);
        let failed = matches!(row.state, RowState::Failed(_));
        let said = state_text(&row.state);
        match bar(&row.state) {
            Some(filled) => {
                p.utext(state.left, r.top + 7, &fit(&said, state.width()), theme::text_dim(), false);
                let track = Rect::sized(state.left, r.top + 27, state.width(), 6);
                theme::rounded(p, track, 3, theme::well());
                let w = (track.width() as i64 * filled as i64 / 1000) as i32;
                if w >= 6 {
                    theme::rounded(p, Rect::sized(track.left, track.top, w, 6), 3, theme::accent_strong());
                }
            }
            None if row.installable() => {
                // (Left of the button, which the state's room ends at.)
                form::note(p, state.left, r.top + (ROW - 13) / 2, state.width(), &said, failed);
            }
            None => {
                let width = r.right - state.left;
                let text = fit(&said, width);
                p.utext(r.right - glyphs::width(&text), r.top + (ROW - 13) / 2, &text, theme::text_dim(), false);
            }
        }
        if row.installable() {
            form::button(p, self.button_rect(index), if failed { "Retry" } else { "Install" }, false, true);
        }
    }
}
