//! The launcher's built-in results that are not files: the commands
//! (lock, log off, sleep, restart, shut down, Task Manager, the radios,
//! the launcher's own settings), every Settings page by the words people
//! use for it, and the user's quicklinks.
//!
//! The commands are a registry: each is a row of [`COMMANDS`], shown when
//! what it needs is there ([`Context`]). A new command is a new row.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::icons::Art;
use super::super::settings::Section;
use super::model::{Action, Do, Entry, Hotkey, Icon, Kind, System};

/// What the computer and the session have, for which commands to offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// Someone is logged on (Lock and Log off make sense).
    pub user: bool,
    pub can_sleep: bool,
    /// There are accounts (User accounts).
    pub accounts: bool,
    /// The Bluetooth radio: None without an adapter, else whether it is on.
    pub bluetooth: Option<bool>,
    /// Airplane mode, when there is a radio to turn off.
    pub airplane: Option<bool>,
    /// The Wi-Fi radio (#497): None without a Wi-Fi card, else whether
    /// it is on.
    pub wifi: Option<bool>,
    /// Do not disturb (#499): None with nobody logged on, else whether it
    /// is on now.
    pub dnd: Option<bool>,
    /// The programs running, for Shut down's question.
    pub running: Vec<String>,
    pub hotkey: Hotkey,
    /// Whether a staged update installs as it restarts.
    pub staged: Option<String>,
    /// The search engine "Search the web" uses.
    pub engine: String,
    /// Clipboard history is on (#585).
    pub clipboard: bool,
    /// What is in the Recycle Bin (#586); None: no bin here.
    pub bin: Option<super::bin::Summary>,
}

/// A command of the registry: its id, title, other names, icon, and what
/// it does in this context (None: not offered here).
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub keywords: &'static [&'static str],
    pub icon: Art,
    pub make: fn(&Context) -> Option<Vec<Action>>,
}

fn system(label: &str, what: System) -> Action {
    Action::new(label, Do::System(what)).keys("Enter")
}

fn shut_down_question(ctx: &Context) -> String {
    if ctx.running.is_empty() {
        String::from("Shut down the computer?")
    } else {
        format!("Shut down the computer? These programs will be asked to close: {}.", ctx.running.join(", "))
    }
}

pub static COMMANDS: &[Command] = &[
    Command { id: "lock", title: "Lock", subtitle: "Lock the computer", keywords: &["lock screen", "away"], icon: Art::Lock, make: |c| c.user.then(|| vec![system("Lock", System::Lock)]) },
    Command { id: "logoff", title: "Log off", subtitle: "End your session; programs are asked to close", keywords: &["sign out", "log out", "logout", "signout"], icon: Art::Run, make: |c| c.user.then(|| vec![system("Log off", System::LogOff)]) },
    Command {
        id: "sleep",
        title: "Sleep",
        subtitle: "Put the computer to sleep",
        keywords: &["suspend", "standby"],
        icon: Art::Power,
        make: |c| c.can_sleep.then(|| vec![system("Sleep", System::Sleep).confirm("Put the computer to sleep?")]),
    },
    Command {
        id: "restart",
        title: "Restart",
        subtitle: "Restart the computer",
        keywords: &["reboot", "reset"],
        icon: Art::Power,
        make: |c| {
            let question = match &c.staged {
                Some(version) => format!("Restart the computer now? OTW {version} is installed as it starts."),
                None => String::from("Restart the computer?"),
            };
            Some(vec![system("Restart", System::Restart).confirm(&question)])
        },
    },
    Command {
        id: "shutdown",
        title: "Shut down",
        subtitle: "Turn the computer off",
        keywords: &["power off", "turn off", "poweroff", "halt"],
        icon: Art::Power,
        make: |c| Some(vec![system("Shut down", System::ShutDown).confirm(&shut_down_question(c))]),
    },
    Command { id: "taskmgr", title: "Task Manager", subtitle: "Programs and processes running", keywords: &["processes", "end task", "kill", "taskmgr", "performance", "cpu", "memory"], icon: Art::TaskManager, make: |_| Some(vec![system("Open Task Manager", System::TaskManager)]) },
    Command { id: "run", title: "Run...", subtitle: "Open a program, folder or document by name", keywords: &["run dialog", "execute"], icon: Art::Run, make: |_| Some(vec![system("Open Run", System::Run)]) },
    Command { id: "explorer", title: "Windows Explorer", subtitle: "Files and folders", keywords: &["file explorer", "my computer", "this pc", "files"], icon: Art::Computer, make: |_| Some(vec![system("Open Explorer", System::Explorer)]) },
    Command {
        id: "bluetooth",
        title: "Bluetooth",
        subtitle: "Turn the radio on or off",
        keywords: &["bt", "toggle bluetooth", "radio"],
        icon: Art::Bluetooth,
        make: |c| {
            let on = c.bluetooth?;
            Some(vec![
                Action::new(if on { "Turn Bluetooth off" } else { "Turn Bluetooth on" }, Do::Bluetooth(!on)).keys("Enter"),
                Action::new("Bluetooth settings", Do::Settings(Section::Bluetooth)).keys("Ctrl+Enter"),
            ])
        },
    },
    Command {
        id: "airplane",
        title: "Airplane mode",
        subtitle: "Every radio off, or back on",
        keywords: &["flight mode", "aeroplane mode", "radios off"],
        icon: Art::Airplane,
        make: |c| {
            let on = c.airplane?;
            Some(vec![Action::new(if on { "Turn airplane mode off" } else { "Turn airplane mode on" }, Do::Airplane(!on)).keys("Enter")])
        },
    },
    Command {
        id: "wifi",
        title: "Wi-Fi",
        subtitle: "Turn the radio on or off",
        keywords: &["wifi", "wlan", "wireless", "toggle wi-fi", "radio"],
        icon: Art::Network,
        make: |c| {
            let on = c.wifi?;
            Some(vec![
                Action::new(if on { "Turn Wi-Fi off" } else { "Turn Wi-Fi on" }, Do::Wifi(!on)).keys("Enter"),
                Action::new("Network settings", Do::Settings(Section::Network)).keys("Ctrl+Enter"),
            ])
        },
    },
    Command {
        id: "dnd",
        title: "Do not disturb",
        subtitle: "Hold notices in the notification centre, or let them show",
        keywords: &["dnd", "focus", "quiet", "notifications", "silence", "toggle do not disturb"],
        icon: Art::BellOff,
        make: |c| {
            let on = c.dnd?;
            Some(vec![
                Action::new(if on { "Turn do not disturb off" } else { "Turn do not disturb on" }, Do::DoNotDisturb(!on)).keys("Enter"),
                Action::new("Notification settings", Do::Settings(Section::Notifications)).keys("Ctrl+Enter"),
            ])
        },
    },
    Command {
        id: "launcher-shortcut",
        title: "Launcher shortcut",
        subtitle: "The keys that open this launcher",
        keywords: &["hotkey", "alt space", "launcher settings", "keyboard shortcut"],
        icon: Art::Keyboard,
        make: |c| {
            let mut actions: Vec<Action> = Hotkey::PRESETS
                .into_iter()
                .filter(|h| *h != c.hotkey)
                .map(|h| Action::new(&if h.is_off() { String::from("Turn the shortcut off (open from the Start menu)") } else { format!("Use {}", h.label()) }, Do::SetHotkey(h)))
                .collect();
            actions[0].keys = "Enter";
            // Any other keys: recorded on Settings, Launcher (#589).
            actions.insert(1, Action::new("Choose other keys...", Do::RecordHotkey).keys("Ctrl+Enter"));
            Some(actions)
        },
    },
    Command {
        id: "launcher-engine",
        title: "Launcher search engine",
        subtitle: "Which site \"Search the web\" opens",
        keywords: &["web search", "google", "duckduckgo", "bing", "search engine"],
        icon: Art::Network,
        make: |c| {
            let mut actions: Vec<Action> = super::prefs::ENGINES
                .iter()
                .filter(|(name, _)| !name.eq_ignore_ascii_case(&c.engine))
                .map(|(name, _)| Action::new(&format!("Use {name}"), Do::SetEngine(name.to_string())))
                .collect();
            actions[0].keys = "Enter";
            // An address of the user's own: typed on Settings, Launcher.
            actions.push(Action::new("Use your own address...", Do::Settings(Section::Launcher)));
            Some(actions)
        },
    },
    Command {
        id: "screenshot",
        title: "Take a screenshot",
        subtitle: "A region, a window or the full screen: copied and saved in Pictures\\Screenshots",
        keywords: &["screen capture", "snip", "snipping tool", "print screen", "prtsc", "screengrab", "capture screen", "grab"],
        icon: Art::Picture,
        make: |_| {
            use crate::shell::capture::Mode;
            Some(vec![
                Action::new("Select a region", Do::Screenshot(Mode::Region, 0)).keys("Enter"),
                Action::new("Pick a window", Do::Screenshot(Mode::Window, 0)).keys("Ctrl+Enter"),
                Action::new("Capture the full screen", Do::Screenshot(Mode::Screen, 0)),
                Action::new("Full screen in 5 seconds", Do::Screenshot(Mode::Screen, 5)),
                Action::new("Select a region in 5 seconds", Do::Screenshot(Mode::Region, 5)),
            ])
        },
    },
    Command {
        id: "clipboard",
        title: "Clipboard history",
        subtitle: "What you copied lately, to paste again (Win+V)",
        keywords: &["clip", "paste", "copy history", "win+v", "pinned clips"],
        icon: Art::Document,
        make: |_| Some(vec![Action::new("Open clipboard history", Do::ClipHistory).keys("Enter"), Action::new("Clipboard settings", Do::Settings(Section::Clipboard)).keys("Ctrl+Enter")]),
    },
    Command { id: "launcher-clear", title: "Clear launcher history", subtitle: "Forget which results you picked", keywords: &["forget", "privacy", "reset ranking"], icon: Art::Keyboard, make: |_| Some(vec![Action::new("Clear history", Do::ClearHistory).keys("Enter").confirm("Forget which results you picked for what you typed?")]) },
];

/// The commands offered in `ctx`, as results.
pub fn commands(ctx: &Context) -> Vec<Entry> {
    COMMANDS
        .iter()
        .filter_map(|c| {
            let actions = (c.make)(ctx)?;
            let mut entry = Entry::new(format!("command:{}", c.id), Kind::Command, c.title, Icon::Art(c.icon)).subtitle(c.subtitle).keywords(c.keywords);
            entry.actions = actions;
            match c.id {
                "bluetooth" => entry.accessory = if ctx.bluetooth == Some(true) { "On".into() } else { "Off".into() },
                "airplane" => entry.accessory = if ctx.airplane == Some(true) { "On".into() } else { "Off".into() },
                "wifi" => entry.accessory = if ctx.wifi == Some(true) { "On".into() } else { "Off".into() },
                "dnd" => entry.accessory = if ctx.dnd == Some(true) { "On".into() } else { "Off".into() },
                "launcher-shortcut" => entry.accessory = ctx.hotkey.label().into(),
                "launcher-engine" => entry.accessory = ctx.engine.clone(),
                "clipboard" => entry.accessory = if ctx.clipboard { "On".into() } else { "Off".into() },
                _ => {}
            }
            Some(entry)
        })
        .collect()
}

/// A Settings page, or a part of one, by the words people use.
struct Page {
    title: &'static str,
    section: Section,
    keywords: &'static [&'static str],
}

const PAGES: &[Page] = &[
    Page { title: "Your account", section: Section::Account, keywords: &["password", "change password", "user name", "sign-in options", "profile"] },
    Page { title: "Personalisation", section: Section::Personalise, keywords: &["background", "wallpaper", "desktop background", "theme", "colours", "colors", "dark mode", "personalization"] },
    Page { title: "Fonts", section: Section::Fonts, keywords: &["font", "install font", "add font", "remove font", "typeface", "truetype"] },
    Page { title: "User accounts", section: Section::Users, keywords: &["add user", "users", "accounts", "family", "administrator"] },
    Page { title: "Display", section: Section::Display, keywords: &["resolution", "screen resolution", "monitor", "screen", "scale"] },
    Page { title: "Launcher", section: Section::Launcher, keywords: &["launcher settings", "alt space", "launcher shortcut", "search engine", "raycast", "spotlight", "hotkey"] },
    Page { title: "Clipboard", section: Section::Clipboard, keywords: &["clipboard history", "clear clipboard", "paste", "copy", "win+v"] },
    Page { title: "Sound", section: Section::Sound, keywords: &["volume", "speakers", "audio", "mute", "app volume"] },
    Page { title: "Date and time", section: Section::DateTime, keywords: &["time zone", "timezone", "clock", "date", "time format", "24 hour", "internet time"] },
    Page { title: "Network", section: Section::Network, keywords: &["ip address", "dns", "proxy", "ethernet", "internet", "wifi", "wi-fi", "computer name", "hosts"] },
    Page { title: "Bluetooth & devices", section: Section::Bluetooth, keywords: &["pair", "devices", "headphones", "keyboard", "mouse", "bluetooth settings"] },
    Page { title: "Apps", section: Section::Apps, keywords: &["uninstall", "uninstall a program", "programs", "installed apps", "add or remove programs", "programs and features"] },
    Page { title: "Default apps", section: Section::Apps, keywords: &["open with", "file associations", "default browser", "default programs"] },
    Page { title: "Firewall", section: Section::Firewall, keywords: &["security", "ports", "allow an app", "blocked"] },
    Page { title: "Updates", section: Section::Updates, keywords: &["check for updates", "update", "upgrade", "windows update", "new version"] },
    Page { title: "Install OTW", section: Section::Install, keywords: &["install otw", "install to disk", "installer", "setup", "internal disk", "partition"] },
    Page { title: "About this computer", section: Section::About, keywords: &["version", "system information", "processor", "memory", "ram", "specs", "computer name"] },
];

/// Every Settings page as a result (`sections`: those this computer has).
pub fn settings(sections: &[Section]) -> Vec<Entry> {
    let mut out: Vec<Entry> = PAGES
        .iter()
        .filter(|p| sections.contains(&p.section))
        .map(|p| {
            Entry::new(format!("settings:{}", p.title.to_ascii_lowercase()), Kind::Setting, p.title, Icon::Art(p.section.icon()))
                .subtitle(format!("Settings - {}", p.section.summary()))
                .keywords(p.keywords)
                // Default apps is a tab of Apps' page (#592).
                .action(Action::new("Open in Settings", if p.title == "Default apps" { Do::System(System::DefaultApps) } else { Do::Settings(p.section) }).keys("Enter"))
        })
        .collect();
    out.push(
        Entry::new("settings:all", Kind::Setting, "Settings", Icon::Art(Art::Settings))
            .subtitle("Every setting of the computer")
            .keywords(&["control panel", "preferences", "options"])
            .action(Action::new("Open Settings", Do::System(System::AllSettings)).keys("Enter")),
    );
    if sections.contains(&Section::Apps) {
        out.push(
            Entry::new("settings:startup apps", Kind::Setting, "Startup apps", Icon::Art(Art::Program))
                .subtitle("Settings - What starts when you log on")
                .keywords(&["autostart", "startup", "run at logon"])
                .action(Action::new("Open in Settings", Do::System(System::StartupApps)).keys("Enter")),
        );
    }
    out
}

// ── Quicklinks ───────────────────────────────────────────────────────────

/// A quicklink: a name and where it goes, a URL, a folder or a command
/// line, with `{query}` for what is typed after the name ("gh 494").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quicklink {
    pub name: String,
    pub target: String,
}

impl Quicklink {
    pub fn takes_query(&self) -> bool {
        self.target.contains("{query}")
    }

    /// Where it goes for `query` (URL-encoded in a URL).
    pub fn expand(&self, query: &str) -> String {
        let url = self.target.contains("://");
        let filled = if url { encode(query) } else { query.to_string() };
        self.target.replace("{query}", &filled)
    }

    /// What opening it does.
    pub fn act(&self, query: &str) -> Do {
        let target = self.expand(query);
        if target.contains("://") || target.starts_with("mailto:") || target.starts_with("ms-settings:") {
            Do::Url(target)
        } else {
            Do::Run(target)
        }
    }
}

/// `text` for a URL's query: letters, digits and `-_.~` as they are, a
/// space as `+`, the rest as `%XX` of its UTF-8.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Quicklinks as saved: a line each, `name<TAB>target`.
pub fn parse_quicklinks(text: &str) -> Vec<Quicklink> {
    text.lines()
        .filter_map(|line| {
            let (name, target) = line.split_once('\t')?;
            let (name, target) = (name.trim(), target.trim());
            (!name.is_empty() && !target.is_empty()).then(|| Quicklink { name: name.to_string(), target: target.to_string() })
        })
        .collect()
}

/// The quicklinks as results for what was typed: one whose name is the
/// first word, with the rest as its query ("gh 494"), opens straight
/// away; the others are found by name.
pub fn quicklinks(links: &[Quicklink], query: &str) -> Vec<Entry> {
    let query = query.trim();
    let (first, rest) = query.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((query, ""));
    links
        .iter()
        .map(|link| {
            let id = format!("quicklink:{}", link.name.to_ascii_lowercase());
            let icon = Icon::Art(if link.target.contains("://") { Art::Network } else { Art::Run });
            let mut entry = Entry::new(id, Kind::Quicklink, link.name.clone(), icon);
            if link.takes_query() && first.eq_ignore_ascii_case(&link.name) && !rest.is_empty() {
                // Typed with its query: found whatever the fuzzy match says.
                entry.title = format!("{} {}", link.name, rest);
                entry.subtitle = link.expand(rest);
                entry.keywords = vec![query.to_string()];
                entry.actions.push(Action::new("Open", link.act(rest)).keys("Enter"));
            } else if link.takes_query() {
                entry.subtitle = format!("{} (type {} and what to look for)", link.target, link.name);
                entry.actions.push(Action::new("Type its query", Do::Type(format!("{} ", link.name))).keys("Enter"));
            } else {
                entry.subtitle = link.target.clone();
                entry.actions.push(Action::new("Open", link.act("")).keys("Enter"));
            }
            entry.actions.push(Action::new("Copy link", Do::Copy(link.expand(rest))));
            entry.actions.push(Action::new("Remove quicklink", Do::RemoveQuicklink(link.name.clone())).confirm(&format!("Remove the quicklink \"{}\"?", link.name)));
            entry
        })
        .collect()
}

/// "quicklink NAME TARGET" adds one; "quicklink" alone says how.
pub fn quicklink_adder(query: &str) -> Option<Entry> {
    let query = query.trim();
    let rest = query.strip_prefix("quicklink").or_else(|| query.strip_prefix("Quicklink"))?;
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let rest = rest.trim();
    let icon = Icon::Art(Art::Network);
    let Some((name, target)) = rest.split_once(' ').map(|(n, t)| (n.trim(), t.trim())).filter(|(n, t)| !n.is_empty() && !t.is_empty()) else {
        return Some(
            Entry::new("command:quicklink-add", Kind::Command, "Add a quicklink", icon)
                .subtitle("Type: quicklink NAME TARGET, e.g. quicklink gh https://github.com/search?q={query}")
                .keywords(&["quicklink", "bookmark", "shortcut"])
                .action(Action::new("Start typing one", Do::Type(String::from("quicklink "))).keys("Enter")),
        );
    };
    Some(
        Entry::new("command:quicklink-add", Kind::Command, format!("Add the quicklink \"{name}\""), icon)
            .subtitle(format!("{name} opens {target}"))
            .keywords(&[query])
            .action(Action::new("Add quicklink", Do::AddQuicklink(name.to_string(), target.to_string())).keys("Enter")),
    )
}

/// The quicklinks as saved, with `name` set to `target` (added, or
/// changed).
pub fn with_quicklink(links: &[Quicklink], name: &str, target: &str) -> String {
    let mut out: Vec<Quicklink> = links.iter().filter(|l| !l.name.eq_ignore_ascii_case(name)).cloned().collect();
    out.push(Quicklink { name: name.to_string(), target: target.to_string() });
    quicklinks_text(&out)
}

/// The quicklinks as saved, without `name`.
pub fn without_quicklink(links: &[Quicklink], name: &str) -> String {
    let out: Vec<Quicklink> = links.iter().filter(|l| !l.name.eq_ignore_ascii_case(name)).cloned().collect();
    quicklinks_text(&out)
}

fn quicklinks_text(links: &[Quicklink]) -> String {
    links.iter().map(|l| format!("{}\t{}\n", l.name.replace('\t', " "), l.target.replace(['\t', '\n'], " "))).collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn ids(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.id.as_str()).collect()
    }

    #[test]
    fn commands_are_offered_when_what_they_need_is_there() {
        let bare = commands(&Context::default());
        let found = ids(&bare);
        assert!(found.contains(&"command:shutdown") && found.contains(&"command:restart") && found.contains(&"command:taskmgr"));
        assert!(!found.contains(&"command:lock"), "nobody to lock");
        assert!(!found.contains(&"command:sleep"));
        assert!(!found.contains(&"command:bluetooth"), "no adapter");
        assert!(!found.contains(&"command:wifi"), "no Wi-Fi card");
        assert!(!found.contains(&"command:dnd"), "nobody logged on");
        let full = commands(&Context { user: true, can_sleep: true, bluetooth: Some(true), airplane: Some(false), ..Context::default() });
        let found = ids(&full);
        for id in ["command:lock", "command:logoff", "command:sleep", "command:bluetooth", "command:airplane"] {
            assert!(found.contains(&id), "{id}");
        }
        let bt = full.iter().find(|e| e.id == "command:bluetooth").unwrap();
        assert_eq!(bt.accessory, "On");
        assert_eq!(bt.actions[0].act, Do::Bluetooth(false));
        assert_eq!(bt.actions[0].label, "Turn Bluetooth off");
        // Wi-Fi (#497) and do not disturb (#499), #587.
        let more = commands(&Context { user: true, wifi: Some(false), dnd: Some(true), ..Context::default() });
        let wifi = more.iter().find(|e| e.id == "command:wifi").expect("a Wi-Fi card");
        assert_eq!((wifi.accessory.as_str(), wifi.actions[0].act.clone(), wifi.actions[0].label.as_str()), ("Off", Do::Wifi(true), "Turn Wi-Fi on"));
        assert_eq!(wifi.actions[1].act, Do::Settings(Section::Network));
        let dnd = more.iter().find(|e| e.id == "command:dnd").expect("someone logged on");
        assert_eq!((dnd.accessory.as_str(), dnd.actions[0].act.clone(), dnd.actions[0].label.as_str()), ("On", Do::DoNotDisturb(false), "Turn do not disturb off"));
        assert_eq!(dnd.actions[1].act, Do::Settings(Section::Notifications));
    }

    #[test]
    fn the_screenshot_command_offers_a_region_a_window_and_the_screen_now_or_later() {
        use crate::shell::capture::Mode;
        let entries = commands(&Context::default());
        let shot = entries.iter().find(|e| e.id == "command:screenshot").expect("offered with nobody logged on too");
        let acts: Vec<(&str, &str, Do)> = shot.actions.iter().map(|a| (a.label.as_str(), a.keys, a.act.clone())).collect();
        assert_eq!(acts[0], ("Select a region", "Enter", Do::Screenshot(Mode::Region, 0)));
        assert_eq!(acts[1], ("Pick a window", "Ctrl+Enter", Do::Screenshot(Mode::Window, 0)));
        assert!(acts.iter().any(|(_, _, act)| *act == Do::Screenshot(Mode::Screen, 0)));
        assert!(acts.iter().any(|(_, _, act)| *act == Do::Screenshot(Mode::Screen, 5)));
        assert!(shot.actions.iter().all(|a| a.confirm.is_none() && !a.act.keeps_open()), "nothing to ask, and the launcher goes first");
    }

    #[test]
    fn sleep_restart_and_shut_down_ask_first_lock_does_not() {
        let ctx = Context { user: true, can_sleep: true, running: vec!["NOTEPAD.EXE".into()], staged: Some("0.5.0".into()), ..Context::default() };
        let all = commands(&ctx);
        let question = |id: &str| all.iter().find(|e| e.id == id).unwrap().actions[0].confirm.clone();
        assert_eq!(question("command:lock"), None);
        assert_eq!(question("command:logoff"), None);
        assert_eq!(question("command:sleep").as_deref(), Some("Put the computer to sleep?"));
        assert_eq!(question("command:restart").as_deref(), Some("Restart the computer now? OTW 0.5.0 is installed as it starts."));
        assert_eq!(question("command:shutdown").as_deref(), Some("Shut down the computer? These programs will be asked to close: NOTEPAD.EXE."));
    }

    #[test]
    fn the_shortcut_command_offers_the_other_shortcuts() {
        let all = commands(&Context { hotkey: Hotkey::ALT_SPACE, ..Context::default() });
        let entry = all.iter().find(|e| e.id == "command:launcher-shortcut").unwrap();
        assert_eq!(entry.accessory, "Alt+Space");
        let acts: Vec<&Do> = entry.actions.iter().map(|a| &a.act).collect();
        assert_eq!(acts, [&Do::SetHotkey(Hotkey::CTRL_SPACE), &Do::RecordHotkey, &Do::SetHotkey(Hotkey::WIN_SPACE), &Do::SetHotkey(Hotkey::CTRL_ALT_SPACE), &Do::SetHotkey(Hotkey::OFF)]);
        assert_eq!(entry.actions[0].keys, "Enter");
        assert_eq!((entry.actions[1].label.as_str(), entry.actions[1].keys), ("Choose other keys...", "Ctrl+Enter"));
        // Any keys recorded on the page show as they are.
        let custom = Hotkey::from_name("ctrl+shift+k");
        let all = commands(&Context { hotkey: custom, ..Context::default() });
        let entry = all.iter().find(|e| e.id == "command:launcher-shortcut").unwrap();
        assert_eq!(entry.accessory, "Ctrl+Shift+K");
        assert_eq!(entry.actions[0].act, Do::SetHotkey(Hotkey::ALT_SPACE), "back to the default first");
    }

    #[test]
    fn the_engine_command_offers_the_others_and_an_address_of_ones_own() {
        let all = commands(&Context { engine: "DuckDuckGo".into(), ..Context::default() });
        let entry = all.iter().find(|e| e.id == "command:launcher-engine").unwrap();
        assert_eq!(entry.accessory, "DuckDuckGo");
        let labels: Vec<&str> = entry.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Use Google", "Use Bing", "Use Brave Search", "Use Ecosia", "Use Startpage", "Use your own address..."]);
        assert_eq!(entry.actions.last().unwrap().act, Do::Settings(Section::Launcher));
    }

    #[test]
    fn settings_pages_by_their_words() {
        let pages = settings(&[Section::Personalise, Section::DateTime, Section::Apps, Section::Bluetooth, Section::Launcher]);
        let find = |word: &str| -> Vec<String> {
            pages.iter().filter(|e| super::super::rank::match_entry(word, e).is_some()).map(|e| e.title.clone()).collect()
        };
        assert!(find("dark").contains(&"Personalisation".to_string()));
        assert!(find("wallpaper").contains(&"Personalisation".to_string()));
        assert!(find("time zone").contains(&"Date and time".to_string()));
        assert!(find("uninstall").contains(&"Apps".to_string()));
        assert!(find("bt").contains(&"Bluetooth & devices".to_string()));
        assert!(find("startup").contains(&"Startup apps".to_string()));
        assert!(find("search engine").contains(&"Launcher".to_string()));
        assert!(find("alt space").contains(&"Launcher".to_string()));
        // Pages this computer lacks are not offered.
        assert!(!pages.iter().any(|e| e.title == "Firewall"));
        let tz = pages.iter().find(|e| e.title == "Date and time").unwrap();
        assert_eq!(tz.actions[0].act, Do::Settings(Section::DateTime));
    }

    #[test]
    fn quicklinks_take_what_is_typed_after_their_name() {
        let links = parse_quicklinks("gh\thttps://github.com/bkielbasa/otw/issues/{query}\nnotes\tC:\\Users\\ann\\Notes\nbad line\n\t\nddg\thttps://duckduckgo.com/?q={query}\n");
        assert_eq!(links.len(), 3);
        let typed = quicklinks(&links, "gh 494");
        let gh = &typed[0];
        assert_eq!(gh.title, "gh 494");
        assert_eq!(gh.actions[0].act, Do::Url("https://github.com/bkielbasa/otw/issues/494".into()));
        assert!(super::super::rank::match_entry("gh 494", gh).is_some());
        // Without its query, Enter types its name for the query.
        let bare = quicklinks(&links, "gh");
        assert_eq!(bare[0].actions[0].act, Do::Type("gh ".into()));
        // A folder opens as the Run dialog would; URLs are encoded.
        assert_eq!(bare[1].actions[0].act, Do::Run("C:\\Users\\ann\\Notes".into()));
        assert_eq!(links[2].expand("a b&c"), "https://duckduckgo.com/?q=a+b%26c");
        assert!(typed[0].actions.iter().any(|a| a.act == Do::RemoveQuicklink("gh".into()) && a.confirm.is_some()));
    }

    #[test]
    fn quicklinks_are_added_and_removed_from_the_launcher() {
        let how = quicklink_adder("quicklink").unwrap();
        assert_eq!(how.actions[0].act, Do::Type("quicklink ".into()));
        let add = quicklink_adder("quicklink gh https://github.com/search?q={query}").unwrap();
        assert_eq!(add.actions[0].act, Do::AddQuicklink("gh".into(), "https://github.com/search?q={query}".into()));
        assert!(super::super::rank::match_entry("quicklink gh https://github.com/search?q={query}", &add).is_some());
        assert!(quicklink_adder("quicklinks").is_none());
        assert!(quicklink_adder("notepad").is_none());
        let links = parse_quicklinks("gh\told\nmail\tmailto:a@b\n");
        let text = with_quicklink(&links, "GH", "new");
        assert_eq!(parse_quicklinks(&text), vec![Quicklink { name: "mail".into(), target: "mailto:a@b".into() }, Quicklink { name: "GH".into(), target: "new".into() }]);
        assert_eq!(parse_quicklinks(&without_quicklink(&links, "gh")).len(), 1);
    }
}
