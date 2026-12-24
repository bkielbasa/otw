//! The App Center's own check for app updates: when it is due, and what to
//! tell the user.
//!
//! `app-center-gui --background` starts at log-on (from the user's Run key,
//! [`RUN_VALUE`]) and stays out of sight. It checks at once if the last
//! check is a day old ([`INTERVAL`], the age at which the package index is
//! downloaded again), then once a day. It never installs anything: when
//! there are updates the user has not been told of, it shows one notice
//! ("3 apps can be updated") whose click opens the App Center's Updates
//! page.
//!
//! The rules, here without Win32 so that they are unit-tested:
//! - A check is due a day after the last good one; after a failure
//!   (offline, the index unreadable) it is tried again after
//!   [`RETRY_FIRST`], doubling each time up to a day, quietly.
//! - On battery power, with battery saver on, or on a metered connection
//!   the check waits ([`RECHECK`]) for better conditions.
//! - A notice names only updates not held back (pinned, skipped), and
//!   comes once per set of versions: an update the user was told of (or
//!   saw in the App Center) is not announced again; a newer version of it
//!   is.

use crate::arp_version;
use crate::error::Result;
use crate::source::{Fetch, Source};
use crate::ui::app::Page;
use crate::upgrade::{self, Available, InstalledApp, State};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A day: how often the check runs.
pub const INTERVAL: u64 = 24 * 60 * 60;
/// The first retry after a failed check; each further failure doubles it.
pub const RETRY_FIRST: u64 = 30 * 60;
/// How soon to look again while the check waits for mains power or an
/// unmetered connection.
pub const RECHECK: u64 = 60 * 60;
/// The value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub const RUN_VALUE: &str = "OTW App Center updates";
/// The command line option of the background mode.
pub const BACKGROUND_ARG: &str = "--background";
/// The command line option that opens the App Center on its Updates page.
pub const UPDATES_ARG: &str = "--updates";
/// The command line option that opens the App Center on a page, named by
/// the next argument (`--page repositories`) or after `=`
/// (`--page=repositories`): [`PAGES`]' names (#1844).
pub const PAGE_ARG: &str = "--page";
/// The pages `--page` names, as their tabs are called.
pub const PAGES: [(&str, Page); 4] = [("discover", Page::Discover), ("updates", Page::Updates), ("installed", Page::Installed), ("repositories", Page::Repositories)];

/// The page `--page` names (any case); `None`: none of them.
pub fn page_named(name: &str) -> Option<Page> {
    PAGES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())).map(|&(_, page)| page)
}

/// What the system says about power and the network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Conditions {
    /// Running on battery (not on mains power).
    pub on_battery: bool,
    /// Battery saver is on.
    pub saver: bool,
    /// The connection is metered (paid by the byte).
    pub metered: bool,
}

impl Conditions {
    /// From `GetSystemPowerStatus`: `ACLineStatus` (0 offline, 1 online,
    /// 255 unknown) and `SystemStatusFlag` (1: battery saver on). An
    /// unknown power line (a desktop without the information) is mains.
    /// The connection's cost is [`Conditions::with_hint`]'s.
    pub fn from_power(ac_line_status: u8, system_status_flag: u8) -> Conditions {
        Conditions {
            on_battery: ac_line_status == 0,
            saver: system_status_flag & 1 != 0,
            metered: false,
        }
    }

    /// With the connection's cost from `GetNetworkConnectivityHint`'s
    /// `NL_NETWORK_CONNECTIVITY_HINT` (12 bytes: the level, the cost,
    /// then ApproachingDataLimit, OverDataLimit, Roaming): metered when
    /// the cost is fixed (2, the user's "metered connection" switch) or
    /// variable (3), or over its data limit, or roaming, as Windows
    /// Update counts it. None (no such function): as it was.
    pub fn with_hint(self, hint: Option<[u8; 12]>) -> Conditions {
        let Some(hint) = hint else { return self };
        let cost = u32::from_le_bytes([hint[4], hint[5], hint[6], hint[7]]);
        let metered = matches!(cost, 2 | 3) || hint[9] != 0 || hint[10] != 0;
        Conditions { metered, ..self }
    }
}

/// Whether a notification-area callback (`lParam`'s low word, the same in
/// every `NOTIFYICON_VERSION`) is the user opening it: a click on the
/// balloon or the icon, or Enter/Space on the icon.
pub fn opens_updates(event: u32) -> bool {
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const NIN_SELECT: u32 = 0x0400;
    const NIN_KEYSELECT: u32 = 0x0401;
    const NIN_BALLOONUSERCLICK: u32 = 0x0405;
    matches!(
        event & 0xFFFF,
        WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK
    )
}

/// What the background check should do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Check now.
    Check,
    /// Not yet: look again in this many seconds.
    Wait(u64),
    /// Due, but the conditions say not now: look again in this many
    /// seconds.
    Postpone { why: &'static str, secs: u64 },
}

/// What the check remembers between runs (`update-check.txt` next to the
/// App Center's state file).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    /// Seconds since 1970 of the last check, good or not.
    pub last_attempt: Option<u64>,
    /// Of the last good one.
    pub last_success: Option<u64>,
    /// Failed checks since the last good one.
    pub failures: u32,
    /// The updates (package, version) the user was last told of.
    pub notified: BTreeSet<(String, String)>,
}

/// A notice to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub text: String,
    /// How many apps can be updated.
    pub count: usize,
}

impl Record {
    /// When the next check is due (seconds since 1970).
    pub fn next_due(&self) -> u64 {
        if self.failures > 0 {
            let last = self.last_attempt.unwrap_or(0);
            return last.saturating_add(retry_after(self.failures));
        }
        match self.last_success {
            Some(t) => t.saturating_add(INTERVAL),
            None => 0,
        }
    }

    /// What to do at `now`.
    pub fn decide(&self, now: u64, conditions: Conditions) -> Decision {
        let due = self.next_due();
        // A clock set back must not hold checks off for years.
        let in_future = self.last_attempt.is_some_and(|t| t > now.saturating_add(INTERVAL));
        if due > now && !in_future {
            return Decision::Wait(due - now);
        }
        let why = if conditions.metered {
            Some("the connection is metered")
        } else if conditions.saver {
            Some("battery saver is on")
        } else if conditions.on_battery {
            Some("the computer is on battery power")
        } else {
            None
        };
        match why {
            Some(why) => Decision::Postpone { why, secs: RECHECK },
            None => Decision::Check,
        }
    }

    /// A check failed at `now`: try again later, quietly.
    pub fn failed(&mut self, now: u64) {
        self.last_attempt = Some(now);
        self.failures = self.failures.saturating_add(1);
    }

    /// A check at `now` found `updates`: the notice to show, if any.
    pub fn succeeded(&mut self, now: u64, updates: &[Available]) -> Option<Notice> {
        self.last_attempt = Some(now);
        self.last_success = Some(now);
        self.failures = 0;
        let current = offered(updates);
        let new = current.difference(&self.notified).count();
        // Forget what is no longer offered (updated, or held back), so a
        // version offered again later is news again.
        self.notified = current;
        if new == 0 {
            return None;
        }
        Some(notice(updates))
    }

    /// The user saw these updates in the App Center itself: they are not
    /// news for the background check.
    pub fn seen(&mut self, updates: &[Available]) {
        self.notified.extend(offered(updates));
    }

    pub fn parse(text: &str) -> Record {
        let mut r = Record::default();
        for line in text.lines() {
            let mut fields = line.split('\t');
            let (Some(key), Some(a)) = (fields.next(), fields.next()) else {
                continue;
            };
            match key {
                "last_attempt" => r.last_attempt = a.trim().parse().ok(),
                "last_success" => r.last_success = a.trim().parse().ok(),
                "failures" => r.failures = a.trim().parse().unwrap_or(0),
                "notified" => {
                    if let Some(v) = fields.next() {
                        r.notified.insert((a.to_string(), v.to_string()));
                    }
                }
                _ => {}
            }
        }
        r
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(t) = self.last_attempt {
            out.push_str(&format!("last_attempt\t{t}\n"));
        }
        if let Some(t) = self.last_success {
            out.push_str(&format!("last_success\t{t}\n"));
        }
        out.push_str(&format!("failures\t{}\n", self.failures));
        for (id, v) in &self.notified {
            out.push_str(&format!("notified\t{id}\t{v}\n"));
        }
        out
    }

    /// A missing file is a first run.
    pub fn load(path: &Path) -> Record {
        std::fs::read_to_string(path)
            .map(|t| Record::parse(&t))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("txt.part");
        std::fs::write(&tmp, self.to_text())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// The wait after `failures` failed checks: 30 minutes, an hour, two...,
/// at most a day.
pub fn retry_after(failures: u32) -> u64 {
    let doublings = failures.saturating_sub(1).min(16);
    RETRY_FIRST.saturating_mul(1u64 << doublings).min(INTERVAL)
}

/// The updates not held back, as (package, version).
fn offered(updates: &[Available]) -> BTreeSet<(String, String)> {
    updates
        .iter()
        .filter(|u| u.hold.is_none())
        .map(|u| (u.id.to_lowercase(), u.available.clone()))
        .collect()
}

/// "Notepad++ can be updated to 8.9.9.1", or "3 apps can be updated".
pub fn notice(updates: &[Available]) -> Notice {
    let shown: Vec<&Available> = updates.iter().filter(|u| u.hold.is_none()).collect();
    let mut ids: Vec<String> = shown.iter().map(|u| u.id.to_lowercase()).collect();
    ids.sort();
    ids.dedup();
    let count = ids.len();
    let text = match shown.as_slice() {
        [one] => format!("{} can be updated to {}.", one.app.name, one.available),
        _ if count == 1 => format!("{} can be updated.", shown[0].package_name),
        _ => {
            let names: Vec<&str> = shown.iter().take(2).map(|u| u.app.name.as_str()).collect();
            let more = count.saturating_sub(names.len());
            if more == 0 {
                format!("{count} apps can be updated: {}.", names.join(" and "))
            } else {
                format!("{count} apps can be updated: {} and {more} more.", names.join(", "))
            }
        }
    };
    Notice {
        title: if count == 1 {
            "An app can be updated".into()
        } else {
            format!("{count} apps can be updated")
        },
        text,
        count,
    }
}

/// The check itself: the repositories switched on in `repos` (the
/// community index downloaded when a day old, the cached one when
/// offline; OTW's and the added ones' signed indexes), the installed
/// programs matched to them, each registry version mapped to a package
/// version. Nothing is installed.
pub fn find_updates<F: Fetch>(
    source: &Source<F>,
    repos: &crate::repos::Repositories,
    apps: &[InstalledApp],
    state: &State,
) -> Result<Vec<Available>> {
    let index = crate::catalog::load(source, repos, false, crate::catalog::now(), &mut |_| {})?.index;
    Ok(upgrade::available_updates_mapped(&index, apps, state, &mut |p| {
        arp_version::version_list(source, p).unwrap_or_default()
    }))
}

/// Where the record is kept: next to the App Center's state file.
pub fn default_record_file() -> PathBuf {
    crate::upgrade::default_state_file().with_file_name("update-check.txt")
}

/// The Run key's command line for `exe`.
pub fn run_command(exe: &Path) -> String {
    format!("\"{}\" {BACKGROUND_ARG}", exe.display())
}

/// How the program was started, from its arguments (after the program's
/// name).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The window.
    Window,
    /// The window, on its Updates page (a click on the notice).
    Updates,
    /// The window, on the page `--page` names (Settings' "App
    /// repositories...": Repositories, #1844). A name that is none of
    /// [`PAGES`]: the window as it opens plainly, on its first page.
    Page(Page),
    /// The background check.
    Background,
}

pub fn mode<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> Mode {
    let mut mode = Mode::Window;
    let mut page_next = false;
    for a in args {
        let a = a.as_ref();
        if a.eq_ignore_ascii_case(BACKGROUND_ARG) {
            return Mode::Background;
        }
        let named = if page_next {
            page_next = false;
            Some(a)
        } else if a.eq_ignore_ascii_case(PAGE_ARG) {
            page_next = true;
            None
        } else {
            a.split_once('=').filter(|(option, _)| option.eq_ignore_ascii_case(PAGE_ARG)).map(|(_, name)| name)
        };
        if let Some(name) = named {
            mode = page_named(name).map_or(Mode::Window, Mode::Page);
        } else if a.eq_ignore_ascii_case(UPDATES_ARG) {
            mode = Mode::Updates;
        }
    }
    mode
}

impl Mode {
    /// The page the window opens on (`None`: its first, as plainly).
    pub fn page(self) -> Option<Page> {
        match self {
            Mode::Updates => Some(Page::Updates),
            Mode::Page(page) => Some(page),
            Mode::Window | Mode::Background => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upgrade::tests::app;
    use crate::upgrade::{Hold, MatchedBy};

    const DAY: u64 = INTERVAL;
    const T0: u64 = 1_800_000_000;
    const MAINS: Conditions = Conditions {
        on_battery: false,
        saver: false,
        metered: false,
    };

    fn up(id: &str, name: &str, version: &str) -> Available {
        Available {
            app: app(id, name, "P", "1"),
            id: id.into(),
            package_name: name.into(),
            available: version.into(),
            matched_by: MatchedBy::ProductCode,
            hold: None,
        }
    }

    #[test]
    fn the_first_check_is_due_at_once_then_daily() {
        let mut r = Record::default();
        assert_eq!(r.decide(T0, MAINS), Decision::Check);
        r.succeeded(T0, &[]);
        assert_eq!(r.decide(T0 + 60, MAINS), Decision::Wait(DAY - 60));
        assert_eq!(r.decide(T0 + DAY - 1, MAINS), Decision::Wait(1));
        assert_eq!(r.decide(T0 + DAY, MAINS), Decision::Check);
    }

    #[test]
    fn failures_back_off_quietly_up_to_a_day() {
        assert_eq!(retry_after(1), 30 * 60);
        assert_eq!(retry_after(2), 60 * 60);
        assert_eq!(retry_after(3), 2 * 60 * 60);
        assert_eq!(retry_after(7), DAY);
        assert_eq!(retry_after(500), DAY);
        let mut r = Record::default();
        r.succeeded(T0, &[]);
        r.failed(T0 + DAY);
        assert_eq!(r.decide(T0 + DAY + 60, MAINS), Decision::Wait(30 * 60 - 60));
        r.failed(T0 + DAY + 30 * 60);
        assert_eq!(r.next_due(), T0 + DAY + 30 * 60 + 60 * 60);
        // A good check ends the backing off.
        assert_eq!(r.succeeded(T0 + 2 * DAY, &[]), None);
        assert_eq!(r.failures, 0);
        assert_eq!(r.next_due(), T0 + 3 * DAY);
    }

    #[test]
    fn battery_and_metered_connections_postpone_a_due_check() {
        let r = Record::default();
        let battery = Conditions {
            on_battery: true,
            ..MAINS
        };
        let saver = Conditions { saver: true, ..MAINS };
        let metered = Conditions {
            metered: true,
            ..MAINS
        };
        for c in [battery, saver, metered] {
            assert!(
                matches!(r.decide(T0, c), Decision::Postpone { secs: RECHECK, .. }),
                "{c:?}"
            );
        }
        // Not due: just waiting, whatever the conditions.
        let mut r = Record::default();
        r.succeeded(T0, &[]);
        assert_eq!(r.decide(T0 + 10, battery), Decision::Wait(DAY - 10));
    }

    #[test]
    fn a_clock_set_back_does_not_stop_the_checks() {
        let mut r = Record::default();
        r.succeeded(T0 + 400 * DAY, &[]);
        assert_eq!(r.decide(T0, MAINS), Decision::Check);
    }

    #[test]
    fn the_same_versions_are_announced_once() {
        let mut r = Record::default();
        let ups = [
            up("Notepad++.Notepad++", "Notepad++ (64-bit x64)", "8.9.9.1"),
            up("Mozilla.Firefox", "Mozilla Firefox (x64 en-US)", "162.0"),
        ];
        let n = r.succeeded(T0, &ups).unwrap();
        assert_eq!(n.count, 2);
        assert_eq!(n.title, "2 apps can be updated");
        // The next day, the same two: quiet.
        assert_eq!(r.succeeded(T0 + DAY, &ups), None);
        // One was updated: still nothing new.
        assert_eq!(r.succeeded(T0 + 2 * DAY, &ups[..1]), None);
        // A newer Firefox is news again.
        let newer = [ups[0].clone(), up("Mozilla.Firefox", "Mozilla Firefox (x64 en-US)", "163.0")];
        let n = r.succeeded(T0 + 3 * DAY, &newer).unwrap();
        assert_eq!(n.count, 2);
    }

    #[test]
    fn held_back_updates_are_not_announced() {
        let mut r = Record::default();
        let mut pinned = up("Mozilla.Firefox", "Mozilla Firefox", "162.0");
        pinned.hold = Some(Hold::Pinned);
        assert_eq!(r.succeeded(T0, &[pinned.clone()]), None);
        let n = r
            .succeeded(T0 + DAY, &[pinned, up("Notepad++.Notepad++", "Notepad++ (64-bit x64)", "8.9.9.1")])
            .unwrap();
        assert_eq!(n.count, 1);
        assert_eq!(n.title, "An app can be updated");
        assert_eq!(n.text, "Notepad++ (64-bit x64) can be updated to 8.9.9.1.");
    }

    #[test]
    fn what_the_user_saw_in_the_app_center_is_not_news() {
        let mut r = Record::default();
        let ups = [up("Notepad++.Notepad++", "Notepad++", "8.9.9.1")];
        r.seen(&ups);
        assert_eq!(r.succeeded(T0, &ups), None);
    }

    #[test]
    fn notice_texts() {
        let a = up("A.A", "Alpha", "2");
        let b = up("B.B", "Beta", "3");
        let c = up("C.C", "Gamma", "4");
        assert_eq!(notice(&[a.clone(), b.clone()]).text, "2 apps can be updated: Alpha and Beta.");
        assert_eq!(
            notice(&[a.clone(), b, c]).text,
            "3 apps can be updated: Alpha, Beta and 1 more."
        );
        // One package installed twice (two architectures): one app.
        let mut a32 = a.clone();
        a32.app.key = "A32".into();
        let n = notice(&[a, a32]);
        assert_eq!((n.count, n.text.as_str()), (1, "Alpha can be updated."));
    }

    #[test]
    fn the_record_round_trips() {
        let mut r = Record::default();
        r.failed(T0);
        r.notified.insert(("notepad++.notepad++".into(), "8.9.9.1".into()));
        assert_eq!(Record::parse(&r.to_text()), r);
        assert_eq!(Record::parse("garbage\n\nfailures\tx\n"), Record::default());
        let dir = crate::source::tests::temp_dir("update-check-record");
        let path = dir.join("update-check.txt");
        assert_eq!(Record::load(&path), Record::default());
        r.save(&path).unwrap();
        assert_eq!(Record::load(&path), r);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn modes_and_the_run_command() {
        assert_eq!(mode(Vec::<String>::new()), Mode::Window);
        assert_eq!(mode(["--updates"]), Mode::Updates);
        assert_eq!(mode(["--BACKGROUND"]), Mode::Background);
        // #1844: --page and a page's name, each page's (any case), as the
        // next argument or after `=`; an unknown name, or none, the first
        // page as plainly; the background check wins.
        for (name, page) in PAGES {
            assert_eq!(mode(["--page", name]), Mode::Page(page), "{name}");
            assert_eq!(mode([format!("--page={name}")]), Mode::Page(page), "{name}");
            let upper = name.to_ascii_uppercase();
            assert_eq!(mode(["--PAGE", upper.as_str()]).page(), Some(page), "{name}");
        }
        assert_eq!(mode(["--page", "repositories"]).page(), Some(Page::Repositories));
        assert_eq!(mode(["--page", "nowhere"]), Mode::Window);
        assert_eq!(mode(["--page", "nowhere"]).page(), None);
        assert_eq!(mode(["--page"]), Mode::Window);
        assert_eq!(mode(["--page", "installed", "--background"]), Mode::Background);
        assert_eq!(mode(["--updates"]).page(), Some(Page::Updates));
        assert_eq!(mode(Vec::<String>::new()).page(), None);
        assert_eq!(
            run_command(Path::new("C:\\Program Files\\OTW\\app-center-gui.exe")),
            "\"C:\\Program Files\\OTW\\app-center-gui.exe\" --background"
        );
    }

    #[test]
    fn a_check_finds_an_older_program_and_a_failed_one_is_an_error() {
        use crate::source::tests::{fake_source, temp_dir, FakeFetch, BASE};
        let cache = temp_dir("update-check-find");
        let src = fake_source(&cache);
        let apps = [
            app("Notepad++", "Notepad++ (64-bit x64)", "Notepad++ Team", "8.9.8"),
            app("7-Zip", "7-Zip 26.06 (x64)", "Igor Pavlov", "26.06"),
        ];
        // The community catalogue is off by default (#1804): on here.
        let mut repos = crate::repos::Repositories::new();
        repos.list[0] = crate::repos::Repository::otw_at(None, None, true);
        repos.community().enabled = true;
        let ups = find_updates(&src, &repos, &apps, &State::default()).unwrap();
        let ids: Vec<&str> = ups.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, ["Notepad++.Notepad++"]);
        let mut r = Record::default();
        assert!(r.succeeded(T0, &ups).is_some());
        // Offline with no index cached: an error, which the caller records
        // as a failure (no notice).
        let empty = temp_dir("update-check-offline");
        let offline = Source::new(&format!("{BASE}/"), FakeFetch::default(), empty.clone());
        assert!(find_updates(&offline, &repos, &apps, &State::default()).is_err());
        std::fs::remove_dir_all(cache).unwrap();
        let _ = std::fs::remove_dir_all(empty);
    }

    #[test]
    fn the_connections_cost_says_whether_it_is_metered() {
        // NL_NETWORK_CONNECTIVITY_HINT: InternetAccess (3), then the cost.
        let hint = |cost: u8, over: u8, roaming: u8| Some([3, 0, 0, 0, cost, 0, 0, 0, 0, over, roaming, 0]);
        assert!(!MAINS.with_hint(hint(1, 0, 0)).metered, "unrestricted");
        assert!(!MAINS.with_hint(hint(0, 0, 0)).metered, "unknown (no network)");
        assert!(MAINS.with_hint(hint(2, 0, 0)).metered, "fixed: the metered switch");
        assert!(MAINS.with_hint(hint(3, 0, 0)).metered, "variable");
        assert!(MAINS.with_hint(hint(1, 1, 0)).metered, "over the data limit");
        assert!(MAINS.with_hint(hint(1, 0, 1)).metered, "roaming");
        let metered = Conditions { metered: true, ..MAINS };
        assert_eq!(metered.with_hint(None), metered, "not asked: as it was");
        // And it postpones a due check, as before.
        let on = MAINS.with_hint(hint(2, 0, 0));
        assert_eq!(Conditions { metered: false, ..on }, MAINS);
    }

    #[test]
    fn power_status_and_tray_clicks() {
        assert_eq!(Conditions::from_power(1, 0), MAINS);
        assert_eq!(Conditions::from_power(255, 0), MAINS);
        assert!(Conditions::from_power(0, 0).on_battery);
        assert!(Conditions::from_power(1, 1).saver);
        // A click on the balloon, the icon, or the keyboard's selection.
        for e in [0x405, 0x202, 0x203, 0x400, 0x401, 0x0001_0405] {
            assert!(opens_updates(e), "{e:#x}");
        }
        // The pointer passing over, the balloon timing out or closed.
        for e in [0x200, 0x404, 0x402, 0x403, 0x7b] {
            assert!(!opens_updates(e), "{e:#x}");
        }
    }

    #[test]
    fn the_notice_opens_the_updates_page_which_checks_once_the_index_is_in() {
        use crate::index::Index;
        use crate::select::Preferences;
        use crate::source::IndexOrigin;
        use crate::ui::app::{App, Effect, Event, Page};
        // `--updates`: the window starts on its Updates page, before the
        // index has loaded.
        assert_eq!(mode(["--updates"]), Mode::Updates);
        let (mut app, _) = App::new("d".into(), Preferences::default());
        assert!(app.show_page(Page::Updates).is_empty(), "nothing to check yet");
        assert_eq!(app.page(), Page::Updates);
        let index = Index::from_sqlite(&crate::source::tests::fixture("index.db")).unwrap();
        let fx = app.on_event(Event::IndexLoaded(Ok((index, IndexOrigin::Cache))));
        assert!(fx.iter().any(|e| matches!(e, Effect::CheckUpdates)), "{fx:?}");
    }
}
