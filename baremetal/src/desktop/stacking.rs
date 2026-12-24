//! The programs' order on the desktop is the kernel's desktop Z order
//! (`otw_vm::win32::zorder`, #1846): the kernel brings a program to the
//! front when it gets the foreground (the user clicked it, picked it on
//! the taskbar, a program gave it) or brings a window to the top, and the
//! desktop stacks the programs it draws and routes the pointer to in that
//! order. Topmost windows are drawn above every program's other windows,
//! and the pointer goes to them first, as `zorder::order` has them.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use super::{look_state, on_screen, Kept, Look, Running, RUNNING};

/// The kernel's count of changes of the programs' order the desktop last
/// followed.
static FOLLOWED: AtomicU64 = AtomicU64::new(0);

/// The programs (back to front) put in the kernel's order; one it does
/// not know yet goes under the others.
pub(super) fn follow(list: &mut [Running]) {
    let (programs, changes) = otw_vm::win32::kobj::with(|k| (k.stack.programs().to_vec(), k.stack.changes));
    FOLLOWED.store(changes, Ordering::Release);
    list.sort_by_key(|r| programs.iter().position(|&p| p == r.pid).map_or(0, |at| at + 1));
}

/// The programs follow the kernel's order if it changed since: whether
/// it did (the screen is drawn again).
pub(super) fn follow_if_changed() -> bool {
    let changes = otw_vm::win32::kobj::with(|k| k.stack.changes);
    if changes == FOLLOWED.load(Ordering::Acquire) {
        return false;
    }
    follow(&mut RUNNING.lock().unwrap().0);
    true
}

/// Which program (of `list`, back to front) has the window on top at
/// (x, y): one of a higher band (`zorder::band`: topmost over the rest,
/// the rest over those put at the bottom) over any other, else the front
/// one's. A
/// program whose lock is busy is found by its windows as the last frame
/// showed them (#563).
pub(super) fn program_at(list: &[Running], kept: &alloc::collections::BTreeMap<u64, Kept>, x: i32, y: i32) -> Option<usize> {
    let hits: Vec<(usize, u8)> = list
        .iter()
        .enumerate()
        .filter(|(_, r)| on_screen(r))
        .filter_map(|(at, r)| match look_state(r, Look::Input) {
            Some(shared) => otw_vm::win32::virtualized::top_level_at(&shared.gui, x, y).map(|hwnd| (at, shared.gui.window(hwnd).map_or(otw_vm::win32::zorder::NORMAL, otw_vm::win32::zorder::band))),
            None => kept.get(&r.id).is_some_and(|k| k.view.contains(x, y)).then_some((at, otw_vm::win32::zorder::NORMAL)),
        })
        .collect();
    let bands: Vec<u8> = hits.iter().map(|&(_, band)| band).collect();
    otw_vm::win32::zorder::on_top(&bands).map(|at| hits[at].0)
}
