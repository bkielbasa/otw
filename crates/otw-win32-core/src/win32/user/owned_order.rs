//! The place of an owner and its owned windows in the Z order (#2984).
//!
//! Windows moves them as one group: the outermost owner's every owned
//! window, and theirs, stays above its owner wherever one of them is put.
//! Measured on Windows Server 2022 and 2025 (runs 52678432562 and
//! 52678638738, `scripts/windows-oracle/ownerz2984.c`):
//!
//! * the group goes together, each window's owned above it and siblings in
//!   the order they had;
//! * the branch of the window moved goes first (highest) when it goes up,
//!   last when it goes down or under one of the group;
//! * `SWP_NOOWNERZORDER` moves the window alone;
//! * setting an owner (`GWLP_HWNDPARENT`) moves nothing.
//!
//! VLC's first-run box, owned by the main window, went under it for good
//! when Qt raised the main window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The longest chain of owners followed: a program can make a ring of them.
const DEPTH: usize = 64;

/// `hwnd` and its owners among the top-level `windows`, `hwnd` first.
fn owners(windows: &[GuestWindow], hwnd: u32) -> Vec<u32> {
    let mut chain = vec![hwnd];
    while chain.len() < DEPTH {
        let last = chain[chain.len() - 1];
        let Some(owner) = windows.iter().find(|w| w.hwnd == last).map(|w| w.owner) else { break };
        if owner == 0 || chain.contains(&owner) || !windows.iter().any(|w| w.hwnd == owner && w.style & WS_CHILD == 0) {
            break;
        }
        chain.push(owner);
    }
    chain
}

/// `of`'s owned windows and theirs, then `of`, the highest first. `path`
/// is the moved window and its owners: their branch goes first with
/// `up`, last without.
fn branch(windows: &[GuestWindow], of: u32, path: &[u32], up: bool, into: &mut Vec<u32>, depth: usize) {
    if depth >= DEPTH || into.contains(&of) {
        return;
    }
    // (`windows` is from the bottom: the highest sibling first.)
    let mut owned: Vec<u32> = windows.iter().rev().filter(|w| w.owner == of && w.hwnd != of && w.style & WS_CHILD == 0).map(|w| w.hwnd).collect();
    owned.sort_by_key(|hwnd| if path.contains(hwnd) { if up { 0 } else { 2 } } else { 1 });
    for hwnd in owned {
        branch(windows, hwnd, path, up, into, depth + 1);
    }
    into.push(of);
}

/// The group the top-level window `hwnd` moves with, the highest first.
pub(super) fn group(windows: &[GuestWindow], hwnd: u32, up: bool) -> Vec<u32> {
    let path = owners(windows, hwnd);
    let mut group = Vec::new();
    branch(windows, path[path.len() - 1], &path, up, &mut group, 0);
    group
}

/// Takes the windows of `group` (the highest first) out of `windows` (the
/// lowest first), and gives them in the order they go back in.
pub(super) fn take(windows: &mut Vec<GuestWindow>, group: &[u32]) -> Vec<GuestWindow> {
    group
        .iter()
        .rev()
        .filter_map(|&hwnd| {
            let at = windows.iter().position(|w| w.hwnd == hwnd)?;
            Some(windows.remove(at))
        })
        .collect()
}
