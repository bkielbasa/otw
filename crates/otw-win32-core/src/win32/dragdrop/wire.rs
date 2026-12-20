//! A drag between processes: its payload, the messages that carry it and the drag the shell starts (#665).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Between processes ────────────────────────────────────────────────────

/// What a drag message carries: the drag, where the pointer is (screen),
/// the key state, the effects the source allows, and (DragEnter, the
/// shell's drop of files) what the source offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Payload {
    pub session: u64,
    pub at: (i32, i32),
    pub keys: u32,
    pub allowed: u32,
    pub entries: Vec<(ClipFormat, Vec<u8>)>,
}

impl Payload {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.session.to_le_bytes());
        for value in [self.at.0 as u32, self.at.1 as u32, self.keys, self.allowed, self.entries.len() as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for (format, bytes) in &self.entries {
            match format {
                ClipFormat::Standard(cf) => {
                    out.push(0);
                    out.extend_from_slice(&cf.to_le_bytes());
                }
                ClipFormat::Named(name) => {
                    out.push(1);
                    out.extend_from_slice(&(name.len() as u32).to_le_bytes());
                    out.extend_from_slice(name.as_bytes());
                }
            }
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Payload> {
        let mut at = 0usize;
        let mut take = |len: usize| -> Option<&[u8]> {
            let slice = bytes.get(at..at.checked_add(len)?)?;
            at += len;
            Some(slice)
        };
        let session = u64::from_le_bytes(take(8)?.try_into().ok()?);
        let mut word = || -> Option<u32> { Some(u32::from_le_bytes(take(4)?.try_into().ok()?)) };
        let (x, y, keys, allowed, count) = (word()?, word()?, word()?, word()?, word()?);
        drop(word);
        let mut entries = Vec::new();
        for _ in 0..count.min(256) {
            let kind = take(1)?[0];
            let format = if kind == 0 {
                ClipFormat::Standard(u32::from_le_bytes(take(4)?.try_into().ok()?))
            } else {
                let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
                ClipFormat::Named(String::from_utf8_lossy(take(len)?).into_owned())
            };
            let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
            entries.push((format, take(len)?.to_vec()));
        }
        Some(Payload { session, at: (x as i32, y as i32), keys, allowed, entries })
    }
}

/// How the shell's drag reaches programs: a message to a program's
/// window (waited for, or not), the answer once it came, whether the
/// program still answers, and giving up on one.
pub trait Wire {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &Payload, answered: bool) -> u64;
    fn answer(&mut self, id: u64) -> Option<u32>;
    fn alive(&mut self, pid: u32) -> bool;
    fn abandon(&mut self, pid: u32, id: u64);
}

/// The wire between processes (`xmsg`), from the desktop: it sends and
/// looks for the answer the next time, never waits.
pub struct Xmsg;

impl Wire for Xmsg {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &Payload, answered: bool) -> u64 {
        use crate::win32::xmsg::{deliver_to, Kind, Message};
        let bytes = payload.encode();
        let kind = if answered { Kind::Sent } else { Kind::Notify };
        deliver_to(pid, Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message, wparam: bytes.len() as u32, lparam: 1, wide: true, kind, data: Some(bytes) })
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        crate::win32::xmsg::take_answer(id).map(|reply| reply.result)
    }
    fn alive(&mut self, pid: u32) -> bool {
        crate::win32::kobj::with(|k| k.answers(pid))
    }
    fn abandon(&mut self, pid: u32, id: u64) {
        crate::win32::xmsg::abandon(pid, id);
    }
}

/// The shell's drag of files over programs' windows (#665): as ole32's
/// loop does for a program's drag, the program under the pointer hears
/// DragEnter, DragOver as the pointer moves (and every [`DRAG_TICK_US`]
/// while it rests), DragLeave when it goes, and Drop; what its target
/// answers is the effect the pointer shows. The desktop cannot wait for
/// a program: each message's answer is looked for at the next step, and
/// while one is awaited no other is sent (the moves meanwhile are told
/// with the next).
pub struct Outgoing {
    pub(super) session: u64,
    pub(super) entries: Vec<(ClipFormat, Vec<u8>)>,
    pub(super) allowed: u32,
    /// The program's top-level window under the pointer: (pid, hwnd).
    pub(super) target: Option<(u32, u32)>,
    /// The message awaiting its answer: its id, and whether it was the
    /// DragEnter.
    waiting: Option<(u64, bool)>,
    /// What the target said it would do; None until it answered.
    pub(super) effect: Option<u32>,
    /// The pointer and keys last told, and when (microseconds).
    told: ((i32, i32), u32),
    sent_at: u64,
}

impl Outgoing {
    pub fn new(entries: Vec<(ClipFormat, Vec<u8>)>, allowed: u32) -> Self {
        Outgoing { session: SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed), entries, allowed, target: None, waiting: None, effect: None, told: ((0, 0), 0), sent_at: 0 }
    }

    /// What the target under the pointer would do: None while there is
    /// none, or it has not said yet.
    pub fn effect(&self) -> Option<u32> {
        self.target.and(self.effect)
    }

    pub fn target(&self) -> Option<(u32, u32)> {
        self.target
    }

    pub(super) fn payload(&self, at: (i32, i32), keys: u32, entries: Vec<(ClipFormat, Vec<u8>)>) -> Payload {
        Payload { session: self.session, at, keys, allowed: self.allowed, entries }
    }

    pub(super) fn send(&mut self, wire: &mut dyn Wire, message: u32, at: (i32, i32), keys: u32, now_us: u64) {
        let Some((pid, hwnd)) = self.target else { return };
        let entries = if message == DRAG_ENTER { self.entries.clone() } else { Vec::new() };
        let id = wire.send(pid, hwnd, message, &self.payload(at, keys, entries), true);
        self.waiting = Some((id, message == DRAG_ENTER));
        self.told = (at, keys);
        self.sent_at = now_us;
    }

    /// The pointer at `at` with the key state `keys`, over the program
    /// window `target` (or none), at `now_us`: the answer looked for,
    /// then what the target is to hear. Whether the effect changed.
    pub fn step(&mut self, wire: &mut dyn Wire, at: (i32, i32), keys: u32, target: Option<(u32, u32)>, now_us: u64) -> bool {
        let before = self.effect();
        if let (Some((id, _)), Some((pid, _))) = (self.waiting, self.target) {
            if let Some(answer) = wire.answer(id) {
                self.waiting = None;
                self.effect = Some(if answer == NO_TARGET { DROPEFFECT_NONE } else { answer & self.allowed });
            } else if !wire.alive(pid) || now_us.saturating_sub(self.sent_at) >= REMOTE_WAIT_MS * 1000 {
                // A program that does not answer takes nothing.
                wire.abandon(pid, id);
                self.waiting = None;
                self.effect = Some(DROPEFFECT_NONE);
            }
        }
        if target != self.target {
            self.leave(wire, at, keys);
            self.target = target;
            if target.is_some() {
                self.send(wire, DRAG_ENTER, at, keys, now_us);
            }
        } else if self.target.is_some() && self.waiting.is_none() && ((at, keys) != self.told || now_us.saturating_sub(self.sent_at) >= DRAG_TICK_US) {
            self.send(wire, DRAG_OVER, at, keys, now_us);
        }
        self.effect() != before
    }

    /// The pointer left the target (or the drag was given up): it hears
    /// DragLeave.
    pub fn leave(&mut self, wire: &mut dyn Wire, at: (i32, i32), keys: u32) {
        if let Some((pid, hwnd)) = self.target.take() {
            // (A message not delivered yet is taken back; one being
            // answered, its answer dropped.)
            if let Some((id, _)) = self.waiting.take() {
                wire.abandon(pid, id);
            }
            wire.send(pid, hwnd, DRAG_LEAVE, &self.payload(at, keys, Vec::new()), false);
        }
        self.effect = None;
    }

    /// The button came up at `at`: the target, unless it said it takes
    /// nothing, hears Drop. Whether it was dropped on.
    pub fn drop(mut self, wire: &mut dyn Wire, at: (i32, i32), keys: u32) -> bool {
        let Some((pid, hwnd)) = self.target else { return false };
        if self.effect == Some(DROPEFFECT_NONE) && self.waiting.is_none() {
            self.leave(wire, at, keys);
            return false;
        }
        match self.waiting.take() {
            // Its DragEnter not answered yet: entered, over and dropped
            // at once, as the shell's drop of files is.
            Some((id, true)) => {
                wire.abandon(pid, id);
                let entries = std::mem::take(&mut self.entries);
                wire.send(pid, hwnd, DROP_FILES, &self.payload(at, keys, entries), false);
            }
            waiting => {
                if let Some((id, _)) = waiting {
                    wire.abandon(pid, id);
                }
                wire.send(pid, hwnd, DRAG_DROP, &self.payload(at, keys, Vec::new()), false);
            }
        }
        true
    }
}

pub use crate::win32::shellfolder::SHELL_IDLIST;

/// What Explorer's data object offers for files: CF_HDROP, the first
/// one's name (`FileNameW`, `FileName`) for programs that look for those,
/// and their ID lists (`Shell IDList Array`, #663) for those that want
/// the shell's items.
pub fn file_entries(paths: &[&str]) -> Vec<(ClipFormat, Vec<u8>)> {
    let mut entries = vec![(ClipFormat::Standard(CF_HDROP), clipboard::dropfiles(paths, (0, 0), true))];
    if let Some(first) = paths.first() {
        let wide: Vec<u8> = first.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let ansi: Vec<u8> = crate::win32::unicode::string_to_cp(first).into_iter().chain([0]).collect();
        entries.push((ClipFormat::Named("FileNameW".into()), wide));
        entries.push((ClipFormat::Named("FileName".into()), ansi));
    }
    if let Some(cida) = crate::win32::shellfolder::cida(paths) {
        entries.push((ClipFormat::Named(SHELL_IDLIST.into()), cida));
    }
    entries
}
