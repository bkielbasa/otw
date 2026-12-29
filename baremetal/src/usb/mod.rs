//! USB: host controller drivers (xHCI), the core that finds what is
//! plugged in (and unplugged), and class drivers for what it finds (HID:
//! keyboards, mice, tablets; hubs, whose ports the core sets devices up
//! on as on the controller's own; mass storage: sticks and disks, which
//! are disks of the kernel's like NVMe and SATA ones). A class driver sees
//! a device only through `class::Control` and `class::Function`, so others
//! are modules of their own added to `DRIVERS`.
//!
//! What does not touch the hardware (descriptors, TRBs and rings, xHCI's
//! contexts and registers, HID) is pure and tested on the host:
//! tests/baremetal_usb.rs.
//!
//! Input goes to the desktop the way PS/2's does (`crate::io::Input`): set
//! 1 scan codes, pointer moves and buttons.

pub mod class;
pub mod context;
pub mod descriptor;
pub mod disk;
pub mod hid;
pub mod hub;
pub mod irq;
pub mod storage;
mod takeback;
pub mod trb;
pub mod uas;
mod xhci;

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::io::Input;
use crate::sync::SpinLock;
use crate::{log, pci, sched};
use class::InputEvent;

/// The class drivers, offered each interface of a new device in turn.
pub const DRIVERS: &[class::Probe] = &[hid::probe, hub::probe, disk::probe, crate::bluetooth::probe];

/// Counts work that arrived for the controllers' tasks from other tasks
/// (a read from a USB disk): they wait on it between their rounds.
static WORK: AtomicU32 = AtomicU32::new(0);
/// Whether programs' files can be read (drive C: is mounted, or there is
/// none): a class driver that keeps files (Bluetooth's keys and firmware)
/// starts then, not while the kernel still looks for its disks.
static FILES_READY: AtomicBool = AtomicBool::new(false);

/// Work arrived for a controller's task: it looks now, not at its next
/// round.
pub(crate) fn work_arrived() {
    WORK.fetch_add(1, Ordering::SeqCst);
    sched::wake(&WORK, true);
    irq::wake(false);
}

/// What `wait_for_work` compares with: read before a round.
fn work_seen() -> u32 {
    WORK.load(Ordering::SeqCst)
}

/// Wait `us` microseconds, or less when work arrived since `seen`.
fn wait_for_work(seen: u32, us: u64) {
    sched::wait_on(&WORK, seen, us);
}

/// Drive C: is there (or there is none): files can be read.
pub fn set_files_ready() {
    FILES_READY.store(true, Ordering::SeqCst);
}

pub fn files_ready() -> bool {
    FILES_READY.load(Ordering::SeqCst)
}

/// Input from USB devices, for the desktop (`poll_input`).
static INPUT: SpinLock<VecDeque<Input>> = SpinLock::new(VecDeque::new());

/// Start a task for each USB host controller this kernel drives; returns
/// how many.
pub fn start(devices: &[pci::Device]) -> usize {
    let mut started = 0;
    for device in devices.iter().filter(|d| d.class == 0x0C && d.subclass == 0x03) {
        let at = alloc::format!("{:02x}:{:02x}.{}", device.bus, device.slot, device.function);
        match device.interface {
            0x30 => {
                let device = *device;
                sched::spawn(move || {
                    let _tag = crate::profile::on().then(|| sched::tagged(crate::profile::tag("[usb]")));
                    if let Some(controller) = xhci::Xhci::new(&device) {
                        controller.run();
                    }
                });
                started += 1;
            }
            0x00 | 0x10 | 0x20 => {
                let kind = match device.interface {
                    0x00 => "UHCI",
                    0x10 => "OHCI",
                    _ => "EHCI",
                };
                log!("OTW kernel: USB: {kind} controller at {at} ({:04x}:{:04x}): not driven yet", device.vendor, device.device);
            }
            _ => {}
        }
    }
    started
}

/// Once the kernel has stopped: `work` with requests to the device at
/// `place`, its controller driven by the stopping CPU (#1188). Refused
/// when the controller's task is in the middle of a round (it may have a
/// transfer under way; its CPU halted or it is the one stopping).
pub fn stopped(place: class::DevicePlace, work: impl FnOnce(&mut dyn class::Control) -> Result<(), &'static str>) -> Result<(), &'static str> {
    xhci::stopped(place, work)
}

/// Hand what devices reported to the desktop.
pub fn push(events: &mut Vec<InputEvent>) {
    if events.is_empty() {
        return;
    }
    let mut queue = INPUT.lock();
    for event in events.drain(..) {
        // The desktop takes input every millisecond; this many waiting
        // means it is stuck, and old input is the least useful.
        if queue.len() >= 4096 {
            queue.pop_front();
            crate::latency::DROPPED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        queue.push_back(match event {
            InputEvent::Scan(code) => Input::Key(code),
            InputEvent::Relative { dx, dy, wheel, pan, buttons } => Input::Pointer { dx, dy, wheel, pan, buttons },
            InputEvent::Absolute { x, y, wheel, pan, buttons } => Input::Tablet { x, y, wheel, pan, buttons },
        });
    }
    drop(queue);
    // The desktop takes it now, not at its next timer tick (#2272).
    crate::desktop::wakeup::input(false);
}

/// The next input from a USB device, if any.
pub fn poll_input() -> Option<Input> {
    INPUT.lock().pop_front()
}
