//! When a task runs: its triggers' times (ISO 8601 boundaries and
//! durations, as task XML writes them) and which runs are due.
//!
//! Time, daily and weekly triggers run at their start boundary and then
//! every `DaysInterval` days (on the `DaysOfWeek` of every
//! `WeeksInterval`-th week), each run repeated every `Repetition.Interval`
//! for `Repetition.Duration`. A run is due once its time has come and the
//! task has not run since; a run missed (the machine off, nobody logged
//! on) is made up only with `StartWhenAvailable`, as on Windows. A task
//! never runs for a time before it was registered (Firefox sets its daily
//! trigger's start a minute in the past for that reason).
//!
//! Logon triggers run when their user (any user, without a `UserId`) logs
//! on, after their `Delay`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::task::{TaskDef, Trigger, DAILY, LOGON, TIME, WEEKLY};
use crate::win32::clock;

/// How late a run not made up (no `StartWhenAvailable`) may still start:
/// the scheduler looks every few seconds.
pub const LATE: i64 = 120;

/// An `xs:dateTime` boundary (`2020-02-12T16:59:32Z`, `...+01:00`, or
/// local time without a zone) in Unix seconds. `local_to_utc` turns local
/// seconds into UTC ones.
pub fn parse_boundary(text: &str, local_to_utc: impl Fn(i64) -> i64) -> Option<i64> {
    let text = text.trim();
    let (date, time) = text.split_once('T')?;
    let mut date_parts = date.splitn(3, '-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    // The zone: Z, +hh:mm or -hh:mm after the time.
    let (clock_text, offset) = if let Some(rest) = time.strip_suffix('Z') {
        (rest, Some(0))
    } else if let Some(at) = time.rfind(['+', '-']) {
        let (hours, minutes) = time[at + 1..].split_once(':')?;
        let sign = if &time[at..at + 1] == "-" { -1 } else { 1 };
        (&time[..at], Some(sign * (hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60)))
    } else {
        (time, None)
    };
    let clock_text = clock_text.split('.').next()?;
    let mut parts = clock_text.splitn(3, ':');
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next()?.parse().ok()?;
    let second: i64 = parts.next().map_or(Some(0), |s| s.parse().ok())?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let seconds = clock::days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(match offset {
        Some(offset) => seconds - offset,
        None => local_to_utc(seconds),
    })
}

/// A boundary in the machine's own time zone where it has none.
pub fn boundary(text: &str) -> Option<i64> {
    parse_boundary(text, |local| {
        let zone = clock::zone::current();
        clock::zone::to_utc_us(&zone, local * 1_000_000).div_euclid(1_000_000)
    })
}

/// An `xs:duration` (`PT12H5M`, `P1D`, `PT30S`) in seconds.
pub fn parse_duration(text: &str) -> Option<i64> {
    let rest = text.trim().strip_prefix('P')?;
    let (days_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, t),
        None => (rest, ""),
    };
    let mut total = 0i64;
    let mut any = false;
    for (part, units) in [(days_part, [('Y', 365 * 86_400), ('M', 30 * 86_400), ('W', 7 * 86_400), ('D', 86_400)]), (time_part, [('H', 3600), ('M', 60), ('S', 1), ('\0', 0)])] {
        let mut number = String::new();
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                number.push(c);
                continue;
            }
            let unit = units.iter().find(|(u, _)| *u == c)?.1;
            let value: f64 = number.parse().ok()?;
            total += (value * unit as f64) as i64;
            number.clear();
            any = true;
        }
        if !number.is_empty() {
            return None;
        }
    }
    any.then_some(total)
}

/// A duration property (None: unset or not a duration).
fn duration(trigger: &Trigger, name: &str) -> Option<i64> {
    trigger.value(name).as_deref().and_then(parse_duration)
}

/// The latest time at or before `now` a time, daily or weekly trigger
/// runs (None: not yet, ended, disabled, or not a timed trigger).
pub fn latest_run(trigger: &Trigger, now: i64, to_utc: &dyn Fn(&str) -> Option<i64>) -> Option<i64> {
    if !trigger.enabled() {
        return None;
    }
    let start = to_utc(&trigger.value("StartBoundary")?)?;
    if now < start {
        return None;
    }
    let end = trigger.value("EndBoundary").as_deref().and_then(to_utc);
    let number = |name: &str| trigger.value(name).and_then(|v| v.parse::<i64>().ok());
    // The latest start of a run (before its repetitions).
    let base = match trigger.kind {
        TIME => start,
        DAILY => {
            let period = number("DaysInterval").unwrap_or(1).max(1) * 86_400;
            start + (now - start) / period * period
        }
        WEEKLY => {
            let days = number("DaysOfWeek").unwrap_or(0);
            let weeks = number("WeeksInterval").unwrap_or(1).max(1);
            if days & 0x7F == 0 {
                return None;
            }
            // Weeks count from the one the start is in (from Sunday).
            let start_day = start.div_euclid(86_400);
            let week_of = |day: i64| (day - clock::weekday(day)).div_euclid(7);
            let first_week = week_of(start_day);
            let time_of_day = start.rem_euclid(86_400);
            let mut found = None;
            let mut day = now.div_euclid(86_400);
            for _ in 0..=7 * weeks {
                let at = day * 86_400 + time_of_day;
                let week = week_of(day) - first_week;
                if at <= now && at >= start && week % weeks == 0 && days & (1 << clock::weekday(day)) != 0 {
                    found = Some(at);
                    break;
                }
                day -= 1;
            }
            found?
        }
        _ => return None,
    };
    // Its repetitions.
    let mut at = base;
    if let Some(interval) = duration(trigger, "Repetition.Interval").filter(|&i| i > 0) {
        let steps = (now - base) / interval;
        let steps = match duration(trigger, "Repetition.Duration").filter(|&d| d > 0) {
            Some(length) => steps.min((length - 1) / interval),
            None => steps,
        };
        at = base + steps * interval;
    }
    if end.is_some_and(|end| at > end) {
        return None;
    }
    Some(at)
}

/// Whether a task is due at `now` by its timed triggers: `since` is when
/// it last ran, or when it was registered.
pub fn due(task: &TaskDef, since: i64, now: i64, to_utc: &dyn Fn(&str) -> Option<i64>) -> bool {
    if !task.enabled() {
        return false;
    }
    let catch_up = task.setting("StartWhenAvailable").as_deref() == Some("true");
    task.triggers
        .iter()
        .filter(|t| matches!(t.kind, TIME | DAILY | WEEKLY))
        .filter_map(|t| latest_run(t, now, to_utc))
        .any(|at| at > since && (catch_up || now - at <= LATE))
}

/// Whether `user` (a name, `DOMAIN\name` or SID) is the one `wanted`
/// names (empty: anyone).
pub fn same_user(wanted: &str, name: &str, sid: &str) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return true;
    }
    let bare = wanted.rsplit('\\').next().unwrap_or(wanted);
    wanted.eq_ignore_ascii_case(sid) || bare.eq_ignore_ascii_case(name)
}

/// The delays (seconds) after a logon of `name`/`sid` at which the task's
/// logon triggers run it (empty: none does), at `now`.
pub fn logon_delays(task: &TaskDef, name: &str, sid: &str, now: i64, to_utc: &dyn Fn(&str) -> Option<i64>) -> Vec<i64> {
    if !task.enabled() {
        return Vec::new();
    }
    task.triggers
        .iter()
        .filter(|t| t.kind == LOGON && t.enabled())
        .filter(|t| same_user(&t.value("UserId").unwrap_or_default(), name, sid))
        .filter(|t| t.value("StartBoundary").as_deref().and_then(to_utc).is_none_or(|start| now >= start))
        .filter(|t| t.value("EndBoundary").as_deref().and_then(to_utc).is_none_or(|end| now <= end))
        .map(|t| duration(t, "Delay").unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::task::{Props, REGISTRATION_TRIGGER};
    use super::*;

    fn utc(text: &str) -> Option<i64> {
        parse_boundary(text, |local| local)
    }

    fn at(text: &str) -> i64 {
        utc(text).unwrap()
    }

    fn trigger(kind: u32, props: &[(&str, &str)]) -> Trigger {
        let mut t = Trigger { kind, props: Props::default() };
        for (name, value) in props {
            t.props.set(name, Some((*value).into()));
        }
        t
    }

    #[test]
    fn boundaries_and_durations_parse_as_task_xml_writes_them() {
        assert_eq!(utc("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(utc("1970-01-02T01:00:00+01:00"), Some(86_400));
        assert_eq!(utc("1970-01-01T23:00:00-01:00"), Some(86_400));
        assert_eq!(utc("1970-01-01T00:00:01.5Z"), Some(1));
        // Local time: the zone given.
        assert_eq!(parse_boundary("1970-01-02T02:00:00", |l| l - 7200), Some(86_400));
        assert_eq!(utc("not a time"), None);
        assert_eq!(utc("2020-13-01T00:00:00Z"), None);
        assert_eq!(parse_duration("PT12H5M"), Some(12 * 3600 + 300));
        assert_eq!(parse_duration("P1D"), Some(86_400));
        assert_eq!(parse_duration("P1DT30S"), Some(86_430));
        assert_eq!(parse_duration("PT1H"), Some(3600));
        assert_eq!(parse_duration("1H"), None);
        assert_eq!(parse_duration("P"), None);
    }

    #[test]
    fn a_daily_trigger_runs_every_interval_from_its_start() {
        let daily = trigger(DAILY, &[("StartBoundary", "2026-12-05T09:59:00Z")]);
        assert_eq!(latest_run(&daily, at("2026-12-05T09:58:59Z"), &utc), None);
        assert_eq!(latest_run(&daily, at("2026-12-05T09:59:00Z"), &utc), Some(at("2026-12-05T09:59:00Z")));
        assert_eq!(latest_run(&daily, at("2026-12-08T12:00:00Z"), &utc), Some(at("2026-12-08T09:59:00Z")));
        let every_other = trigger(DAILY, &[("StartBoundary", "2026-12-05T09:59:00Z"), ("DaysInterval", "2")]);
        assert_eq!(latest_run(&every_other, at("2026-12-08T12:00:00Z"), &utc), Some(at("2026-12-07T09:59:00Z")));
        // Repeated hourly for three hours each day.
        let repeated = trigger(DAILY, &[("StartBoundary", "2026-12-05T09:00:00Z"), ("Repetition.Interval", "PT1H"), ("Repetition.Duration", "PT3H")]);
        assert_eq!(latest_run(&repeated, at("2026-12-06T10:30:00Z"), &utc), Some(at("2026-12-06T10:00:00Z")));
        assert_eq!(latest_run(&repeated, at("2026-12-06T20:00:00Z"), &utc), Some(at("2026-12-06T11:00:00Z")));
        // Ended, disabled.
        let ended = trigger(DAILY, &[("StartBoundary", "2026-12-05T09:00:00Z"), ("EndBoundary", "2026-12-06T00:00:00Z")]);
        assert_eq!(latest_run(&ended, at("2026-12-07T10:00:00Z"), &utc), None);
        let off = trigger(DAILY, &[("StartBoundary", "2026-12-05T09:00:00Z"), ("Enabled", "false")]);
        assert_eq!(latest_run(&off, at("2026-12-07T10:00:00Z"), &utc), None);
    }

    #[test]
    fn a_weekly_trigger_runs_on_its_days_of_its_weeks() {
        // 2026-12-07 is a Monday. Mondays (2) and Fridays (0x20), every
        // other week.
        let weekly = trigger(WEEKLY, &[("StartBoundary", "2026-12-07T08:00:00Z"), ("DaysOfWeek", "34"), ("WeeksInterval", "2")]);
        assert_eq!(latest_run(&weekly, at("2026-12-10T12:00:00Z"), &utc), Some(at("2026-12-07T08:00:00Z")));
        assert_eq!(latest_run(&weekly, at("2026-12-11T12:00:00Z"), &utc), Some(at("2026-12-11T08:00:00Z")));
        // The week after is skipped.
        assert_eq!(latest_run(&weekly, at("2026-12-18T12:00:00Z"), &utc), Some(at("2026-12-11T08:00:00Z")));
        assert_eq!(latest_run(&weekly, at("2026-12-21T09:00:00Z"), &utc), Some(at("2026-12-21T08:00:00Z")));
    }

    #[test]
    fn a_task_is_due_once_per_run_and_never_for_a_time_before_it_was_registered() {
        let mut task = TaskDef::default();
        task.triggers.push(trigger(DAILY, &[("StartBoundary", "2026-12-05T09:59:00Z")]));
        let registered = at("2026-12-05T10:00:00Z");
        // Firefox's start, a minute before it registered: not run then.
        assert!(!due(&task, registered, at("2026-12-05T10:00:30Z"), &utc));
        // The next day at its time; once.
        assert!(due(&task, registered, at("2026-12-06T09:59:05Z"), &utc));
        assert!(!due(&task, at("2026-12-06T09:59:05Z"), at("2026-12-06T10:30:00Z"), &utc));
        // Missed (nobody logged on) and not made up...
        assert!(!due(&task, at("2026-12-06T09:59:05Z"), at("2026-12-07T15:00:00Z"), &utc));
        // ...unless it starts when available, as Firefox's does.
        task.settings.set("StartWhenAvailable", Some("true".into()));
        assert!(due(&task, at("2026-12-06T09:59:05Z"), at("2026-12-07T15:00:00Z"), &utc));
        task.settings.set("Enabled", Some("false".into()));
        assert!(!due(&task, at("2026-12-06T09:59:05Z"), at("2026-12-07T15:00:00Z"), &utc));
        // A one-off time trigger.
        let mut once = TaskDef::default();
        once.triggers.push(trigger(TIME, &[("StartBoundary", "2026-12-05T12:00:00Z")]));
        assert!(due(&once, registered, at("2026-12-05T12:00:10Z"), &utc));
        assert!(!due(&once, at("2026-12-05T12:00:10Z"), at("2026-12-09T12:00:10Z"), &utc));
    }

    #[test]
    fn logon_triggers_run_for_their_user_after_their_delay() {
        let mut task = TaskDef::default();
        task.triggers.push(trigger(LOGON, &[("UserId", "PC\\Bob"), ("Delay", "PT30S")]));
        task.triggers.push(trigger(REGISTRATION_TRIGGER, &[]));
        let now = at("2026-12-05T10:00:00Z");
        assert_eq!(logon_delays(&task, "bob", "S-1-5-21-1-2-3-1001", now, &utc), vec![30]);
        assert!(logon_delays(&task, "Alice", "S-1-5-21-1-2-3-1002", now, &utc).is_empty());
        task.triggers.push(trigger(LOGON, &[("StartBoundary", "2027-01-01T00:00:00Z")]));
        task.triggers.push(trigger(LOGON, &[]));
        assert_eq!(logon_delays(&task, "Alice", "S-1-5-21-1-2-3-1002", now, &utc), vec![0], "any user; not before its start");
        assert!(same_user("S-1-5-21-1-2-3-1002", "Alice", "S-1-5-21-1-2-3-1002"));
    }
}
