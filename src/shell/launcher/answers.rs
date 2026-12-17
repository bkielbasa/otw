//! Results worked out from what was typed rather than found: a sum, a
//! unit conversion, a date, the time somewhere; and the last rows, which
//! search the web or run what was typed as a command.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::icons::Builtin;
use super::model::{Action, Do, Entry, Icon, Kind};
use super::{calc, commands, dates, units};
use crate::win32::clock::calendar::Date;
use crate::win32::clock::format::ClockFormat;
use crate::win32::clock::zone::{self, Zone};
use crate::win32::clock::SystemTime;

/// What the answers need of the system: today, the clock, the zones.
pub struct Now<'a> {
    pub utc_us: i64,
    pub own: &'a Zone,
    pub zones: &'a [Zone],
    pub format: &'a ClockFormat,
}

fn answer(id: &str, title: &str, subtitle: &str, copy: &str, icon: Builtin) -> Entry {
    Entry::new(format!("answer:{id}"), Kind::Answer, title, Icon::Builtin(icon))
        .subtitle(subtitle)
        .action(Action::new("Copy the answer", Do::Copy(copy.to_string())).keys("Enter"))
        .action(Action::new("Copy it all", Do::Copy(format!("{subtitle}: {title}"))).keys("Ctrl+Enter"))
        .accessory("Enter copies")
}

/// The answers for `query`.
pub fn answers(query: &str, now: &Now<'_>) -> Vec<Entry> {
    let query = query.trim();
    if query.is_empty() || query.starts_with('>') {
        return Vec::new();
    }
    if let Some(conversion) = units::convert(query) {
        return vec![answer("unit", &conversion.text, &conversion.sentence, &conversion.copy, Builtin::Tasks)];
    }
    if let Some(value) = calc::evaluate(query) {
        let shown = calc::format(value, 12, true);
        let copy = calc::format(value, 12, false);
        return vec![answer("sum", &shown, query, &copy, Builtin::Tasks)];
    }
    let local = SystemTime::of_us(zone::to_local_us(now.own, now.utc_us));
    let today = Date::of_system(&local);
    let long = |d: Date| now.format.long_date(d.weekday() as usize, d.day as i32, (d.month - 1) as usize, d.year as i32);
    if let Some(a) = dates::answer(query, today, &long) {
        return vec![answer("date", &a.title, &a.detail, &a.copy, Builtin::Clock)];
    }
    if let Some(place) = dates::time_question(query) {
        let keys: Vec<(String, String)> = now.zones.iter().map(|z| (z.key.clone(), z.display.clone())).collect();
        if let Some((key, name)) = dates::find_zone(&place, &keys) {
            if let Some(there) = now.zones.iter().find(|z| z.key == key) {
                return vec![time_answer(&name, there, now)];
            }
        }
    }
    Vec::new()
}

/// "14:05" in Tokyo, with the day and how far ahead it is.
fn time_answer(name: &str, there: &Zone, now: &Now<'_>) -> Entry {
    let other = super::super::clock::OtherClock { name: name.to_string(), zone: there.key.clone() };
    let line = super::super::clock::other_line(&other, now.utc_us, now.own, now.format);
    let (time, offset) = match line {
        Some(line) => (line.time, line.offset),
        None => (String::new(), String::new()),
    };
    let t = SystemTime::of_us(zone::to_local_us(there, now.utc_us));
    let date = now.format.long_date(t.weekday as usize, t.day as i32, (t.month as usize).saturating_sub(1), t.year as i32);
    let subtitle = if offset.is_empty() { format!("{name}, {date}") } else { format!("{name}, {date} ({offset})") };
    answer("time", &time, &subtitle, &time, Builtin::Clock)
}

/// The last rows for `query`: search the web (with `engine`, its name and
/// its address with `{query}`; None: the user hid it), and, for a query
/// starting with `>`, run it in the command prompt (then it is the only
/// row).
pub fn fallbacks(query: &str, engine: Option<(&str, &str)>) -> Vec<Entry> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    if let Some(line) = query.strip_prefix('>') {
        let line = line.trim();
        if line.is_empty() {
            return vec![Entry::new("fallback:cmd", Kind::Fallback, "Type a command to run", Icon::Builtin(Builtin::Run)).subtitle("It runs in the command prompt, which stays open with its output")];
        }
        return vec![Entry::new("fallback:cmd", Kind::Fallback, format!("Run \"{line}\""), Icon::Builtin(Builtin::Run))
            .subtitle("In the command prompt (cmd), which stays open with its output")
            .action(Action::new("Run in the command prompt", Do::CommandLine(line.to_string())).keys("Enter"))
            .action(Action::new("Copy the command", Do::Copy(line.to_string())).keys("Ctrl+Enter"))];
    }
    let Some((name, template)) = engine else { return Vec::new() };
    let url = template.replace("{query}", &commands::encode(query));
    vec![Entry::new("fallback:web", Kind::Fallback, format!("Search the web for \"{query}\""), Icon::Builtin(Builtin::Network))
        .subtitle(format!("{}, in your web browser; nothing is sent until you pick this", site_name(name, template)))
        .action(Action::new("Search the web", Do::Url(url.clone())).keys("Enter"))
        .action(Action::new("Copy the search's address", Do::Copy(url)).keys("Ctrl+Enter"))]
}

/// An engine's name as the web row says it: a custom address by its site
/// ("kagi.com").
fn site_name(name: &str, template: &str) -> String {
    if name != super::prefs::CUSTOM {
        return name.to_string();
    }
    let host = template.split("://").nth(1).unwrap_or(template);
    let host = host.split(['/', '?', '#']).next().unwrap_or(host);
    host.trim_start_matches("www.").to_string()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn with_now(query: &str) -> Vec<Entry> {
        let zones = zone::zones();
        let own = zone::find("GMT Standard Time").unwrap();
        let format = ClockFormat::default();
        // Thursday 17 December 2026, 12:00 UTC.
        let utc_us = Date::new(2026, 12, 17).unwrap().days() * 86_400_000_000 + 12 * 3_600_000_000;
        answers(query, &Now { utc_us, own: &own, zones: &zones, format: &format })
    }

    #[test]
    fn a_sum_a_unit_a_date_and_a_time() {
        let sum = with_now("12*7+3");
        assert_eq!(sum[0].title, "87");
        assert_eq!(sum[0].actions[0].act, Do::Copy("87".into()));
        assert_eq!(with_now("15% of 240")[0].title, "36");
        assert_eq!(with_now("1000*1000")[0].title, "1,000,000");
        assert_eq!(with_now("1000*1000")[0].actions[0].act, Do::Copy("1000000".into()));
        let km = with_now("5 km in miles");
        assert_eq!(km[0].title, "3.107 mi");
        assert_eq!(km[0].actions[0].act, Do::Copy("3.107".into()));
        let days = with_now("days until 24 dec");
        assert_eq!(days[0].title, "7 days");
        let tokyo = with_now("time in Tokyo");
        assert_eq!(tokyo[0].title, "21:00");
        assert!(tokyo[0].subtitle.starts_with("Tokyo, "), "{}", tokyo[0].subtitle);
        assert!(tokyo[0].subtitle.contains("9 hours ahead"), "{}", tokyo[0].subtitle);
        assert!(with_now("notepad").is_empty());
        assert!(with_now("> dir").is_empty());
        assert!(with_now("").is_empty());
    }

    #[test]
    fn the_web_and_the_command_prompt() {
        let google = Some(("Google", "https://www.google.com/search?q={query}"));
        let web = fallbacks("rust lifetimes", google);
        assert_eq!(web[0].title, "Search the web for \"rust lifetimes\"");
        assert_eq!(web[0].actions[0].act, Do::Url("https://www.google.com/search?q=rust+lifetimes".into()));
        let ddg = fallbacks("a&b", Some(("DuckDuckGo", "https://duckduckgo.com/?q={query}")));
        assert_eq!(ddg[0].actions[0].act, Do::Url("https://duckduckgo.com/?q=a%26b".into()));
        // A custom address (#589) names itself by its site; hidden: none.
        let own = fallbacks("x y", Some(("Custom", "https://kagi.com/search?q={query}")));
        assert_eq!(own[0].actions[0].act, Do::Url("https://kagi.com/search?q=x+y".into()));
        assert_eq!(own[0].subtitle, "kagi.com, in your web browser; nothing is sent until you pick this");
        assert!(fallbacks("x", None).is_empty());
        assert_eq!(fallbacks("> dir", None).len(), 1, "the command prompt is not the web");
        let cmd = fallbacks("> ipconfig /all", google);
        assert_eq!(cmd.len(), 1);
        assert_eq!(cmd[0].actions[0].act, Do::CommandLine("ipconfig /all".into()));
        assert!(fallbacks(">", google)[0].actions.is_empty());
        assert!(fallbacks("  ", google).is_empty());
    }
}
