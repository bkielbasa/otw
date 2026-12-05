//! Running tasks: what the Task Scheduler service does on Windows, done
//! by the session (the desktop's shell asks [`Runner::tick`] every step
//! and starts what it gives, as the logged-on user).
//!
//! - Timed triggers (time, daily, weekly) run a task when [`schedule::due`]
//!   says so; the run is noted (`store::set_last_run`), so it runs once.
//! - Logon triggers run it when a user logs on, after their delay.
//! - `IRegisteredTask::Run` and registration triggers ask for a run now
//!   ([`request`]); it starts once someone is logged on.
//!
//! A task runs only while a user is logged on, and as that user: an
//! interactive-token task of another user waits for them. A task for the
//! system's accounts (SYSTEM, a service account) or for a group runs as
//! whoever is logged on, unelevated (OTW has no services' session).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

use super::schedule;
use super::store;
use super::task::TaskDef;

/// How often the timed triggers are looked at (seconds).
pub const EVERY: i64 = 10;

/// Something to start: a task's Exec action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The task (`\Mozilla\...`).
    pub task: String,
    /// The program, a full path (`C:\Program Files\...\x.exe`).
    pub program: String,
    pub arguments: String,
}

#[cfg(not(test))]
static REQUESTS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
#[cfg(test)]
thread_local! {
    static REQUESTS: Mutex<VecDeque<String>> = const { Mutex::new(VecDeque::new()) };
}

#[cfg(not(test))]
fn with_requests<T>(f: impl FnOnce(&mut VecDeque<String>) -> T) -> T {
    f(&mut REQUESTS.lock().unwrap_or_else(PoisonError::into_inner))
}

#[cfg(test)]
fn with_requests<T>(f: impl FnOnce(&mut VecDeque<String>) -> T) -> T {
    REQUESTS.with(|r| f(&mut r.lock().unwrap_or_else(PoisonError::into_inner)))
}

/// Ask for a run of the task at `path` now.
pub fn request(path: &str) {
    with_requests(|r| {
        if !r.iter().any(|p| p.eq_ignore_ascii_case(path)) {
            r.push_back(path.to_owned());
        }
    });
}

/// Who is logged on: (name, SID).
pub type User = (String, String);

/// The well-known accounts a task may be set to run as without a user's
/// session: SYSTEM, LOCAL SERVICE, NETWORK SERVICE.
fn system_account(user: &str) -> bool {
    let bare = user.rsplit('\\').next().unwrap_or(user);
    ["S-1-5-18", "S-1-5-19", "S-1-5-20", "SYSTEM", "LOCAL SERVICE", "NETWORK SERVICE", "LocalSystem"].iter().any(|a| a.eq_ignore_ascii_case(bare))
}

/// Whether the task may run in `user`'s session.
pub fn runs_for(task: &TaskDef, user: &User) -> bool {
    let wanted = task.principal.get("UserId").unwrap_or("");
    wanted.is_empty() || system_account(wanted) || schedule::same_user(wanted, &user.0, &user.1)
}

/// `%name%` variables of a task's command (the system's, as the service
/// expands them).
pub fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else { break };
        let name = &rest[start + 1..start + 1 + len];
        let value = match name.to_ascii_lowercase().as_str() {
            "systemroot" | "windir" => Some("C:\\Windows"),
            "systemdrive" => Some("C:"),
            "programfiles" | "programw6432" => Some("C:\\Program Files"),
            "programfiles(x86)" => Some("C:\\Program Files (x86)"),
            "programdata" | "allusersprofile" => Some("C:\\ProgramData"),
            _ => None,
        };
        out.push_str(&rest[..start]);
        match value {
            Some(value) => {
                out.push_str(value);
                rest = &rest[start + len + 2..];
            }
            None => {
                out.push('%');
                rest = &rest[start + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A task's runs: its Exec actions.
pub fn launches(path: &str, task: &TaskDef) -> Vec<Launch> {
    task.actions
        .iter()
        .filter_map(|action| {
            let program = expand(action.props.get("Path")?.trim().trim_matches('"'));
            let arguments = expand(action.props.get("Arguments").unwrap_or(""));
            (!program.is_empty()).then(|| Launch { task: path.to_owned(), program, arguments })
        })
        .collect()
}

/// The session's scheduler.
#[derive(Default, Debug)]
pub struct Runner {
    user: Option<User>,
    /// Logon runs waiting for their delay: (when, task).
    delayed: Vec<(i64, String)>,
    last_look: Option<i64>,
}

impl Runner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Time passed (`now`, Unix seconds) with `user` logged on (None: no
    /// one is): the runs to start now.
    pub fn tick(&mut self, user: Option<User>, now: i64) -> Vec<Launch> {
        self.tick_with(user, now, &schedule::boundary)
    }

    pub fn tick_with(&mut self, user: Option<User>, now: i64, to_utc: &dyn Fn(&str) -> Option<i64>) -> Vec<Launch> {
        let mut out = Vec::new();
        let Some(user) = user else {
            self.user = None;
            self.delayed.clear();
            return out;
        };
        let logged_on = self.user.as_ref() != Some(&user);
        if logged_on {
            self.user = Some(user.clone());
            self.delayed.clear();
            for (path, task) in store::all() {
                if !runs_for(&task, &user) {
                    continue;
                }
                for delay in schedule::logon_delays(&task, &user.0, &user.1, now, to_utc) {
                    self.delayed.push((now + delay, path.clone()));
                }
            }
        }
        // Runs asked for.
        let mut wanted: Vec<String> = with_requests(|r| r.drain(..).collect());
        // Logon runs whose delay is over.
        let (ready, waiting): (Vec<_>, Vec<_>) = self.delayed.drain(..).partition(|(at, _)| *at <= now);
        self.delayed = waiting;
        wanted.extend(ready.into_iter().map(|(_, path)| path));
        for path in wanted {
            if let Some(task) = store::read(&path).filter(|t| t.enabled() && runs_for(t, &user)) {
                store::set_last_run(&path, now);
                out.extend(launches(&path, &task));
            }
        }
        // Timed triggers, every few seconds.
        if logged_on || self.last_look.is_none_or(|at| now - at >= EVERY || now < at) {
            self.last_look = Some(now);
            for (path, task) in store::all() {
                if !runs_for(&task, &user) || out.iter().any(|l| l.task == path) {
                    continue;
                }
                let since = store::since(&path).unwrap_or(now);
                if schedule::due(&task, since, now, to_utc) {
                    store::set_last_run(&path, now);
                    out.extend(launches(&path, &task));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::store::tests::Drive;
    use super::super::task::{Action, Props, Trigger, DAILY, LOGON};
    use super::*;

    fn utc(text: &str) -> Option<i64> {
        schedule::parse_boundary(text, |l| l)
    }

    fn bob() -> User {
        ("Bob".into(), "S-1-5-21-1-2-3-1001".into())
    }

    fn task(kind: u32, trigger: &[(&str, &str)], user: &str) -> TaskDef {
        let mut def = TaskDef::default();
        let mut t = Trigger { kind, props: Props::default() };
        for (name, value) in trigger {
            t.props.set(name, Some((*value).into()));
        }
        def.triggers.push(t);
        let mut action = Action::default();
        action.props.set("Path", Some("\"%ProgramFiles%\\App\\app.exe\"".into()));
        action.props.set("Arguments", Some("do-task \"X\"".into()));
        def.actions.push(action);
        if !user.is_empty() {
            def.principal.set("UserId", Some(user.into()));
        }
        def
    }

    #[test]
    fn commands_are_expanded_as_the_service_does() {
        assert_eq!(expand("%SystemRoot%\\system32\\x.exe %1 %UNKNOWN%"), "C:\\Windows\\system32\\x.exe %1 %UNKNOWN%");
        assert_eq!(expand("100%"), "100%");
    }

    #[test]
    fn a_logon_task_runs_after_its_delay_once_per_logon() {
        let _drive = Drive::new("runner-logon");
        assert!(store::create_folder("\\Test"));
        assert!(store::write("\\Test\\At logon", &task(LOGON, &[("Delay", "PT30S")], ""), 0));
        assert!(store::write("\\Test\\Alice's", &task(LOGON, &[], "S-1-5-21-1-2-3-1002"), 0));
        let mut runner = Runner::new();
        assert!(runner.tick_with(None, 1000, &utc).is_empty());
        // Bob logs on: nothing yet (its delay), Alice's not at all.
        assert!(runner.tick_with(Some(bob()), 1000, &utc).is_empty());
        let runs = runner.tick_with(Some(bob()), 1030, &utc);
        assert_eq!(runs, vec![Launch { task: "\\Test\\At logon".into(), program: "C:\\Program Files\\App\\app.exe".into(), arguments: "do-task \"X\"".into() }]);
        assert_eq!(store::last_run("\\Test\\At logon"), Some(1030));
        assert!(runner.tick_with(Some(bob()), 1100, &utc).is_empty(), "once per logon");
        // Logged off and on again: again.
        assert!(runner.tick_with(None, 2000, &utc).is_empty());
        runner.tick_with(Some(bob()), 2000, &utc);
        assert_eq!(runner.tick_with(Some(bob()), 2030, &utc).len(), 1);
    }

    #[test]
    fn a_daily_task_runs_at_its_time_while_its_user_is_logged_on() {
        let _drive = Drive::new("runner-daily");
        assert!(store::create_folder("\\Mozilla"));
        let registered = utc("2026-12-05T10:00:00Z").unwrap();
        let def = task(DAILY, &[("StartBoundary", "2026-12-05T09:59:00Z")], "S-1-5-21-1-2-3-1001");
        assert!(store::write("\\Mozilla\\Agent", &def, registered));
        let mut runner = Runner::new();
        assert!(runner.tick_with(Some(bob()), registered + 30, &utc).is_empty(), "not for the minute before it was registered");
        let next = utc("2026-12-06T09:59:00Z").unwrap();
        assert!(runner.tick_with(Some(bob()), next - 5, &utc).is_empty());
        assert_eq!(runner.tick_with(Some(bob()), next + 5, &utc).len(), 1);
        assert!(runner.tick_with(Some(bob()), next + 60, &utc).is_empty());
        // Another user's task does not run in Alice's session.
        let alice = ("Alice".to_string(), "S-1-5-21-1-2-3-1002".to_string());
        assert!(runner.tick_with(Some(alice), utc("2026-12-07T09:59:02Z").unwrap(), &utc).is_empty());
    }

    #[test]
    fn runs_asked_for_start_once_someone_is_logged_on() {
        let _drive = Drive::new("runner-request");
        assert!(store::write("\\Now", &task(DAILY, &[("StartBoundary", "2030-01-01T00:00:00Z")], "SYSTEM"), 0));
        request("\\Now");
        request("\\now");
        let mut runner = Runner::new();
        assert!(runner.tick_with(None, 10, &utc).is_empty());
        assert_eq!(runner.tick_with(Some(bob()), 20, &utc).len(), 1, "a system task runs as the user, once");
        assert!(runner.tick_with(Some(bob()), 40, &utc).is_empty());
    }
}
