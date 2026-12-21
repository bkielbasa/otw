//! Bluetooth: a USB adapter (class E0/01/01: commands over the control
//! endpoint, events on the interrupt one, ACL data on the bulk ones)
//! driven by the host in `host`, which pairs with keyboards and mice and
//! turns their reports into the same input as USB and PS/2 devices'. The
//! Settings page sees it through `otw_vm::platform::bluetooth`.
//!
//! What does not touch the hardware (HCI, L2CAP, SMP and its crypto, SDP,
//! GATT, HID, the key store, firmware files, the host) is pure and tested
//! on the host: tests/baremetal_bluetooth.rs.

pub mod crypto;
pub mod firmware;
pub mod gatt;
pub mod hci;
pub mod hidp;
pub mod host;
pub mod keys;
pub mod l2cap;
pub mod sdp;
pub mod smp;

pub use otw_vm::platform::bluetooth::{Address, DeviceKind, DeviceStatus, Prompt, Request, Status};

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::sync::SpinLock;
use crate::usb::class::{Control, Function, InputEvent, UsbError};
use crate::usb::descriptor::{self, DeviceDescriptor, Endpoint, Interface, Setup};
use crate::{apic, log};
use host::{Host, Output};

/// The wireless controller class, RF subclass, Bluetooth programming
/// interface.
const CLASS: (u8, u8, u8) = (0xE0, 0x01, 0x01);

/// What the Settings page sees, and what it asked for.
static STATUS: SpinLock<Option<Status>> = SpinLock::new(None);
static REQUESTS: SpinLock<VecDeque<Request>> = SpinLock::new(VecDeque::new());
/// An adapter is driven (one at a time).
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The adapter for the library (`System::bluetooth`).
pub struct Kernel;

impl otw_vm::platform::bluetooth::Bluetooth for Kernel {
    fn status(&self) -> Status {
        STATUS.lock().clone().unwrap_or_default()
    }

    fn request(&self, request: Request) {
        let mut requests = REQUESTS.lock();
        if requests.len() < 64 {
            requests.push_back(request);
        }
    }
}

/// Takes the Bluetooth interface of a USB adapter.
pub fn probe(device: &DeviceDescriptor, interface: &Interface) -> Option<Box<dyn Function>> {
    if (interface.class, interface.subclass, interface.protocol) != CLASS || interface.alternate != 0 {
        return None;
    }
    let events = *interface.endpoints.iter().find(|e| e.is_in() && e.transfer_type() == descriptor::INTERRUPT)?;
    let acl_in = *interface.endpoints.iter().find(|e| e.is_in() && e.transfer_type() == descriptor::BULK)?;
    let acl_out = *interface.endpoints.iter().find(|e| !e.is_in() && e.transfer_type() == descriptor::BULK)?;
    if ACTIVE.swap(true, Ordering::AcqRel) {
        log!("OTW kernel: Bluetooth: a second adapter ({:04x}:{:04x}) is left alone", device.vendor, device.product);
        return None;
    }
    Some(Box::new(Adapter {
        events,
        acl_in,
        acl_out,
        vendor: (device.vendor, device.product),
        host: None,
        event_parts: hci::Reassembly::events(),
        acl_parts: hci::Reassembly::acl(),
        last_status: 0,
    }))
}

/// A random number (the processor's, if it has them).
fn random() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        if core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0 {
            let mut value = 0u64;
            // SAFETY: RDRAND is there (CPUID said so).
            for _ in 0..10 {
                if unsafe { core::arch::x86_64::_rdrand64_step(&mut value) } == 1 {
                    return value;
                }
            }
        }
    }
    // Mixed time stamps otherwise.
    let t = crate::arch::rdtsc() ^ apic::now_us().rotate_left(32);
    t.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (t >> 29)
}

struct Adapter {
    events: Endpoint,
    acl_in: Endpoint,
    acl_out: Endpoint,
    vendor: (u16, u16),
    host: Option<Host>,
    event_parts: hci::Reassembly,
    acl_parts: hci::Reassembly,
    last_status: u64,
}

impl Adapter {
    fn run(&mut self, control: &mut dyn Control, input: &mut Vec<InputEvent>) {
        let Some(host) = self.host.as_mut() else { return };
        // Each round may answer what the last sent (firmware, a file).
        for _ in 0..64 {
            let outputs = host.take_output();
            if outputs.is_empty() {
                break;
            }
            for output in outputs {
                match output {
                    Output::Command(command) => {
                        let setup = Setup { request_type: 0x20, request: 0, value: 0, index: 0, length: command.len() as u16 };
                        if let Err(error) = control.control_out(setup, &command) {
                            log!("OTW kernel: Bluetooth: a command did not go ({error:?})");
                        }
                    }
                    Output::Acl(packet) => {
                        if let Err(error) = control.send(self.acl_out.address, &packet) {
                            log!("OTW kernel: Bluetooth: data did not go ({error:?})");
                        }
                    }
                    Output::Firmware(name) => {
                        let path = alloc::format!("{}/{name}", firmware::DIRECTORY);
                        let file = otw_vm::platform::system().read_file(&path);
                        log!("OTW kernel: Bluetooth: firmware {path}: {}", if file.is_some() { "found" } else { "not there" });
                        host.firmware(file);
                    }
                    Output::Save(text) => save(&text),
                    Output::Log(text) => log!("OTW kernel: {text}"),
                }
            }
        }
        host.take_input(input);
    }

    fn publish(&mut self, force: bool) {
        let now = apic::now_us();
        let Some(host) = self.host.as_mut() else { return };
        if host.take_changed() || force || now.saturating_sub(self.last_status) > 250_000 {
            self.last_status = now;
            *STATUS.lock() = Some(host.status());
        }
    }
}

/// The kernel's file system, for the store of paired devices.
struct Disk;

impl keys::Files for Disk {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        otw_vm::platform::system().read_file(path)
    }
    fn write(&self, path: &str, data: &[u8]) -> bool {
        otw_vm::platform::system().write_file(path, data)
    }
    fn exists(&self, path: &str) -> bool {
        otw_vm::platform::system().info(path).is_some()
    }
    fn create_dir(&self, path: &str) -> bool {
        otw_vm::platform::system().create_dir(path)
    }
    fn remove(&self, path: &str) -> bool {
        otw_vm::platform::system().remove(path)
    }
}

/// Keep the store of paired devices.
fn save(text: &str) {
    if !keys::save(&Disk, text) {
        log!("OTW kernel: Bluetooth: the paired devices could not be kept in {}", keys::PATH);
    }
}

impl Function for Adapter {
    fn name(&self) -> &'static str {
        "Bluetooth adapter"
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        vec![self.events, self.acl_in, self.acl_out]
    }

    fn start(&mut self, _control: &mut dyn Control) -> Result<(), UsbError> {
        // The host starts at the first tick with drive C: there (its keys
        // and the adapter's firmware are files): the kernel may still be
        // waiting for the disk it was started from (a USB one, #1180).
        self.host = None;
        Ok(())
    }

    fn report(&mut self, endpoint: u8, data: &[u8], _now_us: u64, input: &mut Vec<InputEvent>) {
        let Some(host) = self.host.as_mut() else { return };
        if endpoint == self.events.address {
            for packet in self.event_parts.push(data) {
                host.event(&packet);
            }
        } else if endpoint == self.acl_in.address {
            for packet in self.acl_parts.push(data) {
                host.acl(&packet);
            }
        }
        host.take_input(input);
    }

    fn tick(&mut self, control: &mut dyn Control, now_us: u64, input: &mut Vec<InputEvent>) {
        if self.host.is_none() && crate::usb::files_ready() {
            let store = keys::load(&Disk);
            self.host = Some(Host::new(self.vendor, store.as_deref(), Box::new(random)));
            REQUESTS.lock().clear();
            self.event_parts.clear();
            self.acl_parts.clear();
        }
        let Some(host) = self.host.as_mut() else { return };
        host.tick(now_us);
        let requests: Vec<Request> = REQUESTS.lock().drain(..).collect();
        for request in requests {
            host.request(request);
        }
        self.run(control, input);
        self.publish(false);
    }

    fn removed(&mut self, input: &mut Vec<InputEvent>) {
        if let Some(host) = self.host.as_mut() {
            host.removed();
            host.take_input(input);
        }
        *STATUS.lock() = None;
        ACTIVE.store(false, Ordering::Release);
        log!("OTW kernel: Bluetooth: the adapter is gone");
    }
}
