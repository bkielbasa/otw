//! The "Install OTW" page of the Settings window (#15): put the running
//! OTW (a USB stick's) on one of the computer's disks. Choose a disk and
//! whether OTW takes all of it or its free space; read what will be
//! erased, kept and made (typing ERASE where something is lost; asked
//! once more, by name, about drives of this OTW that are on the disk and
//! are closed first, #2275; a switch says whether OTW is first among
//! the systems the computer starts, #2274); watch it copy; restart.
//!
//! The page decides nothing about disks itself: the plan and every
//! refusal are `crate::install::plan`'s, the install is the host's (the
//! kernel's, [`Host`]). Where OTW runs as a program on another system
//! there is no host, and the page says why it does nothing. Layout and
//! behaviour are plain functions of its state; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::shell::glyphs::Draw;

use super::{fit, form, wrap, Edit, Key, Mods};
use crate::install::boot;
use crate::install::gpt::Layout;
use crate::install::plan::{closed_line, contents, drives_text, plan, size_text, Disk, Mode, Needs, Plan, Refusal, CONFIRM_WORD};
use crate::install::run::Stage;
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const LINE: i32 = 16;
const DISK_ROW: i32 = 40;
/// Why the page does nothing where OTW runs on another system.
pub const NOT_HERE: &str = "OTW is installed from an OTW that runs on the computer itself (started from a USB disk). This OTW runs as a program on another system, which has the disks.";

/// What the page says while an install runs: what Stop does not bring back.
pub const RUNNING_NOTE: &str = "Leave the computer on and the disk OTW runs from in place until this is done. Stop leaves the disk's partition table as it was. If OTW is taking the whole disk, what was on it is lost all the same: the old partitions are listed, but partly overwritten.";

/// The disks and what the running system needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Survey {
    pub disks: Vec<Disk>,
    pub needs: Needs,
}

/// How far the host's install is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Running { stage: Stage, done: u64, total: u64 },
    /// Installed: what was copied, to which disk, which way; whether
    /// OTW is to be first among the systems the computer starts, and
    /// whether the system that runs was left the request for the boot
    /// entry too (#2274).
    Done { files: u64, bytes: u64, disk: String, mode: Mode, start_first: bool, asked_here: bool },
    Failed(String),
}

/// What the page needs from the kernel.
pub trait Host {
    /// The disks as they are now; Err: why nothing can be installed.
    fn survey(&self) -> Result<Survey, String>;
    /// A new random GUID, as a partition table stores it.
    fn guid(&self) -> [u8; 16];
    /// Start carrying `plan` out.
    fn start(&self, plan: Plan) -> Result<(), String>;
    fn status(&self) -> Status;
    /// Ask the install under way to stop.
    fn stop(&self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do here: why.
    Unavailable(String),
    Choose,
    /// What will happen, before it does.
    Summary,
    /// Asked once more, by name: the drives of this OTW that are on the
    /// disk and are closed for good before it is erased (#2275).
    CloseDrives,
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Restart the computer.
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Disk(usize),
    Mode(Mode),
    /// The button on the left: Next, Install, Stop, Restart now, Back.
    Main,
    /// Back, beside Install.
    Back,
    /// The box ERASE is typed in.
    Confirm,
    /// The switch: OTW first among the systems the computer starts.
    StartFirst,
}

pub struct Page {
    pub rect: Rect,
    pub step: Step,
    pub disks: Vec<Disk>,
    needs: Needs,
    /// The disk chosen, and how much of it.
    pub disk: usize,
    pub mode: Mode,
    /// The plan the summary shows and Install starts.
    pub plan: Option<Plan>,
    pub confirm: Edit,
    pub status: Status,
}

/// GUIDs for a plan that is only looked at.
fn placeholder() -> impl FnMut() -> [u8; 16] {
    let mut next = 0u8;
    move || {
        next += 1;
        [next; 16]
    }
}

fn kind_text(disk: &Disk) -> &'static str {
    if disk.removable {
        "USB disk"
    } else {
        "internal disk"
    }
}

fn stage_text(stage: Stage) -> &'static str {
    match stage {
        Stage::Checking => "Checking the disk",
        Stage::Formatting => "Making the new file systems",
        Stage::CopyingBootFiles => "Copying OTW's boot files",
        Stage::CopyingDriveC => "Copying drive C:",
        Stage::CheckingCopy => "Reading the copy back from the disk",
        Stage::WritingTable => "Writing the partition table",
    }
}

impl Page {
    pub fn new(rect: Rect, host: Option<&dyn Host>) -> Self {
        let mut page = Self {
            rect,
            step: Step::Choose,
            disks: Vec::new(),
            needs: Needs { esp_bytes: 0, drive_c_bytes: 0 },
            disk: 0,
            mode: Mode::WholeDisk,
            plan: None,
            confirm: Edit::new("", false),
            status: Status::Idle,
        };
        match host {
            None => page.step = Step::Unavailable(NOT_HERE.into()),
            Some(host) => {
                page.status = host.status();
                match page.status {
                    // Opened again while it runs, or after.
                    Status::Running { .. } => page.step = Step::Running,
                    Status::Done { .. } => page.step = Step::Done,
                    _ => page.survey(host),
                }
            }
        }
        page
    }

    /// Look at the disks again, and choose the first OTW can use.
    pub fn survey(&mut self, host: &dyn Host) {
        self.plan = None;
        self.confirm = Edit::new("", false);
        match host.survey() {
            Err(why) => self.step = Step::Unavailable(why),
            Ok(survey) => {
                self.disks = survey.disks;
                self.needs = survey.needs;
                self.step = Step::Choose;
                let usable = |index: usize, mode: Mode| plan(&self.disks, index, mode, &self.needs, &mut placeholder()).is_ok();
                // Free space before the whole disk: what erases nothing
                // is what is offered first.
                let first = (0..self.disks.len()).flat_map(|i| [(i, Mode::FreeSpace), (i, Mode::WholeDisk)]).find(|&(i, mode)| usable(i, mode));
                (self.disk, self.mode) = first.unwrap_or((0, Mode::WholeDisk));
            }
        }
    }

    /// What the choice made would do, or why not.
    pub fn preview(&self, index: usize, mode: Mode) -> Result<Plan, Refusal> {
        plan(&self.disks, index, mode, &self.needs, &mut placeholder())
    }

    /// Whether ERASE was typed, where it must be.
    pub fn confirmed(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| !plan.typed_confirmation || self.confirm.text.trim() == CONFIRM_WORD)
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn width(&self) -> i32 {
        self.rect.right - 18 - self.left()
    }

    fn body_top(&self) -> i32 {
        self.rect.top + 14 + 48
    }

    pub fn disk_rect(&self, index: usize) -> Rect {
        Rect::sized(self.left() - 6, self.body_top() + index as i32 * DISK_ROW, self.width() + 12, DISK_ROW - 4)
    }

    pub fn mode_rect(&self, mode: Mode) -> Rect {
        let top = self.body_top() + self.disks.len() as i32 * DISK_ROW + 10;
        let x = self.left() + if mode == Mode::WholeDisk { 0 } else { 190 };
        Rect::sized(x, top, 180, form::BUTTON_H)
    }

    /// The buttons' row: at the page's bottom.
    fn buttons_top(&self) -> i32 {
        self.rect.bottom - 14 - form::BUTTON_H
    }

    pub fn main_rect(&self) -> Rect {
        Rect::sized(self.left(), self.buttons_top(), 150, form::BUTTON_H)
    }

    pub fn back_rect(&self) -> Rect {
        Rect::sized(self.main_rect().right + 10, self.buttons_top(), 100, form::BUTTON_H)
    }

    pub fn confirm_rect(&self) -> Rect {
        Rect::sized(self.left() + 250, self.buttons_top() - 12 - form::FIELD_H, 120, form::FIELD_H)
    }

    /// The switch in the summary, above the buttons (and above the box
    /// ERASE is typed in).
    pub fn start_first_rect(&self) -> Rect {
        let below = if self.typed() { self.confirm_rect().top } else { self.buttons_top() };
        form::switch_rect(self.left(), below - 10 - form::SWITCH_H, boot::START_FIRST)
    }

    fn typed(&self) -> bool {
        self.step == Step::Summary && self.plan.as_ref().is_some_and(|plan| plan.typed_confirmation)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let has_main = !matches!(self.step, Step::Unavailable(_));
        if has_main && self.main_rect().contains(x, y) {
            return Some(Hit::Main);
        }
        match self.step {
            Step::Choose => (0..self.disks.len())
                .find(|&i| self.disk_rect(i).contains(x, y))
                .map(Hit::Disk)
                .or_else(|| [Mode::WholeDisk, Mode::FreeSpace].into_iter().find(|&mode| self.mode_rect(mode).contains(x, y)).map(Hit::Mode)),
            Step::Summary | Step::CloseDrives if self.back_rect().contains(x, y) => Some(Hit::Back),
            Step::Summary if self.typed() && self.confirm_rect().contains(x, y) => Some(Hit::Confirm),
            Step::Summary if self.start_first_rect().contains(x, y) => Some(Hit::StartFirst),
            _ => None,
        }
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// The main button's label, and whether it can be pressed.
    pub fn main_button(&self) -> (&'static str, bool) {
        match &self.step {
            Step::Unavailable(_) => ("", false),
            Step::Choose => ("Next", self.preview(self.disk, self.mode).is_ok()),
            Step::Summary => ("Install", self.confirmed()),
            Step::CloseDrives => ("Close and install", self.plan.is_some()),
            Step::Running => ("Stop", !matches!(self.status, Status::Running { stage: Stage::WritingTable, .. })),
            Step::Done => ("Restart now", true),
            Step::Failed(_) => ("Back", true),
        }
    }

    fn main(&mut self, host: &dyn Host) -> Outcome {
        if !self.main_button().1 {
            return Outcome::Nothing;
        }
        match self.step {
            Step::Unavailable(_) => return Outcome::Nothing,
            // The plan to carry out: the disks read again, new GUIDs.
            Step::Choose => match host.survey() {
                Err(why) => self.step = Step::Failed(why),
                Ok(survey) => {
                    self.disks = survey.disks;
                    self.needs = survey.needs;
                    match plan(&self.disks, self.disk, self.mode, &self.needs, &mut || host.guid()) {
                        Ok(plan) => {
                            self.plan = Some(plan);
                            self.confirm = Edit::new("", false);
                            self.step = Step::Summary;
                        }
                        // The disk changed since it was listed: the
                        // list again, with why.
                        Err(_) => self.step = Step::Choose,
                    }
                }
            },
            // Drives of this OTW are on the disk: asked about, by name,
            // before anything is started.
            Step::Summary if self.plan.as_ref().is_some_and(|plan| !plan.closes.is_empty()) => {
                self.confirm = Edit::new("", false);
                self.step = Step::CloseDrives;
            }
            Step::Summary | Step::CloseDrives => {
                let Some(plan) = self.plan.take() else {
                    return Outcome::Nothing;
                };
                self.confirm = Edit::new("", false);
                match host.start(plan) {
                    Ok(()) => {
                        self.status = host.status();
                        self.step = Step::Running;
                    }
                    Err(why) => self.step = Step::Failed(why),
                }
            }
            Step::Running => host.stop(),
            Step::Done => return Outcome::Restart,
            Step::Failed(_) => self.survey(host),
        }
        Outcome::Redraw
    }

    pub fn click(&mut self, x: i32, y: i32, host: Option<&dyn Host>) -> Outcome {
        let (Some(hit), Some(host)) = (self.hit(x, y), host) else {
            return Outcome::Nothing;
        };
        match hit {
            Hit::Main => return self.main(host),
            Hit::Disk(index) => {
                self.disk = index;
                // The way that can be taken on this disk, if only one can.
                let other = if self.mode == Mode::WholeDisk { Mode::FreeSpace } else { Mode::WholeDisk };
                if self.preview(index, self.mode).is_err() && self.preview(index, other).is_ok() {
                    self.mode = other;
                }
            }
            Hit::Mode(mode) => self.mode = mode,
            Hit::Back => {
                self.plan = None;
                self.confirm = Edit::new("", false);
                self.step = Step::Choose;
            }
            Hit::Confirm => {}
            Hit::StartFirst => {
                if let Some(plan) = self.plan.as_mut() {
                    plan.start_first = !plan.start_first;
                }
            }
        }
        Outcome::Redraw
    }

    /// The box that has the keyboard, and where it is.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        self.typed().then(|| (&self.confirm, self.confirm_rect()))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        self.typed().then_some(&mut self.confirm)
    }

    /// A key: whether the page took it (Escape and the arrows it does
    /// not take are the window's).
    pub fn key(&mut self, key: Key, mods: Mods, host: Option<&dyn Host>) -> Option<Outcome> {
        let host = host?;
        let (choosing, summary, closing) = (self.step == Step::Choose, self.step == Step::Summary, self.step == Step::CloseDrives);
        match key {
            // (Not by the Enter that followed the word typed: closing a
            // drive is pressed for.)
            Key::Enter if closing => Some(Outcome::Nothing),
            Key::Enter => Some(self.main(host)),
            Key::Escape if summary || closing => {
                let back = self.back_rect();
                Some(self.click(back.left, back.top, Some(host)))
            }
            Key::Up | Key::Down if choosing && !self.disks.is_empty() => {
                let last = self.disks.len() - 1;
                let to = if key == Key::Up { self.disk.saturating_sub(1) } else { (self.disk + 1).min(last) };
                let at = self.disk_rect(to);
                Some(self.click(at.left, at.top, Some(host)))
            }
            Key::Left | Key::Right if choosing => {
                self.mode = if key == Key::Left { Mode::WholeDisk } else { Mode::FreeSpace };
                Some(Outcome::Redraw)
            }
            key if summary && self.typed() => Some(if self.confirm.key(key, mods) { Outcome::Redraw } else { Outcome::Nothing }),
            _ => None,
        }
    }

    /// Time passed: how far the install is. Whether to paint again.
    pub fn tick(&mut self, host: Option<&dyn Host>) -> bool {
        let Some(host) = host else {
            return false;
        };
        if self.step != Step::Running {
            return false;
        }
        let status = host.status();
        let changed = status != self.status;
        self.status = status;
        match &self.status {
            Status::Done { .. } => self.step = Step::Done,
            Status::Failed(why) => self.step = Step::Failed(why.clone()),
            Status::Idle => self.step = Step::Failed("The install stopped without saying why.".into()),
            Status::Running { .. } => {}
        }
        changed
    }

    // ── What it says ─────────────────────────────────────────────────────

    /// A disk's two lines in the list.
    pub fn disk_lines(&self, index: usize) -> (String, String) {
        let disk = &self.disks[index];
        let title = format!("{}  -  {}, {}", disk.model, size_text(disk.bytes()), kind_text(disk));
        let holds = if disk.runs_otw {
            "OTW is running from this disk".into()
        } else {
            match (&disk.layout, contents(disk)) {
                (Layout::Empty, _) => "Empty".into(),
                (Layout::Gpt(..) | Layout::Mbr(_), lines) => {
                    let names: Vec<String> = lines.iter().map(|line| line.split(": ").nth(1).unwrap_or(line).to_string()).collect();
                    format!("{} partition{}: {}", lines.len(), if lines.len() == 1 { "" } else { "s" }, names.join("; "))
                }
                (Layout::HalfInstall(half), lines) if half.beside => format!("{} partitions beside an install of OTW that was cut off: they are as they were", lines.len()),
                (_, lines) => lines.join("; "),
            }
        };
        let holds = if disk.drives.is_empty() || disk.runs_otw { holds } else { format!("{holds}  -  open here as {}", drives_text(&disk.drives)) };
        (title, holds)
    }

    /// What the choice made means, under the two choices: and whether
    /// it is a refusal.
    pub fn choice_note(&self) -> (String, bool) {
        if self.disks.is_empty() {
            return ("No disk was found.".into(), true);
        }
        match self.preview(self.disk, self.mode) {
            Err(refusal) => (refusal.text(), true),
            Ok(plan) if plan.mode == Mode::WholeDisk && plan.erased.is_empty() => (format!("The disk is empty. OTW takes all of it: drive C: will be {}.", size_text(plan.drive_c.sectors() * 512)), false),
            Ok(plan) if plan.mode == Mode::WholeDisk => {
                let closed = if plan.closes.is_empty() { String::new() } else { format!(" D{} of this OTW {} closed first.", &drives_text(&plan.closes)[1..], if plan.closes.len() == 1 { "is" } else { "are" }) };
                (format!("Everything on this disk is erased: {} partition{} and all the files in them.{closed}", plan.erased.len(), if plan.erased.len() == 1 { "" } else { "s" }), false)
            }
            Ok(plan) => (format!("Nothing on the disk is erased. OTW takes its largest unallocated space: drive C: will be {}.", size_text(plan.drive_c.sectors() * 512)), false),
        }
    }

    /// The summary's lines: each with whether it is something lost.
    pub fn summary_lines(&self) -> Vec<(String, bool)> {
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        let disk = self.disks.get(plan.disk).map(|disk| format!("{} ({}, {})", disk.model, size_text(disk.bytes()), kind_text(disk))).unwrap_or_default();
        let mut lines = vec![(format!("Disk: {disk}"), false), (String::new(), false)];
        if plan.mode == Mode::WholeDisk {
            lines.push(("ERASED - everything on the disk:".into(), true));
            if !plan.closes.is_empty() {
                lines.push((format!("  {}", closed_line(&plan.closes)), true));
            }
            lines.extend(plan.erased.iter().map(|line| (format!("  {line}"), true)));
            if plan.erased.is_empty() && plan.closes.is_empty() {
                lines.push(("  (the disk is empty)".into(), false));
            }
        } else {
            lines.push(("Erased: nothing.".into(), false));
            lines.push(("Stays as it is:".into(), false));
            lines.extend(plan.kept.iter().map(|line| (format!("  {line}"), false)));
        }
        lines.push((String::new(), false));
        lines.push(("OTW makes:".into(), false));
        lines.extend(plan.made.iter().map(|line| (format!("  {line}"), false)));
        lines.push((String::new(), false));
        lines.extend(boot::after_install(plan.mode, plan.start_first).into_iter().map(|line| (line, false)));
        lines
    }

    /// What is asked before drives of this OTW are closed: each line with
    /// whether it is something lost.
    pub fn close_lines(&self) -> Vec<(String, bool)> {
        let Some(plan) = self.plan.as_ref().filter(|plan| !plan.closes.is_empty()) else {
            return Vec::new();
        };
        let drives = drives_text(&plan.closes);
        let (it, is, disappears) = if plan.closes.len() == 1 { ("it", "It is", "It disappears") } else { ("them", "They are", "They disappear") };
        vec![
            (format!("This OTW has {drives} open. {is} on the disk you are about to erase."), false),
            (String::new(), false),
            (format!("If you go on, OTW closes {drives} now. {disappears} from the file manager and from every program, and everything on {it} is erased with the rest of the disk. Nothing brings {it} back."), true),
            (String::new(), false),
            (format!("A program that still has a file open on {drives} stops this, and then nothing is erased: close such programs first."), false),
            (format!("Go on only if nothing on {drives} is needed any more."), false),
        ]
    }

    /// What the last page says.
    pub fn done_lines(&self) -> Vec<(String, bool)> {
        let Status::Done { files, bytes, disk, mode, start_first, asked_here } = &self.status else {
            return Vec::new();
        };
        let mut lines = vec![(format!("OTW is installed on {disk}."), false), (format!("{files} files ({}) were copied and read back from the disk.", size_text(*bytes)), false), (String::new(), false)];
        lines.extend(boot::restart_steps(*mode, *start_first, *asked_here).into_iter().map(|line| (line, false)));
        lines
    }

    /// The fraction done, in thousandths, and the line under the bar.
    pub fn progress(&self) -> (i32, String) {
        match &self.status {
            Status::Running { stage, done, total } if *total > 0 => (((*done).min(*total) as u128 * 1000 / *total as u128) as i32, format!("{} ({} of {})", stage_text(*stage), size_text(*done), size_text(*total))),
            Status::Running { stage, .. } => (0, format!("{}...", stage_text(*stage))),
            _ => (0, String::new()),
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    /// Draw `lines` (wrapped) from `top` to above `bottom`: where the
    /// next line would go. What does not fit is said, not cut silently.
    fn paint_lines(&self, p: &mut Painter<'_>, top: i32, bottom: i32, lines: &[(String, bool)]) -> i32 {
        let wrapped: Vec<(String, bool)> = lines.iter().flat_map(|(line, lost)| if line.is_empty() { vec![(String::new(), false)] } else { wrap(line, self.width()).into_iter().map(|part| (part, *lost)).collect() }).collect();
        let room = ((bottom - top) / LINE).max(1) as usize;
        let mut y = top;
        for (index, (line, lost)) in wrapped.iter().enumerate() {
            if index + 1 == room && wrapped.len() > room {
                p.utext(self.left(), y, &format!("... and {} more lines: make the window larger to read them.", wrapped.len() - index), theme::error(), false);
                return y + LINE;
            }
            p.utext(self.left(), y, line, if *lost { theme::error() } else { theme::text() }, false);
            y += LINE;
        }
        y
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top, width) = (self.left(), r.top + 14, self.width());
        p.utext(left, top, "Install OTW on this computer", theme::text(), true);
        p.utext(left, top + 18, &fit("Copy this OTW, as it is now, from the disk it runs from to one of the computer's disks.", width), theme::text_dim(), false);
        let body = self.body_top();
        let buttons = self.buttons_top() - 10;
        match &self.step {
            Step::Unavailable(why) => {
                self.paint_lines(p, body, r.bottom - 14, &[(why.clone(), false)]);
            }
            Step::Choose => {
                for index in 0..self.disks.len() {
                    let row = self.disk_rect(index);
                    if index == self.disk {
                        theme::rounded(p, row, 4, theme::selection());
                    }
                    let (title, holds) = self.disk_lines(index);
                    p.utext(left, row.top + 3, &fit(&title, width), theme::text(), index == self.disk);
                    p.utext(left, row.top + 3 + LINE, &fit(&holds, width), theme::text_dim(), false);
                }
                for (mode, label) in [(Mode::WholeDisk, "Use the whole disk"), (Mode::FreeSpace, "Use the free space")] {
                    form::choice(p, self.mode_rect(mode), label, self.mode == mode, !self.disks.is_empty());
                }
                let (note, refused) = self.choice_note();
                self.paint_lines(p, self.mode_rect(Mode::WholeDisk).bottom + 12, buttons, &[(note, refused)]);
            }
            Step::Summary => {
                let switch = self.start_first_rect();
                self.paint_lines(p, body, switch.top - 8, &self.summary_lines());
                form::switch(p, switch, self.plan.as_ref().is_some_and(|plan| plan.start_first), true, boot::START_FIRST);
                if self.typed() {
                    let field = self.confirm_rect();
                    p.utext(left, field.top + 5, &format!("Type {CONFIRM_WORD} to erase the disk:"), theme::error(), true);
                    form::field(p, field, &self.confirm, true, true);
                }
                form::button(p, self.back_rect(), "Back", false, true);
            }
            Step::CloseDrives => {
                self.paint_lines(p, body, buttons, &self.close_lines());
                form::button(p, self.back_rect(), "Back", false, true);
            }
            Step::Running => {
                let (thousandths, line) = self.progress();
                let bar = Rect::sized(left, body + 8, width.min(420), 10);
                theme::rounded(p, bar, 5, theme::well());
                if thousandths > 0 {
                    theme::rounded(p, Rect::sized(bar.left, bar.top, (bar.width() * thousandths / 1000).max(10), bar.height()), 5, theme::accent_strong());
                }
                p.utext(left, bar.bottom + 10, &fit(&line, width), theme::text(), false);
                self.paint_lines(p, bar.bottom + 10 + 2 * LINE, buttons, &[(RUNNING_NOTE.into(), false)]);
            }
            Step::Done => {
                self.paint_lines(p, body, buttons, &self.done_lines());
            }
            Step::Failed(why) => {
                self.paint_lines(p, body, buttons, &[("OTW was not installed.".into(), true), (why.clone(), true)]);
            }
        }
        let (label, enabled) = self.main_button();
        if !label.is_empty() {
            form::button(p, self.main_rect(), label, true, enabled);
        }
    }
}

/// Whether to offer the install on the desktop: OTW runs from a USB
/// disk, and a disk that is not one could take it.
pub fn worth_offering(survey: &Survey) -> bool {
    let usable = |index: usize| [Mode::FreeSpace, Mode::WholeDisk].into_iter().any(|mode| plan(&survey.disks, index, mode, &survey.needs, &mut placeholder()).is_ok());
    survey.disks.iter().any(|disk| disk.runs_otw && disk.removable) && survey.disks.iter().enumerate().any(|(index, disk)| !disk.removable && usable(index))
}

/// The file in the user's profile that says the offer was made.
pub const OFFERED_FILE: &str = "OTW\\install-offered.txt";

// ── The shell's side ─────────────────────────────────────────────────────

impl super::Shell {
    /// Install through `host` (the kernel; none where OTW runs on
    /// another system).
    pub fn set_install_host(&mut self, host: Box<dyn Host>) {
        self.install_host = Some(host);
        // The desktop may have looked before the kernel said what it has.
        self.install_offer_looked = false;
    }

    /// The Install OTW page, when the Settings window has made it.
    pub fn install_page(&self) -> Option<&Page> {
        self.settings.as_ref()?.install.as_ref()
    }

    /// Show the page: the disks read now, unless a summary is being
    /// read or an install runs.
    pub(super) fn show_install(&mut self) {
        let host = self.install_host.as_deref();
        let window = self.settings.as_mut().expect("open");
        let kept = window.install.as_ref().is_some_and(|page| matches!(page.step, Step::Summary | Step::CloseDrives | Step::Running));
        if !kept {
            window.install = Some(Page::new(window.content_rect(), host));
        }
    }

    fn install_outcome(&mut self, outcome: Outcome) {
        if outcome == Outcome::Restart {
            self.restart = true;
        }
    }

    pub(super) fn install_click(&mut self, x: i32, y: i32) {
        let host = self.install_host.as_deref();
        let Some(page) = self.settings.as_mut().and_then(|window| window.install.as_mut()) else {
            return;
        };
        let outcome = page.click(x, y, host);
        self.install_outcome(outcome);
    }

    /// A key for the page: whether it took it.
    pub(super) fn install_key(&mut self, key: Key, mods: Mods) -> bool {
        let host = self.install_host.as_deref();
        let Some(page) = self.settings.as_mut().and_then(|window| window.install.as_mut()) else {
            return false;
        };
        match page.key(key, mods, host) {
            None => false,
            Some(outcome) => {
                self.install_outcome(outcome);
                true
            }
        }
    }

    /// Time passed: an install under way moves on.
    pub(super) fn tick_install(&mut self) -> bool {
        let host = self.install_host.as_deref();
        self.settings.as_mut().and_then(|window| window.install.as_mut()).is_some_and(|page| page.tick(host))
    }

    /// Once, on the desktop of an OTW started from a USB disk on a
    /// computer with a disk that could take it: a notice that opens the
    /// page. Whether one was posted.
    pub(super) fn offer_install(&mut self) -> bool {
        if self.install_offer_looked || self.login.is_some() {
            return false;
        }
        self.install_offer_looked = true;
        let (Some(host), Some(volume)) = (self.install_host.as_deref(), self.volume.as_ref()) else {
            return false;
        };
        let token = self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy);
        let local = crate::win32::security::profile::Folders::of(&token).local;
        let path = super::volume::parse_path(&format!("{local}\\{OFFERED_FILE}"));
        if volume.read(&path).is_ok() || !host.survey().is_ok_and(|survey| worth_offering(&survey)) {
            return false;
        }
        // Its folder first (a new profile has none). An offer that cannot
        // be remembered is not made: it would come back at every start.
        for depth in 1..path.len() {
            if !volume.is_dir(&path[..depth]) {
                let _ = volume.create_dir(&path[..depth]);
            }
        }
        if volume.write(&path, b"offered\r\n").is_err() {
            return false;
        }
        use super::notice::{Action, App, Notice};
        let section = super::settings::Section::Install;
        self.post_notice(
            Notice::new(App::new("otw.install", "Install OTW"), "Install OTW on this computer?", "OTW is running from a USB disk. It can be put on one of this computer's disks.")
                .glyph(section.icon())
                .action(Action::Settings(section))
                .choice("Open Install OTW", Action::Settings(section))
                .choice("Not now", Action::Dismiss),
        );
        true
    }
}
