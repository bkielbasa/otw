//! Task Manager (Ctrl+Shift+Esc, or the Menu button's "Task Manager"):
//! the processes running, with their user, processor time, memory,
//! threads, handles and window title; "End task" and "End process tree";
//! and the processors' and memory's graphs. Like Windows' it stays on top
//! of the other windows.
//!
//! "End task" asks the program to close (WM_CLOSE to its windows) and
//! ends it (TerminateProcess) if it is still there five seconds later, or
//! at once when it does not respond or has no window. A standard user
//! ends only their own programs; ending another user's (or an elevated
//! one) takes an administrator's rights, asked for first.
//!
//! The figures come from `win32::procs` (what each process tells of
//! itself) and `platform::load` (the kernel's count of the processors'
//! time). The window is plain state with its layout, a `Sampler` turns
//! two readings into percentages, the shell's part comes last.
//!
//! Here too: the dialog a window that stopped responding gets when it is
//! clicked ("Wait" or "Close the program").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};
use crate::win32::collate;

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use super::form::{self, BUTTON_H};
use super::icons::{self, Builtin};
use super::{about::size_text, fit, Button, Key, Mods, Shell, CAPTION, CAPTION_BUTTON, taskbar_height};
use crate::platform::load;
use crate::win32::gfx::Rect;
use crate::win32::procs::{self, Info};
use crate::win32::theme;
use crate::win32::user::{Painter, Zoom};
use super::panel::Scale;

const WIDTH: i32 = 760;
const HEIGHT: i32 = 500;
const ROW: i32 = 20;
const HEADER: i32 = 22;
/// How long a program asked to close has before it is ended.
pub const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// How often the figures are read again.
pub const REFRESH: Duration = Duration::from_secs(1);
/// The graphs' length: a minute of readings.
pub const HISTORY: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Processes,
    Performance,
}

pub const TABS: [Tab; 2] = [Tab::Processes, Tab::Performance];

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Processes => "Processes",
            Self::Performance => "Performance",
        }
    }
}

/// The columns of the process list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Pid,
    User,
    Cpu,
    Memory,
    Threads,
    Handles,
    Title,
}

pub const COLUMNS: [(Column, &str, i32); 8] = [
    (Column::Name, "Name", 150),
    (Column::Pid, "PID", 52),
    (Column::User, "User", 86),
    (Column::Cpu, "CPU", 46),
    (Column::Memory, "Memory", 76),
    (Column::Threads, "Threads", 56),
    (Column::Handles, "Handles", 58),
    (Column::Title, "Window title", 0),
];

/// A process as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub user: String,
    /// Percent of all the processors.
    pub cpu: f32,
    pub memory: u64,
    pub threads: u32,
    pub handles: u32,
    pub title: String,
    pub hung: bool,
    pub elevated: bool,
}

/// Two readings of the processors' time make a percentage: what each
/// process (and the machine) used since the last one.
#[derive(Debug, Default)]
pub struct Sampler {
    last: Option<Reading>,
}

#[derive(Clone, Debug, Default)]
struct Reading {
    /// Microseconds of the clock, and of the processors (busy, all).
    at: u64,
    busy: u64,
    total: u64,
    processes: BTreeMap<u32, u64>,
}

impl Sampler {
    /// Take a reading: (each process's share, the machine's), percent of
    /// all the processors since the last reading (none the first time).
    pub fn sample(&mut self, at: u64, cpus: usize, machine: Option<(u64, u64)>, processes: BTreeMap<u32, u64>) -> (BTreeMap<u32, f32>, f32) {
        let (busy, total) = machine.unwrap_or((0, at * cpus as u64));
        let now = Reading { at, busy, total, processes };
        let mut shares = BTreeMap::new();
        let mut machine_share = 0.0;
        if let Some(last) = &self.last {
            let span = (now.at.saturating_sub(last.at) * cpus.max(1) as u64).max(1) as f32;
            for (pid, &time) in &now.processes {
                let before = last.processes.get(pid).copied().unwrap_or(time);
                shares.insert(*pid, (time.saturating_sub(before) as f32 * 100.0 / span).min(100.0));
            }
            let all = now.total.saturating_sub(last.total).max(1) as f32;
            machine_share = if machine.is_some() { (now.busy.saturating_sub(last.busy) as f32 * 100.0 / all).min(100.0) } else { shares.values().sum::<f32>().min(100.0) };
        }
        self.last = Some(now);
        (shares, machine_share)
    }
}

/// The machine as the Performance tab shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    pub cpus: usize,
    pub cpu: f32,
    pub memory_total: u64,
    pub memory_used: u64,
    pub uptime: Duration,
    pub processes: usize,
    pub threads: usize,
    pub handles: usize,
}

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// End this process (End task).
    EndTask(u32),
    /// End this process and those it started (End process tree).
    EndTree(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Caption,
    Tab(Tab),
    Header(Column),
    Row(usize),
    EndTask,
    EndTree,
    Body,
}

pub struct Window {
    pub rect: Rect,
    pub tab: Tab,
    pub rows: Vec<Row>,
    pub selected: Option<u32>,
    /// The first row shown.
    pub scroll: usize,
    pub sort: Column,
    pub descending: bool,
    pub machine: Machine,
    /// The processors' and memory's use, percent, oldest first.
    pub cpu_history: VecDeque<f32>,
    pub memory_history: VecDeque<f32>,
    /// The caption is being dragged, grabbed at this offset.
    pub drag: Option<(i32, i32)>,
    pub message: Option<(String, bool)>,
    pub sampler: Sampler,
    pub refreshed: Option<Instant>,
    /// The scale it is drawn at (#1802): `rect` is on the screen, the rest
    /// is laid out at 100 % in [`Self::area`] and drawn through
    /// [`Self::zoom`].
    pub scale: Scale,
}

impl Window {
    pub fn new(screen: (i32, i32)) -> Self {
        let scale = Scale::shell();
        let (w, h) = (scale.px(WIDTH).min(screen.0), scale.px(HEIGHT).min(screen.1 - taskbar_height()));
        let x = ((screen.0 - w) / 2).max(0) + scale.px(20);
        let y = ((screen.1 - taskbar_height() - h) / 2).max(0);
        Self {
            rect: Rect::sized(x.min((screen.0 - w).max(0)), y, w, h),
            tab: Tab::Processes,
            rows: Vec::new(),
            selected: None,
            scroll: 0,
            sort: Column::Name,
            descending: false,
            machine: Machine::default(),
            cpu_history: VecDeque::new(),
            memory_history: VecDeque::new(),
            drag: None,
            message: None,
            sampler: Sampler::default(),
            refreshed: None,
            scale,
        }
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

    /// Where a part of the 100 % layout is on the screen.
    pub fn on_screen(&self, rect: Rect) -> Rect {
        self.zoom().rect(rect)
    }

    /// The processes now (`infos`), each one's share of the processors and
    /// the machine's (`shares`, `machine`), whether each answers
    /// (`hung`).
    pub fn show(&mut self, infos: &[Info], shares: &BTreeMap<u32, f32>, hung: &dyn Fn(&Info) -> bool, machine: Machine) {
        self.rows = infos
            .iter()
            .map(|info| Row {
                pid: info.pid,
                parent: info.parent,
                name: info.name().to_string(),
                user: info.token.user.name.clone(),
                cpu: shares.get(&info.pid).copied().unwrap_or(0.0),
                memory: info.private.max(info.working_set),
                threads: info.threads.len() as u32,
                handles: info.handles,
                title: info.title().unwrap_or("").to_string(),
                hung: hung(info),
                elevated: info.token.elevated,
            })
            .collect();
        self.sort_rows();
        if self.selected.is_some_and(|pid| !self.rows.iter().any(|r| r.pid == pid)) {
            self.selected = None;
        }
        push(&mut self.cpu_history, machine.cpu);
        let memory = if machine.memory_total > 0 { machine.memory_used as f32 * 100.0 / machine.memory_total as f32 } else { 0.0 };
        push(&mut self.memory_history, memory);
        self.machine = machine;
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(self.visible_rows()));
    }

    pub fn sort_rows(&mut self) {
        let key = self.sort;
        self.rows.sort_by(|a, b| {
            let order = match key {
                Column::Name => collate::compare(&a.name, &b.name),
                Column::Pid => a.pid.cmp(&b.pid),
                Column::User => collate::compare(&a.user, &b.user),
                Column::Cpu => a.cpu.partial_cmp(&b.cpu).unwrap_or(core::cmp::Ordering::Equal),
                Column::Memory => a.memory.cmp(&b.memory),
                Column::Threads => a.threads.cmp(&b.threads),
                Column::Handles => a.handles.cmp(&b.handles),
                Column::Title => collate::compare(&a.title, &b.title),
            };
            let order = order.then(a.pid.cmp(&b.pid));
            if self.descending { order.reverse() } else { order }
        });
    }

    /// Sort by `column` (again: the other way round).
    pub fn sort_by(&mut self, column: Column) {
        if self.sort == column {
            self.descending = !self.descending;
        } else {
            self.sort = column;
            // Figures are wanted biggest first.
            self.descending = matches!(column, Column::Cpu | Column::Memory | Column::Threads | Column::Handles);
        }
        self.sort_rows();
    }

    pub fn selected_row(&self) -> Option<&Row> {
        let pid = self.selected?;
        self.rows.iter().find(|r| r.pid == pid)
    }

    /// Whether `pid` may be ended at all (not the system's own).
    pub fn endable(pid: u32) -> bool {
        pid != procs::api::IDLE_PID && pid != procs::api::SYSTEM_PID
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

    fn inner(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 12, r.top + 3 + CAPTION + 10, r.right - 12, r.bottom - 12)
    }

    pub fn tab_rect(&self, tab: Tab) -> Rect {
        let i = TABS.iter().position(|&t| t == tab).unwrap_or(0) as i32;
        let inner = self.inner();
        Rect::sized(inner.left + i * 112, inner.top, 106, BUTTON_H)
    }

    /// The process list (its header and rows).
    pub fn list_rect(&self) -> Rect {
        let inner = self.inner();
        Rect::new(inner.left, inner.top + BUTTON_H + 10, inner.right, inner.bottom - BUTTON_H - 10)
    }

    pub fn column_rects(&self) -> Vec<(Column, Rect)> {
        let list = self.list_rect();
        let mut x = list.left;
        COLUMNS
            .iter()
            .map(|&(column, _, width)| {
                let right = if width == 0 { list.right } else { (x + width).min(list.right) };
                let rect = Rect::new(x, list.top, right, list.top + HEADER);
                x = right;
                (column, rect)
            })
            .collect()
    }

    pub fn visible_rows(&self) -> usize {
        ((self.list_rect().height() - HEADER) / ROW).max(1) as usize
    }

    /// Row `index` of the list (when shown).
    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        if index < self.scroll || index >= self.scroll + self.visible_rows() {
            return None;
        }
        let list = self.list_rect();
        let top = list.top + HEADER + (index - self.scroll) as i32 * ROW;
        Some(Rect::new(list.left, top, list.right, top + ROW))
    }

    pub fn end_task_rect(&self) -> Rect {
        let inner = self.inner();
        Rect::sized(inner.right - 110, inner.bottom - BUTTON_H, 110, BUTTON_H)
    }

    pub fn end_tree_rect(&self) -> Rect {
        let end = self.end_task_rect();
        Rect::sized(end.left - 10 - 140, end.top, 140, BUTTON_H)
    }

    /// What is at (x, y) on the screen.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let (x, y) = self.point(x, y);
        if self.close_rect().contains(x, y) {
            return Some(Hit::Close);
        }
        if self.caption_rect().contains(x, y) {
            return Some(Hit::Caption);
        }
        if let Some(&tab) = TABS.iter().find(|&&t| self.tab_rect(t).contains(x, y)) {
            return Some(Hit::Tab(tab));
        }
        if self.tab == Tab::Processes {
            if self.end_task_rect().contains(x, y) {
                return Some(Hit::EndTask);
            }
            if self.end_tree_rect().contains(x, y) {
                return Some(Hit::EndTree);
            }
            if let Some((column, _)) = self.column_rects().into_iter().find(|(_, r)| r.contains(x, y)) {
                return Some(Hit::Header(column));
            }
            if let Some(index) = (self.scroll..self.rows.len()).find(|&i| self.row_rect(i).is_some_and(|r| r.contains(x, y))) {
                return Some(Hit::Row(index));
            }
        }
        Some(Hit::Body)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        match self.hit(x, y) {
            None | Some(Hit::Body) => Outcome::Nothing,
            Some(Hit::Close) => Outcome::Close,
            Some(Hit::Caption) => {
                self.drag = Some((x - self.rect.left, y - self.rect.top));
                Outcome::Nothing
            }
            Some(Hit::Tab(tab)) => {
                self.tab = tab;
                Outcome::Redraw
            }
            Some(Hit::Header(column)) => {
                self.sort_by(column);
                Outcome::Redraw
            }
            Some(Hit::Row(index)) => {
                self.selected = self.rows.get(index).map(|r| r.pid);
                Outcome::Redraw
            }
            Some(Hit::EndTask) => self.end(false),
            Some(Hit::EndTree) => self.end(true),
        }
    }

    fn end(&self, tree: bool) -> Outcome {
        match self.selected.filter(|&pid| Self::endable(pid)) {
            Some(pid) if tree => Outcome::EndTree(pid),
            Some(pid) => Outcome::EndTask(pid),
            None => Outcome::Nothing,
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if key == Key::F4 && mods.alt {
            return Outcome::Close;
        }
        if key == Key::Tab && mods.ctrl {
            self.tab = if self.tab == Tab::Processes { Tab::Performance } else { Tab::Processes };
            return Outcome::Redraw;
        }
        if self.tab != Tab::Processes || self.rows.is_empty() {
            return Outcome::Nothing;
        }
        let at = self.selected.and_then(|pid| self.rows.iter().position(|r| r.pid == pid));
        let page = self.visible_rows();
        let last = self.rows.len() - 1;
        let to = match key {
            Key::Up => at.map_or(0, |i| i.saturating_sub(1)),
            Key::Down => at.map_or(0, |i| (i + 1).min(last)),
            Key::PageUp => at.map_or(0, |i| i.saturating_sub(page)),
            Key::PageDown => at.map_or(0, |i| (i + page).min(last)),
            Key::Home => 0,
            Key::End => last,
            Key::Delete => return self.end(mods.shift),
            _ => return Outcome::Nothing,
        };
        self.selected = Some(self.rows[to].pid);
        if to < self.scroll {
            self.scroll = to;
        } else if to >= self.scroll + page {
            self.scroll = to + 1 - page;
        }
        Outcome::Redraw
    }

    pub fn wheel(&mut self, lines: i32) {
        let max = self.rows.len().saturating_sub(self.visible_rows());
        self.scroll = (self.scroll as i32 - lines * 3).clamp(0, max as i32) as usize;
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

    pub fn paint(&self, p: &mut Painter<'_>, active: bool) {
        p.zoomed(self.zoom(), |p| self.paint_zoomed(p, active));
    }

    /// Drawn as laid out, at 100 % ([`Self::area`]).
    fn paint_zoomed(&self, p: &mut Painter<'_>, active: bool) {
        Shell::paint_frame(p, self.area(), self.caption_rect(), "Task Manager", Some(&icons::builtin(Builtin::Tasks)), active, &[(self.close_rect(), theme::GLYPH_CLOSE)]);
        for tab in TABS {
            form::choice(p, self.tab_rect(tab), tab.label(), self.tab == tab, true);
        }
        match self.tab {
            Tab::Processes => self.paint_processes(p),
            Tab::Performance => self.paint_performance(p),
        }
    }

    fn paint_processes(&self, p: &mut Painter<'_>) {
        let list = self.list_rect();
        theme::rounded_box(p, list, 3, theme::well(), theme::border());
        for (column, rect) in self.column_rects() {
            let label = COLUMNS.iter().find(|c| c.0 == column).map_or("", |c| c.1);
            let mut text = String::from(label);
            if column == self.sort {
                text.push_str(if self.descending { " v" } else { " ^" });
            }
            let right = matches!(column, Column::Pid | Column::Cpu | Column::Memory | Column::Threads | Column::Handles);
            cell(p, rect, &text, theme::text_dim(), right, true);
        }
        p.hline(list.left + 1, list.right - 1, list.top + HEADER - 1, theme::border());
        for (index, row) in self.rows.iter().enumerate() {
            let Some(rect) = self.row_rect(index) else { continue };
            if self.selected == Some(row.pid) {
                p.fill(Rect::new(rect.left + 1, rect.top, rect.right - 1, rect.bottom), theme::selection());
            }
            let colour = if row.hung { theme::warning() } else { theme::text() };
            let title = if row.hung { format!("{} (Not responding)", row.title).trim_start().to_string() } else { row.title.clone() };
            for (column, header) in self.column_rects() {
                let cellr = Rect::new(header.left, rect.top, header.right, rect.bottom);
                let (text, right) = match column {
                    Column::Name => (row.name.clone(), false),
                    Column::Pid => (row.pid.to_string(), true),
                    Column::User => (row.user.clone(), false),
                    Column::Cpu => (format!("{:.0}%", row.cpu), true),
                    Column::Memory => (size_text(row.memory), true),
                    Column::Threads => (row.threads.to_string(), true),
                    Column::Handles => (row.handles.to_string(), true),
                    Column::Title => (title.clone(), false),
                };
                cell(p, cellr, &text, colour, right, false);
            }
        }
        let inner = self.inner();
        let m = &self.machine;
        let status = format!("Processes: {}   CPU: {:.0}%   Memory: {:.0}%", self.rows.len(), m.cpu, self.memory_history.back().copied().unwrap_or(0.0));
        let note = self.message.as_ref().map_or(status, |(text, _)| text.clone());
        let failed = self.message.as_ref().is_some_and(|m| m.1);
        form::note(p, inner.left, inner.bottom - BUTTON_H + 5, self.end_tree_rect().left - inner.left - 10, &note, failed);
        let enabled = self.selected.is_some_and(Self::endable);
        form::button(p, self.end_tree_rect(), "End process tree", false, enabled);
        form::button(p, self.end_task_rect(), "End task", true, enabled);
    }

    fn paint_performance(&self, p: &mut Painter<'_>) {
        let inner = self.inner();
        let m = &self.machine;
        let top = inner.top + BUTTON_H + 14;
        let graph_h = ((inner.bottom - top - 90) / 2).max(40);
        let cpu = Rect::new(inner.left, top + 18, inner.right, top + 18 + graph_h);
        p.utext(inner.left, top, &format!("CPU   {:.0}%   ({} processors)", m.cpu, m.cpus), theme::text(), true);
        graph(p, cpu, &self.cpu_history, theme::accent());
        let mem_top = cpu.bottom + 14;
        let memory = Rect::new(inner.left, mem_top + 18, inner.right, mem_top + 18 + graph_h);
        p.utext(inner.left, mem_top, &format!("Memory   {} of {} in use", size_text(m.memory_used), size_text(m.memory_total)), theme::text(), true);
        graph(p, memory, &self.memory_history, 0xB070FF);
        let seconds = m.uptime.as_secs();
        let uptime = format!("{}:{:02}:{:02}:{:02}", seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
        let facts = [
            ("Up time", uptime),
            ("Processors", m.cpus.to_string()),
            ("Processes", m.processes.to_string()),
            ("Threads", m.threads.to_string()),
            ("Handles", m.handles.to_string()),
        ];
        let y = memory.bottom + 12;
        let column = (inner.width() / facts.len() as i32).max(80);
        for (i, (label, value)) in facts.iter().enumerate() {
            let x = inner.left + i as i32 * column;
            p.utext(x, y, label, theme::text_dim(), false);
            p.utext(x, y + 16, value, theme::text(), true);
        }
    }
}

fn push(history: &mut VecDeque<f32>, value: f32) {
    history.push_back(value);
    while history.len() > HISTORY {
        history.pop_front();
    }
}

/// A cell of the list: its text cut to fit, left or right aligned.
fn cell(p: &mut Painter<'_>, rect: Rect, text: &str, colour: u32, right: bool, bold: bool) {
    let width = rect.width() - 12;
    let shown = fit(text, width);
    let x = if right { rect.right - 6 - glyphs::width(&shown) } else { rect.left + 6 };
    p.utext(x, rect.top + (rect.height() - 13) / 2, &shown, colour, bold);
}

/// A graph of percentages, the newest at the right.
fn graph(p: &mut Painter<'_>, rect: Rect, values: &VecDeque<f32>, colour: u32) {
    theme::rounded_box(p, rect, 3, theme::well(), theme::border());
    let inside = Rect::new(rect.left + 1, rect.top + 1, rect.right - 1, rect.bottom - 1);
    for q in 1..4 {
        p.hline(inside.left, inside.right, inside.top + inside.height() * q / 4, theme::scroll_track());
    }
    let step = inside.width() as f32 / (HISTORY - 1) as f32;
    let y_of = |v: f32| inside.bottom - 1 - ((v.clamp(0.0, 100.0) / 100.0) * (inside.height() - 2) as f32) as i32;
    let offset = HISTORY - values.len();
    let mut last: Option<(i32, i32)> = None;
    for (i, &v) in values.iter().enumerate() {
        let x = inside.left + ((i + offset) as f32 * step) as i32;
        let y = y_of(v);
        // The area under the line, then the line.
        if let Some((lx, _)) = last {
            for xx in lx..=x {
                p.vline(xx, y.min(inside.bottom - 1), inside.bottom - 1, dim(colour));
            }
        }
        if let Some((lx, ly)) = last {
            line(p, lx, ly, x, y, colour);
        }
        last = Some((x, y));
    }
}

fn dim(colour: u32) -> u32 {
    let c = |shift: u32| ((colour >> shift) & 0xFF) / 4;
    c(16) << 16 | c(8) << 8 | c(0)
}

fn line(p: &mut Painter<'_>, x0: i32, y0: i32, x1: i32, y1: i32, colour: u32) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    for s in 0..=steps {
        let x = x0 + (x1 - x0) * s / steps;
        let y = y0 + (y1 - y0) * s / steps;
        p.pixel(x, y, colour);
        p.pixel(x, y - 1, colour);
    }
}

/// What washing a window out needs of it ([`ghost`]): taken with its
/// program's lock, kept by the desktop to ghost the window as it last was
/// while the program keeps its lock (#563).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ghost {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub style: u32,
    pub ex_style: u32,
    /// The program draws its own frame (`nc_override`): no caption to
    /// write on.
    pub own_frame: bool,
    pub title: String,
}

impl Ghost {
    pub fn of(window: &crate::win32::GuestWindow) -> Self {
        Self {
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
            style: window.style,
            ex_style: window.ex_style,
            own_frame: window.nc_override.is_some(),
            title: window.title.clone(),
        }
    }
}

/// Show a window that does not respond as Windows does: washed out, its
/// caption saying "(Not responding)" (the program draws nothing now).
pub fn ghost(frame: &mut crate::win32::gfx::Surface, window: &Ghost) {
    use crate::win32::user::{frame_width, CAPTION_BUTTON, CAPTION_HEIGHT, WS_CAPTION};
    let (w, h) = (window.width, window.height);
    let area = Rect::new(window.x.max(0), window.y.max(0), (window.x + w).min(frame.width), (window.y + h).min(frame.height));
    for y in area.top..area.bottom {
        let row = (y * frame.width) as usize;
        for x in area.left..area.right {
            let pixel = &mut frame.pixels[row + x as usize];
            let c = *pixel;
            let mix = |shift: u32| (((c >> shift) & 0xFF) + 0xE0) / 2;
            *pixel = mix(16) << 16 | mix(8) << 8 | mix(0);
        }
    }
    if window.style & WS_CAPTION != WS_CAPTION || window.own_frame {
        return;
    }
    let border = frame_width(window.style, window.ex_style);
    // Room for the caption's buttons, which stay.
    let bar = Rect::new(window.x + border, window.y + border, window.x + w - border - 3 * CAPTION_BUTTON.0, window.y + border + CAPTION_HEIGHT);
    if bar.width() <= 20 {
        return;
    }
    let clip = crate::win32::gfx::Region::from_rect(frame.bounds());
    let mut p = Painter { surface: frame, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    // (The program's icon at its left stays.)
    p.fill(Rect::new(bar.left + 19, bar.top, bar.right, bar.bottom), theme::caption_inactive());
    let title = if window.title.is_empty() { String::from("(Not responding)") } else { format!("{} (Not responding)", window.title) };
    p.utext(bar.left + 20, bar.top + (CAPTION_HEIGHT - 13) / 2, &fit(&title, bar.width() - 24), theme::caption_text_active(), false);
}

// ── The shell's side ─────────────────────────────────────────────────────

/// A program asked to close by End task: when it is ended if it has not
/// closed by then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closing {
    pub pid: u32,
    pub deadline: Instant,
}

impl Shell {
    /// The Task Manager window, when open.
    pub fn task_manager(&self) -> Option<&Window> {
        self.taskmgr.as_ref()
    }

    /// Open Task Manager (or bring it back): it takes the keyboard.
    pub fn open_task_manager(&mut self) {
        if self.taskmgr.is_none() {
            self.taskmgr = Some(Window::new(self.screen));
        }
        self.menu = None;
        self.commit_rename();
        self.taskmgr_focus = true;
        self.refresh_task_manager();
    }

    pub(super) fn close_task_manager(&mut self) {
        self.taskmgr = None;
        self.taskmgr_focus = false;
    }

    /// Read the processes and the machine again.
    pub fn refresh_task_manager(&mut self) {
        let Some(window) = self.taskmgr.as_mut() else {
            return;
        };
        let mut infos = vec![procs::api::system_process(procs::api::IDLE_PID), procs::api::system_process(procs::api::SYSTEM_PID)];
        infos.extend(procs::snapshot());
        let cpus = load::cpu_count();
        let times: BTreeMap<u32, u64> = infos
            .iter()
            .filter(|i| i.pid != procs::api::IDLE_PID)
            .map(|i| (i.pid, load::process_times(i.pid).map_or(0, |(u, k)| u + k)))
            .collect();
        let machine_times = load::cpu_times().map(|(all, _)| (all.busy(), all.total()));
        let (mut shares, cpu) = window.sampler.sample(load::uptime_us(), cpus, machine_times, times);
        shares.insert(procs::api::IDLE_PID, (100.0 - cpu).max(0.0));
        let (total, free) = load::memory().unwrap_or((0, 0));
        let used = if total > 0 { total - free } else { infos.iter().map(|i| i.private).sum() };
        let machine = Machine {
            cpus,
            cpu,
            memory_total: total.max(used),
            memory_used: used,
            uptime: Duration::from_micros(load::uptime_us()),
            processes: infos.len(),
            threads: infos.iter().map(|i| i.threads.len()).sum(),
            handles: infos.iter().map(|i| i.handles as usize).sum(),
        };
        let now = procs::now();
        window.show(&infos, &shares, &|info: &Info| info.hung(now), machine);
        window.refreshed = Some(crate::shell::now());
    }

    /// Time passed: the figures every second, and programs asked to close
    /// that did not are ended. Whether the window changed.
    pub(super) fn tick_task_manager(&mut self) -> bool {
        let now = crate::shell::now();
        let mut changed = false;
        let due: Vec<u32> = self.closing.iter().filter(|c| now >= c.deadline).map(|c| c.pid).collect();
        self.closing.retain(|c| now < c.deadline);
        for pid in due {
            if procs::find(pid).is_some() || crate::win32::kobj::exit_code(pid).is_none() && crate::win32::kobj::known_process(pid) {
                procs::terminate(pid, 1);
                changed = true;
            }
        }
        let stale = changed || self.taskmgr.as_ref().is_some_and(|w| w.refreshed.is_none_or(|at| now.duration_since(at) >= REFRESH));
        if stale {
            self.refresh_task_manager();
            changed = true;
        }
        changed
    }

    /// A press over Task Manager (it is on top of everything but menus and
    /// dialogs): None when it is not there.
    pub(super) fn task_manager_down(&mut self, x: i32, y: i32, button: Button) -> Option<super::PointerOutcome> {
        if !self.taskmgr.as_ref().is_some_and(|w| w.rect.contains(x, y)) {
            self.taskmgr_focus = false;
            return None;
        }
        self.taskmgr_focus = true;
        self.commit_rename();
        if button == Button::Left {
            let outcome = self.taskmgr.as_mut().expect("open").click(x, y);
            self.task_manager_outcome(outcome);
        }
        Some(super::PointerOutcome::Handled)
    }

    /// A key while Task Manager has the keyboard.
    pub(super) fn task_manager_key(&mut self, key: Key, mods: Mods) -> bool {
        let Some(window) = self.taskmgr.as_mut() else {
            return false;
        };
        let outcome = window.key(key, mods);
        let handled = outcome != Outcome::Nothing;
        self.task_manager_outcome(outcome);
        handled
    }

    pub(super) fn task_manager_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Close => self.close_task_manager(),
            Outcome::EndTask(pid) => self.end_processes(vec![pid], false),
            Outcome::EndTree(pid) => {
                let all = procs::snapshot();
                let name = all.iter().find(|i| i.pid == pid).map_or_else(String::new, |i| i.name().to_string());
                let tree = procs::tree(pid, &all);
                let text = format!(
                    "Do you want to end the process tree of {name}?\n\nIf an open program is associated with this process, it will close and you will lose any unsaved data. This ends {} {}.",
                    tree.len(),
                    if tree.len() == 1 { "process" } else { "processes" }
                );
                self.confirm_end_tree(pid, &text);
            }
        }
    }

    /// End task on `pids` (`now`: at once, without asking them first), or
    /// ask for an administrator when the user may not end them all.
    pub(super) fn end_processes(&mut self, pids: Vec<u32>, now: bool) {
        let token = self.acting_token();
        let infos: Vec<Info> = pids.iter().filter_map(|&pid| procs::find(pid)).collect();
        if infos.iter().any(|info| !procs::may_end(&token, &info.token)) && !token.elevated {
            return self.elevate_then(super::Pending::EndTasks(pids, now), "Task Manager", "OTW Task Manager");
        }
        self.end_processes_with(&pids, now, &token);
    }

    /// End `pids` with the rights of `token` (an administrator's, when
    /// agreed to).
    pub(super) fn end_processes_with(&mut self, pids: &[u32], now: bool, token: &crate::win32::security::Token) {
        let mut ended = Vec::new();
        let mut denied = Vec::new();
        let at = procs::now();
        for &pid in pids {
            let Some(info) = procs::find(pid) else { continue };
            if !procs::may_end(token, &info.token) {
                denied.push(info.name().to_string());
                continue;
            }
            // A program that answers is asked to close first.
            if !now && !info.hung(at) && procs::ask_to_close(pid) {
                self.closing.retain(|c| c.pid != pid);
                self.closing.push(Closing { pid, deadline: crate::shell::now() + CLOSE_WAIT });
                ended.push(info.name().to_string());
                continue;
            }
            procs::terminate(pid, 1);
            ended.push(info.name().to_string());
        }
        let message = if !denied.is_empty() {
            Some((format!("Access is denied: {} runs as another user.", denied.join(", ")), true))
        } else {
            None
        };
        if let Some(window) = self.taskmgr.as_mut() {
            window.message = message;
        }
        self.refresh_task_manager();
    }

    fn confirm_end_tree(&mut self, pid: u32, text: &str) {
        self.dialog = Some(self.make_dialog("Task Manager", text, super::DialogKind::Confirm(super::Confirmed::EndTree(pid))));
    }

    // ── Programs that stop responding ────────────────────────────────────

    fn show_not_responding(&mut self, pid: u32, name: &str) {
        let text = format!("{name} is not responding.\n\nIf you close the program, you might lose information.");
        self.dialog = Some(self.make_dialog(name, &text, super::DialogKind::Hung(pid)));
    }

    /// The user clicked a window of process `pid` that does not respond:
    /// offer to close the program, unless they chose to wait on it
    /// already (until it answers again).
    pub fn program_not_responding(&mut self, pid: u32) {
        if self.waited.contains(&pid) || self.dialog.is_some() {
            return;
        }
        let Some(info) = procs::find(pid) else { return };
        let name = info.title().map(str::to_string).unwrap_or_else(|| info.name().to_string());
        self.show_not_responding(pid, &name);
    }

    /// The user asked the window in front to close (Alt+F4) and its
    /// process `pid` does not respond (#872): offer to close the program,
    /// as a click on the window does, also after they chose to wait on
    /// it (the key asks again, as Windows' stand-in window does). Whether
    /// the question shows now.
    pub fn close_not_responding(&mut self, pid: u32) -> bool {
        if self.dialog.is_some() {
            return false;
        }
        self.waited.retain(|&waited| waited != pid);
        self.program_not_responding(pid);
        matches!(self.dialog.as_ref().map(|d| &d.kind), Some(super::DialogKind::Hung(asked)) if *asked == pid)
    }

    /// Programs answer again: they may be asked about once more.
    pub(super) fn forget_waits(&mut self) {
        if self.waited.is_empty() {
            return;
        }
        let at = procs::now();
        self.waited.retain(|&pid| procs::find(pid).is_some_and(|info| info.hung(at)));
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::Token;

    fn info(pid: u32, name: &str, user: &str, private: u64) -> Info {
        let mut token = Token::legacy();
        token.user.name = user.into();
        Info { pid, path: format!("C:\\{name}"), token, private, threads: vec![1, 2], handles: 10, windows: vec![procs::Window { hwnd: pid * 2, thread: 1, title: format!("{name} title"), visible: true }], ..Info::default() }
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn window() -> Window {
        let mut w = Window::new((1024, 768));
        let infos = [info(0x1004, "b.exe", "ann", 5 << 20), info(0x1008, "A.EXE", "bob", 1 << 20), info(0x100C, "c.exe", "ann", 9 << 20)];
        let shares = BTreeMap::from([(0x1004, 12.0), (0x1008, 50.0)]);
        let hung = |i: &Info| i.pid == 0x100C;
        w.show(&infos, &shares, &hung, Machine { cpus: 4, cpu: 62.0, memory_total: 100, memory_used: 25, ..Machine::default() });
        w
    }

    #[test]
    fn names_sort_with_accents_beside_their_letters_and_numbers_by_value() {
        let mut w = Window::new((1024, 768));
        let infos = [info(1, "Żółw.exe", "ann", 1), info(2, "zebra.exe", "ann", 1), info(3, "ÉCOLE.exe", "ann", 1), info(4, "app10.exe", "ann", 1), info(5, "app2.exe", "ann", 1)];
        w.show(&infos, &BTreeMap::new(), &|_| false, Machine::default());
        let names: Vec<&str> = w.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["app2.exe", "app10.exe", "ÉCOLE.exe", "zebra.exe", "Żółw.exe"]);
    }

    #[test]
    fn the_sampler_turns_processor_time_into_shares() {
        let mut s = Sampler::default();
        let (shares, cpu) = s.sample(1_000_000, 2, Some((0, 2_000_000)), BTreeMap::from([(8, 0)]));
        assert!(shares.is_empty() && cpu == 0.0, "no share before a second reading");
        // A second later: process 8 used half a processor of two (25%);
        // the machine was busy 1 s of the 2 the processors had.
        let (shares, cpu) = s.sample(2_000_000, 2, Some((1_000_000, 4_000_000)), BTreeMap::from([(8, 500_000), (12, 7)]));
        assert_eq!(shares[&8], 25.0);
        assert_eq!(shares[&12], 0.0, "new since the last reading");
        assert_eq!(cpu, 50.0);
    }

    #[test]
    fn the_list_shows_each_process_sorted_by_the_column_chosen() {
        let mut w = window();
        let names: Vec<&str> = w.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["A.EXE", "b.exe", "c.exe"], "by name, case aside");
        // Clicking CPU's header: busiest first; again: the other way.
        let cpu = w.column_rects().into_iter().find(|c| c.0 == Column::Cpu).unwrap().1;
        let (x, y) = center(cpu);
        assert_eq!(w.click(x, y), Outcome::Redraw);
        assert_eq!(w.rows[0].pid, 0x1008);
        w.click(x, y);
        assert_eq!(w.rows[0].pid, 0x100C);
        // The figures and title of a row.
        let row = w.rows.iter().find(|r| r.pid == 0x100C).unwrap();
        assert!(row.hung);
        assert_eq!((row.user.as_str(), row.memory, row.threads, row.title.as_str()), ("ann", 9 << 20, 2, "c.exe title"));
        assert_eq!(w.cpu_history.back(), Some(&62.0));
        assert_eq!(w.memory_history.back(), Some(&25.0));
    }

    #[test]
    fn end_task_and_end_process_tree_end_the_selected_process() {
        let mut w = window();
        assert_eq!(w.click(center(w.end_task_rect()).0, center(w.end_task_rect()).1), Outcome::Nothing, "nothing selected");
        let (x, y) = center(w.row_rect(1).unwrap());
        w.click(x, y);
        assert_eq!(w.selected, Some(w.rows[1].pid));
        let pid = w.rows[1].pid;
        assert_eq!(w.click(center(w.end_task_rect()).0, center(w.end_task_rect()).1), Outcome::EndTask(pid));
        assert_eq!(w.click(center(w.end_tree_rect()).0, center(w.end_tree_rect()).1), Outcome::EndTree(pid));
        assert_eq!(w.key(Key::Delete, Mods::default()), Outcome::EndTask(pid));
        // The system's own cannot be ended.
        w.selected = Some(procs::api::SYSTEM_PID);
        assert_eq!(w.key(Key::Delete, Mods::default()), Outcome::Nothing);
    }

    #[test]
    fn keys_move_the_selection_and_switch_tabs() {
        let mut w = window();
        assert_eq!(w.key(Key::Down, Mods::default()), Outcome::Redraw);
        assert_eq!(w.selected, Some(w.rows[0].pid));
        w.key(Key::End, Mods::default());
        assert_eq!(w.selected, Some(w.rows[2].pid));
        w.key(Key::Up, Mods::default());
        assert_eq!(w.selected, Some(w.rows[1].pid));
        w.key(Key::Tab, Mods { ctrl: true, ..Mods::default() });
        assert_eq!(w.tab, Tab::Performance);
        assert_eq!(w.key(Key::F4, Mods { alt: true, ..Mods::default() }), Outcome::Close);
    }

    #[test]
    fn the_window_fits_the_screen_and_both_tabs_paint() {
        let mut w = window();
        assert!(w.rect.right <= 1024 && w.rect.bottom <= 768 - taskbar_height());
        let mut surface = crate::win32::gfx::Surface::new(1024, 768, 24);
        for tab in TABS {
            w.tab = tab;
            let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
            let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            w.paint(&mut p, true);
        }
        let small = Window::new((640, 480));
        assert!(small.rect.right <= 640 && small.rect.bottom <= 480 - taskbar_height());
        // The history keeps a minute.
        for _ in 0..HISTORY + 5 {
            push(&mut w.cpu_history, 1.0);
        }
        assert_eq!(w.cpu_history.len(), HISTORY);
    }
}
