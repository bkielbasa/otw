//! What each CPU did to its engine's memory map lately, and the report
//! when an engine and the record disagree (#2416).
//!
//! The record says what is mapped; each CPU's engine (Unicorn) maps it
//! by the changes it applies. An engine refuses a change it cannot make
//! whole (a map over a range partly mapped, an unmap of a range partly
//! not), and then maps something else than the record says: the next
//! access there ended the process with Unicorn's "MAP" and nothing to
//! tell why. Every change to an engine is noted here with what the engine
//! answered, a refusal is logged as it happens, and the fault hook, about
//! to say an address is mapped, asks whether the engine maps it too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use unicorn_engine::{uc_error, Unicorn};

use super::{AddressSpace, Cursor, Inner};

#[cfg(test)]
#[path = "trail_tests.rs"]
mod tests;

/// What was done to an engine's map, or to the record alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Map,
    Unmap,
    Protect,
    /// Pool memory given out: the record alone, every engine maps it.
    Given,
    /// Pool memory given back: the record alone.
    Taken,
}

/// One change to a CPU's engine and what the engine answered.
#[derive(Clone, Copy, Debug)]
pub(super) struct Event {
    pub step: Step,
    pub start: u64,
    pub end: u64,
    /// The change's number in the log (`Inner::end` when it was made);
    /// `own`: made by this CPU, not applied after another.
    pub number: usize,
    pub own: bool,
    pub error: Option<uc_error>,
}

impl Event {
    pub fn own(step: Step, start: u64, size: u64, number: usize, error: Option<uc_error>) -> Self {
        Event { step, start, end: start + size, number, own: true, error }
    }

    pub fn applied(step: Step, start: u64, size: u64, number: usize, error: Option<uc_error>) -> Self {
        Event { step, start, end: start + size, number, own: false, error }
    }
}

impl core::fmt::Display for Event {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let step = match self.step {
            Step::Map => "map",
            Step::Unmap => "unmap",
            Step::Protect => "protect",
            Step::Given => "pool given out",
            Step::Taken => "pool given back",
        };
        write!(f, "#{} {} {:#x}..{:#x} ({})", self.number, step, self.start, self.end, if self.own { "own" } else { "another CPU's" })?;
        match self.error {
            Some(error) => write!(f, " REFUSED: {error:?}"),
            None => Ok(()),
        }
    }
}

/// The last changes each CPU made to its engine.
#[derive(Default)]
pub(super) struct Trail {
    cpus: HashMap<u32, VecDeque<Event>>,
    /// Refusals and disagreements logged so far (the log is capped: one
    /// refusal is every CPU's, a line each).
    refusals: u32,
    reports: u32,
}

/// How many changes are kept per CPU.
const KEPT: usize = 48;
/// How many refusals and how many disagreements a process logs.
const REFUSALS: u32 = 24;
const REPORTS: u32 = 4;

/// Every change is logged as it is made (OTW_TRACE_SPACE): the whole
/// history of a disagreement, where the ring holds only its end.
fn traced() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_SPACE").is_some())
}

impl Trail {
    pub fn note(&mut self, cpu: u32, event: Event) {
        if traced() {
            eprintln!("[space] cpu {cpu}: {event}");
        }
        let ring = self.cpus.entry(cpu).or_default();
        if ring.len() == KEPT {
            ring.pop_front();
        }
        ring.push_back(event);
    }

    pub fn forget(&mut self, cpu: u32) {
        self.cpus.remove(&cpu);
    }

    /// Whether one more refusal may be logged.
    fn may_log(&mut self) -> bool {
        self.refusals += 1;
        self.refusals <= REFUSALS
    }

    /// Whether one more disagreement may be logged.
    fn may_report(&mut self) -> bool {
        self.reports += 1;
        self.reports <= REPORTS
    }

    #[cfg(test)]
    pub fn of(&self, cpu: u32) -> Vec<Event> {
        self.cpus.get(&cpu).map(|ring| ring.iter().copied().collect()).unwrap_or_default()
    }
}

/// The engine's regions touching `[start, end)` and the nearest on either
/// side, as text.
pub(super) fn engine_near(uc: &Unicorn<'_, ()>, start: u64, end: u64) -> String {
    let mut regions: Vec<(u64, u64, u32)> = uc.mem_regions().unwrap_or_default().iter().map(|r| (r.begin, r.end, r.perms)).collect();
    regions.sort_unstable();
    let first = regions.partition_point(|&(_, last, _)| last < start).saturating_sub(2);
    let after = (regions.partition_point(|&(begin, _, _)| begin < end) + 2).min(regions.len());
    let mut text = format!("{} regions", regions.len());
    for &(begin, last, perms) in &regions[first..after.max(first)] {
        text.push_str(&format!("; {begin:#x}..{:#x} prot {perms}", last.wrapping_add(1)));
    }
    text
}

impl Inner {
    /// Note what `cpu` did to its engine; a refusal is logged with what
    /// the engine maps there. True when the engine refused.
    pub(super) fn trail_note(&mut self, uc: &Unicorn<'_, ()>, cpu: u32, event: Event) -> bool {
        self.trail.note(cpu, event);
        if event.error.is_some() && self.trail.may_log() {
            eprintln!("[space] cpu {cpu}: the engine refused {event}; it has {}", engine_near(uc, event.start, event.end));
            eprintln!("[space]   the record there: {}", self.record_near(event.start, event.end));
        }
        event.error.is_some()
    }

    /// The record's mappings and holes touching `[start, end)`, as text.
    pub(super) fn record_near(&self, start: u64, end: u64) -> String {
        let pool = self.pool.as_ref();
        let mut text = match pool {
            Some(pool) => format!("pool {:#x}..{:#x}", pool.start, pool.end),
            None => String::from("no pool"),
        };
        let from = self.mappings.range(..=start).next_back().map_or(start, |(&s, _)| s);
        for (&s, m) in self.mappings.range(from..end).filter(|(&s, m)| s + m.size > start) {
            let kind = if pool.is_some_and(|pool| std::sync::Arc::ptr_eq(&pool.memory, &m.memory)) { "pool memory" } else { "other memory" };
            text.push_str(&format!("; mapped {s:#x}..{:#x} {kind}", s + m.size));
        }
        let from = self.holes.range(..=start).next_back().map_or(start, |(&s, _)| s);
        for (&s, &n) in self.holes.range(from..end).filter(|(&s, &n)| s + n > start) {
            text.push_str(&format!("; hole {s:#x}..{:#x}", s + n));
        }
        text
    }
}

impl AddressSpace {
    /// The record maps `address` and the CPU has applied every change
    /// (the fault hook is about to answer "mapped, go on"): whether the
    /// CPU's engine maps it too. When it does not, Unicorn ends the run
    /// with its MAP error; what the record and the engine hold there and
    /// the CPU's last changes are logged first.
    pub fn engine_maps(&self, uc: &Unicorn<'_, ()>, cursor: Option<Cursor>, address: u64) -> bool {
        if super::ram_offset(uc, address).is_some() {
            return true;
        }
        let mut inner = self.lock();
        if !inner.trail.may_report() {
            return false;
        }
        let page = address & !0xFFF;
        let cpu = cursor.map_or(0, |cursor| cursor.0);
        eprintln!("[space] cpu {cpu}: {address:#x} is mapped in the record and not in the engine");
        eprintln!("[space]   the record: {}", inner.record_near(page, page + 0x1000));
        eprintln!("[space]   the engine: {}", engine_near(uc, page, page + 0x1000));
        eprintln!(
            "[space]   changes {}..{}, this CPU has applied up to {:?}; {} CPUs",
            inner.base,
            inner.end(),
            inner.cpus.get(&cpu),
            inner.cpus.len()
        );
        let mut cpus: Vec<u32> = inner.trail.cpus.keys().copied().collect();
        cpus.sort_unstable();
        // This CPU's whole ring; of the others' the changes they made
        // themselves within 64 MiB of the address (who cut the hole, who
        // filled it: every CPU applied the same ones after).
        let near = |event: &Event| event.own && event.start < page + (64 << 20) && event.end + (64 << 20) > page;
        for id in cpus {
            for event in inner.trail.cpus[&id].iter().filter(|event| id == cpu || near(event)) {
                eprintln!("[space]   cpu {id}: {event}");
            }
        }
        false
    }
}
