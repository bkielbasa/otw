//! Notepad's undo and redo: each change of the text as what went and what
//! came at one place, found by comparing the text before and after (the
//! Edit control has no undo of its own to ask).
//!
//! Characters typed one after another are one step until a space or a
//! line break starts the next, so Undo takes back a word, not a letter;
//! so are characters deleted one after another.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// One change: at `at`, `removed` went and `inserted` came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub at: usize,
    pub removed: Vec<u16>,
    pub inserted: Vec<u16>,
}

/// The change that makes `new` of `old`: what differs between their
/// common start and common end. None when they are the same.
pub fn diff(old: &[u16], new: &[u16]) -> Option<Change> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if prefix == old.len() && prefix == new.len() {
        return None;
    }
    let room = old.len().min(new.len()) - prefix;
    let suffix = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
    Some(Change { at: prefix, removed: old[prefix..old.len() - suffix].to_vec(), inserted: new[prefix..new.len() - suffix].to_vec() })
}

/// How many steps are kept.
const LIMIT: usize = 2000;

fn is_break(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09 | 0x0A | 0x0D)
}

/// The steps that can be undone and redone, and which of them the saved
/// file is at.
#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// How many undo steps the text had when it was saved or opened; None
    /// when that state cannot be reached any more.
    saved: Option<usize>,
    /// The last step may still grow (typing goes on).
    open: bool,
}

impl History {
    /// A history for a text just opened or made: nothing to undo, and it
    /// is as saved.
    pub fn new() -> Self {
        History { saved: Some(0), ..History::default() }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The text is as the file has it.
    pub fn at_saved(&self) -> bool {
        self.saved == Some(self.undo.len())
    }

    /// The text was just written to its file.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
        self.open = false;
    }

    /// The next change starts a step of its own.
    pub fn close_step(&mut self) {
        self.open = false;
    }

    /// The user changed the text by `change`: a new step, or more of the
    /// last one. What was undone can be redone no more.
    pub fn record(&mut self, change: Change) {
        if !self.redo.is_empty() {
            self.redo.clear();
            // (The saved state was among the undone steps.)
            if self.saved.is_some_and(|saved| saved > self.undo.len()) {
                self.saved = None;
            }
        }
        let joined = self.open && self.saved != Some(self.undo.len()) && self.undo.last_mut().is_some_and(|last| join(last, &change));
        if !joined {
            self.undo.push(change);
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
                self.saved = self.saved.and_then(|saved| saved.checked_sub(1));
            }
        }
        self.open = true;
    }

    /// Take back the last step: the change to make to the text (its
    /// opposite), or None when there is none.
    pub fn undo(&mut self) -> Option<Change> {
        let change = self.undo.pop()?;
        self.open = false;
        let back = Change { at: change.at, removed: change.inserted.clone(), inserted: change.removed.clone() };
        self.redo.push(change);
        Some(back)
    }

    /// Make the last step taken back again.
    pub fn redo(&mut self) -> Option<Change> {
        let change = self.redo.pop()?;
        self.open = false;
        self.undo.push(change.clone());
        Some(change)
    }
}

/// Make `next` part of `last` when it goes on where `last` stopped: one
/// more character typed after it (not the first of a new word), or one
/// more deleted before or after it.
fn join(last: &mut Change, next: &Change) -> bool {
    let typed = last.removed.is_empty() && next.removed.is_empty() && next.inserted.len() == 1;
    if typed && next.at == last.at + last.inserted.len() {
        let (unit, before) = (next.inserted[0], *last.inserted.last().unwrap_or(&0));
        if matches!(unit, 0x0A | 0x0D) || matches!(before, 0x0A | 0x0D) || (is_break(before) && !is_break(unit)) {
            return false;
        }
        last.inserted.push(unit);
        return true;
    }
    let deleted = last.inserted.is_empty() && next.inserted.is_empty() && next.removed.len() == 1;
    if deleted && next.at + 1 == last.at {
        // Backspace.
        last.removed.insert(0, next.removed[0]);
        last.at = next.at;
        return true;
    }
    if deleted && next.at == last.at {
        // Delete.
        last.removed.push(next.removed[0]);
        return true;
    }
    false
}

/// `units` after `change`.
pub fn apply(units: &mut Vec<u16>, change: &Change) {
    let at = change.at.min(units.len());
    let end = (at + change.removed.len()).min(units.len());
    units.splice(at..end, change.inserted.iter().copied());
}
