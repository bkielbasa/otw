//! USB mass storage units as disks of the kernel's (`crate::disk::Disk`),
//! like NVMe and SATA ones. A unit's commands (`storage`) run in its
//! controller's task, the only one that talks to the device; a read or a
//! write from any other task is queued for it and waited for. When the
//! kernel stops, the stopping CPU drives the controller itself to save
//! the crash report (`super::stopped`, #1188).
//!
//! A unit ready at the kernel's start is offered as the system disk
//! (`take_found`): OTW started from a USB stick finds its boot partition
//! and drive C: there (#1180). Units plugged in later are driven but not
//! yet given a drive letter (#685).

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::class::{Control, DevicePlace, Function, InputEvent, UsbError};
use super::context;
use super::descriptor::{DeviceDescriptor, Endpoint, Interface};
use super::storage::{self, Ready, Unit};
use crate::disk::Disk;
use crate::sync::SpinLock;
use crate::{apic, log, sched};

/// How long a unit may take to become ready after it is plugged in (a
/// disk spinning up).
const READY_WITHIN_US: u64 = 30_000_000;
/// How often it is asked meanwhile.
const READY_EVERY_US: u64 = 100_000;
/// How long a task waits for its read or write before it gives up on the
/// controller's task.
const ANSWER_WITHIN_US: u64 = 300_000_000;
/// Reads and writes served before the controller looks at its other
/// devices again.
const JOBS_AT_ONCE: usize = 16;

const UNPLUGGED: &str = "the USB disk was unplugged";
const WRITE_PROTECTED: &str = "the USB disk is write-protected";

enum Work {
    Read { lba: u64, length: usize },
    Write { lba: u64, data: Vec<u8> },
    Flush,
}

/// A read or write some task waits for.
struct Job {
    work: Work,
    /// What it gave (a read: the sectors).
    result: SpinLock<Option<Result<Vec<u8>, &'static str>>>,
    /// 0 until the result is there; what the task waits on.
    done: AtomicU32,
}

impl Job {
    fn finish(&self, result: Result<Vec<u8>, &'static str>) {
        *self.result.lock() = Some(result);
        self.done.store(1, Ordering::SeqCst);
        sched::wake(&self.done, true);
    }
}

/// What the disk and its unit's driver share: the work waiting (None:
/// the device is gone).
struct Shared {
    queue: SpinLock<Option<VecDeque<Arc<Job>>>>,
    /// Write-protected (a locked card or stick): offered read-only.
    read_only: AtomicBool,
    /// `Unit::unsettled` and `Unit::given_up`, as the last command left
    /// them (#2872).
    unsettled: AtomicBool,
    given_up: AtomicBool,
}

pub struct UsbDisk {
    name: String,
    sector_size: usize,
    sectors: u64,
    shared: Arc<Shared>,
    /// Where the device is and what its writes need, for the kernel's
    /// stop (#1188); None: its controller cannot reach it then.
    stop: Option<(DevicePlace, storage::Target)>,
}

impl UsbDisk {
    /// Refused at once when the unit was given up.
    fn in_use(&self) -> Result<(), &'static str> {
        match self.shared.given_up.load(Ordering::SeqCst) {
            true => Err(storage::Error::GivenUp.text()),
            false => Ok(()),
        }
    }

    /// Where the stopping CPU finds the unit, and what its writes need.
    fn stopped(&self) -> Result<(DevicePlace, storage::Target), &'static str> {
        self.in_use()?;
        let (place, target) = self.stop.ok_or("a USB disk its controller cannot reach when the kernel stops")?;
        Ok((place, storage::Target { unsettled: self.shared.unsettled.load(Ordering::SeqCst), ..target }))
    }

    /// Have the controller's task do `work`, and wait for it.
    fn run(&self, work: Work) -> Result<Vec<u8>, &'static str> {
        self.in_use()?;
        let job = Arc::new(Job { work, result: SpinLock::new(None), done: AtomicU32::new(0) });
        match self.shared.queue.lock().as_mut() {
            Some(queue) => queue.push_back(job.clone()),
            None => return Err(UNPLUGGED),
        }
        super::work_arrived();
        let start = apic::now_us();
        while job.done.load(Ordering::SeqCst) == 0 {
            if apic::now_us() - start > ANSWER_WITHIN_US {
                return Err("the USB disk did not answer in time");
            }
            sched::wait_on(&job.done, 0, 100_000);
        }
        let result = job.result.lock().take();
        result.unwrap_or(Err(UNPLUGGED))
    }
}

impl Disk for UsbDisk {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn sector_size(&self) -> usize {
        self.sector_size
    }

    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        // (The last sector of a read that ends within one is read whole.)
        let length = buffer.len().div_ceil(self.sector_size) * self.sector_size;
        let data = self.run(Work::Read { lba, length })?;
        let n = buffer.len();
        buffer.copy_from_slice(data.get(..n).ok_or("the USB disk gave less data than asked")?);
        Ok(())
    }

    fn writable(&self) -> bool {
        !self.shared.read_only.load(Ordering::SeqCst)
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        if data.len() % self.sector_size != 0 {
            return Err("a write of part of a sector");
        }
        if !self.writable() {
            return Err(WRITE_PROTECTED);
        }
        self.run(Work::Write { lba, data: data.to_vec() }).map(|_| ())
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.run(Work::Flush).map(|_| ())
    }

    /// When the kernel stops: its controller driven by the stopping CPU,
    /// if the controller's task is between rounds (#1188).
    fn write_stopped(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        let (place, target) = self.stopped()?;
        if data.len() % self.sector_size != 0 {
            return Err("a write of part of a sector");
        }
        super::stopped(place, |control| storage::write_stopped(&target, control, lba, data).map_err(|e| e.text()))
    }

    fn flush_stopped(&self) -> Result<(), &'static str> {
        let (place, target) = self.stopped()?;
        super::stopped(place, |control| storage::flush_stopped(&target, control).map_err(|e| e.text()))
    }

    fn writes_when_stopped(&self) -> bool {
        self.stop.is_some()
    }
}

/// Units that became ready and nobody took yet.
static FOUND: SpinLock<Vec<Arc<dyn Disk>>> = SpinLock::new(Vec::new());
/// Units set up and not yet ready or given up (the kernel's start waits
/// for them).
static STARTING: AtomicU32 = AtomicU32::new(0);

/// The USB disks that became ready since the last call.
pub fn take_found() -> Vec<Arc<dyn Disk>> {
    core::mem::take(&mut *FOUND.lock())
}

/// How many USB disks are being started (found, not ready yet).
pub fn starting() -> u32 {
    STARTING.load(Ordering::SeqCst)
}

enum State {
    /// Asked whether it is ready, until `deadline`; next at `next`.
    Starting { next: u64, deadline: u64 },
    Ready,
    Failed,
}

struct Stick {
    unit: Unit,
    shared: Arc<Shared>,
    state: State,
    /// The disk, while it waits to be taken (to withdraw it if unplugged).
    offered: Option<Arc<dyn Disk>>,
}

/// The interfaces this driver takes: mass storage with SCSI commands over
/// the bulk-only transport or UAS. (Only first settings are offered: a
/// device with bulk-only there and UAS as its second is driven bulk-only.)
pub fn probe(_device: &DeviceDescriptor, interface: &Interface) -> Option<Box<dyn Function>> {
    let unit = Unit::of(interface)?;
    let no = || AtomicBool::new(false);
    let shared = Arc::new(Shared { queue: SpinLock::new(Some(VecDeque::new())), read_only: no(), unsettled: no(), given_up: no() });
    Some(Box::new(Stick { unit, shared, state: State::Failed, offered: None }))
}

impl Stick {
    fn label(&self) -> String {
        let name = alloc::format!("{} {}", self.unit.vendor, self.unit.product);
        match name.trim() {
            "" => String::from("USB disk"),
            name => alloc::format!("USB disk {name}"),
        }
    }

    /// No longer starting: ready, or given up.
    fn started(&mut self, state: State) {
        if matches!(self.state, State::Starting { .. }) {
            STARTING.fetch_sub(1, Ordering::SeqCst);
        }
        self.state = state;
    }

    /// Ask whether the unit is ready; it becomes a disk when it is.
    fn settle(&mut self, control: &mut dyn Control, now_us: u64) {
        let State::Starting { deadline, .. } = self.state else { return };
        match self.unit.make_ready(control) {
            Ok(Ready::Yes) => {
                let stop = control.place().map(|place| (place, self.unit.target()));
                self.shared.read_only.store(self.unit.read_only, Ordering::SeqCst);
                // How it is reached, in its name: the log, the crash
                // screen and Settings' About page show it (a photo of the
                // screen tells which transport and speed a machine got).
                let name = alloc::format!("{} ({}, {})", self.label(), self.unit.transport.name(), context::speed_name(control.speed()));
                let disk: Arc<dyn Disk> = Arc::new(UsbDisk { name, sector_size: self.unit.block_size, sectors: self.unit.blocks, shared: self.shared.clone(), stop });
                log!(
                    "OTW kernel: USB: {}: {} MiB in sectors of {} bytes, up to {} KiB a command{}{}{}",
                    disk.name(),
                    self.unit.blocks * self.unit.block_size as u64 >> 20,
                    self.unit.block_size,
                    self.unit.max_transfer / 1024,
                    if self.unit.units > 1 { alloc::format!(" (the first of its {} units)", self.unit.units) } else { String::new() },
                    if self.unit.read_only { "; write-protected (a lock switch?): read-only" } else { "" },
                    if disk.writes_when_stopped() { "" } else { "; a crash report cannot be written to it" }
                );
                // A kernel built to try the recovery on a real controller
                // (OTW_TEST_USB_RESET=1, never for releases): a transfer
                // that never ends (a status asked for when none is due,
                // bulk-only), the reset recovery, and the disk read as
                // before; a sector written back as it was; the speed.
                if option_env!("OTW_TEST_USB_RESET").is_some_and(|v| v != "0") {
                    let mut before = vec![0u8; self.unit.block_size];
                    let mut after = before.clone();
                    let read = self.unit.read(control, 0, &mut before);
                    let stuck = match self.unit.transport {
                        storage::Transport::BulkOnly { bulk_in, .. } => Some(control.receive(bulk_in.address, &mut [0u8; storage::CSW_LENGTH], 200)),
                        storage::Transport::Uas(_) => None,
                    };
                    self.unit.reset_recovery(control);
                    let again = self.unit.read(control, 0, &mut after);
                    let last = self.unit.blocks - 1;
                    let mut sector = vec![0u8; self.unit.block_size];
                    let mut back = sector.clone();
                    let written = self.unit.read(control, last, &mut sector).and_then(|()| self.unit.write(control, last, &sector)).and_then(|()| self.unit.read(control, last, &mut back));
                    // And how fast it reads: 32 MiB from its start.
                    let most = self.unit.max_transfer;
                    let mut block = vec![0u8; most];
                    let blocks = (32 << 20) / most as u64;
                    let step = (most / self.unit.block_size) as u64;
                    let start = apic::now_us();
                    let ok = (0..blocks.min(self.unit.blocks / step)).all(|i| self.unit.read(control, i * step, &mut block).is_ok());
                    log!("OTW kernel: USB: {}: speed test: 32 MiB read in {} ms ({})", disk.name(), (apic::now_us() - start) / 1000, if ok { "all read" } else { "a read failed" });
                    log!("OTW kernel: USB: {}: recovery test: read {read:?}, a status not due {stuck:?}, read after the recovery {again:?}, the same bytes: {}", disk.name(), before == after);
                    log!("OTW kernel: USB: {}: write test: the last sector written back {written:?}, the same bytes: {}", disk.name(), sector == back);
                }
                FOUND.lock().push(disk.clone());
                self.offered = Some(disk);
                self.started(State::Ready);
            }
            Ok(Ready::NotYet) if now_us < deadline => self.state = State::Starting { next: now_us + READY_EVERY_US, deadline },
            Ok(Ready::NotYet) => {
                log!("OTW kernel: USB: {}: not ready after {} seconds: given up", self.label(), READY_WITHIN_US / 1_000_000);
                self.started(State::Failed);
            }
            Err(error) => {
                log!("OTW kernel: USB: {}: cannot be used: {}", self.label(), error.text());
                self.started(State::Failed);
            }
        }
    }

    fn serve(&mut self, control: &mut dyn Control) {
        for _ in 0..JOBS_AT_ONCE {
            let Some(job) = self.shared.queue.lock().as_mut().and_then(|q| q.pop_front()) else { return };
            let result = match &job.work {
                Work::Read { lba, length } => {
                    let mut data = vec![0u8; *length];
                    self.unit.read(control, *lba, &mut data).map(|()| data)
                }
                Work::Write { lba, data } => self.unit.write(control, *lba, data).map(|()| Vec::new()),
                Work::Flush => self.unit.flush(control).map(|()| Vec::new()),
            };
            self.shared.unsettled.store(self.unit.unsettled, Ordering::SeqCst);
            let given_up_before = self.shared.given_up.swap(self.unit.given_up, Ordering::SeqCst);
            // (That it was given up is told once.)
            match &result {
                Err(error) if !given_up_before => log!("OTW kernel: USB: {}: {}", self.label(), error.text()),
                _ => {}
            }
            if self.unit.read_only && !self.shared.read_only.swap(true, Ordering::SeqCst) {
                log!("OTW kernel: USB: {}: it refused a write as write-protected (a lock switch?): read-only from now on", self.label());
            }
            job.finish(result.map_err(|e| e.text()));
        }
        // More waiting: the controller comes back at once.
        if self.shared.queue.lock().as_ref().is_some_and(|q| !q.is_empty()) {
            super::work_arrived();
        }
    }
}

impl Function for Stick {
    fn name(&self) -> &'static str {
        "mass storage"
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        self.unit.endpoints()
    }

    fn on_request(&self) -> bool {
        true
    }

    fn start(&mut self, control: &mut dyn Control) -> Result<(), UsbError> {
        self.unit.identify(control).map_err(|error| {
            log!("OTW kernel: USB: mass storage: {}", error.text());
            match error {
                storage::Error::Gone => UsbError::Gone,
                storage::Error::Transport(error) => error,
                _ => UsbError::Unsupported,
            }
        })?;
        let now = apic::now_us();
        STARTING.fetch_add(1, Ordering::SeqCst);
        self.state = State::Starting { next: now, deadline: now + READY_WITHIN_US };
        self.settle(control, now);
        Ok(())
    }

    fn report(&mut self, _endpoint: u8, _data: &[u8], _now_us: u64, _input: &mut Vec<InputEvent>) {}

    fn tick(&mut self, control: &mut dyn Control, now_us: u64, _input: &mut Vec<InputEvent>) {
        match self.state {
            State::Starting { next, .. } if now_us >= next => self.settle(control, now_us),
            State::Ready => self.serve(control),
            _ => {}
        }
    }

    fn removed(&mut self, _input: &mut Vec<InputEvent>) {
        let taken = self.offered.as_ref().is_some_and(|disk| !FOUND.lock().iter().any(|found| Arc::ptr_eq(found, disk)));
        if matches!(self.state, State::Ready) && taken {
            // Taken (its partitions mounted): what is open on it fails.
            log!("OTW kernel: USB: {}: unplugged while in use: its reads and writes fail from now on (what was not written yet is lost)", self.label());
        }
        self.started(State::Failed);
        // Nothing more is queued; what waits fails.
        let waiting = self.shared.queue.lock().take();
        for job in waiting.into_iter().flatten() {
            job.finish(Err(UNPLUGGED));
        }
        if let Some(offered) = self.offered.take() {
            FOUND.lock().retain(|disk| !Arc::ptr_eq(disk, &offered));
        }
    }
}
