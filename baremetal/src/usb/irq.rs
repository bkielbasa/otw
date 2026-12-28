//! The USB controllers' interrupt (#2272): a controller with an event (a
//! mouse's or keyboard's report, a disk's read) signals a message (MSI,
//! else MSI-X) to the first CPU, whose handler wakes the controllers'
//! tasks. They looked at their event rings on the timer tick only, every
//! millisecond or two, before the desktop heard of a report. The
//! millisecond stays as the longest a task sleeps: a controller without
//! message interrupts, an architecture without the setup (aarch64) or an
//! interrupt lost costs what every report cost before.
//!
//! The handler touches no register of the controller's: with message
//! interrupts it clears its own pending bit, and the task clears the
//! event handler's busy bit as it takes the events (`Xhci::next_event`),
//! after which the next event interrupts again.

use crate::desktop::wakeup;
use crate::sched::Waker;

/// The vector the controllers' message names, one for all of them
/// (x86_64: one with a stub no other device uses).
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub const VECTOR: u8 = 49;

/// The tasks of the first controllers, by their number
/// (`Xhci::run`); one past them sleeps on `usb::WORK` alone.
static TASKS: [Waker; super::xhci::STOP_CONTROLLERS] = [const { Waker::new() }; super::xhci::STOP_CONTROLLERS];

/// Have `device`, a controller, signal its events as messages: whether it
/// does (its own interrupt enables are the driver's), or why not.
#[cfg(target_arch = "x86_64")]
pub fn enable(device: &crate::pci::Device) -> Result<(), &'static str> {
    let apic = crate::apic::apic_id_of(0).ok_or("the first CPU's APIC id is not known")?;
    let message = crate::msi::message(apic, VECTOR).ok_or("the first CPU's APIC id needs interrupt remapping")?;
    device.enable_msi(message).map(|_| ())
}

#[cfg(not(target_arch = "x86_64"))]
pub fn enable(_device: &crate::pci::Device) -> Result<(), &'static str> {
    Err("no message-signalled interrupts set up on this architecture")
}

/// The handler (x86_64's `interrupt`, for `VECTOR`): no locks.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub fn interrupt() {
    wake(true);
}

/// Every controller's task looks now: one of them has an event, or work
/// from another task.
pub fn wake(in_interrupt: bool) {
    wakeup::wake(&TASKS, in_interrupt);
}

/// The task of controller `index` sleeps `us` microseconds, or until it
/// is woken; false when it is past the ones with a waker (it did not
/// sleep).
pub fn sleep(index: usize, us: u64) -> bool {
    let Some(task) = TASKS.get(index) else { return false };
    task.sleep(us);
    true
}
