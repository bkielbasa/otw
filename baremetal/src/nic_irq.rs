//! The network card's interrupt (#1768): the card signals a message
//! (MSI, else MSI-X) to the first CPU's local APIC, whose handler masks
//! and acknowledges the card (the driver's `ack`) and wakes the network
//! task; the task drains the ring, lets the card interrupt again
//! (`Nic::interrupts_on`) and sleeps until the next interrupt. While
//! frames come it still looks every millisecond, and with none at most
//! every 10 ms: a lost interrupt costs that much, never the network. A
//! card without MSI, an architecture without the setup (aarch64), or
//! interrupts that never come leave it polled every millisecond, as
//! before. Settings' About page says which (`describe`).
//!
//! The wake/sleep decisions and the capability handling are in `msi`,
//! tested on the host.

use alloc::string::String;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::msi::Wakeup;
use crate::nic::Registers;

/// The vector the card's message names (x86_64: one with a stub no
/// other device uses).
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub const VECTOR: u8 = 48;

/// Masks the card's interrupts and clears their causes, from the
/// handler: the cause bits found.
pub type Ack = fn(Registers) -> u32;

static WAKER: crate::sched::Waker = crate::sched::Waker::new();
static TAKEN: AtomicU64 = AtomicU64::new(0);
/// Cause bits the handler found, for the driver's counters.
static SEEN: AtomicU32 = AtomicU32::new(0);
static REGS: AtomicU64 = AtomicU64::new(0);
/// The driver's `Ack` (0: none set up).
static ACK: AtomicUsize = AtomicUsize::new(0);
static MODE: crate::sync::SpinLock<Wakeup> = crate::sync::SpinLock::new(Wakeup::Polled("no card set up"));

/// Set the card's interrupt up (`how`: its registers and the driver's
/// `Ack`, or why it has none): whether interrupts are on; the driver
/// unmasks its card's then.
pub fn setup(device: &crate::pci::Device, how: Result<(Registers, Ack), &'static str>) -> bool {
    let wakeup = match how {
        Ok((regs, ack)) => enable(device, regs, ack),
        Err(why) => Wakeup::Polled(why),
    };
    let on = matches!(wakeup, Wakeup::Interrupts { .. });
    crate::nic::note(alloc::format!("network card {}", wakeup.describe(0)), 0);
    *MODE.lock() = wakeup;
    on
}

#[cfg(target_arch = "x86_64")]
fn enable(device: &crate::pci::Device, regs: Registers, ack: Ack) -> Wakeup {
    if ACK.load(Ordering::SeqCst) != 0 {
        return Wakeup::Polled("another card has the interrupt");
    }
    let Some(apic) = crate::apic::apic_id_of(0) else {
        return Wakeup::Polled("the first CPU's APIC id is not known");
    };
    let Some(message) = crate::msi::message(apic, VECTOR) else {
        return Wakeup::Polled("the first CPU's APIC id needs interrupt remapping");
    };
    // The handler can run as soon as the capability is on.
    REGS.store(regs.0, Ordering::SeqCst);
    ACK.store(ack as *const () as usize, Ordering::SeqCst);
    match device.enable_msi(message) {
        Ok(msix) => Wakeup::Interrupts { vector: VECTOR, msix, cpu_apic: apic },
        Err(why) => {
            ACK.store(0, Ordering::SeqCst);
            Wakeup::Polled(why)
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn enable(_device: &crate::pci::Device, _regs: Registers, _ack: Ack) -> Wakeup {
    Wakeup::Polled("no message-signalled interrupts set up on this architecture")
}

/// The handler (x86_64's `interrupt`, for `VECTOR`): no locks.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub fn interrupt() {
    TAKEN.fetch_add(1, Ordering::Relaxed);
    let ack = ACK.load(Ordering::SeqCst);
    if ack != 0 {
        // SAFETY: `ACK` only ever holds an `Ack` (`enable`).
        let ack: Ack = unsafe { core::mem::transmute::<usize, Ack>(ack) };
        SEEN.fetch_or(ack(Registers(REGS.load(Ordering::SeqCst))), Ordering::Relaxed);
    }
    WAKER.wake();
}

/// The cause bits the handler found since the last look.
pub fn take_seen() -> u32 {
    SEEN.swap(0, Ordering::Relaxed)
}

/// The network task, after a poll (`busy`: it found frames; `busy_polls`:
/// how many polls have): sleep until the card's interrupt or the time
/// the mode allows.
pub fn sleep_after_poll(busy: bool, busy_polls: u64) {
    static FIRST_SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    let taken = TAKEN.load(Ordering::Relaxed);
    if taken > 0 && !FIRST_SAID.swap(true, Ordering::Relaxed) {
        crate::nic::note(alloc::format!("network card: its first interrupt came ({busy_polls} polls with frames so far)"), 0);
    }
    let wait = {
        let mut mode = MODE.lock();
        if mode.check(busy_polls, taken) {
            let line = mode.describe(0);
            drop(mode);
            crate::nic::note(alloc::format!("network card {line}"), 0);
            crate::msi::POLL_US
        } else {
            mode.wait_us(busy)
        }
    };
    WAKER.sleep(wait);
}

/// The About page's line: which mode, and the interrupts taken.
pub fn describe() -> String {
    MODE.lock().describe(TAKEN.load(Ordering::Relaxed))
}
