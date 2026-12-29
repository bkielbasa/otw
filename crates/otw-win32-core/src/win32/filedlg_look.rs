//! Look in of an Explorer-style file dialog (#2408), as measured on
//! Windows Server 2025 and 2022 at 96 DPI
//! (`scripts/windows-oracle/filedlg2408.c`, groups lookin and more, kept
//! in `testdata/filedlg2408-windows.txt`):
//!
//! * Look in is the shell's hierarchy as far as the dialog has walked it:
//!   it comes up with Recent Items and the Desktop, and under the Desktop
//!   the chain down to the folder shown (This PC, the drive, each folder).
//!   Windows draws each level 10 pixels further right (the dialog was
//!   asked to draw each item into a bitmap: 3, 13, 23, 33 ...).
//! * A place or folder the dialog shows later is added with what leads
//!   to it, each new one as the first under the one above it: Home,
//!   Libraries and Network beside This PC under the Desktop, another
//!   folder's chain under its drive before the ones that were there.
//!   Nothing is taken out again. Only the drives walked through are
//!   listed (the others are in This PC).
//!
//! * The user's Documents shown by its path is not reached through the
//!   drive: it is a row under the Desktop itself (the folders in it
//!   under that row), and Up from it goes to the Desktop (#2428). An item
//!   dialog's was not measured, and walks the path as for any folder.
//!
//! OTW's combo box shows text alone, so a level is three spaces. What
//! Windows does and OTW not: Recent Items leads to the shell's folder of
//! links there, here to the user's Recent folder when there is one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// One row of Look in: the name shown, where it leads (a folder's path
/// or a place), and how deep it is under the Desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub target: String,
    pub depth: usize,
}

/// Look in's rows of the dialogs up, by dialog.
#[derive(Debug, Default)]
struct Looks(std::collections::HashMap<u32, Vec<Node>>);

fn same(a: &str, b: &str) -> bool {
    let trimmed = |path: &str| path.trim_end_matches('\\').to_lowercase();
    trimmed(a) == trimmed(b)
}

/// The user's Documents as `dialog` has it apart from the drive it is on
/// (None for an item dialog, or a user without the folder).
pub(super) fn documents(ctx: &ApiContext, dialog: u32) -> Option<String> {
    with_state(ctx, dialog, |s| !s.item).filter(|&explorer| explorer)?;
    shell::known(ctx, 0x05)
}

/// The names that lead from `documents` down to `folder` (none: it is
/// that folder), without case; None: it is not in it. (A drive's root
/// given as Documents holds nothing apart from the drive.)
pub(super) fn beneath<'a>(folder: &'a str, documents: &str) -> Option<Vec<&'a str>> {
    let mut parts = folder.split('\\').filter(|part| !part.is_empty());
    let mut held = 0;
    for part in documents.split('\\').filter(|part| !part.is_empty()) {
        if parts.next()?.to_lowercase() != part.to_lowercase() {
            return None;
        }
        held += 1;
    }
    (held > 1).then(|| parts.collect())
}

/// Where Up goes from `folder`: the Desktop from `documents` itself,
/// else `shell::above`.
pub(super) fn above(folder: &str, documents: Option<&str>) -> Option<String> {
    match documents.and_then(|documents| beneath(folder, documents)) {
        Some(rest) if rest.is_empty() => Some(shell::DESKTOP.to_string()),
        _ => shell::above(folder),
    }
}

/// What leads to `folder` from the Desktop down, itself last: a place
/// under the Desktop; `documents` and what is in it under the Desktop;
/// another folder of the disk under This PC and its drive.
pub fn chain(folder: &str, documents: Option<&str>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut push = |name: &str, target: &str| {
        let depth = nodes.len();
        nodes.push(Node { name: name.to_string(), target: target.to_string(), depth });
    };
    push("Desktop", shell::DESKTOP);
    if folder == shell::DESKTOP {
        return nodes;
    }
    if let Some(name) = shell::name(folder) {
        push(name, folder);
        return nodes;
    }
    if let Some((documents, rest)) = documents.and_then(|documents| Some((documents, beneath(folder, documents)?))) {
        // (By the shell's name, whatever the folder is called.)
        push("Documents", documents);
        let mut path = documents.trim_end_matches('\\').to_string();
        for part in rest {
            path = format!("{path}\\{part}");
            push(part, &path);
        }
        return nodes;
    }
    let trimmed = folder.trim_end_matches('\\');
    let mut parts = trimmed.split('\\').filter(|part| !part.is_empty());
    let drive = parts.next().filter(|part| part.len() == 2 && part.ends_with(':'));
    let Some(drive) = drive else {
        // (No drive's: a share's path, shown whole.)
        push(folder, folder);
        return nodes;
    };
    push("This PC", shell::THIS_PC);
    let mut path = drive.to_ascii_uppercase();
    let root = format!("{path}\\");
    push(&crate::win32::shellfolder::parsing_name(&root), &root);
    for part in parts {
        path = format!("{path}\\{part}");
        push(part, &path);
    }
    nodes
}

/// Add `chain` to `rows`, each node that is not there yet as the first
/// under the one above it: the row of its last node.
pub fn add(rows: &mut Vec<Node>, chain: Vec<Node>) -> usize {
    let mut above: Option<usize> = None;
    for node in chain {
        let found = match above {
            None => rows.iter().position(|row| row.depth == 0 && same(&row.target, &node.target)),
            Some(parent) => {
                let under = rows.iter().enumerate().skip(parent + 1).take_while(|(_, row)| row.depth > rows[parent].depth);
                under.filter(|(_, row)| row.depth == node.depth).find(|(_, row)| same(&row.target, &node.target)).map(|(index, _)| index)
            }
        };
        above = Some(found.unwrap_or_else(|| {
            let index = above.map_or(rows.len(), |parent| parent + 1);
            rows.insert(index, node);
            index
        }));
    }
    above.unwrap_or(0)
}

/// Look in as a dialog comes up: Recent Items (the user's Recent folder,
/// when there is one); the Desktop comes with the first folder's chain.
fn first(ctx: &ApiContext) -> Vec<Node> {
    shell::known(ctx, 0x08).map(|recent| Node { name: "Recent Items".to_string(), target: recent, depth: 0 }).into_iter().collect()
}

/// Look in for `dialog` now that it shows `folder`: its rows as (the
/// text shown, where it leads), and which is the folder.
pub(super) fn entries(ctx: &ApiContext, dialog: u32, folder: &str) -> (Vec<(String, String)>, usize) {
    let kept = ctx.shared.borrow_mut().gui.ext.get_mut::<Looks>().0.remove(&dialog);
    let mut rows = kept.unwrap_or_else(|| first(ctx));
    let current = add(&mut rows, chain(folder, documents(ctx, dialog).as_deref()));
    let shown = rows.iter().map(|row| (format!("{}{}", "   ".repeat(row.depth), row.name), row.target.clone())).collect();
    ctx.shared.borrow_mut().gui.ext.get_mut::<Looks>().0.insert(dialog, rows);
    (shown, current)
}

/// The dialog's rows as they are (its name, its depth).
#[cfg(test)]
pub(super) fn rows(ctx: &ApiContext, dialog: u32) -> Vec<(String, usize)> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Looks>().0.get(&dialog).map(|rows| rows.iter().map(|row| (row.name.clone(), row.depth)).collect()).unwrap_or_default()
}

/// The dialog is gone.
pub(super) fn forget(ctx: &ApiContext, dialog: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Looks>().0.remove(&dialog);
}

/// The drives an old-style template's dialog lists: those that are
/// there, and `folder`'s own.
pub(super) fn drives(ctx: &ApiContext, folder: &str) -> Vec<char> {
    let own = folder.chars().next().map(|c| c.to_ascii_uppercase());
    ('A'..='Z').filter(|&letter| Some(letter) == own || is_folder(ctx, &format!("{letter}:\\"))).collect()
}

#[cfg(test)]
#[path = "filedlg_look_in_tests.rs"]
mod tests;
