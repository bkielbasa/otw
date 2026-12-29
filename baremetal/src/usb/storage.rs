//! USB mass storage: sticks, card readers and disks in USB cases, as far
//! as their bytes: the bulk-only transport (a command block wrapper out, the
//! data, a status wrapper in, and the reset recovery when that goes wrong)
//! carrying SCSI commands (INQUIRY, TEST UNIT READY, REQUEST SENSE, READ
//! CAPACITY, MODE SENSE, READ, WRITE, SYNCHRONIZE CACHE), or the same
//! commands over UAS (`super::uas`, disk cases that offer only that). Pure:
//! it sees the device only through `class::Control`, so the tests run it
//! against a pretend stick. What makes a unit a disk of the kernel's is
//! `super::disk`.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::class::{Control, UsbError};
use super::descriptor::{self, Endpoint, Interface, Setup};
use super::uas::{self, Uas};

pub const CLASS_STORAGE: u8 = 0x08;
/// SCSI commands, as they are (not the floppy or ATAPI wrappings).
pub const SUBCLASS_SCSI: u8 = 0x06;
/// Bulk-only transport.
const PROTOCOL_BULK_ONLY: u8 = 0x50;

/// The most one command moves unless the controller driver takes more in
/// one transfer (`Control::max_transfer`: more at SuperSpeed).
pub const MAX_TRANSFER: usize = 64 * 1024;
/// MODE SENSE(6) of all pages asks for this much: what Windows asks, and
/// so what many USB disks take (Linux's usb-storage does the same:
/// `use_192_bytes_for_3f`, drivers/usb/storage/scsiglue.c).
const MODE_SENSE_LENGTH: u8 = 192;

/// How long a command block may take to go out.
const COMMAND_MS: u32 = 5_000;
/// How long the data and the status may take (a disk spinning up, a stick
/// tidying its flash).
const DATA_MS: u32 = 20_000;
/// How long emptying the write cache may take.
const FLUSH_MS: u32 = 60_000;

const CBW_SIGNATURE: u32 = 0x4342_5355; // "USBC"
const CSW_SIGNATURE: u32 = 0x5342_5355; // "USBS"
pub const CBW_LENGTH: usize = 31;
pub const CSW_LENGTH: usize = 13;

// SCSI commands.
pub const TEST_UNIT_READY: u8 = 0x00;
pub const REQUEST_SENSE: u8 = 0x03;
pub const INQUIRY: u8 = 0x12;
pub const MODE_SENSE_6: u8 = 0x1A;
pub const START_STOP_UNIT: u8 = 0x1B;
pub const READ_CAPACITY_10: u8 = 0x25;
pub const READ_10: u8 = 0x28;
pub const WRITE_10: u8 = 0x2A;
pub const SYNCHRONIZE_CACHE_10: u8 = 0x35;
pub const READ_16: u8 = 0x88;
pub const WRITE_16: u8 = 0x8A;
pub const SERVICE_ACTION_IN_16: u8 = 0x9E;
/// READ CAPACITY(16), a service action.
pub const READ_CAPACITY_16: u8 = 0x10;

// Sense keys.
pub const NOT_READY: u8 = 0x2;
pub const MEDIUM_ERROR: u8 = 0x3;
pub const ILLEGAL_REQUEST: u8 = 0x5;
pub const UNIT_ATTENTION: u8 = 0x6;
pub const DATA_PROTECT: u8 = 0x7;

/// Why a command failed, as the device tells it (REQUEST SENSE).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sense {
    pub key: u8,
    pub code: u8,
    pub qualifier: u8,
}

impl Sense {
    /// From sense data, in the fixed (0x70, 0x71) or the descriptor (0x72,
    /// 0x73) format.
    pub fn parse(data: &[u8]) -> Option<Self> {
        match data.first()? & 0x7F {
            0x70 | 0x71 if data.len() >= 14 => Some(Self { key: data[2] & 0x0F, code: data[12], qualifier: data[13] }),
            // (A device may send only the first bytes.)
            0x70 | 0x71 if data.len() >= 3 => Some(Self { key: data[2] & 0x0F, code: 0, qualifier: 0 }),
            0x72 | 0x73 if data.len() >= 4 => Some(Self { key: data[1] & 0x0F, code: data[2], qualifier: data[3] }),
            _ => None,
        }
    }

    /// No medium in the drive (a card reader without a card).
    pub fn no_medium(&self) -> bool {
        self.key == NOT_READY && self.code == 0x3A
    }

    /// The unit waits to be told to start.
    fn wants_start(&self) -> bool {
        self.key == NOT_READY && self.code == 0x04 && self.qualifier == 0x02
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The transport failed (reset recovery was done): a transfer that
    /// stalled where it must not, timed out, or a status that is not one.
    Transport(UsbError),
    /// The device refused the command.
    Sense(Sense),
    /// Less data than the command was to move.
    Short,
    /// The device is not there any more.
    Gone,
    /// It is there, but no recovery got it out of a failed command: it is
    /// asked nothing more.
    GivenUp,
    /// What this driver cannot work with.
    Unsupported(&'static str),
}

impl Error {
    /// For the kernel's disk errors.
    pub fn text(&self) -> &'static str {
        match self {
            Error::Transport(UsbError::Timeout) => "the USB disk did not answer in time",
            Error::Transport(_) => "the USB disk's transfer failed",
            Error::Sense(sense) if sense.no_medium() => "no medium in the USB drive",
            Error::Sense(Sense { key: NOT_READY, .. }) => "the USB disk is not ready",
            Error::Sense(Sense { key: MEDIUM_ERROR, .. }) => "the USB disk cannot read or write these sectors",
            Error::Sense(Sense { key: DATA_PROTECT, .. }) => "the USB disk is write-protected",
            Error::Sense(_) => "the USB disk refused the command",
            Error::Short => "the USB disk gave less data than asked",
            Error::Gone => "the USB disk was unplugged",
            Error::GivenUp => "the USB disk did not come back from an error: it is no longer used until it is plugged in again",
            Error::Unsupported(why) => why,
        }
    }
}

/// The data a command moves.
pub enum Data<'a> {
    None,
    In(&'a mut [u8]),
    Out(&'a [u8]),
}

/// A command block wrapper: the SCSI command `command` for unit `lun`,
/// moving `length` bytes of data (`data_in`: to the host).
pub fn command_block(tag: u32, length: u32, data_in: bool, lun: u8, command: &[u8]) -> [u8; CBW_LENGTH] {
    let mut block = [0u8; CBW_LENGTH];
    block[0..4].copy_from_slice(&CBW_SIGNATURE.to_le_bytes());
    block[4..8].copy_from_slice(&tag.to_le_bytes());
    block[8..12].copy_from_slice(&length.to_le_bytes());
    block[12] = if data_in { 0x80 } else { 0 };
    block[13] = lun & 0x0F;
    let n = command.len().min(16);
    block[14] = n as u8;
    block[15..15 + n].copy_from_slice(&command[..n]);
    block
}

/// A command status wrapper for the command `tag`: (bytes of data not
/// moved, status: 0 passed, 1 failed, 2 phase error). None: not one (the
/// wrong length, signature or tag, a status there is none of).
pub fn command_status(data: &[u8], tag: u32) -> Option<(u32, u8)> {
    if data.len() != CSW_LENGTH {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    if word(0) != CSW_SIGNATURE || word(4) != tag || data[12] > 2 {
        return None;
    }
    Some((word(8), data[12]))
}

/// READ or WRITE: the 10-byte command where the sectors fit its 32 bits,
/// the 16-byte one past them (disks over 2 TiB).
pub fn transfer_command(write: bool, lba: u64, blocks: u32) -> ([u8; 16], usize) {
    let mut command = [0u8; 16];
    if lba + blocks as u64 <= 1 << 32 && blocks <= 0xFFFF {
        command[0] = if write { WRITE_10 } else { READ_10 };
        command[2..6].copy_from_slice(&(lba as u32).to_be_bytes());
        command[7..9].copy_from_slice(&(blocks as u16).to_be_bytes());
        (command, 10)
    } else {
        command[0] = if write { WRITE_16 } else { READ_16 };
        command[2..10].copy_from_slice(&lba.to_be_bytes());
        command[10..14].copy_from_slice(&blocks.to_be_bytes());
        (command, 16)
    }
}

/// The text of an INQUIRY field: printable, without the padding.
fn field(bytes: &[u8]) -> String {
    let text: String = bytes.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { ' ' }).collect();
    String::from(text.trim())
}

/// What `Unit::make_ready` found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    /// Its size is known: it can be read.
    Yes,
    /// Not yet (spinning up, just powered): ask again in a moment.
    NotYet,
}

/// The most one command moves when the kernel has stopped: what the
/// controller driver's page-sized buffer takes, so nothing is allocated
/// then (every sector size driven divides it).
pub const STOPPED_TRANSFER: usize = 4096;

/// What a unit's writes need when the kernel has stopped (#1188): its
/// interface, endpoints and size, kept with the disk, for a unit of its
/// own made then (no allocation; the driver's unit is in its controller's
/// task, out of reach).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub interface: u8,
    pub transport: Transport,
    pub block_size: usize,
    pub blocks: u64,
    /// The unit may still be in an old command (`Unit::unsettled`).
    pub unsettled: bool,
}

/// How SCSI commands reach the unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// Bulk-only: a command block, the data and a status, over a bulk
    /// endpoint each way.
    BulkOnly { bulk_in: Endpoint, bulk_out: Endpoint },
    /// USB Attached SCSI: four pipes, streams at SuperSpeed.
    Uas(Uas),
}

impl Transport {
    pub fn name(&self) -> &'static str {
        match self {
            Transport::BulkOnly { .. } => "bulk-only",
            Transport::Uas(Uas { streams: 0, .. }) => "UAS",
            Transport::Uas(_) => "UAS with streams",
        }
    }
}

/// Write `data` (whole sectors) from sector `lba` once the kernel has
/// stopped, in commands of at most `STOPPED_TRANSFER` bytes: the command
/// block, the data, the status, with the transport's recovery as at any
/// time. The device waits for a command block: the controller's task
/// finished its last command before the kernel stopped (its lock was
/// free); one that did not recover from it (`unsettled`) is recovered
/// first.
pub fn write_stopped(target: &Target, control: &mut dyn Control, lba: u64, data: &[u8]) -> Result<(), Error> {
    let mut unit = Unit::stopped(target);
    let per_chunk = (STOPPED_TRANSFER / target.block_size.max(1)) as u64;
    for (i, chunk) in data.chunks(STOPPED_TRANSFER).enumerate() {
        unit.write(control, lba + i as u64 * per_chunk, chunk)?;
    }
    Ok(())
}

/// `flush` once the kernel has stopped.
pub fn flush_stopped(target: &Target, control: &mut dyn Control) -> Result<(), Error> {
    Unit::stopped(target).flush(control)
}

/// A mass storage interface's first logical unit.
pub struct Unit {
    interface: u8,
    pub transport: Transport,
    tag: u32,
    /// Logical units the device has (this driver takes the first).
    pub units: u8,
    pub vendor: String,
    pub product: String,
    pub removable: bool,
    pub block_size: usize,
    pub blocks: u64,
    /// Write-protected (a locked card or stick): MODE SENSE said so, or a
    /// write was refused for it.
    pub read_only: bool,
    /// The most one command moves.
    pub max_transfer: usize,
    /// Reset recoveries done (for the log and the tests).
    pub recoveries: u32,
    /// The last recovery did not work: the device may still be in the
    /// command that failed. A write it waits for the data of would take
    /// the next command block for that data; a UAS one would move its data
    /// with the next command of the same tag. No command is sent until a
    /// recovery works (#2872).
    pub unsettled: bool,
    /// No recovery worked: no command is sent any more, for good.
    pub given_up: bool,
    /// Bulk-only: the device waits for a command's data, or may.
    sending: bool,
}

impl Unit {
    /// The unit behind `interface`, if it is one this driver takes: SCSI
    /// commands over the bulk-only transport (a bulk endpoint each way) or
    /// UAS (its four pipes).
    pub fn of(interface: &Interface) -> Option<Self> {
        if interface.class != CLASS_STORAGE || interface.subclass != SUBCLASS_SCSI {
            return None;
        }
        let transport = match interface.protocol {
            PROTOCOL_BULK_ONLY => {
                let bulk = |data_in: bool| interface.endpoints.iter().find(|e| e.transfer_type() == descriptor::BULK && e.is_in() == data_in).copied();
                Transport::BulkOnly { bulk_in: bulk(true)?, bulk_out: bulk(false)? }
            }
            uas::PROTOCOL_UAS => Transport::Uas(Uas::new(uas::Pipes::of(interface)?)),
            _ => return None,
        };
        Some(Self {
            interface: interface.number,
            transport,
            tag: 0,
            units: 1,
            vendor: String::new(),
            product: String::new(),
            removable: false,
            block_size: 0,
            blocks: 0,
            read_only: false,
            max_transfer: MAX_TRANSFER,
            recoveries: 0,
            unsettled: false,
            given_up: false,
            sending: false,
        })
    }

    /// A unit for `target`, ready (identified and sized before), made
    /// without allocating.
    fn stopped(target: &Target) -> Self {
        Self {
            interface: target.interface,
            transport: target.transport,
            // (Any tag: the device gives it back.)
            tag: 0x5354_4F50,
            units: 1,
            vendor: String::new(),
            product: String::new(),
            removable: false,
            block_size: target.block_size,
            blocks: target.blocks,
            read_only: false,
            max_transfer: STOPPED_TRANSFER,
            recoveries: 0,
            unsettled: target.unsettled,
            given_up: false,
            // (Not known: taken as so.)
            sending: target.unsettled,
        }
    }

    /// What its writes need once the kernel has stopped.
    pub fn target(&self) -> Target {
        Target { interface: self.interface, transport: self.transport, block_size: self.block_size, blocks: self.blocks, unsettled: self.unsettled }
    }

    /// The endpoints its transport uses: two, or UAS's four.
    pub fn endpoints(&self) -> Vec<Endpoint> {
        match self.transport {
            Transport::BulkOnly { bulk_in, bulk_out } => vec![bulk_in, bulk_out],
            Transport::Uas(uas) => uas.pipes.endpoints().to_vec(),
        }
    }

    /// The reset recovery: bulk-only's class reset, then both endpoints
    /// out of their halt (the device then waits for a command block
    /// again); UAS's pipes cleared and its unit reset. `unsettled` says
    /// whether it worked, each step answered. (A device that refuses the
    /// class reset, as some do, is taken as ready unless it may wait for a
    /// write's data: an old read's data or status is told by its tag.)
    pub fn reset_recovery(&mut self, control: &mut dyn Control) {
        self.recoveries += 1;
        let settled = match &mut self.transport {
            Transport::BulkOnly { bulk_in, bulk_out } => {
                let (bulk_in, bulk_out) = (bulk_in.address, bulk_out.address);
                let reset = Setup { request_type: 0x21, request: 0xFF, value: 0, index: self.interface as u16, length: 0 };
                let reset = control.control_out(reset, &[]);
                let cleared = [bulk_in, bulk_out].map(|endpoint| control.clear_halt(endpoint).is_ok());
                cleared == [true; 2] && (reset.is_ok() || reset == Err(UsbError::Stall) && !self.sending)
            }
            Transport::Uas(uas) => uas.reset(control),
        };
        self.unsettled = !settled;
        self.sending &= !settled;
    }

    /// Before a command: the device is where it takes one, a recovery that
    /// did not work tried again.
    fn settle(&mut self, control: &mut dyn Control) -> Result<(), Error> {
        if self.unsettled && !self.given_up {
            self.reset_recovery(control);
        }
        match (self.given_up, self.unsettled) {
            (true, _) => Err(Error::GivenUp),
            (false, true) => Err(Error::Transport(UsbError::Timeout)),
            (false, false) => Ok(()),
        }
    }

    /// Bulk-only's endpoints (in, out).
    fn bulk_only(&self) -> Option<(u8, u8)> {
        match self.transport {
            Transport::BulkOnly { bulk_in, bulk_out } => Some((bulk_in.address, bulk_out.address)),
            Transport::Uas(_) => None,
        }
    }

    /// A transfer failed where the transport has no other way on.
    fn failed(&mut self, control: &mut dyn Control, error: UsbError) -> Error {
        if error == UsbError::Gone {
            return Error::Gone;
        }
        self.reset_recovery(control);
        Error::Transport(error)
    }

    /// An endpoint stalled where the transport allows it (the data, the
    /// status): out of its halt, and on.
    fn clear(&mut self, control: &mut dyn Control, endpoint: u8) -> Result<(), Error> {
        control.clear_halt(endpoint).map_err(|error| self.failed(control, error))
    }

    /// One command through the transport: how much data moved, and the
    /// status the device gave (0 passed, 1 failed, 2 phase error).
    fn transfer(&mut self, control: &mut dyn Control, command: &[u8], data: Data, timeout_ms: u32) -> Result<(usize, u8), Error> {
        self.tag = self.tag.wrapping_add(1);
        let tag = self.tag;
        let (length, data_in) = match &data {
            Data::None => (0, false),
            Data::In(buffer) => (buffer.len(), true),
            Data::Out(bytes) => (bytes.len(), false),
        };
        let Some((bulk_in, bulk_out)) = self.bulk_only() else { return Err(Error::Unsupported("not a bulk-only unit")) };
        let block = command_block(tag, length as u32, data_in, 0, command);
        self.sending = matches!(data, Data::Out(_));
        if let Err(error) = control.send_within(bulk_out, &block, COMMAND_MS) {
            return Err(self.failed(control, error));
        }
        // The data. A device that has less (or none) stalls the endpoint, or
        // ends with a short packet; its status says how much is missing.
        let mut moved = 0;
        match data {
            Data::None => {}
            Data::In(buffer) => match control.receive(bulk_in, buffer, timeout_ms) {
                Ok(n) => moved = n,
                Err(UsbError::Stall) => self.clear(control, bulk_in)?,
                Err(error) => return Err(self.failed(control, error)),
            },
            Data::Out(bytes) => match control.send_within(bulk_out, bytes, timeout_ms) {
                Ok(()) => moved = bytes.len(),
                Err(UsbError::Stall) => self.clear(control, bulk_out)?,
                Err(error) => return Err(self.failed(control, error)),
            },
        }
        self.sending = false;
        // The status: asked for again after a stall, or after an empty
        // packet (which some devices end their data with).
        let mut status = [0u8; CSW_LENGTH];
        let mut got = control.receive(bulk_in, &mut status, timeout_ms);
        match got {
            Err(UsbError::Stall) => {
                self.clear(control, bulk_in)?;
                got = control.receive(bulk_in, &mut status, timeout_ms);
            }
            Ok(0) => got = control.receive(bulk_in, &mut status, timeout_ms),
            _ => {}
        }
        let n = match got {
            Ok(n) => n,
            Err(error) => return Err(self.failed(control, error)),
        };
        let Some((residue, result)) = command_status(&status[..n.min(CSW_LENGTH)], tag) else {
            self.reset_recovery(control);
            return Err(Error::Transport(UsbError::Failed(0)));
        };
        if residue as usize <= length {
            moved = moved.min(length - residue as usize);
        }
        Ok((moved, result))
    }

    /// Run a SCSI command: how much data it moved. A command the device
    /// fails is asked about (REQUEST SENSE).
    pub fn command(&mut self, control: &mut dyn Control, command: &[u8], data: Data, timeout_ms: u32) -> Result<usize, Error> {
        self.settle(control)?;
        if let Transport::Uas(uas) = &mut self.transport {
            let done = uas.run(control, command, data, timeout_ms);
            self.unsettled = uas.unsettled;
            // The sense data comes with the status.
            return match done? {
                uas::Done { moved, status: uas::GOOD, .. } => Ok(moved),
                uas::Done { status: uas::CHECK_CONDITION, sense, .. } => Err(Error::Sense(sense)),
                // Busy, its task set full: as a unit becoming ready.
                _ => Err(Error::Sense(Sense { key: NOT_READY, code: 0x04, qualifier: 0 })),
            };
        }
        match self.transfer(control, command, data, timeout_ms)? {
            (moved, 0) => Ok(moved),
            (_, 1) => Err(Error::Sense(self.request_sense(control)?)),
            // A phase error: the two sides no longer agree where they are.
            _ => {
                self.reset_recovery(control);
                Err(Error::Transport(UsbError::Failed(2)))
            }
        }
    }

    fn request_sense(&mut self, control: &mut dyn Control) -> Result<Sense, Error> {
        let mut data = [0u8; 18];
        match self.transfer(control, &[REQUEST_SENSE, 0, 0, 0, 18, 0], Data::In(&mut data), COMMAND_MS)? {
            (moved, 0) => Ok(Sense::parse(&data[..moved]).unwrap_or_default()),
            _ => {
                self.reset_recovery(control);
                Err(Error::Transport(UsbError::Failed(1)))
            }
        }
    }

    /// Run `command` until it works, as far as trying again can help: after
    /// a transport failure (recovered from), a unit that says it changed
    /// (after power-on or a reset: once per command is normal) or is not
    /// ready yet, a command it gave up. A device that is still in a failed
    /// command after all of that is given up.
    ///
    /// Every command here may be repeated, a write too: it writes the same
    /// bytes to the same sectors, and the device takes nothing else until
    /// the first is over (`unsettled`).
    fn repeat<T>(&mut self, control: &mut dyn Control, mut command: impl FnMut(&mut Self, &mut dyn Control) -> Result<T, Error>) -> Result<T, Error> {
        let mut failures = 0;
        let mut waits = 0;
        loop {
            let error = match command(self, control) {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            match error {
                Error::Gone | Error::GivenUp | Error::Unsupported(_) => return Err(error),
                Error::Sense(sense) if sense.no_medium() || matches!(sense.key, ILLEGAL_REQUEST | DATA_PROTECT) => return Err(error),
                Error::Sense(Sense { key: NOT_READY, .. }) if waits < 50 => {
                    waits += 1;
                    control.sleep_ms(100);
                }
                _ => {
                    failures += 1;
                    if failures >= 4 {
                        self.given_up = self.unsettled;
                        return Err(if self.given_up { Error::GivenUp } else { error });
                    }
                }
            }
        }
    }

    /// What the device is: how many units, and the first one's INQUIRY
    /// data (only disks are taken: not CD drives, not tapes).
    pub fn identify(&mut self, control: &mut dyn Control) -> Result<(), Error> {
        self.max_transfer = control.max_transfer().clamp(STOPPED_TRANSFER, 1 << 20);
        if let Transport::Uas(uas) = &mut self.transport {
            // Streams at SuperSpeed: as many as all three pipes have.
            let pipes = uas.pipes;
            uas.streams = [pipes.status, pipes.data_in, pipes.data_out].iter().map(|e| control.streams(e.address)).min().unwrap_or(0);
            if uas.streams == 0 && control.speed() >= super::context::SUPER_SPEED {
                return Err(Error::Unsupported("a UAS disk at SuperSpeed needs streams, which this USB controller does not give"));
            }
        }
        // Get Max LUN (bulk-only); a device with one unit may stall it.
        let mut last = [0u8; 1];
        let get_max_lun = Setup { request_type: 0xA1, request: 0xFE, value: 0, index: self.interface as u16, length: 1 };
        self.units = match self.bulk_only().map(|_| control.control_in(get_max_lun, &mut last)) {
            Some(Ok(1)) if last[0] < 16 => last[0] + 1,
            Some(Err(UsbError::Gone)) => return Err(Error::Gone),
            _ => 1,
        };
        let mut data = [0u8; 36];
        let moved = self.repeat(control, |unit, control| unit.command(control, &[INQUIRY, 0, 0, 0, 36, 0], Data::In(&mut data), COMMAND_MS))?;
        if moved < 5 {
            return Err(Error::Short);
        }
        // Direct access (0) and its simplified form (0x0E); connected.
        if !matches!(data[0], 0x00 | 0x0E) {
            return Err(Error::Unsupported("not a disk (a CD drive, or no unit there)"));
        }
        self.removable = data[1] & 0x80 != 0;
        if moved >= 32 {
            self.vendor = field(&data[8..16]);
            self.product = field(&data[16..32]);
        }
        Ok(())
    }

    /// See whether the unit is ready, and if so learn its size. Called
    /// again a moment later while it says not yet (a stick needs up to a
    /// few seconds after power-on, a disk until it spins).
    pub fn make_ready(&mut self, control: &mut dyn Control) -> Result<Ready, Error> {
        match self.command(control, &[TEST_UNIT_READY, 0, 0, 0, 0, 0], Data::None, COMMAND_MS) {
            Ok(_) => {}
            Err(Error::Gone) => return Err(Error::Gone),
            Err(Error::Sense(sense)) if sense.no_medium() => return Err(Error::Sense(sense)),
            Err(Error::Sense(sense)) if sense.wants_start() => {
                let _ = self.command(control, &[START_STOP_UNIT, 0, 0, 0, 1, 0], Data::None, DATA_MS);
                return Ok(Ready::NotYet);
            }
            Err(_) => return Ok(Ready::NotYet),
        }
        self.read_capacity(control)?;
        self.read_only = self.write_protected(control)?;
        Ok(Ready::Yes)
    }

    /// Whether the medium is write-protected: MODE SENSE(6), all pages, 192
    /// bytes, its header's write-protect bit. A unit that refuses or fails
    /// it (some do) is taken as writable, until a write is refused.
    fn write_protected(&mut self, control: &mut dyn Control) -> Result<bool, Error> {
        let mut data = [0u8; MODE_SENSE_LENGTH as usize];
        for _ in 0..2 {
            match self.command(control, &[MODE_SENSE_6, 0, 0x3F, 0, MODE_SENSE_LENGTH, 0], Data::In(&mut data), COMMAND_MS) {
                // The device-specific byte of the header: bit 7 for disks.
                Ok(moved) if moved >= 4 => return Ok(data[2] & 0x80 != 0),
                Err(Error::Gone) => return Err(Error::Gone),
                // (A unit that says it changed is asked again.)
                Err(Error::Sense(Sense { key: UNIT_ATTENTION, .. })) => continue,
                _ => return Ok(false),
            }
        }
        Ok(false)
    }

    /// The unit's size: READ CAPACITY(10), and (16) where that one's 32
    /// bits are too few.
    fn read_capacity(&mut self, control: &mut dyn Control) -> Result<(), Error> {
        let mut data = [0u8; 8];
        let moved = self.repeat(control, |unit, control| unit.command(control, &[READ_CAPACITY_10, 0, 0, 0, 0, 0, 0, 0, 0, 0], Data::In(&mut data), COMMAND_MS))?;
        if moved < 8 {
            return Err(Error::Short);
        }
        let mut last = u32::from_be_bytes(data[0..4].try_into().unwrap()) as u64;
        let mut block_size = u32::from_be_bytes(data[4..8].try_into().unwrap());
        if last == 0xFFFF_FFFF {
            let mut data = [0u8; 32];
            let mut command = [0u8; 16];
            command[0] = SERVICE_ACTION_IN_16;
            command[1] = READ_CAPACITY_16;
            command[13] = 32;
            let moved = self.repeat(control, |unit, control| unit.command(control, &command, Data::In(&mut data), COMMAND_MS))?;
            if moved < 12 {
                return Err(Error::Short);
            }
            last = u64::from_be_bytes(data[0..8].try_into().unwrap());
            block_size = u32::from_be_bytes(data[8..12].try_into().unwrap());
        }
        if !matches!(block_size, 512 | 1024 | 2048 | 4096) {
            return Err(Error::Unsupported("sectors of a size not driven"));
        }
        if last == u64::MAX {
            return Err(Error::Unsupported("no size"));
        }
        self.block_size = block_size as usize;
        self.blocks = last + 1;
        Ok(())
    }

    /// READ or WRITE whole sectors from `lba`, as many commands as it takes.
    fn move_blocks(&mut self, control: &mut dyn Control, lba: u64, length: usize, mut each: impl FnMut(&mut Self, &mut dyn Control, u64, usize, usize) -> Result<usize, Error>) -> Result<(), Error> {
        if self.block_size == 0 {
            return Err(Error::Sense(Sense { key: NOT_READY, code: 0x04, qualifier: 0 }));
        }
        if length % self.block_size != 0 {
            return Err(Error::Unsupported("part of a sector"));
        }
        let blocks = (length / self.block_size) as u64;
        if lba.checked_add(blocks).is_none_or(|end| end > self.blocks) {
            return Err(Error::Unsupported("past the end of the disk"));
        }
        let step = (self.max_transfer / self.block_size).max(1) * self.block_size;
        let mut done = 0;
        while done < length {
            let n = (length - done).min(step);
            let first = lba + (done / self.block_size) as u64;
            self.repeat(control, |unit, control| match each(unit, control, first, done, n) {
                Ok(moved) if moved == n => Ok(()),
                Ok(_) => Err(Error::Short),
                Err(error) => Err(error),
            })?;
            done += n;
        }
        Ok(())
    }

    /// Read `buffer.len()` bytes (whole sectors) from sector `lba`.
    pub fn read(&mut self, control: &mut dyn Control, lba: u64, buffer: &mut [u8]) -> Result<(), Error> {
        let length = buffer.len();
        self.move_blocks(control, lba, length, |unit, control, first, done, n| {
            let (command, size) = transfer_command(false, first, (n / unit.block_size) as u32);
            unit.command(control, &command[..size], Data::In(&mut buffer[done..done + n]), DATA_MS)
        })
    }

    /// Write `data` (whole sectors) from sector `lba`. A write-protected
    /// unit is not asked (it refused once: from then on it is read-only).
    pub fn write(&mut self, control: &mut dyn Control, lba: u64, data: &[u8]) -> Result<(), Error> {
        if self.read_only {
            return Err(Error::Sense(Sense { key: DATA_PROTECT, code: 0x27, qualifier: 0 }));
        }
        let result = self.move_blocks(control, lba, data.len(), |unit, control, first, done, n| {
            let (command, size) = transfer_command(true, first, (n / unit.block_size) as u32);
            unit.command(control, &command[..size], Data::Out(&data[done..done + n]), DATA_MS)
        });
        if let Err(Error::Sense(Sense { key: DATA_PROTECT, .. })) = result {
            self.read_only = true;
        }
        result
    }

    /// Have what was written reach the medium. A device without a cache to
    /// empty (most sticks) refuses the command: nothing to do then.
    pub fn flush(&mut self, control: &mut dyn Control) -> Result<(), Error> {
        match self.repeat(control, |unit, control| unit.command(control, &[SYNCHRONIZE_CACHE_10, 0, 0, 0, 0, 0, 0, 0, 0, 0], Data::None, FLUSH_MS)) {
            Ok(_) | Err(Error::Sense(Sense { key: ILLEGAL_REQUEST, .. })) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
#[path = "unsettled_tests.rs"]
mod unsettled_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const IN: u8 = 0x81;
    const OUT: u8 = 0x02;
    const BLOCK: usize = 512;
    const UNIT_ATTENTION: u8 = 0x6;
    const ABORTED_COMMAND: u8 = 0xB;

    /// Where the pretend stick is in a command.
    enum Phase {
        Command,
        /// Data to give, then this status.
        DataIn(Vec<u8>, [u8; CSW_LENGTH]),
        /// A write from this sector awaited (the command's tag).
        DataOut(u64, u32),
        Status([u8; CSW_LENGTH]),
    }

    /// A stick behind a bulk endpoint each way: what it holds, how it
    /// misbehaves, and what it was asked.
    struct PretendStick {
        disk: Vec<u8>,
        /// The size it claims (the sectors past `disk` read as zeros).
        blocks: u64,
        kind: u8,
        phase: Phase,
        sense: Sense,
        /// After a transfer went wrong it answers nothing until the reset
        /// recovery is done in order: the reset, then each endpoint.
        wedged: bool,
        recovery: Vec<u8>,
        // How it misbehaves (each count is used up).
        max_lun: Result<u8, UsbError>,
        not_ready: u32,
        not_ready_sense: Sense,
        unit_attention: u32,
        stall_command: u32,
        stall_data: u32,
        stall_status: u32,
        timeout_data: u32,
        wrong_tag: u32,
        phase_error: u32,
        short_data: u32,
        empty_before_status: u32,
        fail_transfer: Option<Sense>,
        no_cache: bool,
        gone: bool,
        /// What MODE SENSE says: write-protected or not (None: refused).
        mode_sense: Option<bool>,
        /// What its controller takes in one transfer.
        max_transfer: usize,
        // What it was asked.
        commands: Vec<Vec<u8>>,
        units_asked: Vec<u8>,
        resets: u32,
        cleared: Vec<u8>,
        flushes: u32,
        started: bool,
        slept_ms: u32,
    }

    impl PretendStick {
        fn new(blocks: usize) -> Self {
            let disk = (0..blocks * BLOCK).map(|i| (i / BLOCK) as u8 ^ (i as u8).wrapping_mul(7)).collect();
            Self {
                disk,
                blocks: blocks as u64,
                kind: 0,
                phase: Phase::Command,
                sense: Sense::default(),
                wedged: false,
                recovery: Vec::new(),
                max_lun: Ok(0),
                not_ready: 0,
                not_ready_sense: Sense { key: NOT_READY, code: 0x04, qualifier: 0x01 },
                unit_attention: 0,
                stall_command: 0,
                stall_data: 0,
                stall_status: 0,
                timeout_data: 0,
                wrong_tag: 0,
                phase_error: 0,
                short_data: 0,
                empty_before_status: 0,
                fail_transfer: None,
                no_cache: false,
                gone: false,
                mode_sense: Some(false),
                max_transfer: MAX_TRANSFER,
                commands: Vec::new(),
                units_asked: Vec::new(),
                resets: 0,
                cleared: Vec::new(),
                flushes: 0,
                started: false,
                slept_ms: 0,
            }
        }

        fn used(count: &mut u32) -> bool {
            let yes = *count > 0;
            *count = count.saturating_sub(1);
            yes
        }

        fn status(tag: u32, residue: u32, status: u8) -> [u8; CSW_LENGTH] {
            let mut csw = [0u8; CSW_LENGTH];
            csw[0..4].copy_from_slice(b"USBS");
            csw[4..8].copy_from_slice(&tag.to_le_bytes());
            csw[8..12].copy_from_slice(&residue.to_le_bytes());
            csw[12] = status;
            csw
        }

        fn sectors(&self, lba: u64, count: usize) -> Vec<u8> {
            (lba as usize * BLOCK..(lba as usize + count) * BLOCK).map(|i| self.disk.get(i).copied().unwrap_or(0)).collect()
        }

        /// A command block arrived.
        fn command(&mut self, block: &[u8]) {
            assert_eq!(block.len(), CBW_LENGTH, "a command block is 31 bytes");
            assert_eq!(&block[0..4], b"USBC");
            let tag = u32::from_le_bytes(block[4..8].try_into().unwrap());
            let length = u32::from_le_bytes(block[8..12].try_into().unwrap());
            let command = block[15..15 + block[14] as usize].to_vec();
            self.units_asked.push(block[13]);
            self.commands.push(command.clone());
            let fail = |stick: &mut Self, sense: Sense| {
                stick.sense = sense;
                let csw = Self::status(tag, length, 1);
                stick.phase = if block[12] & 0x80 != 0 && length > 0 { Phase::DataIn(Vec::new(), csw) } else { Phase::Status(csw) };
            };
            if !matches!(command[0], INQUIRY | REQUEST_SENSE) && Self::used(&mut self.unit_attention) {
                return fail(self, Sense { key: UNIT_ATTENTION, code: 0x29, qualifier: 0 });
            }
            let be32 = |at: usize| u32::from_be_bytes(command[at..at + 4].try_into().unwrap());
            let (lba, count) = match command[0] {
                READ_10 | WRITE_10 => (be32(2) as u64, u16::from_be_bytes([command[7], command[8]]) as usize),
                READ_16 | WRITE_16 => (u64::from_be_bytes(command[2..10].try_into().unwrap()), be32(10) as usize),
                _ => (0, 0),
            };
            let data: Vec<u8> = match command[0] {
                TEST_UNIT_READY => {
                    if Self::used(&mut self.not_ready) {
                        let sense = self.not_ready_sense;
                        return fail(self, sense);
                    }
                    Vec::new()
                }
                START_STOP_UNIT => {
                    self.started = command[4] & 1 != 0;
                    Vec::new()
                }
                REQUEST_SENSE => {
                    let mut data = vec![0u8; 18];
                    data[0] = 0x70;
                    data[2] = self.sense.key;
                    data[7] = 10;
                    data[12] = self.sense.code;
                    data[13] = self.sense.qualifier;
                    self.sense = Sense::default();
                    data
                }
                INQUIRY => {
                    let mut data = vec![0u8; 36];
                    data[0] = self.kind;
                    data[1] = 0x80;
                    data[4] = 31;
                    data[8..16].copy_from_slice(b"Pretend ");
                    data[16..32].copy_from_slice(b"Stick 3.0       ");
                    data
                }
                READ_CAPACITY_10 => [((self.blocks - 1).min(0xFFFF_FFFF) as u32).to_be_bytes(), (BLOCK as u32).to_be_bytes()].concat(),
                MODE_SENSE_6 => {
                    assert_eq!((command[2], command[4]), (0x3F, 192), "all pages, 192 bytes");
                    match self.mode_sense {
                        // The header only: no block descriptors, no pages.
                        Some(protected) => vec![3, 0, if protected { 0x80 } else { 0 }, 0],
                        None => return fail(self, Sense { key: ILLEGAL_REQUEST, code: 0x24, qualifier: 0 }),
                    }
                }
                SERVICE_ACTION_IN_16 if command[1] == READ_CAPACITY_16 => {
                    let mut data = vec![0u8; 32];
                    data[0..8].copy_from_slice(&(self.blocks - 1).to_be_bytes());
                    data[8..12].copy_from_slice(&(BLOCK as u32).to_be_bytes());
                    data
                }
                READ_10 | READ_16 => {
                    if let Some(sense) = self.fail_transfer {
                        return fail(self, sense);
                    }
                    self.sectors(lba, count)
                }
                WRITE_10 | WRITE_16 => {
                    if let Some(sense) = self.fail_transfer {
                        self.sense = sense;
                        // (It takes the data, then says no.)
                        self.phase = Phase::DataOut(u64::MAX, tag);
                        return;
                    }
                    assert_eq!(length as usize, count * BLOCK);
                    self.phase = Phase::DataOut(lba, tag);
                    return;
                }
                SYNCHRONIZE_CACHE_10 => {
                    if self.no_cache {
                        return fail(self, Sense { key: ILLEGAL_REQUEST, code: 0x20, qualifier: 0 });
                    }
                    self.flushes += 1;
                    Vec::new()
                }
                _ => return fail(self, Sense { key: ILLEGAL_REQUEST, code: 0x20, qualifier: 0 }),
            };
            let give = data.len().min(length as usize);
            let result = if Self::used(&mut self.phase_error) { 2 } else { 0 };
            let csw = Self::status(tag, length - give as u32, result);
            self.phase = if give > 0 { Phase::DataIn(data[..give].to_vec(), csw) } else { Phase::Status(csw) };
        }
    }

    impl Control for PretendStick {
        fn control_in(&mut self, setup: Setup, buffer: &mut [u8]) -> Result<usize, UsbError> {
            assert_eq!((setup.request_type, setup.request, setup.index), (0xA1, 0xFE, 3), "Get Max LUN, to the interface");
            buffer[0] = self.max_lun?;
            Ok(1)
        }

        fn control_out(&mut self, setup: Setup, _data: &[u8]) -> Result<(), UsbError> {
            if self.gone {
                return Err(UsbError::Gone);
            }
            assert_eq!((setup.request_type, setup.request, setup.index), (0x21, 0xFF, 3), "the mass storage reset, to the interface");
            self.resets += 1;
            self.recovery = vec![0];
            self.phase = Phase::Command;
            Ok(())
        }

        fn clear_halt(&mut self, endpoint: u8) -> Result<(), UsbError> {
            if self.gone {
                return Err(UsbError::Gone);
            }
            self.cleared.push(endpoint);
            self.recovery.push(endpoint);
            if self.recovery == [0, IN, OUT] {
                self.wedged = false;
            }
            Ok(())
        }

        fn send_within(&mut self, endpoint: u8, data: &[u8], _timeout_ms: u32) -> Result<(), UsbError> {
            assert_eq!(endpoint, OUT);
            if self.gone {
                return Err(UsbError::Gone);
            }
            if self.wedged {
                return Err(UsbError::Timeout);
            }
            self.recovery.clear();
            match self.phase {
                Phase::Command => {
                    if Self::used(&mut self.stall_command) {
                        self.wedged = true;
                        return Err(UsbError::Stall);
                    }
                    self.command(data);
                    Ok(())
                }
                Phase::DataOut(lba, tag) => {
                    if Self::used(&mut self.stall_data) {
                        self.sense = Sense { key: ABORTED_COMMAND, code: 0, qualifier: 0 };
                        self.phase = Phase::Status(Self::status(tag, data.len() as u32, 1));
                        return Err(UsbError::Stall);
                    }
                    if lba == u64::MAX {
                        self.phase = Phase::Status(Self::status(tag, 0, 1));
                        return Ok(());
                    }
                    let at = lba as usize * BLOCK;
                    self.disk[at..at + data.len()].copy_from_slice(data);
                    self.phase = Phase::Status(Self::status(tag, 0, 0));
                    Ok(())
                }
                _ => panic!("data sent when the stick had an answer to give"),
            }
        }

        fn receive(&mut self, endpoint: u8, buffer: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
            assert_eq!(endpoint, IN);
            if self.gone {
                return Err(UsbError::Gone);
            }
            if self.wedged {
                return Err(UsbError::Timeout);
            }
            match core::mem::replace(&mut self.phase, Phase::Command) {
                Phase::DataIn(mut data, mut csw) => {
                    if Self::used(&mut self.timeout_data) {
                        self.wedged = true;
                        return Err(UsbError::Timeout);
                    }
                    if Self::used(&mut self.stall_data) {
                        self.sense = Sense { key: MEDIUM_ERROR, code: 0x11, qualifier: 0 };
                        csw[8..12].copy_from_slice(&(buffer.len() as u32).to_le_bytes());
                        csw[12] = 1;
                        self.phase = Phase::Status(csw);
                        return Err(UsbError::Stall);
                    }
                    if Self::used(&mut self.short_data) {
                        data.truncate(data.len() - BLOCK);
                        csw[8..12].copy_from_slice(&(BLOCK as u32).to_le_bytes());
                    }
                    buffer[..data.len()].copy_from_slice(&data);
                    self.phase = Phase::Status(csw);
                    Ok(data.len())
                }
                Phase::Status(mut csw) => {
                    if Self::used(&mut self.stall_status) {
                        self.phase = Phase::Status(csw);
                        return Err(UsbError::Stall);
                    }
                    if Self::used(&mut self.empty_before_status) {
                        self.phase = Phase::Status(csw);
                        return Ok(0);
                    }
                    if Self::used(&mut self.wrong_tag) {
                        csw[4] ^= 0xFF;
                        self.wedged = true;
                    }
                    if csw[12] == 2 {
                        self.wedged = true;
                    }
                    buffer[..CSW_LENGTH].copy_from_slice(&csw);
                    Ok(CSW_LENGTH)
                }
                phase => {
                    self.phase = phase;
                    Err(UsbError::Timeout)
                }
            }
        }

        fn sleep_ms(&mut self, ms: u32) {
            self.slept_ms += ms;
        }

        fn max_transfer(&self) -> usize {
            self.max_transfer
        }
    }

    fn interface() -> Interface {
        Interface {
            number: 3,
            alternate: 0,
            class: 0x08,
            subclass: 0x06,
            protocol: 0x50,
            endpoints: vec![Endpoint { address: IN, attributes: 2, max_packet: 512, interval: 0, ..Default::default() }, Endpoint { address: OUT, attributes: 2, max_packet: 512, interval: 0, ..Default::default() }],
            hid_report_length: None,
        }
    }

    /// A unit identified and ready, on a stick of `blocks` sectors.
    fn ready(blocks: usize) -> (Unit, PretendStick) {
        let mut stick = PretendStick::new(blocks);
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
        stick.commands.clear();
        (unit, stick)
    }

    fn opcodes(stick: &PretendStick) -> Vec<u8> {
        stick.commands.iter().map(|c| c[0]).collect()
    }

    #[test]
    fn a_command_block_says_what_follows() {
        let block = command_block(0x1122_3344, 0x1_0000, true, 0, &[READ_10, 0, 0, 0, 0, 8, 0, 0, 0x80, 0]);
        assert_eq!(&block[0..4], b"USBC");
        assert_eq!(block[4..8], [0x44, 0x33, 0x22, 0x11]);
        assert_eq!(block[8..12], [0, 0, 1, 0], "the data's length");
        assert_eq!(block[12], 0x80, "to the host");
        assert_eq!((block[13], block[14]), (0, 10), "unit 0, a 10-byte command");
        assert_eq!(block[15..25], [READ_10, 0, 0, 0, 0, 8, 0, 0, 0x80, 0]);
        assert_eq!(block[25..], [0; 6]);
        assert_eq!(command_block(1, 512, false, 0, &[WRITE_10; 10])[12], 0, "to the device");
    }

    #[test]
    fn a_status_is_one_only_with_its_length_signature_and_tag() {
        let good = PretendStick::status(7, 512, 1);
        assert_eq!(command_status(&good, 7), Some((512, 1)));
        assert_eq!(command_status(&good, 8), None, "another command's");
        assert_eq!(command_status(&good[..12], 7), None);
        let mut bad = good;
        bad[3] = b'C';
        assert_eq!(command_status(&bad, 7), None);
        let mut odd = good;
        odd[12] = 3;
        assert_eq!(command_status(&odd, 7), None, "no such status");
    }

    #[test]
    fn sectors_past_32_bits_take_the_16_byte_commands() {
        let (command, size) = transfer_command(false, 0x1234_5678, 128);
        assert_eq!(command[..size], [READ_10, 0, 0x12, 0x34, 0x56, 0x78, 0, 0, 128, 0]);
        let (command, size) = transfer_command(true, 0x1_0000_0000, 128);
        assert_eq!(command[..size], [WRITE_16, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0]);
        // A read that ends past them, too.
        assert_eq!(transfer_command(false, 0xFFFF_FFF0, 128).1, 16);
        assert_eq!(transfer_command(false, 0xFFFF_FF80, 128).1, 10);
    }

    #[test]
    fn sense_data_is_read_in_both_formats() {
        let mut fixed = [0u8; 18];
        fixed[0] = 0xF0; // valid bit set
        fixed[2] = 0x02;
        fixed[12] = 0x3A;
        let sense = Sense::parse(&fixed).unwrap();
        assert_eq!(sense, Sense { key: NOT_READY, code: 0x3A, qualifier: 0 });
        assert!(sense.no_medium());
        assert_eq!(Sense::parse(&[0x72, 0x06, 0x29, 0x00, 0, 0, 0, 0]), Some(Sense { key: 6, code: 0x29, qualifier: 0 }));
        assert_eq!(Sense::parse(&[0x70, 0, 0x05]), Some(Sense { key: ILLEGAL_REQUEST, code: 0, qualifier: 0 }), "cut short");
        assert_eq!(Sense::parse(&[]), None);
        assert_eq!(Sense::parse(&[0x00; 18]), None);
    }

    #[test]
    fn only_scsi_over_bulk_only_with_an_endpoint_each_way_is_taken() {
        assert!(Unit::of(&interface()).is_some());
        // UAS (protocol 0x62), a floppy's command set (subclass 4), HID.
        assert!(Unit::of(&Interface { protocol: 0x62, ..interface() }).is_none());
        assert!(Unit::of(&Interface { subclass: 0x04, ..interface() }).is_none());
        assert!(Unit::of(&Interface { class: 0x03, ..interface() }).is_none());
        let mut one_way = interface();
        one_way.endpoints.pop();
        assert!(Unit::of(&one_way).is_none());
        // An interrupt endpoint beside them is left alone.
        let mut more = interface();
        more.endpoints.insert(0, Endpoint { address: 0x83, attributes: 3, max_packet: 2, interval: 8, ..Default::default() });
        let unit = Unit::of(&more).unwrap();
        assert_eq!(unit.endpoints().iter().map(|e| e.address).collect::<Vec<_>>(), [IN, OUT]);
    }

    #[test]
    fn a_stick_is_identified_sized_read_and_written() {
        let mut stick = PretendStick::new(2048);
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!((unit.vendor.as_str(), unit.product.as_str(), unit.removable, unit.units), ("Pretend", "Stick 3.0", true, 1));
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
        assert_eq!((unit.block_size, unit.blocks), (512, 2048));
        assert_eq!(opcodes(&stick), [INQUIRY, TEST_UNIT_READY, READ_CAPACITY_10, MODE_SENSE_6]);
        assert!(!unit.read_only);

        let mut sectors = vec![0u8; 3 * BLOCK];
        unit.read(&mut stick, 5, &mut sectors).unwrap();
        assert_eq!(sectors, stick.sectors(5, 3));
        assert_eq!(stick.commands.last().unwrap(), &[READ_10, 0, 0, 0, 0, 5, 0, 0, 3, 0]);

        let new = vec![0xA5u8; 2 * BLOCK];
        unit.write(&mut stick, 100, &new).unwrap();
        assert_eq!(stick.commands.last().unwrap(), &[WRITE_10, 0, 0, 0, 0, 100, 0, 0, 2, 0]);
        assert_eq!(stick.sectors(100, 2), new);
        let mut back = vec![0u8; 2 * BLOCK];
        unit.read(&mut stick, 100, &mut back).unwrap();
        assert_eq!(back, new);
        assert_eq!((unit.recoveries, stick.resets, stick.cleared.len()), (0, 0, 0), "nothing went wrong");
    }

    #[test]
    fn the_first_unit_is_taken_of_a_device_with_several() {
        // A card reader with four slots.
        let mut stick = PretendStick::new(64);
        stick.max_lun = Ok(3);
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        unit.make_ready(&mut stick).unwrap();
        unit.read(&mut stick, 0, &mut [0u8; BLOCK]).unwrap();
        assert_eq!(unit.units, 4);
        assert!(stick.units_asked.iter().all(|&lun| lun == 0), "every command to unit 0");
        // A device with one unit may stall the question.
        let mut stick = PretendStick::new(64);
        stick.max_lun = Err(UsbError::Stall);
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.units, 1);
    }

    #[test]
    fn a_unit_not_ready_after_power_on_is_asked_again() {
        let mut stick = PretendStick::new(64);
        stick.not_ready = 3;
        stick.unit_attention = 1;
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        // Unit attention (it was just powered), then becoming ready.
        for _ in 0..4 {
            assert_eq!(unit.make_ready(&mut stick), Ok(Ready::NotYet));
        }
        assert_eq!(unit.blocks, 0, "no size yet");
        assert_eq!(unit.read(&mut stick, 0, &mut [0u8; BLOCK]).map_err(|e| e.text()), Err("the USB disk is not ready"));
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
        assert_eq!(unit.blocks, 64);
        assert_eq!(opcodes(&stick).iter().filter(|&&c| c == REQUEST_SENSE).count(), 4, "each failure asked about");
        assert!(!stick.started);
    }

    #[test]
    fn a_unit_that_waits_to_be_started_is_started() {
        let mut stick = PretendStick::new(64);
        stick.not_ready = 1;
        stick.not_ready_sense = Sense { key: NOT_READY, code: 0x04, qualifier: 0x02 };
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::NotYet));
        assert!(stick.started);
        assert_eq!(stick.commands.last().unwrap(), &[START_STOP_UNIT, 0, 0, 0, 1, 0]);
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
    }

    #[test]
    fn a_reader_without_a_card_is_not_waited_for() {
        let mut stick = PretendStick::new(64);
        stick.not_ready = 100;
        stick.not_ready_sense = Sense { key: NOT_READY, code: 0x3A, qualifier: 0 };
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        let error = unit.make_ready(&mut stick).unwrap_err();
        assert_eq!(error.text(), "no medium in the USB drive");
    }

    #[test]
    fn a_cd_drive_is_not_taken_as_a_disk() {
        let mut stick = PretendStick::new(64);
        stick.kind = 0x05;
        let mut unit = Unit::of(&interface()).unwrap();
        assert!(matches!(unit.identify(&mut stick), Err(Error::Unsupported(_))));
    }

    #[test]
    fn a_unit_that_says_it_changed_has_the_command_repeated() {
        let (mut unit, mut stick) = ready(64);
        stick.unit_attention = 1;
        let mut sector = [0u8; BLOCK];
        unit.read(&mut stick, 9, &mut sector).unwrap();
        assert_eq!(sector[..], stick.sectors(9, 1)[..]);
        assert_eq!(opcodes(&stick), [READ_10, REQUEST_SENSE, READ_10]);
        assert_eq!(unit.recoveries, 0);
    }

    #[test]
    fn a_stalled_data_phase_is_cleared_and_the_status_still_read() {
        // The stick has nothing to give for a read (a bad sector): it
        // stalls the endpoint going in, and its status says the command
        // failed.
        let (mut unit, mut stick) = ready(64);
        stick.stall_data = 1;
        let mut sector = [0u8; BLOCK];
        unit.read(&mut stick, 9, &mut sector).unwrap();
        assert_eq!(stick.cleared, [IN], "only the stalled endpoint, no reset");
        assert_eq!((unit.recoveries, stick.resets), (0, 0));
        assert_eq!(opcodes(&stick), [READ_10, REQUEST_SENSE, READ_10], "asked why, then again");
        assert_eq!(sector[..], stick.sectors(9, 1)[..]);
        // Going out, the same.
        stick.cleared.clear();
        stick.stall_data = 1;
        unit.write(&mut stick, 3, &[0x5A; BLOCK]).unwrap();
        assert_eq!(stick.cleared, [OUT]);
        assert_eq!(stick.sectors(3, 1), [0x5A; BLOCK]);
        assert_eq!(stick.resets, 0);
    }

    #[test]
    fn a_stalled_status_is_cleared_and_asked_for_again() {
        let (mut unit, mut stick) = ready(64);
        stick.stall_status = 1;
        let mut sector = [0u8; BLOCK];
        unit.read(&mut stick, 2, &mut sector).unwrap();
        assert_eq!(stick.cleared, [IN]);
        assert_eq!(opcodes(&stick), [READ_10], "the command itself is not repeated");
        assert_eq!(sector[..], stick.sectors(2, 1)[..]);
        // Stalled twice: the transport is reset, and the command repeated.
        stick.cleared.clear();
        stick.stall_status = 2;
        unit.read(&mut stick, 2, &mut sector).unwrap();
        assert_eq!(stick.resets, 1);
        assert_eq!(stick.cleared, [IN, IN, OUT]);
        assert_eq!(opcodes(&stick), [READ_10, READ_10, READ_10]);
    }

    #[test]
    fn an_empty_packet_before_the_status_is_passed_over() {
        let (mut unit, mut stick) = ready(64);
        stick.empty_before_status = 1;
        unit.read(&mut stick, 2, &mut [0u8; BLOCK]).unwrap();
        assert_eq!((opcodes(&stick), stick.resets), (vec![READ_10], 0));
    }

    #[test]
    fn a_stalled_command_block_needs_the_reset_recovery() {
        let (mut unit, mut stick) = ready(64);
        stick.stall_command = 1;
        let mut sector = [0u8; BLOCK];
        unit.read(&mut stick, 4, &mut sector).unwrap();
        assert_eq!(stick.resets, 1);
        assert_eq!(stick.cleared, [IN, OUT], "after the reset: both endpoints, in that order");
        assert_eq!(unit.recoveries, 1);
        assert_eq!(sector[..], stick.sectors(4, 1)[..]);
    }

    #[test]
    fn data_that_never_comes_is_given_up_recovered_from_and_asked_for_again() {
        let (mut unit, mut stick) = ready(64);
        stick.timeout_data = 1;
        let mut sector = [0u8; BLOCK];
        // (The pretend stick answers nothing more until reset, cleared in
        // and cleared out.)
        unit.read(&mut stick, 4, &mut sector).unwrap();
        assert_eq!((stick.resets, unit.recoveries), (1, 1));
        assert_eq!(sector[..], stick.sectors(4, 1)[..]);
        assert_eq!(opcodes(&stick), [READ_10, READ_10]);
    }

    #[test]
    fn a_status_for_another_command_or_a_phase_error_resets_the_transport() {
        let (mut unit, mut stick) = ready(64);
        stick.wrong_tag = 1;
        let mut sector = [0u8; BLOCK];
        unit.read(&mut stick, 4, &mut sector).unwrap();
        assert_eq!((stick.resets, opcodes(&stick)), (1, vec![READ_10, READ_10]));
        stick.phase_error = 1;
        unit.read(&mut stick, 5, &mut sector).unwrap();
        assert_eq!(stick.resets, 2);
        assert_eq!(sector[..], stick.sectors(5, 1)[..]);
    }

    #[test]
    fn a_transport_that_keeps_failing_fails_the_read() {
        let (mut unit, mut stick) = ready(64);
        stick.timeout_data = 100;
        let error = unit.read(&mut stick, 4, &mut [0u8; BLOCK]).unwrap_err();
        assert_eq!(error, Error::Transport(UsbError::Timeout));
        assert_eq!(opcodes(&stick).len(), 4, "tried four times, not for ever");
        assert_eq!(error.text(), "the USB disk did not answer in time");
    }

    #[test]
    fn a_short_data_phase_is_not_taken_for_the_whole_read() {
        // Seven of eight sectors, the status naming what is missing.
        let (mut unit, mut stick) = ready(64);
        stick.short_data = 1;
        let mut sectors = vec![0u8; 8 * BLOCK];
        unit.read(&mut stick, 8, &mut sectors).unwrap();
        assert_eq!(opcodes(&stick), [READ_10, READ_10], "read again, whole");
        assert_eq!(sectors, stick.sectors(8, 8));
        assert_eq!(stick.resets, 0, "the transport was fine");
        stick.short_data = 100;
        assert_eq!(unit.read(&mut stick, 8, &mut sectors), Err(Error::Short));
    }

    #[test]
    fn a_bad_sector_fails_the_read_with_what_the_stick_said() {
        let (mut unit, mut stick) = ready(64);
        stick.fail_transfer = Some(Sense { key: MEDIUM_ERROR, code: 0x11, qualifier: 0 });
        let error = unit.read(&mut stick, 4, &mut [0u8; BLOCK]).unwrap_err();
        assert_eq!(error, Error::Sense(Sense { key: MEDIUM_ERROR, code: 0x11, qualifier: 0 }));
        assert_eq!(error.text(), "the USB disk cannot read or write these sectors");
        assert_eq!(stick.resets, 0);
    }

    #[test]
    fn a_write_protected_stick_refuses_once() {
        let (mut unit, mut stick) = ready(64);
        stick.fail_transfer = Some(Sense { key: DATA_PROTECT, code: 0x27, qualifier: 0 });
        let error = unit.write(&mut stick, 4, &[0u8; BLOCK]).unwrap_err();
        assert_eq!(error.text(), "the USB disk is write-protected");
        assert_eq!(opcodes(&stick), [WRITE_10, REQUEST_SENSE], "not tried again");
        // From then on it is read-only: the next write is not sent.
        assert!(unit.read_only);
        stick.commands.clear();
        assert_eq!(unit.write(&mut stick, 4, &[0u8; BLOCK]).unwrap_err().text(), "the USB disk is write-protected");
        assert!(stick.commands.is_empty());
    }

    #[test]
    fn a_locked_card_is_read_only_from_the_start() {
        let mut stick = PretendStick::new(64);
        stick.mode_sense = Some(true);
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
        assert!(unit.read_only);
        stick.commands.clear();
        assert!(matches!(unit.write(&mut stick, 0, &[0u8; BLOCK]), Err(Error::Sense(Sense { key: DATA_PROTECT, .. }))));
        assert!(stick.commands.is_empty(), "not asked");
        // It still reads.
        unit.read(&mut stick, 0, &mut [0u8; BLOCK]).unwrap();
    }

    #[test]
    fn a_unit_that_refuses_mode_sense_is_writable() {
        let mut stick = PretendStick::new(64);
        stick.mode_sense = None;
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
        assert!(!unit.read_only);
        assert_eq!(opcodes(&stick)[3..], [MODE_SENSE_6, REQUEST_SENSE], "asked once");
        unit.write(&mut stick, 0, &[1u8; BLOCK]).unwrap();
        // One that chokes on it (no answer: the transport recovered) too.
        let mut stick = PretendStick::new(64);
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        stick.commands.clear();
        unit.make_ready(&mut stick).unwrap();
        stick.timeout_data = 1;
        assert_eq!(unit.write_protected(&mut stick), Ok(false));
        assert_eq!(unit.recoveries, 1);
        unit.write(&mut stick, 0, &[1u8; BLOCK]).unwrap();
    }

    #[test]
    fn a_controller_that_takes_more_at_once_gets_bigger_commands() {
        let mut stick = PretendStick::new(2048);
        stick.max_transfer = 256 * 1024;
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.max_transfer, 256 * 1024);
        unit.make_ready(&mut stick).unwrap();
        stick.commands.clear();
        let mut sectors = vec![0u8; 1024 * BLOCK];
        unit.read(&mut stick, 0, &mut sectors).unwrap();
        assert_eq!(stick.commands.iter().map(|c| u16::from_be_bytes([c[7], c[8]])).collect::<Vec<_>>(), [512, 512]);
        assert_eq!(sectors, stick.sectors(0, 1024));
    }

    #[test]
    fn a_uas_interface_is_taken_with_its_four_pipes() {
        let pipe = |address: u8, id: u8| Endpoint { address, attributes: 2, max_packet: 512, pipe: id, ..Default::default() };
        let case = Interface { protocol: uas::PROTOCOL_UAS, endpoints: vec![pipe(0x01, 1), pipe(0x82, 2), pipe(0x83, 3), pipe(0x04, 4)], ..interface() };
        let unit = Unit::of(&case).unwrap();
        assert!(matches!(unit.transport, Transport::Uas(_)));
        assert_eq!(unit.transport.name(), "UAS");
        assert_eq!(unit.endpoints().iter().map(|e| e.address).collect::<Vec<_>>(), [0x01, 0x82, 0x83, 0x04]);
        assert_eq!(Unit::of(&interface()).unwrap().transport.name(), "bulk-only");
    }

    #[test]
    fn a_read_is_as_many_commands_as_the_controller_takes_at_once() {
        // 300 sectors: 128 (64 KiB), 128, 44.
        let (mut unit, mut stick) = ready(1024);
        let mut sectors = vec![0u8; 300 * BLOCK];
        unit.read(&mut stick, 10, &mut sectors).unwrap();
        assert_eq!(sectors, stick.sectors(10, 300));
        let reads: Vec<(u8, u8)> = stick.commands.iter().map(|c| (c[5], c[8])).collect();
        assert_eq!(reads, [(10, 128), (138, 128), (10, 44)], "(low byte of the first sector, sectors)");
        // And a write.
        stick.commands.clear();
        let new: Vec<u8> = (0..200 * BLOCK).map(|i| (i % 251) as u8).collect();
        unit.write(&mut stick, 500, &new).unwrap();
        assert_eq!(stick.commands.len(), 2);
        assert_eq!(stick.sectors(500, 200), new);
    }

    #[test]
    fn a_disk_past_2_tib_is_sized_and_read_with_the_16_byte_commands() {
        // 3 TiB in sectors of 512 bytes.
        let mut stick = PretendStick::new(64);
        stick.blocks = 3 << 31;
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        assert_eq!(unit.make_ready(&mut stick), Ok(Ready::Yes));
        assert_eq!(opcodes(&stick), [INQUIRY, TEST_UNIT_READY, READ_CAPACITY_10, SERVICE_ACTION_IN_16, MODE_SENSE_6]);
        assert_eq!(unit.blocks, 3 << 31);
        let mut sector = [0xFFu8; BLOCK];
        unit.read(&mut stick, 5 << 30, &mut sector).unwrap();
        assert_eq!(stick.commands.last().unwrap()[..14], [READ_16, 0, 0, 0, 0, 1, 0x40, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(sector, [0u8; BLOCK]);
        // Below 2 TiB the 10-byte command still (some bridges know no other).
        unit.read(&mut stick, 7, &mut sector).unwrap();
        assert_eq!(stick.commands.last().unwrap()[0], READ_10);
        // Exactly 2 TiB fits READ CAPACITY(10) (its last sector is 0xFFFFFFFE).
        let mut stick = PretendStick::new(64);
        stick.blocks = (1 << 32) - 1;
        let mut unit = Unit::of(&interface()).unwrap();
        unit.identify(&mut stick).unwrap();
        unit.make_ready(&mut stick).unwrap();
        assert_eq!(unit.blocks, (1 << 32) - 1);
        assert!(!opcodes(&stick).contains(&SERVICE_ACTION_IN_16));
    }

    #[test]
    fn reads_and_writes_stay_on_the_disk_and_in_whole_sectors() {
        let (mut unit, mut stick) = ready(64);
        assert!(matches!(unit.read(&mut stick, 63, &mut [0u8; 2 * BLOCK]), Err(Error::Unsupported(_))));
        assert!(matches!(unit.read(&mut stick, u64::MAX, &mut [0u8; BLOCK]), Err(Error::Unsupported(_))));
        assert!(matches!(unit.write(&mut stick, 0, &[0u8; 100]), Err(Error::Unsupported(_))));
        assert!(stick.commands.is_empty(), "nothing was asked of the stick");
        unit.read(&mut stick, 63, &mut [0u8; BLOCK]).unwrap();
    }

    #[test]
    fn a_flush_empties_the_cache_and_a_stick_without_one_is_fine() {
        let (mut unit, mut stick) = ready(64);
        unit.flush(&mut stick).unwrap();
        assert_eq!(stick.flushes, 1);
        assert_eq!(stick.commands.last().unwrap(), &[SYNCHRONIZE_CACHE_10, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        stick.no_cache = true;
        stick.commands.clear();
        assert_eq!(unit.flush(&mut stick), Ok(()));
        assert_eq!(opcodes(&stick), [SYNCHRONIZE_CACHE_10, REQUEST_SENSE], "refused once, not repeated");
    }

    #[test]
    fn a_stopped_write_is_page_sized_commands_each_with_its_data_and_status() {
        let (unit, mut stick) = ready(64);
        let target = unit.target();
        assert_eq!((target.block_size, target.blocks, target.interface), (BLOCK, 64, 3));
        let data: Vec<u8> = (0..20 * BLOCK).map(|i| (i % 251) as u8).collect();
        write_stopped(&target, &mut stick, 10, &data).unwrap();
        // 20 sectors: 8, 8 and 4, one after the other.
        let writes: Vec<(u32, u16)> = stick.commands.iter().map(|c| (u32::from_be_bytes(c[2..6].try_into().unwrap()), u16::from_be_bytes([c[7], c[8]]))).collect();
        assert_eq!(opcodes(&stick), [WRITE_10; 3]);
        assert_eq!(writes, [(10, 8), (18, 8), (26, 4)]);
        assert_eq!(stick.disk[10 * BLOCK..30 * BLOCK], data[..]);
        flush_stopped(&target, &mut stick).unwrap();
        assert_eq!(stick.flushes, 1);
    }

    #[test]
    fn a_stopped_write_recovers_from_a_stall_as_any_other() {
        let (unit, mut stick) = ready(64);
        stick.stall_command = 1;
        write_stopped(&unit.target(), &mut stick, 0, &[0x5A; BLOCK]).unwrap();
        assert_eq!((stick.resets, &stick.cleared[..]), (1, &[IN, OUT][..]));
        assert!(stick.disk[..BLOCK].iter().all(|&b| b == 0x5A));
        // A stick gone fails it at once.
        stick.gone = true;
        assert_eq!(write_stopped(&unit.target(), &mut stick, 0, &[0; BLOCK]), Err(Error::Gone));
    }

    #[test]
    fn a_crash_report_written_when_stopped_reads_back_from_its_file_sectors() {
        use otw_vm::kernel::crash::saved;
        let (unit, mut stick) = ready(512);
        // CRASH.BIN's sectors, in two runs (the file in two extents).
        let sectors: Vec<u64> = (300..400).chain(100..228).collect();
        assert!(sectors.len() * BLOCK >= saved::SIZE);
        // Long enough to need both.
        let text = "Reason: forced by OTW_TEST_PANIC\nCPU 0\n".repeat(1500);
        let mut file = vec![0u8; saved::SIZE];
        let used = saved::encode(&text, saved::NEW, &mut file);
        // As the kernel's stop does: the runs of the sectors needed.
        let needed = used.div_ceil(BLOCK);
        assert!(needed > 100, "the report reaches the file's second piece");
        let mut done = 0;
        for (first, count) in saved::runs(&sectors[..needed]) {
            write_stopped(&unit.target(), &mut stick, first, &file[done..done + count * BLOCK]).unwrap();
            done += count * BLOCK;
        }
        // The file as the next start reads it.
        let read: Vec<u8> = sectors.iter().flat_map(|&s| stick.sectors(s, 1)).collect();
        let report = saved::decode(&read).expect("a report");
        assert_eq!((report.state, report.text.as_str()), (saved::NEW, text.as_str()));
    }

    #[test]
    fn a_stick_pulled_out_fails_at_once_without_recovery() {
        let (mut unit, mut stick) = ready(64);
        stick.gone = true;
        assert_eq!(unit.read(&mut stick, 0, &mut [0u8; BLOCK]), Err(Error::Gone));
        assert_eq!(unit.write(&mut stick, 0, &[0u8; BLOCK]), Err(Error::Gone));
        assert_eq!(unit.flush(&mut stick), Err(Error::Gone));
        assert_eq!(unit.make_ready(&mut stick), Err(Error::Gone));
        assert_eq!((unit.recoveries, stick.commands.len()), (0, 0));
        assert_eq!(Error::Gone.text(), "the USB disk was unplugged");
    }
}
