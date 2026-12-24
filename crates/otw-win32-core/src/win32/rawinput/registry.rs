//! Who gets raw input: every process's RegisterRawInputDevices, kept for
//! the whole desktop (as Windows' raw input thread keeps them), and the
//! records made for each process that it has not taken yet.
//!
//! A record goes, as Windows sends it (`raw1612.c`, run 51596692433):
//! to the foreground process if it registered for the device (RIM_INPUT),
//! to a background one registered with RIDEV_INPUTSINK (RIM_INPUTSINK),
//! to one with RIDEV_EXINPUTSINK only when the foreground process did not
//! register for it; a background process without either gets nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicUsize, Ordering};

use super::record::{Data, Record};
use super::{RIDEV_EXCLUDE_MASK, RIDEV_EXINPUTSINK, RIDEV_INPUTSINK, RIDEV_NOLEGACY, RIDEV_PAGEONLY};

/// One RAWINPUTDEVICE a process registered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registration {
    pub pid: u32,
    pub page: u16,
    pub usage: u16,
    pub flags: u32,
    pub hwnd: u32,
}

#[derive(Debug, Default)]
struct Registry {
    registrations: Vec<Registration>,
    /// Records for a process: (pid, its registration's window, record).
    mail: Vec<(u32, u32, Record)>,
}

static REGISTRY: std::sync::Mutex<Registry> = std::sync::Mutex::new(Registry { registrations: Vec::new(), mail: Vec::new() });
/// Registrations and records waiting: a look without the lock.
static REGISTERED: AtomicUsize = AtomicUsize::new(0);
static MAIL: AtomicUsize = AtomicUsize::new(0);

// Unit tests run side by side: each thread its own desktop.
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_REGISTRY: std::cell::RefCell<Registry> = std::cell::RefCell::new(Registry::default());
}

fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_REGISTRY.with(|r| f(&mut r.borrow_mut()));
    }
    let mut registry = REGISTRY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = f(&mut registry);
    REGISTERED.store(registry.registrations.len(), Ordering::Release);
    MAIL.store(registry.mail.len(), Ordering::Release);
    result
}

/// A unit test's registrations start empty (tests may share a thread).
#[cfg(test)]
pub fn reset_for_test() {
    TEST_REGISTRY.with(|r| *r.borrow_mut() = Registry::default());
}

/// Whether any process registered for raw input (the input path's one
/// look when none did).
pub fn any() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return with(|r| !r.registrations.is_empty());
    }
    REGISTERED.load(Ordering::Acquire) != 0
}

fn mail_waiting() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return with(|r| !r.mail.is_empty());
    }
    MAIL.load(Ordering::Acquire) != 0
}

/// `pid`'s registrations, by page and usage (Windows lists the mouse's
/// before the keyboard's whichever came first).
pub fn registered(pid: u32) -> Vec<Registration> {
    if !any() {
        return Vec::new();
    }
    let mut regs: Vec<Registration> = with(|r| r.registrations.iter().filter(|g| g.pid == pid).copied().collect());
    regs.sort_by_key(|g| (g.page, g.usage));
    regs
}

/// Set (or with RIDEV_REMOVE, take back) one registration of `pid`'s:
/// a usage registered again has the new flags and window.
pub fn set(registration: Registration, remove: bool) {
    with(|r| {
        let same = |g: &Registration| g.pid == registration.pid && g.page == registration.page && g.usage == registration.usage;
        match r.registrations.iter().position(same) {
            Some(at) if remove => {
                r.registrations.remove(at);
            }
            Some(at) => r.registrations[at] = registration,
            None if remove => {}
            None => r.registrations.push(registration),
        }
    });
}

/// A process ended: its registrations and records go.
pub fn process_ended(pid: u32) {
    if !any() && !mail_waiting() {
        return;
    }
    with(|r| {
        r.registrations.retain(|g| g.pid != pid);
        r.mail.retain(|m| m.0 != pid);
    });
}

/// The registration of `regs` (one process's) a generic-desktop device of
/// `usage` (2 the mouse, 6 the keyboard) goes to: its own usage's, else
/// the page's (RIDEV_PAGEONLY) unless the usage is excluded.
fn matching(regs: &[Registration], pid: u32, usage: u16) -> Option<Registration> {
    let of = |usage: u16| regs.iter().find(|g| g.pid == pid && g.page == 1 && g.usage == usage).copied();
    match of(usage) {
        Some(g) if g.flags & RIDEV_EXCLUDE_MASK == super::RIDEV_EXCLUDE => None,
        Some(g) => Some(g),
        None => of(0).filter(|g| g.flags & RIDEV_EXCLUDE_MASK == RIDEV_PAGEONLY),
    }
}

/// The usage a record's device is of.
fn usage_of(record: &Record) -> u16 {
    match record.data {
        Data::Mouse { .. } => 2,
        Data::Keyboard { .. } => 6,
    }
}

/// Whether `pid` registered the mouse (`usage` 2) or the keyboard (6)
/// with RIDEV_NOLEGACY: then it gets no mouse (key) messages of them.
pub fn no_legacy(pid: u32, usage: u16) -> bool {
    any() && with(|r| matching(&r.registrations, pid, usage).is_some_and(|g| g.flags & RIDEV_EXCLUDE_MASK == RIDEV_NOLEGACY))
}

/// Who `record` goes to with the foreground process `foreground`: each
/// process's (pid, window, wParam).
pub fn recipients(regs: &[Registration], foreground: u32, record: &Record) -> Vec<(u32, u32, u32)> {
    let usage = usage_of(record);
    let foreground_has = matching(regs, foreground, usage).is_some();
    let mut pids: Vec<u32> = regs.iter().map(|g| g.pid).collect();
    pids.sort_unstable();
    pids.dedup();
    pids.into_iter()
        .filter_map(|pid| {
            let g = matching(regs, pid, usage)?;
            let wparam = if pid == foreground {
                super::RIM_INPUT
            } else if g.flags & RIDEV_INPUTSINK != 0 || (g.flags & RIDEV_EXINPUTSINK != 0 && !foreground_has) {
                super::RIM_INPUTSINK
            } else {
                return None;
            };
            Some((pid, g.hwnd, wparam))
        })
        .collect()
}

/// A record made by `producer` (SendInput's process, or 0: the desktop's
/// devices) goes to whoever registered for its device. The foreground
/// process is the kernel's (none known: the producer's).
pub fn deliver(producer: u32, record: Record) {
    if !any() {
        return;
    }
    let foreground = match crate::win32::foreground::current().pid {
        0 => producer,
        pid => pid,
    };
    let woken = with(|r| {
        let to = recipients(&r.registrations, foreground, &record);
        for &(pid, hwnd, wparam) in &to {
            r.mail.push((pid, hwnd, Record { wparam, ..record }));
        }
        to
    });
    for (pid, ..) in woken {
        crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_MESSAGES);
    }
}

/// The records waiting for `pid`, with the window each is for.
pub fn take_mail(pid: u32) -> Vec<(u32, Record)> {
    if !mail_waiting() {
        return Vec::new();
    }
    with(|r| {
        let mut taken = Vec::new();
        r.mail.retain(|&(to, hwnd, record)| {
            if to == pid {
                taken.push((hwnd, record));
                false
            } else {
                true
            }
        });
        taken
    })
}
