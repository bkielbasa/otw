//! What the TCP/IP stack needs of a network card, and finding one: virtio
//! (virtual machines), Intel's gigabit cards (e1000, e1000e, igb) and
//! Realtek's (RTL8169/8168/8111/8125). Polled; the Intel and Realtek
//! cards wake the poll with their interrupt where they can (`nic_irq`).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::pci;

pub trait Nic: Send {
    /// What kind of card, for the log.
    fn name(&self) -> &'static str;
    fn mac(&self) -> [u8; 6];
    /// A frame the card received (Ethernet, without its checksum).
    fn receive(&mut self) -> Option<Vec<u8>>;
    /// Room to send a frame.
    fn can_send(&mut self) -> bool;
    /// Send an Ethernet frame (the card adds the checksum). Dropped when
    /// there is no room.
    fn send(&mut self, frame: &[u8]);
    /// Whether a cable is in and the link negotiated.
    fn link_up(&mut self) -> bool {
        true
    }
    /// Frames received and sent so far.
    fn counters(&self) -> (u64, u64);
    /// What else identifies the card, for Settings' About page (a chip's
    /// version).
    fn detail(&self) -> Option<String> {
        None
    }
    /// The driver's own counters (rings found full, the chip's error and
    /// missed counts), for Settings' About page (#1757).
    fn diagnostics(&mut self) -> Option<String> {
        None
    }
    /// After a poll: let the card interrupt again, if it does (its
    /// handler masked it: `nic_irq`, #1768).
    fn interrupts_on(&mut self) {}
}

/// Where a card is on the PCI bus ("PCI 10ec:8168 at 39:00.1").
pub fn place(device: &pci::Device) -> String {
    alloc::format!("PCI {:04x}:{:04x} at {:02x}:{:02x}.{}", device.vendor, device.device, device.bus, device.slot, device.function)
}

/// The network's lines of the log, the last few, with when they came:
/// shown on Settings' About page (#1698: on a laptop with no serial port
/// the log is read nowhere else).
static NOTES: crate::sync::SpinLock<alloc::collections::VecDeque<String>> = crate::sync::SpinLock::new(alloc::collections::VecDeque::new());
const NOTES_KEPT: usize = 10;

/// Log a line of the network's bring-up and keep it for the About page;
/// a line that starts as the last one did (`same`: its first bytes)
/// takes its place.
pub fn note(line: String, same: usize) {
    crate::log!("OTW kernel: {line}");
    let at = crate::apic::now_us() / 100_000;
    let kept = alloc::format!("[{}.{} s] {line}", at / 10, at % 10);
    let mut notes = NOTES.lock();
    let prefix = &line.as_bytes()[..same.min(line.len())];
    if same > 0 && notes.back().is_some_and(|last| last.split_once("] ").is_some_and(|(_, l)| l.as_bytes().starts_with(prefix))) {
        notes.pop_back();
    }
    if notes.len() == NOTES_KEPT {
        notes.pop_front();
    }
    notes.push_back(kept);
}

/// The network's lines kept so far.
pub fn notes() -> Vec<String> {
    NOTES.lock().iter().cloned().collect()
}

/// The first network card a driver here takes, and where it is.
pub fn find(devices: &[pci::Device]) -> Option<(Box<dyn Nic>, String)> {
    for device in devices {
        if let Some(card) = crate::virtio_net::probe(device) {
            crate::nic_irq::setup(device, Err("virtio's interrupts are not set up here"));
            return Some((Box::new(card), place(device)));
        }
        if let Some(card) = crate::intel_net::probe(device) {
            return Some((Box::new(card), place(device)));
        }
        if let Some(card) = crate::realtek_net::probe(device) {
            return Some((Box::new(card), place(device)));
        }
        if device.class == 2 {
            note(alloc::format!("network card {} has no driver here", place(device)), 0);
        }
    }
    None
}

/// A ring of buffers the card reads or writes, each `size` bytes, in one
/// physically contiguous block.
pub struct Buffers {
    block: crate::disk::DmaBuffer,
    size: usize,
}

impl Buffers {
    pub fn new(count: usize, size: usize) -> Self {
        Self { block: crate::disk::DmaBuffer::new(count * size), size }
    }

    pub fn address(&self, i: usize) -> u64 {
        self.block.address() + (i * self.size) as u64
    }

    pub fn get(&self, i: usize) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.block.pointer.add(i * self.size), self.size) }
    }
}

/// Registers a card has in memory.
#[derive(Clone, Copy)]
pub struct Registers(pub u64);

impl Registers {
    pub fn r8(&self, offset: u32) -> u8 {
        unsafe { core::ptr::read_volatile((self.0 + offset as u64) as *const u8) }
    }
    pub fn r16(&self, offset: u32) -> u16 {
        unsafe { core::ptr::read_volatile((self.0 + offset as u64) as *const u16) }
    }
    pub fn r32(&self, offset: u32) -> u32 {
        unsafe { core::ptr::read_volatile((self.0 + offset as u64) as *const u32) }
    }
    pub fn w8(&self, offset: u32, value: u8) {
        unsafe { core::ptr::write_volatile((self.0 + offset as u64) as *mut u8, value) }
    }
    pub fn w16(&self, offset: u32, value: u16) {
        unsafe { core::ptr::write_volatile((self.0 + offset as u64) as *mut u16, value) }
    }
    pub fn w32(&self, offset: u32, value: u32) {
        unsafe { core::ptr::write_volatile((self.0 + offset as u64) as *mut u32, value) }
    }

    /// Map the device's first memory BAR.
    pub fn of(device: &pci::Device) -> Option<Self> {
        let (_, base, size) = device.memory_bar()?;
        Some(Self(crate::arch::map_device(base, size)))
    }
}

/// Wait up to `us` microseconds for `done`.
pub fn wait_for(us: u64, mut done: impl FnMut() -> bool) -> bool {
    let start = crate::apic::now_us();
    while !done() {
        if crate::apic::now_us() - start > us {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

/// Wait `us` microseconds (spinning: at boot, before tasks).
pub fn delay_us(us: u64) {
    wait_for(us, || false);
}
