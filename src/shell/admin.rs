//! The firewall and User Accounts windows, and User Account Control's
//! prompts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    /// Keep the firewall's policy in `store` (the registry unless told).
    pub fn set_firewall_store(&mut self, store: Box<dyn PolicyStore>) {
        self.firewall_store = store;
        if let Some(panel) = self.settings.as_mut().and_then(|w| w.firewall.as_mut()) {
            panel.replace_policy(self.firewall_store.load());
        }
    }

    /// The Firewall page of the Settings window, when open.
    pub fn firewall_panel(&self) -> Option<&firewall::Panel> {
        self.settings.as_ref()?.firewall.as_ref()
    }

    /// Open Settings on the Firewall (or bring it back): it changes the
    /// computer's settings, so it asks for an administrator's rights.
    pub fn open_firewall(&mut self) {
        self.show_section(settings::Section::Firewall, true);
    }

    pub(super) fn open_firewall_now(&mut self) {
        let (generation, policy, screen) = (self.firewall_store.generation(), self.firewall_store.load(), self.screen);
        let window = self.settings_window(settings::Section::Firewall);
        if window.firewall.is_none() {
            window.firewall = Some(firewall::Panel::new(policy, screen));
            window.layout();
            self.firewall_generation = generation;
        }
        self.commit_rename();
        self.focus_settings();
    }

    /// Read the policy again when it changed elsewhere while the Firewall
    /// window is open (a prompt answered). Returns whether it did.
    pub(super) fn refresh_firewall(&mut self) -> bool {
        let Some(panel) = self.settings.as_mut().and_then(|w| w.firewall.as_mut()) else {
            return false;
        };
        let generation = self.firewall_store.generation();
        if generation == self.firewall_generation {
            return false;
        }
        self.firewall_generation = generation;
        panel.replace_policy(self.firewall_store.load());
        true
    }

    /// What the Firewall window did: save a changed policy, close.
    pub(super) fn firewall_outcome(&mut self, outcome: firewall::Outcome) {
        match outcome {
            firewall::Outcome::Changed => {
                if let Some(panel) = self.settings.as_ref().and_then(|w| w.firewall.as_ref()) {
                    self.firewall_store.save(&panel.policy);
                    self.firewall_generation = self.firewall_store.generation();
                }
            }
            firewall::Outcome::Close => self.close_settings(),
            firewall::Outcome::Nothing | firewall::Outcome::Redraw => {}
        }
    }

    // ── User accounts ────────────────────────────────────────────────────

    /// The User accounts page of the Settings window, when open.
    pub fn users_panel(&self) -> Option<&users::Panel> {
        self.settings.as_ref()?.users.as_ref()
    }

    /// Open Settings on User accounts: an administrator's rights first.
    pub fn open_users(&mut self) {
        if self.accounts.is_none() {
            return self.message("User Accounts", "This computer has no user accounts: everyone uses it as the same user.");
        }
        self.show_section(settings::Section::Users, true);
    }

    pub(super) fn open_users_now(&mut self) {
        let Some(store) = &self.accounts else {
            return;
        };
        let rows = users::rows(&store.load());
        let current = self.user.as_ref().map(|u| u.user.name.clone());
        let screen = self.screen;
        let window = self.settings_window(settings::Section::Users);
        if window.users.is_none() {
            window.users = Some(users::Panel::new(rows, current, screen));
            window.layout();
        }
        self.commit_rename();
        self.focus_settings();
    }

    pub(super) fn users_outcome(&mut self, outcome: users::Outcome) {
        match outcome {
            users::Outcome::Act(action) => {
                let Some(store) = &self.accounts else {
                    return;
                };
                let mut accounts = store.load();
                let current = self.user.as_ref().map(|u| u.user.name.clone());
                let salt = store.salt();
                let result = users::apply(&mut accounts, &action, current.as_deref(), &salt).and_then(|()| store.save(&accounts));
                let select = match &action {
                    users::Action::Create { name, .. } => Some(name.clone()),
                    _ => None,
                };
                if let Some(panel) = self.settings.as_mut().and_then(|w| w.users.as_mut()) {
                    match result {
                        Ok(()) => panel.replace_accounts(users::rows(&accounts), select.as_deref()),
                        Err(error) => panel.fail(&error),
                    }
                }
            }
            users::Outcome::Close => self.close_settings(),
            users::Outcome::Nothing | users::Outcome::Redraw => {}
        }
    }

    // ── User Account Control ─────────────────────────────────────────────

    /// The User Account Control screen being shown.
    pub fn elevation_shown(&self) -> Option<&elevate::Screen> {
        self.elevation.as_ref()
    }

    /// Whether the shell's user may not start the program at `program` as
    /// they are: its manifest or installer detection asks for an
    /// administrator's full rights.
    pub(super) fn program_needs_elevation(&self, program: &VolPath) -> Option<elevation::Program> {
        let volume = self.volume.as_ref()?;
        let token = self.acting_token();
        if token.elevated || token.is_legacy() {
            return None;
        }
        let bytes = volume.read(program).ok()?;
        let image = crate::kernel::pe::PeImage::parse(bytes).ok()?;
        let info = elevation::Program::of(&volume.guest_path(program), &image);
        if !elevation::needs_elevation(&info, &token) {
            return None;
        }
        // Only for the prompt: its signature, checked (#141).
        let file = volume.read(program).ok()?;
        Some(info.signed_by(&file))
    }

    /// Do `action` with an administrator's full rights: at once when the
    /// shell's user has them already (no accounts), else once the user
    /// agrees on the User Account Control screen.
    pub(super) fn elevate_then(&mut self, action: Pending, app_name: &str, app_path: &str) {
        self.elevate_then_from(action, app_name, app_path, "Unknown");
    }

    /// [`Self::elevate_then`], naming who made what asks (`publisher`).
    pub(super) fn elevate_then_from(&mut self, action: Pending, app_name: &str, app_path: &str, publisher: &str) {
        let token = self.acting_token();
        if token.elevated || token.is_legacy() {
            return self.perform(action, None);
        }
        let id = prompt::post_elevation(app_name, app_path, publisher, &token.user.name, token.user.admin);
        self.pending.push((id, action));
        self.commit_rename();
        self.menu = None;
        self.poll_prompts();
    }

    /// Do what was agreed to; `token`: the elevated token it runs with.
    pub(super) fn perform(&mut self, action: Pending, token: Option<Token>) {
        match action {
            Pending::Launch(mut request) => {
                request.token = token;
                self.launch = Some(request);
                self.focus = Focus::Program;
            }
            Pending::Firewall => self.open_firewall_now(),
            Pending::Users => self.open_users_now(),
            Pending::Explorer(operation) => self.explorer_elevated(operation, token),
            Pending::Answer(request) => self.answer_prompt(request.id, 0),
            Pending::Updates => self.updates_approved(),
            Pending::UpdateRepos(change) => self.update_repos_approved(change),
            Pending::DateTime => self.unlock_datetime(),
            Pending::Network => self.unlock_network(),
            Pending::Startup(id, on) => self.switch_startup_now(&id, on),
            Pending::EndTasks(pids, now) => {
                let token = token.unwrap_or_else(|| self.acting_token());
                self.end_processes_with(&pids, now, &token);
            }
        }
    }

    /// Answer system prompt `id` and show the next one waiting, if any.
    pub(super) fn answer_prompt(&mut self, id: u64, choice: usize) {
        prompt::answer(id, choice);
        if self.dialog.is_none() {
            if let Some(next) = prompt::take_next() {
                self.show_prompt(next);
            }
        }
    }

    /// Show an elevation prompt on the User Account Control screen.
    pub(super) fn show_elevation(&mut self, request: prompt::Request) {
        let admins = self
            .accounts
            .as_ref()
            .map(|store| store.load().list().iter().filter(|a| a.is_admin()).map(|a| a.name.clone()).collect())
            .unwrap_or_default();
        self.commit_rename();
        self.menu = None;
        self.drag = None;
        self.elevation = Some(elevate::Screen::new(&request, admins));
    }

    pub(super) fn elevation_request(&mut self, request: elevate::Request) -> bool {
        match request {
            elevate::Request::Nothing => false,
            elevate::Request::Redraw => true,
            elevate::Request::Yes => {
                self.finish_elevation(elevation::Answer::consent());
                true
            }
            elevate::Request::No => {
                self.finish_elevation(elevation::Answer::declined());
                true
            }
            elevate::Request::Verify { name, password } => {
                // Checked here, against the account store: the asker gets
                // only the administrator's name, after this.
                let accounts = self.accounts.as_ref().map(|store| store.load());
                let right = accounts.as_ref().and_then(|a| a.verify(&name, &password)).is_some_and(|account| account.is_admin());
                if right {
                    self.finish_elevation(elevation::Answer::as_account(&name));
                } else if let Some(screen) = &mut self.elevation {
                    screen.fail("The user name or password is incorrect.");
                }
                true
            }
        }
    }

    /// The User Account Control screen was answered: the asker is told;
    /// the shell's own request goes on (or not).
    pub(super) fn finish_elevation(&mut self, answer: elevation::Answer) {
        let Some(screen) = self.elevation.take() else {
            return;
        };
        // (A question under it is looked at afresh, #3012.)
        if let Some(dialog) = &self.dialog {
            dialog.guard.restart();
        }
        prompt::answer_elevation(screen.id, &answer);
        if let Some(at) = self.pending.iter().position(|(id, _)| *id == screen.id) {
            let (_, action) = self.pending.remove(at);
            let answer = prompt::take_elevation(screen.id).unwrap_or_else(elevation::Answer::declined);
            let accounts = self.accounts.as_ref().map(|store| store.load()).unwrap_or_else(|| Accounts::new([0; 3]));
            match elevation::elevated_token(&self.acting_token(), &answer, &accounts) {
                Ok(token) => self.perform(action, Some(token)),
                // Not agreed to: the question is asked again (Keep
                // blocking needs no administrator).
                Err(_) => {
                    if action == Pending::Updates {
                        self.updates.declined();
                        self.refresh_updates_page();
                    }
                    if let Pending::UpdateRepos(_) = action {
                        self.updates.repos_declined();
                        self.refresh_updates_page();
                    }
                    if let Pending::Answer(request) = action {
                        if self.dialog.is_none() {
                            self.show_prompt(request);
                        } else {
                            prompt::answer(request.id, 1);
                        }
                    }
                }
            }
            // (The dialog that asked, a firewall question, closed before
            // this screen came: agreed to or not, the program under it
            // gets the keyboard now, #2718.)
            self.dialog_closed();
        }
        self.poll_prompts();
    }
}
