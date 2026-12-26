//! A set of address ranges, kept as the fewest ranges that say it: the
//! decommitted parts of a high reservation's pieces (#2341) and the pages
//! reset whose contents are still there (#2340, `win32::reset`). Ranges
//! of gigabytes cost an entry, not one per page.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

/// Ranges `[start, end)`, none overlapping or touching another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spans(BTreeMap<u64, u64>);

impl Spans {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The ranges, by address.
    pub fn iter(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.0.iter().map(|(&start, &end)| (start, end))
    }

    /// `[start, end)` is in the set.
    pub fn add(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let (mut start, mut end) = (start, end);
        // Everything it overlaps or touches becomes part of it.
        let joined: Vec<(u64, u64)> = self.0.range(..=end).rev().take_while(|(_, &e)| e >= start).map(|(&s, &e)| (s, e)).collect();
        for (s, e) in joined {
            self.0.remove(&s);
            start = start.min(s);
            end = end.max(e);
        }
        self.0.insert(start, end);
    }

    /// `[start, end)` is in the set no longer.
    pub fn remove(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let cut: Vec<(u64, u64)> = self.0.range(..end).rev().take_while(|(_, &e)| e > start).map(|(&s, &e)| (s, e)).collect();
        for (s, e) in cut {
            self.0.remove(&s);
            if s < start {
                self.0.insert(s, start);
            }
            if e > end {
                self.0.insert(end, e);
            }
        }
    }

    /// The range holding `address`.
    pub fn at(&self, address: u64) -> Option<(u64, u64)> {
        self.0.range(..=address).next_back().filter(|(_, &end)| address < end).map(|(&start, &end)| (start, end))
    }

    /// The parts of `[start, end)` in the set, by address.
    pub fn within(&self, start: u64, end: u64) -> Vec<(u64, u64)> {
        let mut parts: Vec<(u64, u64)> = self.0.range(..end).rev().take_while(|(_, &e)| e > start).map(|(&s, &e)| (s.max(start), e.min(end))).collect();
        parts.reverse();
        parts
    }

    /// The parts of `[start, end)` not in the set, by address.
    pub fn outside(&self, start: u64, end: u64) -> Vec<(u64, u64)> {
        let mut parts = Vec::new();
        let mut at = start;
        for (s, e) in self.within(start, end) {
            if s > at {
                parts.push((at, s));
            }
            at = e;
        }
        if at < end {
            parts.push((at, end));
        }
        parts
    }

    /// Whether all of `[start, end)` is in the set (a range of no bytes
    /// is not).
    pub fn covers(&self, start: u64, end: u64) -> bool {
        start < end && self.at(start).is_some_and(|(_, e)| e >= end)
    }
}
