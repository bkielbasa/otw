//! Settings' Default apps (#2440): what the page lists and what a choice
//! there does. First the web browser and the mail program, each chosen as
//! a whole (`assoc_defaults::Role`); then the kinds of link (`mailto`,
//! `http`, ...), then the kinds of file, each with the program that opens
//! it now, the programs registered for it, and "Choose another program",
//! which is the Open with picker.
//!
//! A browser or mail program that registers (an installer just ran) is
//! offered once, by a notification that opens the page: nothing becomes
//! the default without the user choosing it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::apps::{picture_viewer_offered, Kind, WEB_BROWSER};
use super::Shell;
use crate::win32::assoc::{self, Handler};
use crate::win32::assoc_defaults::{self, Role};

/// The second row of Default apps: the mail program.
pub const MAIL_PROGRAM: &str = "Mail program";

/// "Choose another program...", under a kind's programs.
pub const ANOTHER: &str = "Choose another program...";

/// The role a row of the page stands for, if it is one of the first two.
pub fn role_of(kind: &str) -> Option<Role> {
    match kind {
        WEB_BROWSER => Some(Role::Browser),
        MAIL_PROGRAM => Some(Role::Mail),
        _ => None,
    }
}

fn role_row(role: Role) -> &'static str {
    match role {
        Role::Browser => WEB_BROWSER,
        Role::Mail => MAIL_PROGRAM,
    }
}

/// A role's row: the programs that can be it (each `Handler`'s class its
/// application's name), and the one that is, else whatever opens its link
/// now. `there`: whether a handler's program is on the drive.
fn role_kind(role: Role, hkcu: &str, there: &dyn Fn(&Handler) -> bool) -> Kind {
    let handler = |program: crate::win32::userchoice::Browser| Handler { prog_id: program.app, name: program.name, command: program.command };
    let current = assoc_defaults::default_program(role, hkcu).map(handler).or_else(|| {
        let now = assoc_defaults::current(role.kinds()[0], hkcu)?;
        Some(Handler { prog_id: String::new(), ..now })
    });
    let choices = assoc_defaults::programs(role, hkcu).into_iter().map(handler).filter(|h| there(h)).collect();
    Kind { ext: role_row(role).to_string(), current: current.filter(|h| there(h)), choices }
}

/// The page's rows for user `hkcu`: the browser, the mail program, the
/// kinds of link, the kinds of file (the kinds of picture whatever opens
/// them: the shell's viewer does, #1031).
pub fn kinds(hkcu: &str, there: &dyn Fn(&Handler) -> bool) -> Vec<Kind> {
    let mut out: Vec<Kind> = assoc_defaults::ROLES.iter().map(|role| role_kind(*role, hkcu, there)).collect();
    for link in assoc_defaults::link_kinds(hkcu) {
        let current = assoc_defaults::current(&link, hkcu).filter(|h| there(h));
        let choices = assoc_defaults::candidates(&link, hkcu).into_iter().filter(|h| there(h)).collect();
        out.push(Kind { ext: link, current, choices });
    }
    let mut extensions = assoc_defaults::file_kinds(hkcu);
    for ext in assoc::PICTURE_EXTENSIONS {
        if !extensions.iter().any(|e| e == ext) {
            extensions.push(ext.to_string());
        }
    }
    extensions.sort();
    for ext in extensions {
        let current = assoc_defaults::current(&ext, hkcu).filter(|h| there(h));
        let choices = assoc_defaults::candidates(&ext, hkcu).into_iter().filter(|h| there(h)).collect();
        out.push(picture_viewer_offered(&ext, hkcu, current, choices));
    }
    out
}

/// What a row is called in the list.
pub fn label(kind: &str) -> String {
    if role_of(kind).is_some() || kind.starts_with('.') { kind.to_string() } else { format!("{kind} links") }
}

/// The heading over a row's programs.
pub fn title(kind: &str) -> String {
    match role_of(kind) {
        Some(Role::Browser) => "Open web links with".to_string(),
        Some(Role::Mail) => "Write mail with".to_string(),
        None if kind.starts_with('.') => format!("Open {kind} files with"),
        None => format!("Open {kind} links with"),
    }
}

/// What the page says when a role has no program.
pub fn none_installed(kind: &str) -> Option<&'static str> {
    match role_of(kind)? {
        Role::Browser => Some("No web browser is installed."),
        Role::Mail => Some("No mail program is installed."),
    }
}

/// What the Open with picker is asked about for a row's "Choose another
/// program" (None for the browser and the mail program, which are chosen
/// from those that registered as one).
pub fn picker_target(kind: &str) -> Option<String> {
    match role_of(kind) {
        Some(_) => None,
        None if kind.starts_with('.') => Some(format!("*{kind}")),
        None => Some(format!("{kind}:")),
    }
}

/// The user chose `handler` in row `kind`: kept as their choice. What the
/// page says of it; None when the program is not among the row's any
/// more.
pub fn choose(kind: &str, handler: &Handler, hkcu: &str) -> Option<String> {
    match role_of(kind) {
        Some(role) => {
            let program = assoc_defaults::programs(role, hkcu).into_iter().find(|program| program.app == handler.prog_id)?;
            assoc_defaults::choose_role(role, &program, hkcu);
            Some(match role {
                Role::Browser => format!("Web links open with {} from now on.", program.name),
                Role::Mail => format!("Mail is written with {} from now on.", program.name),
            })
        }
        None => {
            assoc_defaults::choose(kind, handler, hkcu);
            let what = if kind.starts_with('.') { "files" } else { "links" };
            Some(format!("{kind} {what} open with {} from now on.", handler.name))
        }
    }
}

/// The notices for the browsers and mail programs that registered since
/// the user was last told (`assoc_defaults::newly_registered`): title and
/// text.
pub fn offers(hkcu: &str) -> Vec<(String, String)> {
    assoc_defaults::newly_registered(hkcu)
        .into_iter()
        .map(|(role, program)| match role {
            Role::Browser => (format!("{} can be your web browser", program.name), "Choose the program that opens web links in Settings, Default apps.".to_string()),
            Role::Mail => (format!("{} can be your mail program", program.name), "Choose the program that writes mail in Settings, Default apps.".to_string()),
        })
        .collect()
}

impl Shell {
    /// A browser or mail program registered: the user is told once, by a
    /// notice that opens Default apps. Whether any was posted.
    pub(super) fn offer_default_apps(&mut self) -> bool {
        use super::notice::{Action, App, Notice};
        let open = || Action::Open("ms-settings:defaultapps".to_string());
        let offers = offers(&self.user_hkcu());
        for (title, text) in &offers {
            self.post_notice(
                Notice::new(App::new("otw.defaultapps", "Default apps"), title, text)
                    .glyph(super::settings::Section::Apps.icon())
                    .action(open())
                    .choice("Open Default apps", open())
                    .choice("Not now", Action::Dismiss),
            );
        }
        !offers.is_empty()
    }

    /// Time passed: once the registry has changed and been still for a
    /// moment (an installer writes it thousands of times), the programs
    /// that registered as a browser or mail program are offered.
    pub(super) fn tick_default_apps(&mut self) -> bool {
        let generation = crate::win32::registry::generation();
        let now = crate::shell::now();
        if generation != self.default_apps_seen.0 {
            self.default_apps_seen = (generation, Some(now));
            return false;
        }
        match self.default_apps_seen.1 {
            Some(changed) if now.saturating_duration_since(changed) >= std::time::Duration::from_secs(2) => {
                self.default_apps_seen.1 = None;
                self.offer_default_apps()
            }
            _ => false,
        }
    }
}
