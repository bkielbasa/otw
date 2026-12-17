//! "How do you want to open this?" for a link no program is chosen for
//! (#593). Windows shows it when a URL's protocol has no default (no
//! `UserChoice` for it, no class of the protocol's own) but applications
//! registered for it (`RegisteredApplications`, their `Capabilities\
//! URLAssociations`): after Firefox's silent install, `https://...`
//! in Run. The user picks one; with "Always use this app" ticked, it
//! becomes the protocol's default (a signed `UserChoice`), so the next
//! link opens without asking.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{assoc, gfx::Rect, userchoice};

/// The height of a program's row.
pub const ROW: i32 = 40;
/// The height of the "Always use this app" line.
pub const CHECK: i32 = 26;

/// A program offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What it is called (`ApplicationName`).
    pub name: String,
    /// Its class for the protocol (`FirefoxURL-308046B0AF4A39CB`).
    pub class: String,
    /// How that class opens a link (`%1` the link).
    pub command: String,
}

/// The question, while it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chooser {
    pub url: String,
    pub scheme: String,
    pub choices: Vec<Choice>,
    /// The program highlighted (the first at first).
    pub selected: usize,
    /// "Always use this app to open ... links": on at first, as the
    /// question is about the protocol's default.
    pub always: bool,
    /// Started as administrator (Run's Ctrl+Shift+Enter).
    pub admin: bool,
}

impl Chooser {
    /// The question for `url`, for user `hkcu`: None when it is no URL,
    /// a program opens it already, or none is registered for it.
    pub fn new(hkcu: &str, url: &str, admin: bool) -> Option<Self> {
        let scheme = assoc::url_scheme(url)?.to_ascii_lowercase();
        if assoc::open_command(url, "open", "", hkcu).is_some() {
            return None;
        }
        let choices: Vec<Choice> = userchoice::registered_for(hkcu, &scheme)
            .into_iter()
            .filter_map(|app| Some(Choice { class: app.class(&scheme)?.to_string(), name: app.name, command: app.command }))
            .collect();
        if choices.is_empty() {
            return None;
        }
        Some(Self { url: url.to_string(), scheme, choices, selected: 0, always: true, admin })
    }

    /// The dialog's text above the list.
    pub fn text(&self) -> String {
        format!("How do you want to open this?\nChoose the app that opens {}", self.url)
    }

    pub fn always_label(&self) -> String {
        format!("&Always use this app to open {} links", self.scheme)
    }

    /// How much taller the dialog is than its text and buttons.
    pub fn extra_height(&self) -> i32 {
        self.choices.len() as i32 * ROW + CHECK + 8
    }

    /// Each program's row, the list starting at `top` between `left` and
    /// `right`.
    pub fn rows(&self, left: i32, top: i32, right: i32) -> Vec<Rect> {
        (0..self.choices.len() as i32).map(|i| Rect::new(left, top + i * ROW, right, top + (i + 1) * ROW)).collect()
    }

    /// The check box's line, under the list.
    pub fn always_rect(&self, left: i32, top: i32, right: i32) -> Rect {
        let top = top + self.choices.len() as i32 * ROW + 6;
        Rect::new(left, top, right, top + CHECK - 6)
    }

    /// A key: the arrows move through the programs, Space (or Alt+A's
    /// letter) ticks the box. Whether it was the chooser's.
    pub fn key(&mut self, key: super::Key) -> bool {
        use super::Key;
        match key {
            Key::Up => self.selected = self.selected.saturating_sub(1),
            Key::Down => self.selected = (self.selected + 1).min(self.choices.len().saturating_sub(1)),
            Key::Home => self.selected = 0,
            Key::End => self.selected = self.choices.len().saturating_sub(1),
            Key::Char(' ') | Key::Char('a') | Key::Char('A') => self.always = !self.always,
            _ => return false,
        }
        true
    }

    /// OK: the program chosen opens the link (its program and arguments);
    /// with the box ticked, it is the protocol's default from now on (the
    /// user's signed choice, as Windows writes it).
    pub fn choose(&self, hkcu: &str) -> Option<(String, String)> {
        let choice = self.choices.get(self.selected)?;
        if self.always {
            userchoice::choose(hkcu, &self.scheme, &choice.class);
            crate::win32::registry::flush();
        }
        let (program, template) = assoc::split_command(&choice.command);
        Some((program, assoc::arguments(&template, &self.url, "")))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::registry;

    const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";

    fn register(client: &str, name: &str, program: &str) {
        let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", client, caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", name.as_bytes());
        for scheme in ["http", "https"] {
            registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), scheme, format!("{client}URL").as_bytes());
        }
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{client}URL\\shell\\open\\command"), "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
    }

    #[test]
    fn the_registered_programs_are_offered_and_the_one_chosen_always_becomes_the_default() {
        let root = crate::win32::crt::TestDir::drive("url-chooser").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        // Nothing registered: no question.
        assert_eq!(Chooser::new(HKCU, "https://example.com/", false), None);
        register("Firefox-1", "Firefox", "C:\\ff\\firefox.exe");
        register("Brave-1", "Brave", "C:\\brave\\brave.exe");
        assert_eq!(Chooser::new(HKCU, "C:\\notes.txt", false), None, "no URL");
        assert_eq!(Chooser::new(HKCU, "ftp://example.com/", false), None, "nothing for ftp");
        let mut chooser = Chooser::new(HKCU, "HTTPS://example.com/", false).expect("asked");
        assert_eq!(chooser.scheme, "https");
        let names: Vec<&str> = chooser.choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Brave", "Firefox"]);
        assert_eq!(chooser.text(), "How do you want to open this?\nChoose the app that opens HTTPS://example.com/");
        assert_eq!(chooser.always_label(), "&Always use this app to open https links");
        assert!(chooser.always);
        // The keys: down to Firefox, not past the last.
        assert!(chooser.key(super::super::Key::Down));
        assert!(chooser.key(super::super::Key::Down));
        assert_eq!(chooser.selected, 1);
        // Just once: it opens, nothing is remembered.
        assert!(chooser.key(super::super::Key::Char(' ')));
        assert!(!chooser.always);
        assert_eq!(chooser.choose(HKCU), Some(("C:\\ff\\firefox.exe".into(), "-osint -url \"HTTPS://example.com/\"".into())));
        assert_eq!(userchoice::chosen(HKCU, "https"), None);
        assert!(Chooser::new(HKCU, "https://example.com/", false).is_some(), "asked again");
        // Always: the user's signed choice, and no question after it.
        chooser.always = true;
        chooser.choose(HKCU);
        assert_eq!(userchoice::chosen(HKCU, "https").as_deref(), Some("Firefox-1URL"));
        assert!(userchoice::signed(HKCU, "https"));
        assert_eq!(Chooser::new(HKCU, "https://example.com/", false), None);
        let (program, _) = assoc::open_command("https://example.com/", "open", "", HKCU).unwrap();
        assert_eq!(program, "C:\\ff\\firefox.exe");
        // http was not chosen: still asked (Windows sets the one protocol).
        assert!(Chooser::new(HKCU, "http://example.com/", false).is_some());
        // Layout: a row per program, the box under them.
        let rows = chooser.rows(10, 100, 300);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[1].top, rows[1].bottom), (100 + ROW, 100 + 2 * ROW));
        assert!(chooser.always_rect(10, 100, 300).top >= rows[1].bottom);
        assert_eq!(chooser.extra_height(), 2 * ROW + CHECK + 8);
        let _ = std::fs::remove_dir_all(root);
    }
}
