//! The Installed page: every installed program, as Settings → Apps lists
//! it ([`crate::uninstall`]), with its package where the App Center can
//! tell, and Uninstall. Plain state like the rest of [`super::app`]:
//! [`super::app::App`] passes it actions and [`Event`]s, and paints what
//! [`Installed::view`] describes.
//!
//! Uninstalling asks first (on the program's row: what will happen, and
//! that Windows asks an administrator for a program installed for
//! everyone), then goes through [`Phase`]s as the worker reports them: the
//! uninstaller running, then the check that the program is gone, then what
//! came of it, said as it is ([`installed_programs::Verdict`]): a program
//! still listed is never called uninstalled. One uninstalls at a time.

use super::app::{Action, ButtonStyle, ButtonView, Effect, Kind, Notice, ProgressView};
use super::format::Message;
use super::scroll::Scroll;
use crate::error::{Error, Result};
use crate::uninstall::{Entry, Step};
use crate::upgrade::MatchedBy;
use installed_programs::Verdict;

/// What the window's worker found: the programs, and whether they were
/// matched against an index.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub entries: Vec<Entry>,
    pub matched: bool,
}

/// From the worker.
#[derive(Debug)]
pub enum Event {
    Listed(Result<Listed>),
    Step { id: String, step: Step },
    Done { id: String, result: Result<Verdict> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ListState {
    NotListed,
    Listing,
    Ready { matched: bool },
    Failed(Message),
}

/// Where one program's uninstalling is.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Idle,
    /// Uninstall was pressed: asking to be sure.
    Confirming,
    /// Its uninstaller runs (`elevate`: after Windows' prompt).
    Running { elevate: bool, quiet: bool },
    /// It ended: making sure the program is gone.
    Checking,
    Done(Verdict),
    Failed(Message),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub entry: Entry,
    pub phase: Phase,
}

/// One program on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledRowView {
    pub id: String,
    pub name: String,
    /// "Notepad++ Team · 8.6.9 · for everyone"
    pub details: String,
    /// The program's own icon (file, index), from its uninstall entry.
    pub icon: Option<(String, i32)>,
    /// Seeds the letter tile drawn when there is no icon.
    pub tile_id: String,
    /// "Installed by the App Center", "App Center package: VideoLAN.VLC".
    pub package: Option<String>,
    /// What uninstalling will do, while asking.
    pub note: Option<String>,
    pub status: Option<(Kind, String)>,
    pub progress: Option<ProgressView>,
    pub error: Option<Message>,
    pub buttons: Vec<ButtonView>,
    /// Gone: drawn faded.
    pub removed: bool,
    pub accessible_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InstalledView {
    pub title: String,
    pub summary: String,
    pub buttons: Vec<ButtonView>,
    pub progress: Option<ProgressView>,
    pub notice: Option<Notice>,
    pub rows: Vec<InstalledRowView>,
    /// Shown instead of rows: a title and a line.
    pub empty: Option<(String, String)>,
}

#[derive(Debug, Default)]
pub struct Installed {
    pub list: Option<ListState>,
    pub rows: Vec<Row>,
    /// The program being uninstalled.
    running: Option<String>,
    /// What the status bar says about the last uninstall.
    status: Option<(Kind, String)>,
    /// The control the keyboard is on.
    pub focus: Option<Action>,
    pub scroll: Scroll,
}

fn button(label: &str, action: Action, style: ButtonStyle, enabled: bool) -> ButtonView {
    ButtonView {
        label: label.into(),
        action,
        style,
        enabled,
    }
}

/// An uninstall error for the user.
pub fn error_message(e: &Error, name: &str) -> Message {
    match e {
        Error::Declined => Message {
            title: "Permission wasn't given".into(),
            detail: format!(
                "{name} is installed for everyone, so uninstalling it needs an \
                 administrator's permission, and the request was declined or closed. \
                 Nothing was changed."
            ),
        },
        Error::Launch(d) => Message {
            title: "The uninstaller couldn't start".into(),
            detail: format!("{d}. {name} is still installed."),
        },
        Error::Unsupported(_) => Message {
            title: "Can't uninstall this app here".into(),
            detail: format!("{name} did not register how to uninstall it."),
        },
        other => Message {
            title: "Something went wrong".into(),
            detail: format!("{other}. {name} may still be installed."),
        },
    }
}

impl Installed {
    pub fn new() -> Installed {
        Installed {
            list: Some(ListState::NotListed),
            ..Default::default()
        }
    }

    pub fn list_state(&self) -> &ListState {
        self.list.as_ref().unwrap_or(&ListState::NotListed)
    }

    /// An uninstaller is running.
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn busy(&self) -> bool {
        self.running() || matches!(self.list_state(), ListState::Listing)
    }

    fn row(&self, id: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.entry.id() == id)
    }

    fn row_mut(&mut self, id: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.entry.id() == id)
    }

    /// Reads what is installed again. Not while uninstalling or listing;
    /// `prune`: forget the records of programs gone (not while updates
    /// run, which remove and write keys).
    pub fn start_list(&mut self, prune: bool) -> Vec<Effect> {
        if self.busy() {
            return Vec::new();
        }
        self.list = Some(ListState::Listing);
        vec![Effect::ListInstalled { prune }]
    }

    /// Programs that were removed stay (marked) until the list is read
    /// again; the others keep where they were.
    fn listed(&mut self, result: Result<Listed>) {
        match result {
            Ok(l) => {
                let old = std::mem::take(&mut self.rows);
                self.rows = l
                    .entries
                    .into_iter()
                    .map(|entry| {
                        let id = entry.id();
                        let phase = old
                            .iter()
                            .find(|r| r.entry.id() == id)
                            .map(|r| r.phase.clone())
                            .filter(|p| !matches!(p, Phase::Done(v) if v.removed()))
                            .unwrap_or(Phase::Idle);
                        Row { entry, phase }
                    })
                    .collect();
                self.list = Some(ListState::Ready { matched: l.matched });
            }
            Err(e) => self.list = Some(ListState::Failed(super::format::friendly_error(&e))),
        }
        if let Some(f) = &self.focus {
            if !self.focusables().contains(f) {
                self.focus = None;
            }
        }
    }

    /// The worker's news. True when a program was uninstalled.
    pub fn on_event(&mut self, event: Event) -> bool {
        match event {
            Event::Listed(result) => {
                self.listed(result);
                false
            }
            Event::Step { id, step } => {
                if let Some(r) = self.row_mut(&id) {
                    r.phase = match step {
                        Step::Running { elevate, quiet } => Phase::Running { elevate, quiet },
                        Step::Checking => Phase::Checking,
                    };
                }
                false
            }
            Event::Done { id, result } => {
                self.running = None;
                let Some(r) = self.row_mut(&id) else {
                    return false;
                };
                let name = r.entry.program.name.clone();
                let (phase, status, removed) = match result {
                    Ok(v) => {
                        let kind = if v.removed() {
                            Kind::Success
                        } else if matches!(v, Verdict::Failed(_)) {
                            Kind::Error
                        } else {
                            Kind::Warning
                        };
                        let removed = v.removed();
                        ((Phase::Done(v.clone())), (kind, v.message(&name)), removed)
                    }
                    Err(e) => {
                        let m = error_message(&e, &name);
                        let text = format!("{name}: {}", m.title);
                        (Phase::Failed(m), (Kind::Error, text), false)
                    }
                };
                r.phase = phase;
                self.status = Some(status);
                if let Some(f) = &self.focus {
                    if !self.focusables().contains(f) {
                        self.focus = None;
                    }
                }
                removed
            }
        }
    }

    pub fn action(&mut self, action: &Action) -> Vec<Effect> {
        match action {
            Action::Uninstall(id) => {
                if self.running() {
                    return Vec::new();
                }
                for r in &mut self.rows {
                    if r.phase == Phase::Confirming {
                        r.phase = Phase::Idle;
                    }
                }
                if let Some(r) = self.row_mut(id).filter(|r| r.entry.program.can_uninstall()) {
                    r.phase = Phase::Confirming;
                    self.focus = Some(Action::ConfirmUninstall(id.clone()));
                }
                Vec::new()
            }
            Action::KeepInstalled(id) => {
                if let Some(r) = self.row_mut(id).filter(|r| r.phase == Phase::Confirming) {
                    r.phase = Phase::Idle;
                    self.focus = Some(Action::Uninstall(id.clone()));
                }
                Vec::new()
            }
            Action::ConfirmUninstall(id) => {
                if self.running() {
                    return Vec::new();
                }
                let Some(r) = self.row_mut(id).filter(|r| r.phase == Phase::Confirming) else {
                    return Vec::new();
                };
                let program = r.entry.program.clone();
                // Quietly where it can: the App Center asks once, here.
                let quiet = true;
                let command = program.uninstall_command(quiet);
                r.phase = Phase::Running {
                    elevate: command.as_ref().is_some_and(|c| c.elevate),
                    quiet: command.as_ref().is_some_and(|c| c.quiet),
                };
                self.running = Some(id.clone());
                self.status = None;
                self.focus = None;
                vec![Effect::Uninstall {
                    id: id.clone(),
                    program,
                    quiet,
                }]
            }
            Action::RefreshInstalled => self.start_list(true),
            _ => Vec::new(),
        }
    }

    pub fn status_text(&self) -> Option<(Kind, String)> {
        if let Some(r) = self.running.as_ref().and_then(|id| self.row(id)) {
            return Some((
                Kind::Info,
                format!("{} {}", phase_text(&r.phase), r.entry.program.name),
            ));
        }
        self.status.clone()
    }

    pub fn view(&self) -> InstalledView {
        let mut v = InstalledView {
            title: "Installed".into(),
            summary: String::new(),
            buttons: Vec::new(),
            progress: None,
            notice: None,
            rows: Vec::new(),
            empty: None,
        };
        let listing = matches!(self.list_state(), ListState::Listing);
        match self.list_state() {
            ListState::NotListed | ListState::Listing if self.rows.is_empty() => {
                v.summary = "Looking at what is installed on this computer...".into();
                v.progress = Some(ProgressView {
                    fraction: None,
                    label: String::new(),
                });
                v.empty = Some(("Looking at your apps".into(), "This takes a moment.".into()));
                return v;
            }
            ListState::Failed(m) => {
                v.notice = Some(Notice {
                    kind: Kind::Error,
                    title: format!("Couldn't list the installed apps: {}", m.title),
                    detail: m.detail.clone(),
                });
            }
            _ => {}
        }
        let present = self
            .rows
            .iter()
            .filter(|r| !matches!(&r.phase, Phase::Done(v) if v.removed()))
            .count();
        let ours = self
            .rows
            .iter()
            .filter(|r| r.entry.from_app_center() && !matches!(&r.phase, Phase::Done(v) if v.removed()))
            .count();
        v.summary = match (present, ours) {
            (1, _) => "1 app is installed".to_string(),
            (n, _) => format!("{n} apps are installed"),
        };
        v.summary.push_str(&match ours {
            0 => ".".to_string(),
            n => format!(", {n} of them from the App Center."),
        });
        v.summary
            .push_str(" Settings → Apps lists the same apps.");
        v.buttons.push(button(
            if listing { "Refreshing..." } else { "Refresh" },
            Action::RefreshInstalled,
            ButtonStyle::Secondary,
            !listing && !self.running(),
        ));
        if self.rows.is_empty() {
            if !matches!(self.list_state(), ListState::Failed(_)) {
                v.empty = Some((
                    "No apps are installed".into(),
                    "Apps you install from the Discover page show here.".into(),
                ));
            }
            return v;
        }
        v.rows = self.rows.iter().map(|r| self.row_view(r)).collect();
        v
    }

    fn row_view(&self, r: &Row) -> InstalledRowView {
        let p = &r.entry.program;
        let id = r.entry.id();
        let mut details: Vec<String> = Vec::new();
        if !p.publisher.is_empty() {
            details.push(p.publisher.clone());
        }
        if !p.version.is_empty() {
            details.push(p.version.clone());
        }
        details.push(if p.machine() { "for everyone" } else { "for you" }.into());
        let package = r.entry.package.as_ref().map(|(pkg, by)| match by {
            MatchedBy::Recorded => format!("Installed by the App Center ({pkg})"),
            _ => format!("App Center package: {pkg}"),
        });
        let mut v = InstalledRowView {
            id: id.clone(),
            name: p.name.clone(),
            details: details.join(" · "),
            icon: p.icon_file(),
            tile_id: r
                .entry
                .package
                .as_ref()
                .map(|(pkg, _)| pkg.clone())
                .unwrap_or_else(|| p.key.clone()),
            package,
            note: None,
            status: None,
            progress: None,
            error: None,
            buttons: Vec::new(),
            removed: false,
            accessible_name: String::new(),
        };
        let can = p.can_uninstall();
        let free = !self.running();
        match &r.phase {
            Phase::Idle => {
                if can {
                    v.buttons.push(button(
                        "Uninstall",
                        Action::Uninstall(id.clone()),
                        ButtonStyle::Secondary,
                        free,
                    ));
                } else {
                    v.note = Some(if p.no_remove {
                        "This app says it can't be uninstalled.".into()
                    } else {
                        "This app did not register how to uninstall it.".into()
                    });
                }
            }
            Phase::Confirming => {
                v.note = Some(confirm_text(r));
                v.buttons.push(button(
                    "Uninstall",
                    Action::ConfirmUninstall(id.clone()),
                    ButtonStyle::Primary,
                    free,
                ));
                v.buttons.push(button(
                    "Keep it",
                    Action::KeepInstalled(id.clone()),
                    ButtonStyle::Secondary,
                    true,
                ));
            }
            Phase::Running { .. } | Phase::Checking => {
                v.status = Some((Kind::Info, phase_text(&r.phase)));
                v.progress = Some(ProgressView {
                    fraction: None,
                    label: String::new(),
                });
            }
            Phase::Done(verdict) => {
                let kind = if verdict.removed() {
                    Kind::Success
                } else if matches!(verdict, Verdict::Failed(_)) {
                    Kind::Error
                } else {
                    Kind::Warning
                };
                v.status = Some((kind, verdict.message(&p.name)));
                v.removed = verdict.removed();
                if !verdict.removed() {
                    v.buttons.push(button(
                        "Try again",
                        Action::Uninstall(id.clone()),
                        ButtonStyle::Secondary,
                        free,
                    ));
                }
            }
            Phase::Failed(m) => {
                v.status = Some((Kind::Error, m.title.clone()));
                v.error = Some(m.clone());
                v.buttons.push(button(
                    "Try again",
                    Action::Uninstall(id.clone()),
                    ButtonStyle::Secondary,
                    free,
                ));
            }
        }
        let mut said = vec![v.name.clone(), v.details.clone()];
        said.extend(v.package.clone());
        said.extend(v.note.clone());
        said.extend(v.status.as_ref().map(|(_, s)| s.clone()));
        v.accessible_name = said.join(". ");
        v
    }

    // ── The keyboard ────────────────────────────────────────────────────

    /// The controls Tab moves through, in order: the page's buttons, then
    /// each program's.
    pub fn focusables(&self) -> Vec<Action> {
        self.grid().into_iter().flatten().collect()
    }

    fn grid(&self) -> Vec<Vec<Action>> {
        let v = self.view();
        let enabled = |b: &[ButtonView]| -> Vec<Action> {
            b.iter()
                .filter(|b| b.enabled)
                .map(|b| b.action.clone())
                .collect()
        };
        let mut grid = vec![enabled(&v.buttons)];
        grid.extend(v.rows.iter().map(|r| enabled(&r.buttons)));
        grid
    }

    /// Tab (`forward`) or Shift+Tab.
    pub fn focus_next(&mut self, forward: bool) {
        let all = self.focusables();
        if all.is_empty() {
            self.focus = None;
            return;
        }
        let at = self
            .focus
            .as_ref()
            .and_then(|f| all.iter().position(|a| a == f));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1) % all.len(),
            (Some(i), false) => (i + all.len() - 1) % all.len(),
        };
        self.focus = Some(all[next].clone());
    }

    /// Up/Down: the first control of the program above or below.
    pub fn focus_row(&mut self, down: bool) {
        let grid = self.grid();
        let here = self
            .focus
            .as_ref()
            .and_then(|f| grid.iter().position(|row| row.contains(f)));
        let Some(row) = here else {
            self.focus_next(down);
            return;
        };
        let mut r = row as isize;
        loop {
            r += if down { 1 } else { -1 };
            if r < 0 || r as usize >= grid.len() {
                return;
            }
            if let Some(a) = grid[r as usize].first() {
                self.focus = Some(a.clone());
                return;
            }
        }
    }

    /// What a screen reader would say for `action`'s control.
    pub fn describe(&self, action: &Action) -> String {
        match action {
            Action::RefreshInstalled => {
                "Refresh, button. Looks at what is installed again.".into()
            }
            Action::Uninstall(id) | Action::ConfirmUninstall(id) | Action::KeepInstalled(id) => {
                let Some(r) = self.row(id) else {
                    return String::new();
                };
                let v = self.row_view(r);
                let label = v
                    .buttons
                    .iter()
                    .find(|b| &b.action == action)
                    .map(|b| b.label.clone())
                    .unwrap_or_default();
                format!("{label}, button. {}", v.accessible_name)
            }
            _ => String::new(),
        }
    }
}

/// What uninstalling `r` will do, said before it is done.
fn confirm_text(r: &Row) -> String {
    let p = &r.entry.program;
    let mut s = match p.uninstall_command(true) {
        Some(c) if c.quiet => format!("Uninstall {}? It will be removed without questions.", p.name),
        _ => format!(
            "Uninstall {}? Its own uninstaller will open and may ask you questions.",
            p.name
        ),
    };
    if p.machine() {
        s.push_str(
            " It is installed for everyone, so Windows will ask for an administrator's \
             permission.",
        );
    }
    s
}

/// What a phase is called on screen.
pub fn phase_text(p: &Phase) -> String {
    match p {
        Phase::Running {
            elevate: true,
            quiet: _,
        } => "Uninstalling (with an administrator's permission)...".into(),
        Phase::Running {
            elevate: false,
            quiet: false,
        } => "Uninstalling: finish in the uninstaller's window...".into(),
        Phase::Running { .. } => "Uninstalling...".into(),
        Phase::Checking => "Making sure it's gone...".into(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use installed_programs::{Program, VIEWS};

    fn entry(name: &str, view: usize, package: Option<(&str, MatchedBy)>) -> Entry {
        Entry {
            program: Program {
                key: name.into(),
                view: VIEWS[view],
                name: name.into(),
                publisher: "Pub".into(),
                version: "1.0".into(),
                uninstall: Some(format!("\"C:\\Program Files\\{name}\\uninstall.exe\"")),
                ..Program::default()
            },
            package: package.map(|(p, by)| (p.to_string(), by)),
        }
    }

    fn listed() -> Installed {
        let mut page = Installed::new();
        assert_eq!(page.start_list(true), [Effect::ListInstalled { prune: true }]);
        assert!(page.busy());
        assert!(page.view().empty.is_some(), "looking");
        let mut next = entry("NotepadNext", 2, None);
        next.program.quiet = Some("u.exe /S".into());
        page.on_event(Event::Listed(Ok(Listed {
            entries: vec![
                entry("Notepad++", 0, Some(("Notepad++.Notepad++", MatchedBy::Recorded))),
                next,
                entry("VLC media player", 1, Some(("VideoLAN.VLC", MatchedBy::NameAndPublisher))),
            ],
            matched: true,
        })));
        page
    }

    fn id(page: &Installed, i: usize) -> String {
        page.rows[i].entry.id()
    }

    #[test]
    fn the_page_lists_every_program_and_its_package() {
        let page = listed();
        let v = page.view();
        assert_eq!(
            v.summary,
            "3 apps are installed, 1 of them from the App Center. Settings → Apps lists the same apps."
        );
        assert_eq!(v.rows.len(), 3);
        assert_eq!(v.rows[0].details, "Pub · 1.0 · for everyone");
        assert_eq!(
            v.rows[0].package.as_deref(),
            Some("Installed by the App Center (Notepad++.Notepad++)")
        );
        assert_eq!(v.rows[1].details, "Pub · 1.0 · for you");
        assert_eq!(v.rows[1].package, None);
        assert_eq!(v.rows[2].package.as_deref(), Some("App Center package: VideoLAN.VLC"));
        assert!(v.rows.iter().all(|r| r.buttons.len() == 1 && r.buttons[0].label == "Uninstall"));
        assert_eq!(v.buttons[0].action, Action::RefreshInstalled);
    }

    #[test]
    fn rows_show_each_programs_own_icon() {
        // #613: DisplayIcon as a path and with an index; none, so the
        // uninstaller's; an MSI product: none, the letter tile.
        let mut page = listed();
        let npp = "C:\\Program Files\\Notepad++\\notepad++.exe";
        let vlc = "C:\\Program Files\\VideoLAN\\VLC\\vlc.exe";
        page.rows[0].entry.program.icon = Some((npp.into(), 0));
        page.rows[2].entry.program.icon = Some((vlc.into(), -101));
        let mut msi = entry("7-Zip", 1, None);
        msi.program.uninstall = Some("MsiExec.exe /I{23170F69-40C1-2702-2301-000001000000}".into());
        page.rows.push(Row {
            entry: msi,
            phase: Phase::Idle,
        });
        let v = page.view();
        let icons: Vec<Option<(String, i32)>> = v.rows.iter().map(|r| r.icon.clone()).collect();
        let uninstaller = "C:\\Program Files\\NotepadNext\\uninstall.exe";
        assert_eq!(
            icons,
            [
                Some((npp.into(), 0)),
                Some((uninstaller.into(), 0)),
                Some((vlc.into(), -101)),
                None,
            ]
        );
        assert_eq!(v.rows[3].tile_id, "7-Zip", "the letter tile's seed");
    }

    #[test]
    fn uninstall_asks_first_and_says_what_will_happen() {
        let mut page = listed();
        let npp = id(&page, 0);
        assert!(page.action(&Action::Uninstall(npp.clone())).is_empty());
        let row = &page.view().rows[0];
        assert_eq!(
            row.note.as_deref(),
            Some(
                "Uninstall Notepad++? Its own uninstaller will open and may ask you questions. \
                 It is installed for everyone, so Windows will ask for an administrator's permission."
            )
        );
        assert_eq!(
            row.buttons.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
            ["Uninstall", "Keep it"]
        );
        assert_eq!(page.focus, Some(Action::ConfirmUninstall(npp.clone())));
        // Keep it: nothing happens.
        page.action(&Action::KeepInstalled(npp.clone()));
        assert_eq!(page.rows[0].phase, Phase::Idle);
        // The user's own, with a quiet uninstaller: no administrator.
        let next = id(&page, 1);
        page.action(&Action::Uninstall(next));
        assert_eq!(
            page.view().rows[1].note.as_deref(),
            Some("Uninstall NotepadNext? It will be removed without questions.")
        );
    }

    #[test]
    fn confirming_runs_the_uninstaller_one_at_a_time() {
        let mut page = listed();
        let npp = id(&page, 0);
        let vlc = id(&page, 2);
        page.action(&Action::Uninstall(npp.clone()));
        let fx = page.action(&Action::ConfirmUninstall(npp.clone()));
        assert_eq!(
            fx,
            [Effect::Uninstall {
                id: npp.clone(),
                program: page.rows[0].entry.program.clone(),
                quiet: true
            }]
        );
        assert_eq!(
            page.rows[0].phase,
            Phase::Running {
                elevate: true,
                quiet: false
            }
        );
        assert!(page.busy());
        // Nothing else starts meanwhile, and the list is not read again.
        assert!(page.action(&Action::Uninstall(vlc.clone())).is_empty());
        assert_eq!(page.rows[2].phase, Phase::Idle);
        assert!(page.view().rows[2].buttons.iter().all(|b| !b.enabled));
        assert!(page.start_list(true).is_empty());
        assert_eq!(
            page.status_text(),
            Some((
                Kind::Info,
                "Uninstalling (with an administrator's permission)... Notepad++".into()
            ))
        );
        page.on_event(Event::Step {
            id: npp.clone(),
            step: Step::Checking,
        });
        assert_eq!(page.view().rows[0].status, Some((Kind::Info, "Making sure it's gone...".into())));
        assert!(page.view().rows[0].progress.is_some());
        assert!(page.on_event(Event::Done {
            id: npp.clone(),
            result: Ok(Verdict::Removed)
        }));
        let v = page.view();
        assert!(v.rows[0].removed && v.rows[0].buttons.is_empty());
        assert_eq!(v.rows[0].status, Some((Kind::Success, "Notepad++ was uninstalled.".into())));
        assert!(v.summary.starts_with("2 apps are installed"));
        assert_eq!(page.status_text(), Some((Kind::Success, "Notepad++ was uninstalled.".into())));
        assert!(!page.busy());
        // Read again: the removed one is gone from the list.
        page.start_list(true);
        let entries = page.rows[1..].iter().map(|r| r.entry.clone()).collect();
        page.on_event(Event::Listed(Ok(Listed {
            entries,
            matched: true,
        })));
        assert_eq!(page.rows.len(), 2);
    }

    #[test]
    fn what_did_not_work_is_said_and_can_be_tried_again() {
        let mut page = listed();
        let vlc = id(&page, 2);
        for (result, kind, text) in [
            (
                Ok(Verdict::StillListed),
                Kind::Warning,
                "The uninstaller of VLC media player ended, but VLC media player is still installed. It may have been cancelled, or need a restart.",
            ),
            (
                Ok(Verdict::Failed(2)),
                Kind::Error,
                "The uninstaller of VLC media player failed (exit code 2); VLC media player is still installed.",
            ),
            (Err(Error::Declined), Kind::Error, "Permission wasn't given"),
        ] {
            page.action(&Action::Uninstall(vlc.clone()));
            page.action(&Action::ConfirmUninstall(vlc.clone()));
            assert!(!page.on_event(Event::Done {
                id: vlc.clone(),
                result
            }));
            let row = &page.view().rows[2];
            assert_eq!(row.status, Some((kind, text.to_string())));
            assert!(!row.removed);
            assert_eq!(row.buttons[0].label, "Try again");
            assert_eq!(row.buttons[0].action, Action::Uninstall(vlc.clone()));
        }
        assert!(page.view().rows[2]
            .error
            .as_ref()
            .unwrap()
            .detail
            .contains("Nothing was changed"));
    }

    #[test]
    fn programs_that_cannot_be_uninstalled_have_no_button() {
        let mut page = listed();
        page.rows[1].entry.program.uninstall = None;
        page.rows[1].entry.program.quiet = None;
        page.rows[2].entry.program.no_remove = true;
        let v = page.view();
        assert!(v.rows[1].buttons.is_empty() && v.rows[2].buttons.is_empty());
        assert_eq!(v.rows[1].note.as_deref(), Some("This app did not register how to uninstall it."));
        assert_eq!(v.rows[2].note.as_deref(), Some("This app says it can't be uninstalled."));
        let id2 = id(&page, 2);
        page.action(&Action::Uninstall(id2));
        assert_eq!(page.rows[2].phase, Phase::Idle);
    }

    #[test]
    fn the_keyboard_moves_through_the_buttons() {
        let mut page = listed();
        page.focus_next(true);
        assert_eq!(page.focus, Some(Action::RefreshInstalled));
        page.focus_row(true);
        assert_eq!(page.focus, Some(Action::Uninstall(id(&page, 0))));
        page.focus_row(true);
        assert_eq!(page.focus, Some(Action::Uninstall(id(&page, 1))));
        page.focus_next(false);
        assert_eq!(page.focus, Some(Action::Uninstall(id(&page, 0))));
        let said = page.describe(&Action::Uninstall(id(&page, 0)));
        assert_eq!(
            said,
            "Uninstall, button. Notepad++. Pub · 1.0 · for everyone. Installed by the App Center (Notepad++.Notepad++)"
        );
    }

    #[test]
    fn a_failed_list_is_said() {
        let mut page = Installed::new();
        page.start_list(false);
        page.on_event(Event::Listed(Err(Error::Launch("no registry".into()))));
        let v = page.view();
        assert!(v.notice.unwrap().title.starts_with("Couldn't list the installed apps"));
        assert!(v.empty.is_none());
        // Empty but listed.
        page.start_list(false);
        page.on_event(Event::Listed(Ok(Listed {
            entries: Vec::new(),
            matched: false,
        })));
        assert_eq!(page.view().empty.unwrap().0, "No apps are installed");
    }

    mod in_the_window {
        use super::*;
        use crate::index::Index;
        use crate::select::Preferences;
        use crate::source::IndexOrigin;
        use crate::ui::app::{App, Event as AppEvent, Page};
        use crate::ui::updates::Checked;
        use crate::upgrade::State;
        use std::path::PathBuf;

        fn index() -> Index {
            Index::from_sqlite(
                &std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/index.db"))
                    .unwrap(),
            )
            .unwrap()
        }

        fn listed_event(matched: bool) -> AppEvent {
            AppEvent::Installed(Event::Listed(Ok(Listed {
                entries: vec![
                    entry("Notepad++", 0, None),
                    entry("NotepadNext", 2, None),
                ],
                matched,
            })))
        }

        #[test]
        fn the_page_is_a_tab_and_reads_the_list_each_time_it_shows() {
            let (mut app, _) = App::new(PathBuf::from("d"), Preferences::default());
            assert_eq!(
                app.action(&Action::ShowPage(Page::Installed)),
                [Effect::ListInstalled { prune: true }]
            );
            assert_eq!(app.page(), Page::Installed);
            assert!(app.busy());
            app.on_event(listed_event(false));
            assert_eq!(app.installed_view().rows.len(), 2);
            // The index came after: listed again, to find the packages.
            let fx = app.on_event(AppEvent::IndexLoaded(Ok((index(), IndexOrigin::Cache))));
            assert!(fx.contains(&Effect::ListInstalled { prune: false }), "{fx:?}");
            app.on_event(listed_event(true));
            // Shown again: read again.
            app.show_page(Page::Discover);
            assert_eq!(
                app.show_page(Page::Installed),
                [Effect::ListInstalled { prune: true }]
            );
        }

        #[test]
        fn uninstalling_through_the_window_with_the_keyboard() {
            let (mut app, _) = App::new(PathBuf::from("d"), Preferences::default());
            app.on_event(AppEvent::IndexLoaded(Ok((index(), IndexOrigin::Cache))));
            app.on_event(AppEvent::UpdatesChecked(Ok(Checked {
                updates: Vec::new(),
                state: State::default(),
            })));
            app.show_page(Page::Installed);
            app.on_event(listed_event(true));
            // Enter with nothing focused focuses the first control.
            assert!(app.activate_focus().is_empty());
            assert_eq!(app.installed.focus, Some(Action::RefreshInstalled));
            app.installed.focus_row(true);
            let npp = app.installed.rows[0].entry.id();
            assert_eq!(app.installed.focus, Some(Action::Uninstall(npp.clone())));
            assert!(app.status_line().text.starts_with("Uninstall, button. Notepad++."));
            // Enter asks; Enter again (on the confirming Uninstall) runs it.
            assert!(app.activate_focus().is_empty());
            let fx = app.activate_focus();
            assert!(matches!(&fx[..], [Effect::Uninstall { id, quiet: true, .. }] if *id == npp), "{fx:?}");
            // No updates meanwhile.
            assert!(app.action(&Action::UpdateAll).is_empty());
            assert_eq!(app.status_line().text, "Uninstalling (with an administrator's permission)... Notepad++");
            // Gone: the Updates page looks again.
            let fx = app.on_event(AppEvent::Installed(Event::Done {
                id: npp,
                result: Ok(Verdict::Removed),
            }));
            assert_eq!(fx, [Effect::CheckUpdates]);
            assert_eq!(app.status_line().text, "Notepad++ was uninstalled.");
        }
    }
}
