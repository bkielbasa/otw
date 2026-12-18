//! What the launcher learns from use: which result the user picked for
//! which letters, how often and how lately. A result picked before for
//! the same letters (or letters that start the same way) comes first the
//! next time; picks fade over weeks, so habits can change.
//!
//! It stays on the computer, in the user's profile (the registry, under
//! the user's key), and "Clear launcher history" forgets it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The most picks kept; the weakest go first.
pub const MAX_PICKS: usize = 300;
/// The most a learned pick adds to a score. A pick adds 300 for these
/// very letters: twice is enough to lift even a scattered match (about
/// 450) over an exact name (1000), as Raycast does.
pub const MAX_BOOST: i32 = 800;
/// How fast a pick fades: its weight halves every this many seconds.
const HALF_LIFE: f64 = 14.0 * 86_400.0;

/// One remembered pick: the letters typed (lower case, trimmed), the
/// result's id, how many times and when last (seconds since 1970).
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub query: String,
    pub id: String,
    pub count: u32,
    pub last: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub picks: Vec<Pick>,
}

/// A query as it is remembered: trimmed, without case for all of
/// Unicode ("ŻÓŁW" is "żółw"; ASCII as before).
pub fn normal(query: &str) -> String {
    crate::shell::fold::key(query.trim(), crate::shell::fold::Fold::Case)
}

fn fade(age: i64) -> f64 {
    (-(age.max(0) as f64) * core::f64::consts::LN_2 / HALF_LIFE).exp()
}

impl History {
    /// How much picks of `id` lift it for `query`, now: picks for these
    /// very letters count fully, picks for letters that start the same
    /// way ("fi" then "fir") half, and every pick of it a little (a
    /// favourite).
    pub fn boost(&self, query: &str, id: &str, now: i64) -> i32 {
        let query = normal(query);
        let mut weight = 0.0;
        let mut overall = 0.0;
        for pick in self.picks.iter().filter(|p| p.id == id) {
            let w = pick.count as f64 * fade(now - pick.last);
            overall += w;
            if query.is_empty() {
                continue;
            }
            if pick.query == query {
                weight += w;
            } else if pick.query.starts_with(&query) || query.starts_with(&pick.query) {
                weight += w * 0.5;
            }
        }
        let learned = (weight * 300.0).min(MAX_BOOST as f64);
        let favourite = (overall * 8.0).min(40.0);
        (learned + favourite) as i32
    }

    /// Remember that `id` was picked for `query`.
    pub fn picked(&mut self, query: &str, id: &str, now: i64) {
        let query = normal(query);
        match self.picks.iter_mut().find(|p| p.query == query && p.id == id) {
            Some(pick) => {
                // Older uses count less, as they fade.
                pick.count = (pick.count as f64 * fade(now - pick.last)).round() as u32 + 1;
                pick.last = now;
            }
            None => self.picks.push(Pick { query, id: id.to_string(), count: 1, last: now }),
        }
        if self.picks.len() > MAX_PICKS {
            self.picks.sort_by(|a, b| {
                let (wa, wb) = (a.count as f64 * fade(now - a.last), b.count as f64 * fade(now - b.last));
                wb.partial_cmp(&wa).unwrap_or(core::cmp::Ordering::Equal)
            });
            self.picks.truncate(MAX_PICKS);
        }
    }

    /// How many picks are learned.
    pub fn len(&self) -> usize {
        self.picks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.picks.is_empty()
    }

    /// The ids picked lately, most recent first, each once.
    pub fn recent(&self, limit: usize) -> Vec<String> {
        let mut picks: Vec<&Pick> = self.picks.iter().collect();
        picks.sort_by(|a, b| b.last.cmp(&a.last));
        let mut out: Vec<String> = Vec::new();
        for pick in picks {
            if !out.contains(&pick.id) {
                out.push(pick.id.clone());
            }
            if out.len() == limit {
                break;
            }
        }
        out
    }

    /// Forget an id (a program uninstalled, a file deleted).
    pub fn forget(&mut self, id: &str) {
        self.picks.retain(|p| p.id != id);
    }

    /// As kept in the registry: a line a pick, its fields by tabs.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for p in &self.picks {
            let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
            text.push_str(&format!("{}\t{}\t{}\t{}\n", p.count, p.last, clean(&p.query), clean(&p.id)));
        }
        text
    }

    /// From the registry's text; lines that do not read are left out.
    pub fn from_text(text: &str) -> Self {
        let picks = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(4, '\t');
                let count = fields.next()?.parse().ok()?;
                let last = fields.next()?.parse().ok()?;
                let query = fields.next()?.to_string();
                let id = fields.next()?.to_string();
                (!id.is_empty()).then_some(Pick { query, id, count, last })
            })
            .collect();
        Self { picks }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const DAY: i64 = 86_400;

    #[test]
    fn a_pick_lifts_its_result_for_the_same_letters_and_letters_that_start_alike() {
        let mut h = History::default();
        let now = 1_000_000_000;
        h.picked("fi", "program:firefox", now);
        let same = h.boost("fi", "program:firefox", now);
        let longer = h.boost("fir", "program:firefox", now);
        let other = h.boost("no", "program:firefox", now);
        assert!(same > longer && longer > other && other > 0, "{same} {longer} {other}");
        assert_eq!(h.boost("fi", "program:fiddler", now), 0);
        // Case and spaces do not matter.
        assert_eq!(h.boost(" FI ", "program:firefox", now), same);
        // For all of Unicode (#690).
        h.picked("żółw", "file:zolw", now);
        assert_eq!(h.boost("ŻÓŁW", "file:zolw", now), h.boost("żółw", "file:zolw", now));
        assert!(h.boost("ŻÓŁW", "file:zolw", now) > 0);
    }

    #[test]
    fn more_picks_lift_more_up_to_a_limit_and_old_ones_fade() {
        let mut h = History::default();
        let now = 1_000_000_000;
        h.picked("n", "a", now);
        let once = h.boost("n", "a", now);
        h.picked("n", "a", now);
        h.picked("n", "a", now);
        let thrice = h.boost("n", "a", now);
        assert!(thrice > once);
        for _ in 0..50 {
            h.picked("n", "a", now);
        }
        assert!(h.boost("n", "a", now) <= MAX_BOOST + 40);
        // Two weeks on, half the weight; months on, almost nothing.
        let fresh = h.boost("n", "b", now);
        assert_eq!(fresh, 0);
        let mut g = History::default();
        g.picked("n", "a", now);
        let later = g.boost("n", "a", now + 14 * DAY);
        assert!((later - once / 2).abs() <= 2, "{once} {later}");
        assert!(g.boost("n", "a", now + 200 * DAY) <= 1);
    }

    #[test]
    fn recent_lists_the_latest_picks_once_each() {
        let mut h = History::default();
        h.picked("a", "x", 10);
        h.picked("b", "y", 20);
        h.picked("c", "x", 30);
        assert_eq!(h.recent(5), vec!["x".to_string(), "y".to_string()]);
        assert_eq!(h.recent(1), vec!["x".to_string()]);
        h.forget("x");
        assert_eq!(h.recent(5), vec!["y".to_string()]);
    }

    #[test]
    fn the_history_is_capped_keeping_the_strongest() {
        let mut h = History::default();
        for i in 0..MAX_PICKS {
            h.picked("q", &format!("old{i}"), 0);
        }
        h.picked("q", "strong", 100 * DAY);
        assert_eq!(h.picks.len(), MAX_PICKS);
        assert!(h.picks.iter().any(|p| p.id == "strong"));
    }

    #[test]
    fn it_round_trips_through_text_and_skips_bad_lines() {
        let mut h = History::default();
        h.picked("five km", "calc", 5);
        h.picked("tab\there", "file:C:\\a.txt", 7);
        let back = History::from_text(&h.to_text());
        assert_eq!(back.picks.len(), 2);
        assert_eq!(back.picks[0], h.picks[0]);
        assert_eq!(back.picks[1].query, "tab here");
        assert_eq!(History::from_text("junk\n1\t2\n3\t4\tq\tid\n").picks.len(), 1);
    }
}
