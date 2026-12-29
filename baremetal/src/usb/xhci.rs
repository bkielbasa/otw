//! xHCI host controllers (USB 3, and USB 2 and 1 devices on the same
//! ports: every PC since about 2012). One task per controller takes it from
//! the firmware, resets it, and then takes its events as it interrupts
//! (`irq`; every millisecond at least): ports that change (devices
//! plugged in or out), commands done, reports from devices. A new device
//! gets a slot, an address, its descriptors read, and the class drivers
//! (`super::DRIVERS`) offered its interfaces; their endpoints are opened
//! and their interrupt transfers kept going.
//!
//! The bits of TRBs, contexts and registers are in the pure modules
//! (`trb`, `context`); this is what moves them to and from the device.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use super::class::{Control, DevicePlace, Function, InputEvent, UsbError};
use super::context::{self, EndpointContext};
use super::descriptor::{self, Configuration, DeviceDescriptor, Endpoint, Setup};
use super::takeback;
use super::trb::{self, Event, EventRing, ProducerRing, Trb, TrbMemory};
use crate::sync::SpinLock;
use crate::{apic, arch, log, pci, sched};

fn read32(address: u64) -> u32 {
    unsafe { read_volatile(address as *const u32) }
}

fn write32(address: u64, value: u32) {
    unsafe { write_volatile(address as *mut u32, value) }
}

/// A 64-bit register, as two halves, the low one first (what every
/// controller takes).
fn write64(address: u64, value: u64) {
    write32(address, value as u32);
    write32(address + 4, (value >> 32) as u32);
}

/// A page the controller reaches: zeroed, page-aligned (so never across
/// the 64 KiB boundaries rings must not cross).
struct Page {
    pointer: *mut u8,
}

const PAGE: usize = 4096;
/// TRBs in a ring of one page (the last links back to the first).
const RING_TRBS: usize = PAGE / 16;

impl Page {
    fn new() -> Self {
        let layout = core::alloc::Layout::from_size_align(PAGE, PAGE).unwrap();
        let pointer = unsafe { alloc::alloc::alloc_zeroed(layout) };
        assert!(!pointer.is_null(), "out of memory for USB");
        Self { pointer }
    }

    /// Where the controller finds it (physical).
    fn address(&self) -> u64 {
        crate::paging::to_physical(self.pointer as u64)
    }

    fn at(&self, offset: usize) -> u64 {
        debug_assert!(offset < PAGE);
        self.pointer as u64 + offset as u64
    }

    fn read32(&self, offset: usize) -> u32 {
        read32(self.at(offset))
    }

    fn write32(&self, offset: usize, value: u32) {
        write32(self.at(offset), value)
    }

    fn write64(&self, offset: usize, value: u64) {
        write64(self.at(offset), value)
    }

    fn zero(&self) {
        for offset in (0..PAGE).step_by(4) {
            self.write32(offset, 0);
        }
    }

    fn read(&self, length: usize) -> Vec<u8> {
        (0..length.min(PAGE)).map(|i| unsafe { read_volatile(self.pointer.add(i)) }).collect()
    }

    fn write(&self, data: &[u8]) {
        for (i, &byte) in data.iter().take(PAGE).enumerate() {
            unsafe { write_volatile(self.pointer.add(i), byte) };
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let layout = core::alloc::Layout::from_size_align(PAGE, PAGE).unwrap();
        unsafe { alloc::alloc::dealloc(self.pointer, layout) };
    }
}

unsafe impl Send for Page {}

/// The most a bulk transfer on request moves below SuperSpeed
/// (`Xhci::bulk`): one TRB's worth.
const BIG: usize = 64 * 1024;
/// The most one moves at SuperSpeed: chained TRBs of 64 KiB each (Linux
/// gives USB 3 disks up to 1 MiB a command, drivers/usb/storage/
/// scsiglue.c; this is a quarter of that).
const SUPER_BIG: usize = 256 * 1024;
/// The most TRBs one transfer takes (`SUPER_BIG`, aligned to 64 KiB).
const MAX_PIECES: usize = SUPER_BIG / BIG;

/// Memory for a transfer of more than a page: zeroed, aligned to 64 KiB
/// (its pieces then are whole TRBs).
struct Big {
    pointer: *mut u8,
    size: usize,
}

impl Big {
    fn layout(size: usize) -> core::alloc::Layout {
        core::alloc::Layout::from_size_align(size, BIG).unwrap()
    }

    fn new(size: usize) -> Self {
        let pointer = unsafe { alloc::alloc::alloc_zeroed(Self::layout(size)) };
        assert!(!pointer.is_null(), "out of memory for USB");
        Self { pointer, size }
    }

    fn address(&self) -> u64 {
        crate::paging::to_physical(self.pointer as u64)
    }
}

impl Drop for Big {
    fn drop(&mut self) {
        unsafe { alloc::alloc::dealloc(self.pointer, Self::layout(self.size)) };
    }
}

/// A transfer submitted on an endpoint read or written on request: its
/// TRBs (address, offset in the transfer, length), and how it ended once
/// its event came (bytes moved, or the completion code).
struct Queued {
    pieces: [(u64, usize, usize); MAX_PIECES],
    count: usize,
    length: usize,
    done: Option<Result<usize, u8>>,
}

impl Queued {
    /// The event for `trb` with `code` and `remaining`, if it is one of
    /// this transfer's: how it ended.
    fn ended(&self, trb: u64, code: u8, remaining: u32) -> Option<Result<usize, u8>> {
        let &(_, offset, length) = self.pieces[..self.count].iter().find(|piece| piece.0 == trb)?;
        Some(if code == trb::SUCCESS || code == trb::SHORT_PACKET { Ok((offset + length.saturating_sub(remaining as usize)).min(self.length)) } else { Err(code) })
    }
}

unsafe impl Send for Big {}

impl TrbMemory for Page {
    fn len(&self) -> usize {
        RING_TRBS
    }

    fn base(&self) -> u64 {
        self.address()
    }

    fn read(&self, index: usize) -> Trb {
        let at = index * 16;
        let control = self.read32(at + 12);
        arch::dma_rmb();
        Trb {
            parameter: self.read32(at) as u64 | (self.read32(at + 4) as u64) << 32,
            status: self.read32(at + 8),
            control,
        }
    }

    fn write(&mut self, index: usize, trb: Trb) {
        let at = index * 16;
        self.write64(at, trb.parameter);
        self.write32(at + 8, trb.status);
        arch::dma_wmb();
        // The cycle bit hands the entry over: last.
        self.write32(at + 12, trb.control);
    }
}

/// An endpoint a class driver uses (other than the control endpoint).
struct Pipe {
    dci: u8,
    address: u8,
    ring_page: Page,
    ring: ProducerRing,
    buffer: Page,
    length: u32,
    /// The function (of the device's) it brings reports to.
    function: usize,
    /// The TRB in flight, if any.
    pending: u64,
    halted: bool,
    /// Its function reads it when it wants to (`Xhci::bulk`): no transfer
    /// is kept going on it.
    on_request: bool,
    /// For transfers of more than a page, once one was made.
    big: Option<Big>,
    /// Its endpoint context (to set it up again: `Xhci::clear_halt`).
    context: EndpointContext,
    /// Nothing went over it since the controller last reset it (its data
    /// toggle is at its start).
    fresh: bool,
    /// A bulk endpoint with streams: its stream context array, and each
    /// stream's ring (stream 1 first); `ring` is then not used.
    stream_array: Option<Page>,
    streams: Vec<(Page, ProducerRing)>,
    /// What was submitted on it and not yet collected (on request).
    queued: Option<Queued>,
    /// A transfer on it did not end and could not be taken back: the
    /// controller may still use its ring and buffers, so nothing is
    /// submitted (`Xhci::take_back`, #2872).
    stuck: bool,
}

/// Streams opened on a bulk endpoint that has them: MaxPStreams 1, an
/// array of 4 (the first is not a stream), streams 1 to 3.
const MAX_STREAMS: u8 = 1;
const STREAMS: usize = 3;

impl Pipe {
    /// The ring of `stream` (0: its one ring, on an endpoint without).
    fn ring_of(&mut self, stream: u16) -> Option<(&mut Page, &mut ProducerRing)> {
        if stream == 0 {
            return match self.stream_array {
                None => Some((&mut self.ring_page, &mut self.ring)),
                Some(_) => None,
            };
        }
        self.streams.get_mut(stream as usize - 1).map(|(page, ring)| (page, ring))
    }

    /// Where each stream's next transfer goes, in the stream context
    /// array (before the endpoint is added again).
    fn write_stream_array(&self) {
        let Some(array) = &self.stream_array else { return };
        array.zero();
        for (index, (page, ring)) in self.streams.iter().enumerate() {
            for (word, value) in context::stream_context(ring.dequeue_pointer(page.address())).iter().enumerate() {
                array.write32((index + 1) * 16 + word * 4, *value);
            }
        }
    }

    /// Each stream's next place (stream, dequeue pointer), for Set TR
    /// Dequeue after a halt (no allocation).
    fn stream_places(&self) -> [(u16, u64); STREAMS] {
        let mut places = [(0, 0); STREAMS];
        for (index, (page, ring)) in self.streams.iter().enumerate().take(STREAMS) {
            places[index] = (index as u16 + 1, ring.dequeue_pointer(page.address()));
        }
        places
    }
}

struct Device {
    /// Where it is (root port, route through hubs, translator), its speed,
    /// and (a hub) its ports: what its slot context says.
    place: context::Slot,
    /// Hubs between it and the controller.
    depth: u8,
    /// The hub (slot, port) it is on; none on a root port.
    parent: Option<(u8, u8)>,
    /// A hub's devices: (port, slot).
    children: Vec<(u8, u8)>,
    /// The device context the controller keeps (its pointer is in the
    /// device context base address array).
    _output: Page,
    input: Page,
    ep0_page: Page,
    ep0: ProducerRing,
    /// Control transfers' data.
    buffer: Page,
    /// A control transfer could not be taken back (as `Pipe::stuck`).
    control_stuck: bool,
    pipes: Vec<Pipe>,
    /// Its interfaces' drivers (None: one that failed to start). Taken out
    /// while one runs (it may make requests): reports that come meanwhile
    /// wait in `Xhci::deferred`.
    functions: Vec<Option<Box<dyn Function>>>,
    functions_out: bool,
}

pub struct Xhci {
    name: String,
    op: u64,
    runtime: u64,
    doorbells: u64,
    /// Contexts are 32 bytes, or 64.
    context_size: usize,
    /// Its largest stream context array, as MaxPStreams (0: no streams).
    max_psa: u8,
    max_slots: u8,
    ports: u8,
    dcbaa: Page,
    _scratchpad: Vec<Page>,
    command_page: Page,
    command: ProducerRing,
    event_page: Page,
    events: EventRing,
    _event_table: Page,
    /// Each port's USB major version (index: port - 1).
    protocols: [u8; 256],
    /// By slot.
    devices: Vec<Option<Device>>,
    /// The slot of the device on each port (0: none).
    port_slot: [u8; 256],
    /// Attempts to set up the device on each port (a broken one is not
    /// tried forever).
    port_tries: [u8; 256],
    pending_ports: VecDeque<u8>,
    /// What hubs said about their ports: (hub slot, port, the speed of a
    /// device that came, or none: gone).
    pending_children: VecDeque<(u8, u8, Option<u8>)>,
    /// Reports for devices whose functions were busy: (slot, dci, data).
    deferred: Vec<(u8, u8, Vec<u8>)>,
    input: Vec<InputEvent>,
    /// Where the kernel's stop finds it (`CONTROLLERS`), once it runs.
    index: Option<u8>,
    /// Its command ring did not stop: nothing is asked of it any more.
    given_up: bool,
}

// Operational registers.
const USBCMD: u64 = 0x00;
const USBSTS: u64 = 0x04;
const CRCR: u64 = 0x18;
const DCBAAP: u64 = 0x30;
/// CRCR's Command Abort, and whether the command ring runs.
const CRCR_ABORT: u64 = 1 << 2;
const CRCR_RUNNING: u32 = 1 << 3;
const CONFIG: u64 = 0x38;
const CMD_RUN: u32 = 1 << 0;
const CMD_RESET: u32 = 1 << 1;
const CMD_INTERRUPTS: u32 = 1 << 2;
const STS_HALTED: u32 = 1 << 0;
/// An interrupt is pending (cleared by writing one).
const STS_EVENT: u32 = 1 << 3;
const STS_NOT_READY: u32 = 1 << 11;
// Interrupter 0's registers (runtime).
const IMAN: u64 = 0x20;
const IMAN_PENDING: u32 = 1 << 0;
const IMAN_ENABLE: u32 = 1 << 1;
const IMOD: u64 = 0x24;
/// The least time between two interrupts, in 250 ns: 40 us, so that a
/// disk's reads do not interrupt one by one (the reset value is 1 ms).
const IMOD_INTERVAL: u32 = 160;
const ERSTSZ: u64 = 0x28;
const ERSTBA: u64 = 0x30;
const ERDP: u64 = 0x38;
/// The event handler busy bit of ERDP (cleared by writing one).
const ERDP_BUSY: u64 = 1 << 3;

/// Whether the kernel has stopped: the CPU stopping it drives the
/// controller (`stopped`), spinning where it would sleep, and events
/// nobody waits for are dropped (nothing allocated, no task woken).
fn kernel_stopped() -> bool {
    crate::crash::STOPPED.load(Ordering::SeqCst)
}

/// The longest one transfer is waited for once the kernel has stopped
/// (the crash screen waits for the report's write).
const STOPPED_TIMEOUT_US: u64 = 3_000_000;

/// Wait (up to `timeout_us`) for `done`: spinning briefly, then a
/// millisecond at a time.
fn wait_until(timeout_us: u64, mut done: impl FnMut() -> bool) -> bool {
    let start = apic::now_us();
    loop {
        if done() {
            return true;
        }
        let waited = apic::now_us() - start;
        if waited > timeout_us {
            return false;
        }
        if waited < 200 || kernel_stopped() {
            core::hint::spin_loop();
        } else {
            sched::sleep_us(1000);
        }
    }
}

/// The most controllers the kernel's stop can reach.
pub(super) const STOP_CONTROLLERS: usize = 8;
/// Each controller's state, once its task runs it (`Xhci::run`): the task
/// holds the lock for each round, the CPU stopping the kernel takes it
/// between rounds (`stopped`).
static CONTROLLERS: [AtomicPtr<SpinLock<Xhci>>; STOP_CONTROLLERS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; STOP_CONTROLLERS];
static CONTROLLERS_STARTED: AtomicUsize = AtomicUsize::new(0);

/// Once the kernel has stopped: `work` with requests to the device at
/// `place`, on the CPU stopping it (#1188). Only when the controller's
/// task is between rounds: then no transfer of its is under way, its
/// rings and the device's transport are where a new command starts.
pub fn stopped(place: DevicePlace, work: impl FnOnce(&mut dyn Control) -> Result<(), &'static str>) -> Result<(), &'static str> {
    let pointer = CONTROLLERS.get(place.controller as usize).map_or(core::ptr::null_mut(), |c| c.load(Ordering::SeqCst));
    if pointer.is_null() {
        return Err("the USB controller is not reachable");
    }
    // SAFETY: leaked in `run`, never freed.
    let controller = unsafe { &*pointer };
    let mut guard = controller.lock_within(crate::disk::STOP_SPINS).ok_or("the USB controller was busy when OTW stopped")?;
    if guard.device(place.slot).is_none() {
        return Err("the USB disk was unplugged");
    }
    work(&mut Requests { controller: &mut guard, slot: place.slot })
}

impl Xhci {
    /// Take the controller from the firmware, reset and start it.
    pub fn new(device: &pci::Device) -> Option<Self> {
        let name = alloc::format!("xHCI {:02x}:{:02x}.{}", device.bus, device.slot, device.function);
        let Some((_, physical, size)) = device.memory_bar() else {
            log!("OTW kernel: USB: {name}: no registers (BAR0 {:#x}, BAR1 {:#x}, command {:#x})", device.read(0x10), device.read(0x14), device.read(0x04));
            return None;
        };
        device.enable();
        let base = arch::map_device(physical, size.max(0x1_0000));
        let capability_length = read32(base) & 0xFF;
        let version = read32(base) >> 16;
        let structural1 = read32(base + 0x04);
        let structural2 = read32(base + 0x08);
        let capabilities1 = read32(base + 0x10);
        let max_slots = (structural1 & 0xFF) as u8;
        let ports = (structural1 >> 24) as u8;
        let scratchpads = ((structural2 >> 21) & 0x1F) << 5 | (structural2 >> 27) & 0x1F;
        let context_size = if capabilities1 & (1 << 2) != 0 { 64 } else { 32 };
        // The largest stream context array it takes (2^(n+1); 0: none).
        let max_psa = ((capabilities1 >> 12) & 0xF) as u8;
        let op = base + capability_length as u64;
        let doorbells = base + (read32(base + 0x14) & !3) as u64;
        let runtime = base + (read32(base + 0x18) & !0x1F) as u64;

        // The firmware may own it (to make USB keyboards look like PS/2
        // ones): ask for it; and learn which ports are USB 2, which 3.
        let mut protocols = [0u8; 256];
        for (id, at) in context::capabilities(capabilities1 >> 16, |at| read32(base + at as u64 * 4)) {
            let word = |i: u32| base + (at + i) as u64 * 4;
            match id {
                context::CAP_LEGACY => {
                    write32(word(0), read32(word(0)) | context::OS_OWNED);
                    if !wait_until(1_000_000, || read32(word(0)) & context::BIOS_OWNED == 0) {
                        log!("OTW kernel: USB: {name}: the firmware does not let go; taking it");
                        write32(word(0), read32(word(0)) & !context::BIOS_OWNED);
                    }
                    write32(word(1), context::legacy_control_without_smi(read32(word(1))));
                }
                context::CAP_PROTOCOL => {
                    if let Some((major, first, count)) = context::supported_protocol([read32(word(0)), read32(word(1)), read32(word(2))]) {
                        for port in first..first.saturating_add(count) {
                            if port >= 1 {
                                protocols[port as usize - 1] = major;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // Intel's 7 and 8 series chipsets give their ports to the EHCI
        // controller beside it until told otherwise.
        if device.vendor == 0x8086 && matches!(device.device, 0x1E31 | 0x8C31 | 0x9C31 | 0x8CB1 | 0x9CB1) {
            device.write(0xD8, device.read(0xDC));
            device.write(0xD0, device.read(0xD4));
        }

        // Stop, reset.
        if read32(op + USBSTS) & STS_HALTED == 0 {
            write32(op + USBCMD, read32(op + USBCMD) & !CMD_RUN);
            wait_until(100_000, || read32(op + USBSTS) & STS_HALTED != 0);
        }
        write32(op + USBCMD, CMD_RESET);
        // (Some Intel controllers must not be read for a moment.)
        apic::delay_us(1000);
        if !wait_until(1_000_000, || read32(op + USBCMD) & CMD_RESET == 0 && read32(op + USBSTS) & STS_NOT_READY == 0) {
            log!("OTW kernel: USB: {name}: does not come out of reset");
            return None;
        }

        write32(op + CONFIG, max_slots as u32);
        let dcbaa = Page::new();
        let mut scratchpad = Vec::new();
        if scratchpads > 0 {
            let array = Page::new();
            for i in 0..scratchpads.min(PAGE as u32 / 8) as usize {
                let page = Page::new();
                array.write64(i * 8, page.address());
                scratchpad.push(page);
            }
            dcbaa.write64(0, array.address());
            scratchpad.push(array);
        }
        write64(op + DCBAAP, dcbaa.address());
        let command_page = Page::new();
        write64(op + CRCR, command_page.address() | 1);
        let event_page = Page::new();
        let event_table = Page::new();
        event_table.write64(0, event_page.address());
        event_table.write32(8, RING_TRBS as u32);
        arch::dma_wmb();
        write32(runtime + ERSTSZ, 1);
        write64(runtime + ERDP, event_page.address());
        write64(runtime + ERSTBA, event_table.address());
        // Its events interrupt where they can be messages (`irq`), a
        // pending one cleared; else its task looks every millisecond.
        let messages = super::irq::enable(device);
        match messages {
            Ok(()) => log!("OTW kernel: USB: {name}: its events interrupt"),
            Err(why) => log!("OTW kernel: USB: {name}: looked at every millisecond ({why})"),
        }
        write32(runtime + IMOD, IMOD_INTERVAL);
        write32(runtime + IMAN, if messages.is_ok() { IMAN_PENDING | IMAN_ENABLE } else { IMAN_PENDING });
        write32(op + USBCMD, if messages.is_ok() { CMD_RUN | CMD_INTERRUPTS } else { CMD_RUN });
        if !wait_until(100_000, || read32(op + USBSTS) & STS_HALTED == 0) {
            log!("OTW kernel: USB: {name}: does not start");
            // (It was given them: it may start yet.)
            core::mem::forget((dcbaa, scratchpad, command_page, event_page, event_table));
            return None;
        }
        let mut controller = Self {
            name,
            op,
            runtime,
            doorbells,
            context_size,
            max_psa,
            max_slots,
            ports,
            dcbaa,
            _scratchpad: scratchpad,
            command_page,
            command: ProducerRing::new(),
            event_page,
            events: EventRing::new(),
            _event_table: event_table,
            protocols,
            devices: (0..=max_slots).map(|_| None).collect(),
            port_slot: [0; 256],
            port_tries: [0; 256],
            pending_ports: VecDeque::new(),
            pending_children: VecDeque::new(),
            deferred: Vec::new(),
            input: Vec::new(),
            index: None,
            given_up: false,
        };
        // The command ring works.
        if let Err(error) = controller.command(Trb::no_op_command()) {
            log!("OTW kernel: USB: {}: does not take commands ({error:?})", controller.name);
            // (It runs, and writes events: its memory stays its.)
            core::mem::forget(controller);
            return None;
        }
        // Power the ports where software switches it.
        if capabilities1 & (1 << 3) != 0 {
            for port in 1..=ports {
                let status = controller.portsc(port);
                if status & context::PORT_POWER == 0 {
                    controller.set_portsc(port, context::port_write(status, context::PORT_POWER));
                }
            }
            sched::sleep_us(20_000);
        }
        let usb3 = protocols.iter().filter(|&&p| p == 3).count();
        log!(
            "OTW kernel: USB: {} (version {:x}.{:02x}): {} ports ({} USB 3), {} slots, {} scratchpad pages",
            controller.name,
            version >> 8,
            version & 0xFF,
            ports,
            usb3,
            max_slots,
            scratchpads
        );
        // What is plugged in already (its port reports a change too).
        for port in 1..=ports {
            if controller.portsc(port) & context::PORT_CONNECTED != 0 {
                controller.pending_ports.push_back(port);
            }
        }
        Some(controller)
    }

    /// Drive the controller from now on, a round at a time with its lock
    /// held (where the kernel's stop finds it: `stopped`).
    pub fn run(mut self) -> ! {
        let index = CONTROLLERS_STARTED.fetch_add(1, Ordering::SeqCst);
        self.index = (index < STOP_CONTROLLERS).then_some(index as u8);
        let me: &'static SpinLock<Xhci> = Box::leak(Box::new(SpinLock::uncounted(self)));
        if let Some(slot) = CONTROLLERS.get(index) {
            slot.store(me as *const SpinLock<Xhci> as *mut SpinLock<Xhci>, Ordering::SeqCst);
        }
        loop {
            let seen = super::work_seen();
            {
                let mut controller = me.lock();
                if kernel_stopped() {
                    // The stopping CPU drives it (or did): left alone.
                    drop(controller);
                    loop {
                        sched::sleep_us(1_000_000);
                    }
                }
                controller.round();
            }
            // Until the controller interrupts (a mouse's report) or a disk
            // has work (a read waits), a millisecond at most.
            if !super::irq::sleep(index, 1000) {
                super::wait_for_work(seen, 1000);
            }
        }
    }

    /// Events, ports, hubs' ports, halted endpoints, the functions' timed
    /// work and what is waiting for them.
    fn round(&mut self) {
        if read32(self.op + USBSTS) & STS_EVENT != 0 {
            write32(self.op + USBSTS, STS_EVENT);
        }
        while let Some(event) = self.next_event() {
            self.dispatch(event);
        }
        while let Some(port) = self.pending_ports.pop_front() {
            self.port_changed(port);
        }
        while let Some((hub, port, speed)) = self.pending_children.pop_front() {
            match speed {
                Some(speed) => self.attach_child(hub, port, speed),
                None => {
                    let child = self.device(hub).and_then(|d| d.children.iter().find(|(p, _)| *p == port)).map(|&(_, slot)| slot);
                    if let Some(child) = child {
                        self.detach_slot(child);
                    }
                }
            }
        }
        self.recover_halted();
        for slot in 1..=self.max_slots {
            if self.devices[slot as usize].is_some() {
                self.tick(slot);
            }
        }
        self.deliver_deferred();
        super::push(&mut self.input);
    }

    fn portsc_address(&self, port: u8) -> u64 {
        self.op + 0x400 + 0x10 * (port as u64 - 1)
    }

    fn portsc(&self, port: u8) -> u32 {
        read32(self.portsc_address(port))
    }

    fn set_portsc(&self, port: u8, value: u32) {
        write32(self.portsc_address(port), value)
    }

    fn ring_doorbell(&self, slot: u8, target: u8) {
        arch::dma_wmb();
        write32(self.doorbells + slot as u64 * 4, target as u32);
    }

    // ── Events ──

    fn next_event(&mut self) -> Option<Event> {
        let trb = self.events.pop(&self.event_page)?;
        arch::dma_rmb();
        write64(self.runtime + ERDP, self.events.dequeue_pointer(self.event_page.address()) | ERDP_BUSY);
        Some(Event::decode(&trb))
    }

    /// An event nobody waits for (dropped once the kernel has stopped),
    /// or the end of a transfer submitted on request (kept for `collect`).
    fn dispatch(&mut self, event: Event) {
        if let Event::Transfer { trb, code, remaining, slot, dci } = event {
            if self.record(slot, dci, trb, code, remaining) {
                return;
            }
        }
        if kernel_stopped() {
            return;
        }
        match event {
            Event::Port { port } => {
                if !self.pending_ports.contains(&port) {
                    self.pending_ports.push_back(port);
                }
            }
            Event::Transfer { trb, code, remaining, slot, dci } if dci > 1 => self.transfer_done(slot, dci, trb, code, remaining),
            _ => {}
        }
    }

    /// A transfer submitted on request ended (`trb` is one of its): noted.
    fn record(&mut self, slot: u8, dci: u8, trb: u64, code: u8, remaining: u32) -> bool {
        let Some(queued) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).and_then(|d| d.pipes.iter_mut().find(|p| p.dci == dci)).and_then(|p| p.queued.as_mut()) else {
            return false;
        };
        match queued.ended(trb, code, remaining) {
            Some(done) if queued.done.is_none() => {
                queued.done = Some(done);
                true
            }
            _ => false,
        }
    }

    /// An interrupt transfer ended: its report to the function, and the
    /// next transfer queued.
    fn transfer_done(&mut self, slot: u8, dci: u8, trb: u64, code: u8, remaining: u32) {
        let doorbells = self.doorbells;
        let Some(device) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()) else {
            return;
        };
        let Some(pipe) = device.pipes.iter_mut().find(|p| p.dci == dci) else {
            return;
        };
        if trb != pipe.pending {
            return;
        }
        pipe.pending = 0;
        if code != trb::SUCCESS && code != trb::SHORT_PACKET {
            // Halted (a stall, an error): reset in the main loop.
            log!("OTW kernel: USB: slot {slot} endpoint {:#x}: transfer failed ({code})", pipe.address);
            pipe.halted = true;
            return;
        }
        let data = pipe.buffer.read(pipe.length.saturating_sub(remaining) as usize);
        let (address, function) = (pipe.address, pipe.function);
        pipe.pending = pipe.ring.push(&mut pipe.ring_page, Trb::normal(pipe.buffer.address(), pipe.length));
        arch::dma_wmb();
        write32(doorbells + slot as u64 * 4, dci as u32);
        if device.functions_out {
            self.deferred.push((slot, dci, data));
        } else if let Some(Some(f)) = device.functions.get_mut(function) {
            f.report(address, &data, apic::now_us(), &mut self.input);
        }
    }

    fn deliver_deferred(&mut self) {
        for (slot, dci, data) in core::mem::take(&mut self.deferred) {
            let Some(device) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()) else {
                continue;
            };
            let Some(pipe) = device.pipes.iter().find(|p| p.dci == dci) else {
                continue;
            };
            if let Some(Some(f)) = device.functions.get_mut(pipe.function) {
                f.report(pipe.address, &data, apic::now_us(), &mut self.input);
            }
        }
    }

    /// Run a command; the slot its completion names. One not completed in
    /// time is aborted: none is left for a later one to meet (#2872). A
    /// controller whose commands cannot be aborted either is given up:
    /// none is asked for any more, nor a transfer.
    fn command(&mut self, command: Trb) -> Result<u8, UsbError> {
        if self.given_up {
            return Err(UsbError::Timeout);
        }
        let at = self.command.push(&mut self.command_page, command);
        self.ring_doorbell(0, 0);
        let mut result = None;
        wait_until(2_000_000, || {
            self.look_for(at, &mut result);
            result.is_some()
        });
        if result.is_none() {
            self.abort_command(at, &mut result);
        }
        result.map_or(Err(UsbError::Timeout), |(code, slot)| if code == trb::SUCCESS { Ok(slot) } else { Err(UsbError::Failed(code)) })
    }

    /// Take the events there are, the completion (code, slot) of the
    /// command at `at` into `result`.
    fn look_for(&mut self, at: u64, result: &mut Option<(u8, u8)>) {
        while result.is_none() {
            match self.next_event() {
                // (The ring's stop names the command it stopped before.)
                Some(Event::Command { trb, code: trb::COMMAND_RING_STOPPED | trb::COMMAND_ABORTED, .. }) if trb == at => {}
                Some(Event::Command { trb, code, slot }) if trb == at => *result = Some((code, slot)),
                Some(other) => self.dispatch(other),
                None => return,
            }
        }
    }

    /// Stop the command ring, giving up the command at `at` that did not
    /// complete (xHCI 1.2, 4.6.1.2; it may have after all: `result`), and
    /// have it go on past it.
    fn abort_command(&mut self, at: u64, result: &mut Option<(u8, u8)>) {
        let next = self.command.dequeue_pointer(self.command_page.address());
        write64(self.op + CRCR, next | CRCR_ABORT);
        let stopped = wait_until(5_000_000, || {
            self.look_for(at, result);
            read32(self.op + CRCR) & CRCR_RUNNING == 0
        });
        self.look_for(at, result);
        if stopped {
            log!("OTW kernel: USB: {}: a command not answered in time was aborted", self.name);
            write64(self.op + CRCR, next);
        } else {
            self.given_up = true;
            log!("OTW kernel: USB: {}: it takes no commands any more: given up", self.name);
        }
    }

    /// A control transfer on the device's endpoint 0: `data` out, or up to
    /// `length` bytes in.
    fn control(&mut self, slot: u8, setup: Setup, data: &[u8], length: usize) -> Result<Vec<u8>, UsbError> {
        // An earlier request may still be the controller's, and the buffer.
        if self.given_up || self.device(slot).is_some_and(|d| d.control_stuck) && !self.take_back(slot, 1, false) {
            return Err(UsbError::Timeout);
        }
        let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
        let data_in = setup.is_in();
        let length = if data_in { length.min(PAGE) } else { data.len().min(PAGE) };
        let stage = (length > 0).then_some(data_in);
        let setup = Setup { length: length as u16, ..setup };
        device.ep0.push(&mut device.ep0_page, Trb::setup(setup.bytes(), stage));
        let mut data_trb = 0;
        if length > 0 {
            if !data_in {
                device.buffer.write(data);
            }
            data_trb = device.ep0.push(&mut device.ep0_page, Trb::data(device.buffer.address(), length as u32, data_in));
        }
        let status_trb = device.ep0.push(&mut device.ep0_page, Trb::status_stage(stage));
        self.ring_doorbell(slot, 1);
        let mut transferred = length;
        let mut result = None;
        wait_until(1_000_000, || {
            while let Some(event) = self.next_event() {
                match event {
                    Event::Transfer { trb, code, remaining, slot: s, dci: 1 } if s == slot => match code {
                        trb::SUCCESS | trb::SHORT_PACKET if trb == status_trb => {
                            result = Some(Ok(()));
                            return true;
                        }
                        trb::SUCCESS | trb::SHORT_PACKET => {
                            if trb == data_trb {
                                transferred = length.saturating_sub(remaining as usize);
                            }
                        }
                        6 => {
                            result = Some(Err(UsbError::Stall));
                            return true;
                        }
                        code => {
                            result = Some(Err(UsbError::Failed(code)));
                            return true;
                        }
                    },
                    other => self.dispatch(other),
                }
            }
            false
        });
        match result {
            Some(Ok(())) => {
                let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
                Ok(if data_in { device.buffer.read(transferred) } else { Vec::new() })
            }
            Some(Err(error)) => {
                // The control endpoint halted: back to running, past what
                // is left of this transfer.
                if !self.take_back(slot, 1, true) {
                    log!("OTW kernel: USB: slot {slot}: the control endpoint does not come back");
                }
                Err(error)
            }
            None => {
                // Not left for the controller to go on with: the next
                // request uses the same buffer.
                if !self.take_back(slot, 1, false) {
                    log!("OTW kernel: USB: slot {slot}: the control endpoint does not stop");
                }
                Err(UsbError::Timeout)
            }
        }
    }

    /// Take back what endpoint `dci` has under way (`failed`: it ended
    /// with an error): whether the endpoint can be used again. If not, it
    /// is stuck: nothing is submitted on it, its ring and buffer are left
    /// alone (#2872).
    fn take_back(&mut self, slot: u8, dci: u8, failed: bool) -> bool {
        self.set_stuck(slot, dci, true);
        let mut endpoint = Endpoints { controller: self, slot, dci };
        let back = if failed { takeback::after_error(&mut endpoint) } else { takeback::take_back(&mut endpoint) };
        if back {
            self.set_stuck(slot, dci, false);
        }
        back
    }

    /// Whether endpoint `dci` may still have an old transfer (what was
    /// submitted on it is given up either way).
    fn set_stuck(&mut self, slot: u8, dci: u8, stuck: bool) {
        let Some(device) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()) else { return };
        if dci == 1 {
            device.control_stuck = stuck;
        } else if let Some(pipe) = device.pipes.iter_mut().find(|p| p.dci == dci) {
            pipe.stuck = stuck;
            pipe.queued = None;
        }
    }

    /// The controller's data toggle of endpoint `dci` is at its start.
    fn set_fresh(&mut self, slot: u8, dci: u8) {
        if let Some(pipe) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).and_then(|d| d.pipes.iter_mut().find(|p| p.dci == dci)) {
            pipe.fresh = true;
        }
    }

    /// A stopped endpoint's next transfer is the next one submitted (on
    /// each of its streams).
    fn move_on(&mut self, slot: u8, dci: u8) -> Result<(), UsbError> {
        let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
        let dequeue = if dci == 1 {
            device.ep0.dequeue_pointer(device.ep0_page.address())
        } else {
            let pipe = device.pipes.iter_mut().find(|p| p.dci == dci).ok_or(UsbError::Gone)?;
            if pipe.stream_array.is_some() {
                // Each stream past what it had.
                let places = pipe.stream_places();
                for (stream, dequeue) in places.into_iter().filter(|&(stream, _)| stream != 0) {
                    self.command(Trb::set_tr_dequeue_stream(dequeue, slot, dci, stream))?;
                }
                return Ok(());
            }
            pipe.ring.dequeue_pointer(pipe.ring_page.address())
        };
        self.command(Trb::set_tr_dequeue(dequeue, slot, dci)).map(|_| ())
    }

    fn recover_halted(&mut self) {
        let mut halted = Vec::new();
        for (slot, device) in self.devices.iter_mut().enumerate() {
            for pipe in device.iter_mut().flat_map(|d| d.pipes.iter_mut()).filter(|p| p.halted) {
                pipe.halted = false;
                halted.push((slot as u8, pipe.dci));
            }
        }
        for (slot, dci) in halted {
            if self.take_back(slot, dci, true) {
                self.queue_transfer(slot, dci);
            }
        }
    }

    fn queue_transfer(&mut self, slot: u8, dci: u8) {
        let Some(device) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()) else {
            return;
        };
        // (Pipes going out carry what a function sends: `bulk_out`.)
        if let Some(pipe) = device.pipes.iter_mut().find(|p| p.dci == dci && p.pending == 0 && p.address & 0x80 != 0 && !p.on_request) {
            pipe.pending = pipe.ring.push(&mut pipe.ring_page, Trb::normal(pipe.buffer.address(), pipe.length));
            self.ring_doorbell(slot, dci);
        }
    }

    /// Run the device's functions' timed work (key repeat, lights).
    fn tick(&mut self, slot: u8) {
        let now = apic::now_us();
        self.with_functions(slot, |functions, control, input| {
            for f in functions.iter_mut().flatten() {
                f.tick(control, now, input);
            }
        });
    }

    /// `f` with the device's functions taken out, and requests to it.
    fn with_functions(&mut self, slot: u8, f: impl FnOnce(&mut Vec<Option<Box<dyn Function>>>, &mut dyn Control, &mut Vec<InputEvent>)) {
        let Some(device) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()) else {
            return;
        };
        let mut functions = core::mem::take(&mut device.functions);
        device.functions_out = true;
        let mut input = Vec::new();
        f(&mut functions, &mut Requests { controller: self, slot }, &mut input);
        self.input.append(&mut input);
        if let Some(device) = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()) {
            device.functions = functions;
            device.functions_out = false;
        }
    }

    // ── Ports and devices ──

    fn port_changed(&mut self, port: u8) {
        if port == 0 || port > self.ports {
            return;
        }
        let status = self.portsc(port);
        self.set_portsc(port, context::port_write(status, status & context::PORT_CHANGES));
        let connected = status & context::PORT_CONNECTED != 0;
        if self.port_slot[port as usize] != 0 && (!connected || status & context::PORT_CONNECT_CHANGE != 0) {
            self.detach(port);
        }
        if !connected {
            self.port_tries[port as usize] = 0;
            return;
        }
        if self.port_slot[port as usize] != 0 || self.port_tries[port as usize] >= 3 {
            return;
        }
        self.port_tries[port as usize] += 1;
        if let Err(error) = self.attach(port) {
            log!("OTW kernel: USB: port {port}: the device cannot be set up ({error:?})");
            self.detach(port);
        }
    }

    /// Reset a port (USB 2 ports enable that way; USB 3 ones on their
    /// own) until it is enabled; its speed.
    fn enable_port(&mut self, port: u8) -> Result<u8, UsbError> {
        if self.protocols[port as usize - 1] == 3 {
            wait_until(100_000, || self.portsc(port) & context::PORT_ENABLED != 0);
        }
        if self.portsc(port) & context::PORT_ENABLED == 0 {
            let status = self.portsc(port);
            self.set_portsc(port, context::port_write(status, context::PORT_RESET));
            let reset = wait_until(500_000, || {
                let status = self.portsc(port);
                status & context::PORT_RESET == 0 && status & context::PORT_RESET_CHANGE != 0
            });
            let status = self.portsc(port);
            self.set_portsc(port, context::port_write(status, status & context::PORT_CHANGES & !context::PORT_CONNECT_CHANGE));
            if !reset {
                return Err(UsbError::Timeout);
            }
            // The device's time to recover from the reset.
            sched::sleep_us(10_000);
        }
        let status = self.portsc(port);
        if status & context::PORT_ENABLED == 0 {
            return Err(UsbError::Failed(0));
        }
        Ok(context::port_speed(status))
    }

    fn input_context(&self, slot: u8) -> Option<&Page> {
        self.devices.get(slot as usize)?.as_ref().map(|d| &d.input)
    }

    /// Write `words` as context `index` (0: input control, 1: slot, 2:
    /// endpoint 0, ...) of the slot's input context.
    fn write_context(&self, slot: u8, index: usize, words: &[u32]) {
        if let Some(input) = self.input_context(slot) {
            for (i, &word) in words.iter().enumerate() {
                input.write32(index * self.context_size + i * 4, word);
            }
        }
    }

    fn device(&self, slot: u8) -> Option<&Device> {
        self.devices.get(slot as usize)?.as_ref()
    }

    /// The device on root port `port`.
    fn attach(&mut self, port: u8) -> Result<(), UsbError> {
        let speed = self.enable_port(port)?;
        self.attach_at(context::Slot { speed, root_port: port, ..context::Slot::default() }, 0, None)
    }

    /// A device a hub found on its port `port`.
    fn attach_child(&mut self, hub: u8, port: u8, speed: u8) {
        let Some(parent) = self.device(hub) else {
            return;
        };
        if parent.children.iter().any(|(p, _)| *p == port) {
            return;
        }
        let name = context::location_name(parent.place.root_port, parent.place.route);
        let Some(route) = context::child_route(parent.place.route, parent.depth, port) else {
            log!("OTW kernel: USB: port {name}.{port}: too many hubs deep");
            return;
        };
        let place = context::Slot {
            speed,
            root_port: parent.place.root_port,
            route,
            tt: context::child_tt(speed, hub, parent.place.speed, port, parent.place.tt),
            ..context::Slot::default()
        };
        let depth = parent.depth + 1;
        if let Err(error) = self.attach_at(place, depth, Some((hub, port))) {
            log!("OTW kernel: USB: port {name}.{port}: the device cannot be set up ({error:?})");
        }
    }

    /// Give a device at `place` a slot and set it up (taken away again if
    /// that fails).
    fn attach_at(&mut self, place: context::Slot, depth: u8, parent: Option<(u8, u8)>) -> Result<(), UsbError> {
        let slot = self.command(Trb::enable_slot())?;
        if slot == 0 || slot > self.max_slots {
            return Err(UsbError::Failed(0));
        }
        let device = Device {
            place: context::Slot { context_entries: 1, ..place },
            depth,
            parent,
            children: Vec::new(),
            _output: Page::new(),
            input: Page::new(),
            ep0_page: Page::new(),
            ep0: ProducerRing::new(),
            buffer: Page::new(),
            control_stuck: false,
            pipes: Vec::new(),
            functions: Vec::new(),
            functions_out: false,
        };
        self.dcbaa.write64(slot as usize * 8, device._output.address());
        self.devices[slot as usize] = Some(device);
        match parent {
            Some((hub, port)) => {
                if let Some(Some(hub)) = self.devices.get_mut(hub as usize) {
                    hub.children.push((port, slot));
                }
            }
            None => self.port_slot[place.root_port as usize] = slot,
        }
        let result = self.set_up(slot);
        if result.is_err() {
            self.detach_slot(slot);
        }
        result
    }

    /// Address the device in `slot`, read what it is, and start drivers
    /// for its interfaces.
    fn set_up(&mut self, slot: u8) -> Result<(), UsbError> {
        let device = self.device(slot).ok_or(UsbError::Gone)?;
        let place = device.place;
        let speed = place.speed;
        let ep0_ring = device.ep0_page.address();
        let port = context::location_name(place.root_port, place.route);
        let max_packet0 = context::default_max_packet0(speed);

        // An address.
        self.write_context(slot, 0, &[0, 0b11]);
        self.write_context(slot, 1, &place.words());
        self.write_context(slot, 2, &context::control_endpoint(max_packet0, ep0_ring | 1));
        self.command(Trb::address_device(self.input_context(slot).ok_or(UsbError::Gone)?.address(), slot))?;
        sched::sleep_us(2_000);

        // The control endpoint's real packet size (full speed devices say).
        let first = self.control(slot, Setup::get_descriptor(descriptor::DEVICE, 0, 8), &[], 8)?;
        let first = DeviceDescriptor::parse(&first).ok_or(UsbError::Unsupported)?;
        let max_packet = if speed >= context::SUPER_SPEED { 1u16 << first.max_packet0.min(15) } else { first.max_packet0 as u16 };
        if max_packet != max_packet0 && max_packet >= 8 {
            self.input_context(slot).ok_or(UsbError::Gone)?.zero();
            self.write_context(slot, 0, &[0, 0b10]);
            self.write_context(slot, 2, &context::control_endpoint(max_packet, ep0_ring | 1));
            self.command(Trb::evaluate_context(self.input_context(slot).ok_or(UsbError::Gone)?.address(), slot))?;
        }
        let bytes = self.control(slot, Setup::get_descriptor(descriptor::DEVICE, 0, 18), &[], 18)?;
        let device_descriptor = DeviceDescriptor::parse(&bytes).ok_or(UsbError::Unsupported)?;
        let header = self.control(slot, Setup::get_descriptor(descriptor::CONFIGURATION, 0, 9), &[], 9)?;
        let total = Configuration::total_length(&header).ok_or(UsbError::Unsupported)?;
        let bytes = self.control(slot, Setup::get_descriptor(descriptor::CONFIGURATION, 0, total), &[], total as usize)?;
        let configuration = Configuration::parse(&bytes).ok_or(UsbError::Unsupported)?;
        log!(
            "OTW kernel: USB: port {port}: device {:04x}:{:04x} ({}, USB {:x}.{:x}, class {:02x}, {} interfaces)",
            device_descriptor.vendor,
            device_descriptor.product,
            context::speed_name(speed),
            device_descriptor.usb >> 8,
            (device_descriptor.usb >> 4) & 0xF,
            device_descriptor.class,
            configuration.interfaces.len()
        );

        // Drivers for its interfaces.
        let mut functions: Vec<Box<dyn Function>> = Vec::new();
        for interface in configuration.interfaces.iter().filter(|i| i.alternate == 0) {
            if let Some(f) = super::DRIVERS.iter().find_map(|probe| probe(&device_descriptor, interface)) {
                functions.push(f);
            } else {
                log!(
                    "OTW kernel: USB: port {port}: interface {} (class {:02x}.{:02x}.{:02x}): no driver",
                    interface.number,
                    interface.class,
                    interface.subclass,
                    interface.protocol
                );
            }
        }
        if functions.is_empty() {
            return Ok(());
        }

        // Their endpoints.
        let mut pipes = Vec::new();
        let mut contexts: Vec<(u8, [u32; 8])> = Vec::new();
        for (index, f) in functions.iter().enumerate() {
            for endpoint in f.endpoints() {
                if matches!(endpoint.transfer_type(), descriptor::CONTROL | descriptor::ISOCHRONOUS) {
                    log!("OTW kernel: USB: port {port}: endpoint {:#x} is of a kind not driven yet", endpoint.address);
                    continue;
                }
                let (mut pipe, words) = self.open_endpoint(speed, &endpoint, index);
                pipe.on_request = f.on_request();
                contexts.push((pipe.dci, words));
                pipes.push(pipe);
            }
        }
        let last = contexts.iter().map(|(dci, _)| *dci).max().unwrap_or(1);
        self.input_context(slot).ok_or(UsbError::Gone)?.zero();
        let add = contexts.iter().fold(1u32, |add, (dci, _)| add | 1 << dci);
        self.write_context(slot, 0, &[0, add]);
        let place = context::Slot { context_entries: last, ..place };
        self.write_context(slot, 1, &place.words());
        for (dci, words) in &contexts {
            self.write_context(slot, 1 + *dci as usize, words);
        }
        // (Their rings are the device's before the controller hears of
        // them: they go with its slot, not before.)
        if let Some(Some(device)) = self.devices.get_mut(slot as usize) {
            device.pipes = pipes;
        }
        self.command(Trb::configure_endpoint(self.input_context(slot).ok_or(UsbError::Gone)?.address(), slot))?;
        self.control(slot, Setup::set_configuration(configuration.value), &[], 0)?;
        if let Some(Some(device)) = self.devices.get_mut(slot as usize) {
            device.place = place;
            device.functions = functions.into_iter().map(Some).collect();
        }

        // Start them, and their transfers.
        let name = self.name.clone();
        let mut started = Vec::new();
        self.with_functions(slot, |functions, control, _| {
            for (index, slot_function) in functions.iter_mut().enumerate() {
                let Some(f) = slot_function else { continue };
                match f.start(control) {
                    Ok(()) => {
                        log!("OTW kernel: USB: port {port}: {} ({name})", f.name());
                        started.push(index);
                    }
                    Err(error) => {
                        log!("OTW kernel: USB: port {port}: {} does not start ({error:?})", f.name());
                        *slot_function = None;
                    }
                }
            }
        });
        let dcis: Vec<u8> = match self.devices.get(slot as usize) {
            Some(Some(device)) => device.pipes.iter().filter(|p| started.contains(&p.function)).map(|p| p.dci).collect(),
            _ => Vec::new(),
        };
        for dci in dcis {
            self.queue_transfer(slot, dci);
        }
        Ok(())
    }

    /// A pipe for `endpoint` of the function `function`, and its endpoint
    /// context.
    fn open_endpoint(&self, speed: u8, endpoint: &Endpoint, function: usize) -> (Pipe, [u32; 8]) {
        let ring_page = Page::new();
        let ring = ProducerRing::new();
        let max_packet = endpoint.packet_size().max(1);
        let interrupt = endpoint.transfer_type() == descriptor::INTERRUPT;
        let kind = match (endpoint.transfer_type(), endpoint.is_in()) {
            (descriptor::INTERRUPT, true) => context::EP_INTERRUPT_IN,
            (descriptor::INTERRUPT, false) => context::EP_INTERRUPT_OUT,
            // Bulk (no other kind is opened).
            (_, true) => context::EP_BULK_IN,
            (_, false) => context::EP_BULK_OUT,
        };
        let bulk = endpoint.transfer_type() == descriptor::BULK;
        let superspeed = speed >= context::SUPER_SPEED;
        // High speed interrupt endpoints may move up to 3 packets each
        // interval; SuperSpeed bulk ones a burst of up to 16 packets (their
        // companion descriptor says).
        let burst = match () {
            _ if speed == context::HIGH_SPEED && interrupt => ((endpoint.max_packet >> 11) & 3) as u8,
            _ if superspeed && bulk => endpoint.burst,
            _ => 0,
        };
        // Streams, where the endpoint and the controller have them (a UAS
        // disk's status and data pipes).
        let streaming = superspeed && bulk && endpoint.streams > 0 && self.max_psa >= MAX_STREAMS;
        let (stream_array, streams) = if streaming {
            let count = STREAMS.min(1 << endpoint.streams);
            debug_assert!(count < context::stream_array_entries(MAX_STREAMS));
            (Some(Page::new()), (0..count).map(|_| (Page::new(), ProducerRing::new())).collect())
        } else {
            (None, Vec::new())
        };
        let context = EndpointContext {
            kind,
            max_packet,
            max_burst: burst,
            interval: if interrupt { context::interrupt_interval(speed, endpoint.interval) } else { 0 },
            dequeue: match &stream_array {
                Some(array) => array.address(),
                None => ring.dequeue_pointer(ring_page.address()),
            },
            average_trb_length: if bulk { 3 * 1024 } else { max_packet },
            max_esit_payload: if interrupt { max_packet as u32 * (burst as u32 + 1) } else { 0 },
            max_streams: if streaming { MAX_STREAMS } else { 0 },
        };
        let words = context.words();
        // A bulk transfer going in may span packets (it ends at a short
        // one): room for what a Bluetooth adapter sends at once.
        let length = if endpoint.transfer_type() == descriptor::BULK { 2048 } else { (max_packet as u32 * (burst as u32 + 1)).min(PAGE as u32) };
        let pipe = Pipe {
            dci: endpoint.dci(),
            address: endpoint.address,
            ring_page,
            ring,
            buffer: Page::new(),
            length,
            function,
            pending: 0,
            halted: false,
            on_request: false,
            big: None,
            context,
            fresh: true,
            stream_array,
            streams,
            queued: None,
            stuck: false,
        };
        pipe.write_stream_array();
        (pipe, words)
    }

    /// The device on root port `port` is gone.
    fn detach(&mut self, port: u8) {
        let slot = core::mem::take(&mut self.port_slot[port as usize]);
        if slot != 0 {
            self.detach_slot(slot);
        }
    }

    /// The device in `slot` is gone (or failed to set up); a hub's devices
    /// with it.
    fn detach_slot(&mut self, slot: u8) {
        let Some(mut device) = self.devices.get_mut(slot as usize).and_then(|d| d.take()) else {
            let _ = self.command(Trb::disable_slot(slot));
            return;
        };
        for &(_, child) in &device.children {
            self.detach_slot(child);
        }
        match device.parent {
            Some((hub, _)) => {
                if let Some(Some(hub)) = self.devices.get_mut(hub as usize) {
                    hub.children.retain(|&(_, s)| s != slot);
                }
            }
            None => {
                if self.port_slot[device.place.root_port as usize] == slot {
                    self.port_slot[device.place.root_port as usize] = 0;
                }
            }
        }
        let name = context::location_name(device.place.root_port, device.place.route);
        for f in device.functions.iter_mut().flatten() {
            f.removed(&mut self.input);
            log!("OTW kernel: USB: port {name}: {} unplugged ({})", f.name(), context::speed_name(device.place.speed));
        }
        match self.command(Trb::disable_slot(slot)) {
            Ok(_) | Err(UsbError::Failed(trb::SLOT_NOT_ENABLED)) => {
                // (Its memory goes now, the controller done with it.)
                self.dcbaa.write64(slot as usize * 8, 0);
                drop(device);
            }
            Err(error) => {
                // The controller may still use its contexts, rings and
                // buffers: never given back.
                log!("OTW kernel: USB: port {name}: its slot is not let go of ({error:?}): its memory is kept");
                core::mem::forget(device);
            }
        }
        self.deferred.retain(|(s, _, _)| *s != slot);
    }

    /// One transfer on the device's endpoint `address` (bulk or interrupt),
    /// waited for: `data` out, or up to `into.len()` bytes in on an
    /// endpoint read on request. How many bytes moved (in: fewer when the
    /// device ended with a short packet).
    fn bulk(&mut self, slot: u8, address: u8, data: &[u8], into: &mut [u8], timeout_us: u64) -> Result<usize, UsbError> {
        let length = if address & 0x80 != 0 { into.len() } else { data.len() };
        self.submit(slot, address, 0, data, length)?;
        self.collect(slot, address, into, timeout_us)
    }

    /// The most one transfer moves on the device in `slot`.
    fn max_transfer(&self, slot: u8) -> usize {
        match self.device(slot) {
            Some(device) if device.place.speed >= context::SUPER_SPEED => SUPER_BIG,
            _ => BIG,
        }
    }

    /// Start a transfer on the device's endpoint `address` (stream
    /// `stream`, or 0): `data` out, or up to `length` bytes in on an
    /// endpoint read on request; not waited for (`collect`). One at a time
    /// on each endpoint. Past a page it goes through the pipe's big buffer
    /// in chained TRBs (made the first time: never once the kernel has
    /// stopped, whose transfers are a page at most).
    fn submit(&mut self, slot: u8, address: u8, stream: u16, data: &[u8], length: usize) -> Result<(), UsbError> {
        let data_in = address & 0x80 != 0;
        let length = if data_in { length } else { data.len() };
        let most = self.max_transfer(slot);
        let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
        let pipe = device.pipes.iter_mut().find(|p| p.address == address && (!data_in || p.on_request)).ok_or(UsbError::Unsupported)?;
        if length > most || pipe.queued.is_some() {
            return Err(UsbError::Unsupported);
        }
        if self.given_up || pipe.stuck {
            // The ring and the buffer may still be the controller's.
            return Err(UsbError::Timeout);
        }
        let (pointer, physical) = if length <= PAGE {
            (pipe.buffer.pointer, pipe.buffer.address())
        } else {
            let big = pipe.big.get_or_insert_with(|| Big::new(most));
            (big.pointer, big.address())
        };
        if !data_in {
            // SAFETY: the buffer holds `length` bytes (a page, or `most`).
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), pointer, length) };
        }
        let max_packet = pipe.context.max_packet as usize;
        let dci = pipe.dci;
        let (ring_page, ring) = pipe.ring_of(stream).ok_or(UsbError::Unsupported)?;
        let mut queued = Queued { pieces: [(0, 0, 0); MAX_PIECES], count: 0, length, done: None };
        if length <= trb::TRB_MOST as usize && physical % trb::TRB_MOST + length as u64 <= trb::TRB_MOST {
            // One TRB (an empty transfer too).
            queued.pieces[0] = (ring.push(ring_page, Trb::normal(physical, length as u32)), 0, length);
            queued.count = 1;
        } else {
            let mut offset = 0;
            for (at, n, still) in trb::pieces(physical, length, max_packet) {
                let last = offset + n as usize == length;
                queued.pieces[queued.count] = (ring.push(ring_page, Trb::normal_piece(at, n, last, still)), offset, n as usize);
                queued.count += 1;
                offset += n as usize;
            }
        }
        pipe.queued = Some(queued);
        pipe.fresh = false;
        arch::dma_wmb();
        write32(self.doorbells + slot as u64 * 4, dci as u32 | (stream as u32) << 16);
        Ok(())
    }

    /// Wait (up to `timeout_us`) for the transfer submitted on endpoint
    /// `address`: how many bytes moved (in: copied to `into`). Other
    /// events are seen to meanwhile (another endpoint's submitted transfer
    /// ending is kept for its own `collect`). On a timeout it is still
    /// there (`cancel` or `clear_halt` take it away).
    fn collect(&mut self, slot: u8, address: u8, into: &mut [u8], timeout_us: u64) -> Result<usize, UsbError> {
        // A disk answers within a few hundred microseconds or a few
        // milliseconds: looked for more often than a millisecond apart at
        // first (other tasks run meanwhile, if any wait).
        let start = apic::now_us();
        let stopped = kernel_stopped();
        let timeout_us = if stopped { timeout_us.min(STOPPED_TIMEOUT_US) } else { timeout_us };
        let result = loop {
            let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
            let pipe = device.pipes.iter_mut().find(|p| p.address == address && p.queued.is_some()).ok_or(UsbError::Unsupported)?;
            if let Some(done) = pipe.queued.as_ref().and_then(|q| q.done) {
                let queued = pipe.queued.take();
                let pointer = match (&pipe.big, queued.as_ref().map_or(0, |q| q.length)) {
                    (Some(big), length) if length > PAGE => big.pointer,
                    _ => pipe.buffer.pointer,
                };
                break (done, pipe.dci, pointer);
            }
            while let Some(event) = self.next_event() {
                self.dispatch(event);
            }
            let waited = apic::now_us() - start;
            if waited > timeout_us {
                return Err(UsbError::Timeout);
            }
            if waited < 100 || stopped {
                core::hint::spin_loop();
            } else if waited < 5_000 {
                sched::yield_now();
            } else {
                sched::sleep_us(1000);
            }
        };
        match result {
            (Ok(moved), _, pointer) => {
                if address & 0x80 != 0 {
                    let moved = moved.min(into.len());
                    // SAFETY: the buffer the transfer used; `moved` is at
                    // most its length.
                    unsafe { core::ptr::copy_nonoverlapping(pointer, into.as_mut_ptr(), moved) };
                }
                Ok(moved)
            }
            (Err(code), dci, _) => {
                // The endpoint halted: the controller's side of it back to
                // running (the device's: `clear_halt`).
                self.take_back(slot, dci, true);
                Err(if code == trb::STALL { UsbError::Stall } else { UsbError::Failed(code) })
            }
        }
    }

    /// Give up the transfer submitted on endpoint `address`: the endpoint
    /// stopped, its ring (or the stream's) moved past it.
    fn cancel(&mut self, slot: u8, address: u8) {
        let pipe = self.device(slot).and_then(|d| d.pipes.iter().find(|p| p.address == address && p.queued.is_some()));
        let Some(dci) = pipe.map(|p| p.dci) else { return };
        self.take_back(slot, dci, false);
    }

    /// Endpoint `address` back to its start on both sides: the transfer
    /// that never ended given up and the controller's data toggle reset
    /// (a halted endpoint's was when it halted: `take_back`), then the
    /// device's (CLEAR_FEATURE ENDPOINT_HALT). An endpoint that does not
    /// stop, or is not set up again, stays stuck.
    fn clear_halt(&mut self, slot: u8, address: u8) -> Result<(), UsbError> {
        let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
        let place = device.place;
        let pipe = device.pipes.iter_mut().find(|p| p.address == address).ok_or(UsbError::Unsupported)?;
        let dci = pipe.dci;
        if !pipe.fresh || pipe.stuck {
            // Stopped (refused if it is already), then dropped and added
            // again, its ring (each stream's) from where the next transfer
            // goes.
            self.set_stuck(slot, dci, true);
            if !takeback::not_running(&self.command(Trb::stop_endpoint(slot, dci)).map(|_| ())) {
                log!("OTW kernel: USB: slot {slot} endpoint {address:#x}: does not stop: not used");
                return Err(UsbError::Timeout);
            }
            let pipe = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).and_then(|d| d.pipes.iter_mut().find(|p| p.address == address)).ok_or(UsbError::Gone)?;
            match &pipe.stream_array {
                Some(_) => pipe.write_stream_array(),
                None => pipe.context.dequeue = pipe.ring.dequeue_pointer(pipe.ring_page.address()),
            }
            let words = pipe.context.words();
            self.input_context(slot).ok_or(UsbError::Gone)?.zero();
            self.write_context(slot, 0, &[1 << dci, 1 << dci | 1]);
            self.write_context(slot, 1, &place.words());
            self.write_context(slot, 1 + dci as usize, &words);
            self.command(Trb::configure_endpoint(self.input_context(slot).ok_or(UsbError::Gone)?.address(), slot))?;
            self.set_stuck(slot, dci, false);
            self.set_fresh(slot, dci);
        }
        self.control(slot, Setup::clear_endpoint_halt(address), &[], 0).map(|_| ())
    }

    /// The device in `slot` is a hub: its slot context says so (and how
    /// many ports, how its translator works).
    fn set_hub(&mut self, slot: u8, ports: u8, think_time: u8) -> Result<(), UsbError> {
        let device = self.devices.get_mut(slot as usize).and_then(|d| d.as_mut()).ok_or(UsbError::Gone)?;
        device.place.hub = Some((ports, think_time, false));
        let place = device.place;
        self.input_context(slot).ok_or(UsbError::Gone)?.zero();
        self.write_context(slot, 0, &[0, 1]);
        self.write_context(slot, 1, &place.words());
        self.command(Trb::configure_endpoint(self.input_context(slot).ok_or(UsbError::Gone)?.address(), slot)).map(|_| ())
    }
}

/// The commands for one endpoint (`Xhci::take_back`).
struct Endpoints<'a> {
    controller: &'a mut Xhci,
    slot: u8,
    dci: u8,
}

impl takeback::Commands for Endpoints<'_> {
    fn stop(&mut self) -> Result<(), UsbError> {
        self.controller.command(Trb::stop_endpoint(self.slot, self.dci)).map(|_| ())
    }

    fn reset(&mut self) -> Result<(), UsbError> {
        self.controller.command(Trb::reset_endpoint(self.slot, self.dci))?;
        self.controller.set_fresh(self.slot, self.dci);
        Ok(())
    }

    fn move_on(&mut self) -> Result<(), UsbError> {
        self.controller.move_on(self.slot, self.dci)
    }
}

/// Requests to one device, for its functions.
struct Requests<'a> {
    controller: &'a mut Xhci,
    slot: u8,
}

impl Control for Requests<'_> {
    fn control_in(&mut self, setup: Setup, buffer: &mut [u8]) -> Result<usize, UsbError> {
        let data = self.controller.control(self.slot, setup, &[], buffer.len())?;
        let n = data.len().min(buffer.len());
        buffer[..n].copy_from_slice(&data[..n]);
        Ok(n)
    }

    fn control_out(&mut self, setup: Setup, data: &[u8]) -> Result<(), UsbError> {
        self.controller.control(self.slot, setup, data, 0).map(|_| ())
    }

    fn sleep_ms(&mut self, ms: u32) {
        if kernel_stopped() {
            apic::delay_us(ms as u64 * 1000);
        } else {
            sched::sleep_us(ms as u64 * 1000);
        }
    }

    fn place(&self) -> Option<DevicePlace> {
        self.controller.index.map(|controller| DevicePlace { controller, slot: self.slot })
    }

    fn speed(&self) -> u8 {
        self.controller.device(self.slot).map_or(0, |d| d.place.speed)
    }

    fn depth(&self) -> u8 {
        self.controller.device(self.slot).map_or(0, |d| d.depth)
    }

    fn set_hub(&mut self, ports: u8, think_time: u8) -> Result<(), UsbError> {
        self.controller.set_hub(self.slot, ports, think_time)
    }

    fn send(&mut self, endpoint: u8, data: &[u8]) -> Result<(), UsbError> {
        self.send_within(endpoint, data, 1000)
    }

    fn send_within(&mut self, endpoint: u8, data: &[u8], timeout_ms: u32) -> Result<(), UsbError> {
        if endpoint & 0x80 != 0 {
            return Err(UsbError::Unsupported);
        }
        self.controller.bulk(self.slot, endpoint, data, &mut [], timeout_ms as u64 * 1000).map(|_| ())
    }

    fn receive(&mut self, endpoint: u8, buffer: &mut [u8], timeout_ms: u32) -> Result<usize, UsbError> {
        if endpoint & 0x80 == 0 {
            return Err(UsbError::Unsupported);
        }
        self.controller.bulk(self.slot, endpoint, &[], buffer, timeout_ms as u64 * 1000)
    }

    fn clear_halt(&mut self, endpoint: u8) -> Result<(), UsbError> {
        self.controller.clear_halt(self.slot, endpoint)
    }

    fn streams(&self, endpoint: u8) -> u16 {
        let pipe = self.controller.device(self.slot).and_then(|d| d.pipes.iter().find(|p| p.address == endpoint));
        pipe.map_or(0, |p| p.streams.len() as u16)
    }

    fn submit(&mut self, endpoint: u8, stream: u16, data: &[u8], length: usize) -> Result<(), UsbError> {
        self.controller.submit(self.slot, endpoint, stream, data, length)
    }

    fn collect(&mut self, endpoint: u8, into: &mut [u8], timeout_ms: u32) -> Result<usize, UsbError> {
        self.controller.collect(self.slot, endpoint, into, timeout_ms as u64 * 1000)
    }

    fn cancel(&mut self, endpoint: u8) {
        self.controller.cancel(self.slot, endpoint)
    }

    fn max_transfer(&self) -> usize {
        self.controller.max_transfer(self.slot)
    }

    fn child_attached(&mut self, port: u8, speed: u8) {
        self.controller.pending_children.push_back((self.slot, port, Some(speed)));
    }

    fn child_detached(&mut self, port: u8) {
        self.controller.pending_children.push_back((self.slot, port, None));
    }
}
