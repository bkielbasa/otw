//! The Repositories page (#1803): where the App Center finds programs.
//! Each repository's name, address, an on/off switch, Remove (added ones),
//! and how its last refresh went; Refresh; "Add a repository..." with its
//! form (Name, Address, Key, Get key, Add, Cancel).
//!
//! Nothing here changes the list by itself: a switch, Remove and Add first
//! show what they would do (the name, the address and an added key's
//! whole fingerprint) and ask to be sure; then [`Effect::ChangeRepos`]
//! runs the App Center again elevated (User Account Control asks), which
//! writes the administrators' file. The key is typed (64 hex digits) or
//! brought from the repository's `otw-apps.json` ("Get key") and shown by
//! its fingerprint, to compare with what the publisher printed: it is
//! trusted because an administrator then adds it, never by being fetched.

use super::app::{Action, ButtonStyle, ButtonView, Effect, Kind};
use super::geom::Rect;
use super::scroll::Scroll;
use super::text_input::TextInput;
use crate::otw_repo::{Info, RepoState, RepoStatus};
use crate::repos::{self, Change, Kind as RepoKind, Repositories};

/// The Add form's text fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Name,
    Address,
    Key,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::Name, Field::Address, Field::Key];

    pub fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Address => "Address",
            Field::Key => "Key (64 hex digits, or Get key)",
        }
    }
}

/// "Add a repository...".
#[derive(Debug, Clone, Default)]
pub struct AddForm {
    pub name: TextInput,
    pub address: TextInput,
    pub key: TextInput,
    /// What "Get key" brought, or why it could not.
    pub got: Option<Result<Info, String>>,
    pub getting: bool,
    /// Why Add was refused.
    pub error: Option<String>,
}

impl AddForm {
    fn new() -> AddForm {
        let mut form = AddForm::default();
        form.address.set("http://");
        form
    }

    pub fn input(&mut self, field: Field) -> &mut TextInput {
        match field {
            Field::Name => &mut self.name,
            Field::Address => &mut self.address,
            Field::Key => &mut self.key,
        }
    }

    pub fn text(&self, field: Field) -> String {
        match field {
            Field::Name => self.name.text(),
            Field::Address => self.address.text(),
            Field::Key => self.key.text(),
        }
    }

    /// The key typed, when it is one.
    fn typed_key(&self) -> Option<[u8; 32]> {
        repos::parse_key(&self.key.text()).ok()
    }
}

/// The page's state.
#[derive(Debug, Clone, Default)]
pub struct Repos {
    pub list: Repositories,
    /// Why the list file was not read.
    pub damaged: Option<String>,
    pub statuses: Vec<RepoStatus>,
    /// The keyboard's control: a button's action, or a field
    /// ([`Action::RepoField`]).
    pub focus: Option<Action>,
    pub form: Option<AddForm>,
    /// A change waiting to be confirmed.
    pub confirm: Option<Change>,
    /// A change is being made (User Account Control, the helper).
    pub changing: bool,
    /// How the last change went.
    pub message: Option<(Kind, String)>,
    pub scroll: Scroll,
}

/// One repository's row.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoRowView {
    pub id: String,
    pub name: String,
    /// Its address; the community catalogue's winget source.
    pub address: String,
    /// The community catalogue's warning, an added key's fingerprint.
    pub note: Option<String>,
    /// "Last refreshed 24 Dec 2026, 10:02 UTC: 3 programs (index serial 4)".
    pub last: String,
    pub failed: bool,
    pub enabled: bool,
    pub switch: ButtonView,
    pub remove: Option<ButtonView>,
}

/// A text field of the form.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldView {
    pub field: Field,
    pub label: &'static str,
    pub text: String,
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormView {
    pub fields: Vec<FieldView>,
    /// What the repository says it is ("Get key").
    pub said: Option<String>,
    /// The key's fingerprint, in two lines of eight groups of four.
    pub fingerprint: Option<[String; 2]>,
    pub error: Option<String>,
    /// Get key, Add, Cancel.
    pub buttons: Vec<ButtonView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmView {
    pub title: String,
    pub text: String,
    /// An added key's fingerprint, in two lines.
    pub fingerprint: Option<[String; 2]>,
    pub buttons: Vec<ButtonView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReposView {
    pub title: String,
    pub intro: String,
    pub damaged: Option<String>,
    pub message: Option<(Kind, String)>,
    /// Refresh, "Add a repository..." (none while the form is open).
    pub buttons: Vec<ButtonView>,
    pub rows: Vec<RepoRowView>,
    pub form: Option<FormView>,
    pub confirm: Option<ConfirmView>,
}

/// A date and time to read: "24 Dec 2026, 10:02 UTC".
pub fn utc_text(secs: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = (secs / 86_400) as i64;
    let (hour, minute) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    // Days to a civil date (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day} {} {year}, {hour:02}:{minute:02} UTC", MONTHS[(month - 1) as usize])
}

/// A fingerprint's sixteen groups in two lines of eight.
pub fn fingerprint_lines(fingerprint: &str) -> [String; 2] {
    let groups: Vec<&str> = fingerprint.split(' ').collect();
    let half = groups.len().div_ceil(2);
    [groups[..half].join(" "), groups[half..].join(" ")]
}

fn button(label: &str, action: Action, style: ButtonStyle, enabled: bool) -> ButtonView {
    ButtonView {
        label: label.into(),
        action,
        style,
        enabled,
    }
}

/// The rectangles of the form's fields from (`x`, `y`), `w` wide: each a
/// label line then a box; the key's box is the widest. At 96 DPI, as the
/// rest of the layout ([`super::scale`] scales it).
pub fn form_rects(x: i32, y: i32, w: i32, label_h: i32) -> Vec<(Field, Rect)> {
    const BOX: i32 = 36;
    const GAP: i32 = 14;
    let mut out = Vec::new();
    let mut top = y;
    for field in Field::ALL {
        let width = match field {
            Field::Name => w.min(360),
            Field::Address => w.min(520),
            Field::Key => w.min(720),
        };
        top += label_h + 4;
        out.push((field, Rect::xywh(x, top, width.max(80), BOX)));
        top += BOX + GAP;
    }
    out
}

impl Repos {
    pub fn new() -> Repos {
        Repos::default()
    }

    /// The list and how each repository's refresh went (a load of the
    /// index read them).
    pub fn loaded(&mut self, list: Repositories, damaged: Option<String>, statuses: Vec<RepoStatus>) {
        self.list = list;
        self.damaged = damaged;
        self.statuses = statuses;
        if self.focus.as_ref().is_some_and(|f| !self.focusables().contains(f)) {
            self.focus = None;
        }
    }

    pub fn busy(&self) -> bool {
        self.changing || self.form.as_ref().is_some_and(|f| f.getting)
    }

    /// The field that has the keyboard, if one does.
    pub fn focused_field(&self) -> Option<Field> {
        match &self.focus {
            Some(Action::RepoField(f)) if self.form.is_some() && self.confirm.is_none() => Some(*f),
            _ => None,
        }
    }

    /// The controls in keyboard order.
    pub fn focusables(&self) -> Vec<Action> {
        if self.confirm.is_some() {
            return vec![Action::RepoConfirm, Action::RepoCancel];
        }
        let mut all = vec![Action::RepoRefresh];
        for r in &self.list.list {
            all.push(Action::RepoSwitch(r.id().into(), !r.enabled));
            if !r.builtin() {
                all.push(Action::RepoRemove(r.id().into()));
            }
        }
        match &self.form {
            None => all.push(Action::RepoAddForm),
            Some(_) => {
                all.extend(Field::ALL.map(Action::RepoField));
                all.extend([Action::RepoGetKey, Action::RepoAdd, Action::RepoCancel]);
            }
        }
        all
    }

    /// Tab (`forward`) and Shift+Tab.
    pub fn focus_next(&mut self, forward: bool) {
        let all = self.focusables();
        let at = self.focus.as_ref().and_then(|f| all.iter().position(|a| a == f));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1) % all.len(),
            (Some(i), false) => (i + all.len() - 1) % all.len(),
        };
        self.focus = Some(all[next].clone());
    }

    /// Escape: the confirmation, else the form, closes; `false` when there
    /// was neither (the page then goes back to Discover).
    pub fn escape(&mut self) -> bool {
        if self.confirm.take().is_some() {
            self.focus = None;
            return true;
        }
        if self.form.take().is_some() {
            self.focus = Some(Action::RepoAddForm);
            return true;
        }
        false
    }

    /// Text typed (a field has the keyboard).
    pub fn type_text(&mut self, text: &str) -> bool {
        let Some(field) = self.focused_field() else {
            return false;
        };
        let form = self.form.as_mut().expect("a field has the keyboard");
        form.error = None;
        if field == Field::Key {
            form.got = None;
        }
        form.input(field).insert(text)
    }

    /// The text field with the keyboard, to edit (Backspace, arrows).
    pub fn field_input(&mut self) -> Option<&mut TextInput> {
        let field = self.focused_field()?;
        Some(self.form.as_mut()?.input(field))
    }

    /// What a button of the page does.
    pub fn action(&mut self, action: &Action) -> Vec<Effect> {
        match action {
            Action::RepoRefresh => {
                self.message = Some((Kind::Info, "Refreshing every repository switched on...".into()));
                vec![Effect::LoadIndex { refresh: true }]
            }
            Action::RepoSwitch(id, on) => self.ask(Change::Switch(id.clone(), *on)),
            Action::RepoRemove(id) => self.ask(Change::Remove(id.clone())),
            Action::RepoAddForm => {
                self.form = Some(AddForm::new());
                self.focus = Some(Action::RepoField(Field::Name));
                Vec::new()
            }
            Action::RepoField(f) => {
                self.focus = Some(Action::RepoField(*f));
                Vec::new()
            }
            Action::RepoGetKey => {
                let Some(form) = self.form.as_mut() else { return Vec::new() };
                match repos::parse_base(&form.address.text()) {
                    Ok(base) => {
                        form.getting = true;
                        form.got = None;
                        form.error = None;
                        vec![Effect::GetRepoKey { base }]
                    }
                    Err(why) => {
                        form.error = Some(why);
                        Vec::new()
                    }
                }
            }
            Action::RepoAdd => {
                let Some(form) = self.form.as_mut() else { return Vec::new() };
                let checked = (|| {
                    let base = repos::parse_base(&form.address.text())?;
                    let key = match (form.typed_key(), &form.got) {
                        (Some(k), _) => k,
                        (None, _) if !form.key.is_empty() => return Err(repos::parse_key(&form.key.text()).unwrap_err()),
                        (None, _) => return Err("Type the repository's key, or bring it with Get key.".into()),
                    };
                    let name = repos::parse_name(&form.name.text())?;
                    Ok(Change::Add { name, base, key })
                })();
                match checked {
                    Ok(change) => self.ask(change),
                    Err(why) => {
                        form.error = Some(why);
                        Vec::new()
                    }
                }
            }
            Action::RepoCancel => {
                if !self.escape() {
                    self.focus = None;
                }
                Vec::new()
            }
            Action::RepoConfirm => {
                let Some(change) = self.confirm.take() else { return Vec::new() };
                self.changing = true;
                self.focus = None;
                self.message = Some((Kind::Info, "Asking for an administrator's permission...".into()));
                vec![Effect::ChangeRepos(change)]
            }
            _ => Vec::new(),
        }
    }

    fn ask(&mut self, change: Change) -> Vec<Effect> {
        if self.changing {
            return Vec::new();
        }
        self.confirm = Some(change);
        self.focus = Some(Action::RepoConfirm);
        Vec::new()
    }

    /// "Get key" answered.
    pub fn key_fetched(&mut self, base: &str, result: Result<Info, String>) {
        let Some(form) = self.form.as_mut() else { return };
        if repos::parse_base(&form.address.text()).ok().as_deref() != Some(base) {
            // The address was changed meanwhile: this answer is not its.
            form.getting = false;
            return;
        }
        form.getting = false;
        if let Ok(info) = &result {
            form.key.set(&repos::key_hex(&info.key));
            if form.name.is_empty() {
                form.name.set(&info.name);
            }
        }
        form.got = Some(result);
    }

    /// The change was made (or not): the list is read again with the
    /// index.
    pub fn changed(&mut self, result: Result<(), String>) -> Vec<Effect> {
        self.changing = false;
        match result {
            Ok(()) => {
                self.form = None;
                self.message = Some((Kind::Success, "Changed. Refreshing the list of apps...".into()));
                vec![Effect::LoadIndex { refresh: true }]
            }
            Err(why) => {
                self.message = Some((Kind::Error, format!("Not changed: {why}")));
                Vec::new()
            }
        }
    }

    fn status(&self, id: &str) -> Option<&RepoStatus> {
        self.statuses.iter().find(|s| s.id == id)
    }

    pub fn view(&self) -> ReposView {
        let rows = self
            .list
            .list
            .iter()
            .map(|r| {
                let status = self.status(r.id());
                let last = match status {
                    _ if !r.enabled => "Switched off".to_string(),
                    _ if !r.published() => repos::NOT_PUBLISHED.to_string(),
                    None => "Not refreshed yet".to_string(),
                    Some(s) => match s.at {
                        Some(at) => format!("Last refreshed {}: {}", utc_text(at), s.text),
                        None => s.text.clone(),
                    },
                };
                RepoRowView {
                    id: r.id().into(),
                    name: r.name.clone(),
                    address: match r.kind {
                        RepoKind::Community => crate::source::DEFAULT_SOURCE.into(),
                        RepoKind::Otw if !r.published() => "Built in".into(),
                        _ => r.base.clone(),
                    },
                    note: match r.kind {
                        RepoKind::Community => Some(repos::COMMUNITY_NOTE.into()),
                        RepoKind::Added => Some(format!("Key fingerprint {}", r.fingerprint())),
                        RepoKind::Otw => None,
                    },
                    failed: r.enabled && status.is_some_and(|s| matches!(s.state, RepoState::Failed | RepoState::Stale)),
                    last,
                    enabled: r.enabled,
                    switch: button(
                        if r.enabled { "Switch off" } else { "Switch on" },
                        Action::RepoSwitch(r.id().into(), !r.enabled),
                        if r.enabled { ButtonStyle::Secondary } else { ButtonStyle::Primary },
                        !self.changing,
                    ),
                    remove: (!r.builtin()).then(|| {
                        button("Remove", Action::RepoRemove(r.id().into()), ButtonStyle::Secondary, !self.changing)
                    }),
                }
            })
            .collect();
        let mut buttons = vec![button("Refresh", Action::RepoRefresh, ButtonStyle::Secondary, !self.changing)];
        if self.form.is_none() {
            buttons.push(button("Add a repository...", Action::RepoAddForm, ButtonStyle::Primary, !self.changing));
        }
        let form = self.form.as_ref().map(|f| {
            let key = f.typed_key();
            FormView {
                fields: Field::ALL
                    .iter()
                    .map(|&field| FieldView {
                        field,
                        label: field.label(),
                        text: f.text(field),
                        focused: self.focused_field() == Some(field),
                    })
                    .collect(),
                said: match &f.got {
                    _ if f.getting => Some("Asking the repository for its key...".into()),
                    Some(Ok(info)) => Some(format!(
                        "The repository says it is \"{}\". Compare the fingerprint with the one its publisher gave you.",
                        info.name
                    )),
                    Some(Err(why)) => Some(format!("Could not get the key: {why}")),
                    None => None,
                },
                fingerprint: key.map(|k| fingerprint_lines(&repos::fingerprint(&k))),
                error: f.error.clone(),
                buttons: vec![
                    button("Get key", Action::RepoGetKey, ButtonStyle::Secondary, !f.getting),
                    button("Add", Action::RepoAdd, ButtonStyle::Primary, !self.changing),
                    button("Cancel", Action::RepoCancel, ButtonStyle::Secondary, true),
                ],
            }
        });
        let confirm = self.confirm.as_ref().map(|c| ConfirmView {
            title: match c {
                Change::Add { .. } => "Add this repository?".into(),
                Change::Remove(_) => "Remove this repository?".into(),
                Change::Switch(_, true) => "Switch this repository on?".into(),
                Change::Switch(_, false) => "Switch this repository off?".into(),
            },
            text: format!(
                "{}. An administrator's permission is asked for next.{}",
                c.describe(&self.list),
                match c {
                    Change::Add { .. } | Change::Switch(_, true) =>
                        " Programs it lists can then be installed on this computer: add only repositories you trust.",
                    _ => "",
                }
            ),
            fingerprint: match c {
                Change::Add { key, .. } => Some(fingerprint_lines(&repos::fingerprint(key))),
                _ => None,
            },
            buttons: vec![
                button(
                    match c {
                        Change::Add { .. } => "Add",
                        Change::Remove(_) => "Remove",
                        Change::Switch(..) => "Change",
                    },
                    Action::RepoConfirm,
                    ButtonStyle::Primary,
                    true,
                ),
                button("Cancel", Action::RepoCancel, ButtonStyle::Secondary, true),
            ],
        });
        ReposView {
            title: "Repositories".into(),
            intro: "Where the App Center finds apps. Each added repository's list is signed with its key and checked \
                    before it is used; each installer is checked against that list before it runs."
                .into(),
            damaged: self.damaged.clone(),
            message: self.message.clone(),
            buttons,
            rows,
            form,
            confirm,
        }
    }
}

#[cfg(test)]
#[path = "repos_tests.rs"]
mod tests;
