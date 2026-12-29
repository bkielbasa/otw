//! USB Attached SCSI (UAS, interface protocol 0x62): the transport of disk
//! cases and fast sticks that offer no bulk-only one. Four bulk pipes,
//! named by the pipe usage descriptor after each endpoint: commands go out
//! on the command pipe as information units (IUs) of 32 bytes, each with a
//! tag; the status pipe brings back a sense IU (the SCSI status and sense
//! data) or a response IU (to a task management IU), and the data goes
//! over the data-in and data-out pipes.
//!
//! At SuperSpeed the status and data pipes have streams, one per tag: the
//! host submits the status and data transfers on stream `tag` before the
//! command, and the device moves them when it is ready. Below SuperSpeed
//! there are no streams: the device says on the status pipe when it is
//! ready for a command's data (a READ READY or WRITE READY IU), then the
//! host moves it.
//!
//! One command at a time (no queueing), tags 1 and 2 in turn (Linux's uas
//! driver: tags from 1, tag = stream ID; `drivers/usb/storage/uas.c`). The
//! IU layouts: T10 UAS-2, as `include/linux/usb/uas.h` writes them down.
//! Pure: it sees the device through `class::Control`.

use super::class::{Control, UsbError};
use super::descriptor::{self, Endpoint, Interface};
use super::storage::{Data, Error, Sense};

pub const PROTOCOL_UAS: u8 = 0x62;

// Pipe usage IDs.
pub const COMMAND_PIPE: u8 = 1;
pub const STATUS_PIPE: u8 = 2;
pub const DATA_IN_PIPE: u8 = 3;
pub const DATA_OUT_PIPE: u8 = 4;

// Information unit IDs.
pub const IU_COMMAND: u8 = 0x01;
pub const IU_SENSE: u8 = 0x03;
pub const IU_RESPONSE: u8 = 0x04;
pub const IU_TASK_MANAGEMENT: u8 = 0x05;
pub const IU_READ_READY: u8 = 0x06;
pub const IU_WRITE_READY: u8 = 0x07;

// Task management functions (ABORT TASK is 0x01).
pub const LOGICAL_UNIT_RESET: u8 = 0x08;

// Response codes.
pub const TMF_COMPLETE: u8 = 0x00;
pub const TMF_SUCCEEDED: u8 = 0x08;

pub const COMMAND_IU_LENGTH: usize = 32;
pub const TASK_MANAGEMENT_IU_LENGTH: usize = 16;
/// Room for a sense IU: its 16 bytes and up to 96 of sense data.
pub const STATUS_LENGTH: usize = 112;

// SCSI status.
pub const GOOD: u8 = 0x00;
pub const CHECK_CONDITION: u8 = 0x02;

/// The tags (stream IDs) used, in turn.
const TAGS: u16 = 2;

/// How long a command IU may take to go out.
const COMMAND_MS: u32 = 5_000;
/// How long the data may take to finish once the status came.
const DATA_AFTER_STATUS_MS: u32 = 200;
/// How many IUs a reset reads, looking for its own answer.
const STRAY_ANSWERS: u32 = 4;

/// The four pipes of a UAS interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipes {
    pub command: Endpoint,
    pub status: Endpoint,
    pub data_in: Endpoint,
    pub data_out: Endpoint,
}

impl Pipes {
    /// The pipes of `interface`, if it is SCSI over UAS with all four
    /// (bulk, each named by its pipe usage descriptor, going the right way).
    pub fn of(interface: &Interface) -> Option<Self> {
        if interface.class != super::storage::CLASS_STORAGE || interface.subclass != super::storage::SUBCLASS_SCSI || interface.protocol != PROTOCOL_UAS {
            return None;
        }
        let pipe = |id: u8, data_in: bool| interface.endpoints.iter().find(|e| e.pipe == id && e.transfer_type() == descriptor::BULK && e.is_in() == data_in).copied();
        Some(Self { command: pipe(COMMAND_PIPE, false)?, status: pipe(STATUS_PIPE, true)?, data_in: pipe(DATA_IN_PIPE, true)?, data_out: pipe(DATA_OUT_PIPE, false)? })
    }

    pub fn endpoints(&self) -> [Endpoint; 4] {
        [self.command, self.status, self.data_in, self.data_out]
    }
}

/// A command IU: `cdb` (at most 16 bytes) for the first logical unit,
/// a simple task.
pub fn command_iu(tag: u16, cdb: &[u8]) -> [u8; COMMAND_IU_LENGTH] {
    let mut iu = [0u8; COMMAND_IU_LENGTH];
    iu[0] = IU_COMMAND;
    iu[2..4].copy_from_slice(&tag.to_be_bytes());
    // Byte 4: the priority and task attribute (0: simple); byte 6: more
    // CDB bytes past 16 (none); bytes 8-15: the LUN (0).
    let n = cdb.len().min(16);
    iu[16..16 + n].copy_from_slice(&cdb[..n]);
    iu
}

/// A task management IU: `function` (`ABORT_TASK` of `task`,
/// `LOGICAL_UNIT_RESET`) for the first logical unit.
pub fn task_management_iu(tag: u16, function: u8, task: u16) -> [u8; TASK_MANAGEMENT_IU_LENGTH] {
    let mut iu = [0u8; TASK_MANAGEMENT_IU_LENGTH];
    iu[0] = IU_TASK_MANAGEMENT;
    iu[2..4].copy_from_slice(&tag.to_be_bytes());
    iu[4] = function;
    iu[6..8].copy_from_slice(&task.to_be_bytes());
    iu
}

/// What came on the status pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Iu {
    /// The device has the data of command `tag` to give (no streams).
    ReadReady { tag: u16 },
    /// It is ready for the data of command `tag` (no streams).
    WriteReady { tag: u16 },
    /// Command `tag` ended: its SCSI status, and the sense data's key and
    /// codes (none: zeros).
    Sense { tag: u16, status: u8, sense: Sense },
    /// A task management IU `tag` answered (`TMF_COMPLETE`...), or an IU
    /// the device could not take.
    Response { tag: u16, code: u8 },
}

/// The IU in `bytes`, if one is whole.
pub fn decode(bytes: &[u8]) -> Option<Iu> {
    if bytes.len() < 4 {
        return None;
    }
    let tag = u16::from_be_bytes([bytes[2], bytes[3]]);
    match bytes[0] {
        IU_READ_READY => Some(Iu::ReadReady { tag }),
        IU_WRITE_READY => Some(Iu::WriteReady { tag }),
        IU_SENSE if bytes.len() >= 16 => {
            let length = u16::from_be_bytes([bytes[14], bytes[15]]) as usize;
            let data = &bytes[16..(16 + length).min(bytes.len())];
            Some(Iu::Sense { tag, status: bytes[6], sense: Sense::parse(data).unwrap_or_default() })
        }
        IU_RESPONSE if bytes.len() >= 8 => Some(Iu::Response { tag, code: bytes[7] }),
        _ => None,
    }
}

/// How a command ended: the data moved, the SCSI status and sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    pub moved: usize,
    pub status: u8,
    pub sense: Sense,
}

/// A UAS interface's transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uas {
    pub pipes: Pipes,
    /// Streams on its status and data pipes (0: none, below SuperSpeed).
    pub streams: u16,
    tag: u16,
    /// The last reset was not answered as done: a command from before may
    /// still move its data, with the next one of its tag.
    pub unsettled: bool,
}

impl Uas {
    pub fn new(pipes: Pipes) -> Self {
        Self { pipes, streams: 0, tag: 0, unsettled: false }
    }

    /// The next tag (1 and 2 in turn): the stream the command's status
    /// and data go on.
    fn next_tag(&mut self) -> u16 {
        let tags = if self.streams > 0 { TAGS.min(self.streams) } else { TAGS };
        self.tag = self.tag % tags + 1;
        self.tag
    }

    /// Give up what is submitted, and take the pipes out of their halts:
    /// back where the next command starts. Then reset the logical unit
    /// (what a command left in it is dropped). Whether all of it worked,
    /// and the unit said the reset was done (`unsettled` if not).
    pub fn reset(&mut self, control: &mut dyn Control) -> bool {
        let pipes = self.pipes;
        for endpoint in [pipes.status, pipes.data_in, pipes.data_out] {
            control.cancel(endpoint.address);
        }
        let cleared = pipes.endpoints().map(|endpoint| control.clear_halt(endpoint.address).is_ok());
        let reset = self.reset_unit(control);
        self.unsettled = !(reset && cleared == [true; 4]);
        !self.unsettled
    }

    /// LOGICAL UNIT RESET: whether the unit said it was done.
    fn reset_unit(&mut self, control: &mut dyn Control) -> bool {
        let status = self.pipes.status.address;
        let tag = self.next_tag();
        let iu = task_management_iu(tag, LOGICAL_UNIT_RESET, 0);
        // What an old command or an old reset still has to say comes
        // first: read past, a few times.
        for asked in 0..STRAY_ANSWERS {
            if self.streams > 0 && control.submit(status, tag, &[], STATUS_LENGTH).is_err() {
                return false;
            }
            let sent = if asked == 0 { control.send_within(self.pipes.command.address, &iu, COMMAND_MS) } else { Ok(()) };
            let mut answer = [0u8; STATUS_LENGTH];
            let answered = sent.and_then(|()| if self.streams > 0 { control.collect(status, &mut answer, COMMAND_MS) } else { control.receive(status, &mut answer, COMMAND_MS) });
            let Ok(n) = answered else {
                control.cancel(status);
                return false;
            };
            if let Some(Iu::Response { tag: t, code }) = decode(&answer[..n.min(STATUS_LENGTH)]) {
                if t == tag {
                    return matches!(code, TMF_COMPLETE | TMF_SUCCEEDED);
                }
            }
        }
        false
    }

    /// A transfer failed where nothing else helps: the reset, and the
    /// error.
    fn failed(&mut self, control: &mut dyn Control, error: UsbError) -> Error {
        if error == UsbError::Gone {
            return Error::Gone;
        }
        self.reset(control);
        Error::Transport(error)
    }

    /// Run `cdb` with `data`: how it ended (the caller asks nothing more:
    /// the sense data came with the status).
    pub fn run(&mut self, control: &mut dyn Control, cdb: &[u8], data: Data, timeout_ms: u32) -> Result<Done, Error> {
        if self.streams > 0 {
            self.run_on_streams(control, cdb, data, timeout_ms)
        } else {
            self.run_told(control, cdb, data, timeout_ms)
        }
    }

    /// SuperSpeed: the status and data submitted on the command's stream,
    /// then the command; the status waited for, then the data.
    fn run_on_streams(&mut self, control: &mut dyn Control, cdb: &[u8], data: Data, timeout_ms: u32) -> Result<Done, Error> {
        let tag = self.next_tag();
        let pipes = self.pipes;
        if let Err(error) = control.submit(pipes.status.address, tag, &[], STATUS_LENGTH) {
            return Err(self.failed(control, error));
        }
        let (data_pipe, submitted) = match &data {
            Data::None => (None, Ok(())),
            Data::In(buffer) => (Some(pipes.data_in.address), control.submit(pipes.data_in.address, tag, &[], buffer.len())),
            Data::Out(bytes) => (Some(pipes.data_out.address), control.submit(pipes.data_out.address, tag, bytes, bytes.len())),
        };
        if let Err(error) = submitted {
            return Err(self.failed(control, error));
        }
        if let Err(error) = control.send_within(pipes.command.address, &command_iu(tag, cdb), COMMAND_MS) {
            return Err(self.failed(control, error));
        }
        let mut status = [0u8; STATUS_LENGTH];
        let n = match control.collect(pipes.status.address, &mut status, timeout_ms) {
            Ok(n) => n,
            Err(error) => return Err(self.failed(control, error)),
        };
        let (status, sense) = match decode(&status[..n]) {
            Some(Iu::Sense { tag: t, status, sense }) if t == tag => (status, sense),
            _ => return Err(self.failed(control, UsbError::Failed(0))),
        };
        // The data ended before the status (less of it than asked: a
        // short transfer; none: it is given up).
        let mut moved = 0;
        if let Some(pipe) = data_pipe {
            let into: &mut [u8] = match data {
                Data::In(buffer) => buffer,
                _ => &mut [],
            };
            match control.collect(pipe, into, DATA_AFTER_STATUS_MS) {
                Ok(n) => moved = n,
                Err(UsbError::Gone) => return Err(Error::Gone),
                Err(UsbError::Timeout) => control.cancel(pipe),
                Err(_) => {
                    let _ = control.clear_halt(pipe);
                }
            }
        }
        Ok(Done { moved, status, sense })
    }

    /// Below SuperSpeed: the command, then what the status pipe says: the
    /// device ready for the data (moved then), or the status.
    fn run_told(&mut self, control: &mut dyn Control, cdb: &[u8], mut data: Data, timeout_ms: u32) -> Result<Done, Error> {
        let tag = self.next_tag();
        let pipes = self.pipes;
        if let Err(error) = control.send_within(pipes.command.address, &command_iu(tag, cdb), COMMAND_MS) {
            return Err(self.failed(control, error));
        }
        let mut moved = 0;
        let mut data_done = false;
        loop {
            let mut status = [0u8; STATUS_LENGTH];
            let n = match control.receive(pipes.status.address, &mut status, timeout_ms) {
                Ok(n) => n,
                Err(error) => return Err(self.failed(control, error)),
            };
            match (decode(&status[..n]), &mut data) {
                (Some(Iu::Sense { tag: t, status, sense }), _) if t == tag => return Ok(Done { moved, status, sense }),
                (Some(Iu::ReadReady { tag: t }), Data::In(buffer)) if t == tag && !data_done => {
                    data_done = true;
                    match control.receive(pipes.data_in.address, buffer, timeout_ms) {
                        Ok(n) => moved = n,
                        Err(UsbError::Stall) => {
                            let _ = control.clear_halt(pipes.data_in.address);
                        }
                        Err(error) => return Err(self.failed(control, error)),
                    }
                }
                (Some(Iu::WriteReady { tag: t }), Data::Out(bytes)) if t == tag && !data_done => {
                    data_done = true;
                    match control.send_within(pipes.data_out.address, bytes, timeout_ms) {
                        Ok(()) => moved = bytes.len(),
                        Err(UsbError::Stall) => {
                            let _ = control.clear_halt(pipes.data_out.address);
                        }
                        Err(error) => return Err(self.failed(control, error)),
                    }
                }
                // Another command's, a second ready, a response: the two
                // sides no longer agree.
                _ => return Err(self.failed(control, UsbError::Failed(0))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    const ABORT_TASK: u8 = 0x01;

    fn pipes() -> Pipes {
        let e = |address: u8, pipe: u8| Endpoint { address, attributes: 2, max_packet: 1024, streams: 5, pipe, ..Default::default() };
        Pipes { command: e(0x01, 1), status: e(0x82, 2), data_in: e(0x83, 3), data_out: e(0x04, 4) }
    }

    fn sense_iu(tag: u16, status: u8, sense: Option<(u8, u8)>) -> Vec<u8> {
        let mut iu = vec![0u8; 16];
        iu[0] = IU_SENSE;
        iu[2..4].copy_from_slice(&tag.to_be_bytes());
        iu[6] = status;
        if let Some((key, code)) = sense {
            let mut data = vec![0u8; 18];
            data[0] = 0x70;
            data[2] = key;
            data[12] = code;
            iu[14..16].copy_from_slice(&18u16.to_be_bytes());
            iu.extend(data);
        }
        iu
    }

    #[test]
    fn a_command_iu_carries_its_tag_and_cdb() {
        let iu = command_iu(0x0102, &[0x28, 0, 0, 0, 0, 8, 0, 0, 1, 0]);
        assert_eq!(&iu[..8], &[IU_COMMAND, 0, 1, 2, 0, 0, 0, 0]);
        assert_eq!(&iu[8..16], &[0; 8], "the first logical unit");
        assert_eq!(&iu[16..26], &[0x28, 0, 0, 0, 0, 8, 0, 0, 1, 0]);
        assert_eq!(&iu[26..], &[0; 6]);
        let tmf = task_management_iu(3, ABORT_TASK, 1);
        assert_eq!(tmf, [IU_TASK_MANAGEMENT, 0, 0, 3, ABORT_TASK, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn status_pipe_ius_decode() {
        assert_eq!(decode(&[IU_READ_READY, 0, 0, 2]), Some(Iu::ReadReady { tag: 2 }));
        assert_eq!(decode(&[IU_WRITE_READY, 0, 0, 1]), Some(Iu::WriteReady { tag: 1 }));
        assert_eq!(decode(&sense_iu(1, GOOD, None)), Some(Iu::Sense { tag: 1, status: GOOD, sense: Sense::default() }));
        assert_eq!(
            decode(&sense_iu(2, CHECK_CONDITION, Some((0x07, 0x27)))),
            Some(Iu::Sense { tag: 2, status: CHECK_CONDITION, sense: Sense { key: 0x07, code: 0x27, qualifier: 0 } })
        );
        assert_eq!(decode(&[IU_RESPONSE, 0, 0, 3, 0, 0, 0, TMF_SUCCEEDED]), Some(Iu::Response { tag: 3, code: TMF_SUCCEEDED }));
        // Cut short, or not one.
        assert_eq!(decode(&sense_iu(1, GOOD, None)[..10]), None);
        assert_eq!(decode(&[IU_RESPONSE, 0, 0, 3]), None);
        assert_eq!(decode(&[0x55, 0, 0, 1]), None);
        assert_eq!(decode(&[IU_SENSE]), None);
    }

    #[test]
    fn only_scsi_over_uas_with_all_four_pipes_is_taken() {
        let p = pipes();
        let interface = Interface { number: 0, alternate: 0, class: 8, subclass: 6, protocol: PROTOCOL_UAS, endpoints: p.endpoints().to_vec(), hid_report_length: None };
        assert_eq!(Pipes::of(&interface), Some(p));
        // In any order.
        let mut shuffled = interface.clone();
        shuffled.endpoints.reverse();
        assert_eq!(Pipes::of(&shuffled), Some(p));
        // A pipe missing, or the wrong way, or bulk-only.
        let mut missing = interface.clone();
        missing.endpoints.remove(1);
        assert_eq!(Pipes::of(&missing), None);
        let mut wrong = interface.clone();
        wrong.endpoints[1].address = 0x02;
        assert_eq!(Pipes::of(&wrong), None);
        assert_eq!(Pipes::of(&Interface { protocol: 0x50, ..interface }), None);
    }

    /// A UAS device: what was submitted and sent, and what it answers.
    #[derive(Default)]
    struct PretendCase {
        streams: u16,
        disk: Vec<u8>,
        /// Submitted, per pipe: (stream, out data or in length).
        submitted: Vec<(u8, u16, Vec<u8>, usize)>,
        /// What the status pipe gives next, below SuperSpeed (in order).
        told: Vec<Vec<u8>>,
        /// The command waiting (tag, cdb).
        command: Option<(u16, Vec<u8>)>,
        tmfs: Vec<u8>,
        cancelled: Vec<u8>,
        cleared: Vec<u8>,
        /// The status never comes (a command that hangs).
        hang: bool,
        /// The next command fails with this sense.
        fail: Option<Sense>,
        /// The last command was refused: its data never moves.
        refused: bool,
        tags: Vec<u16>,
    }

    impl PretendCase {
        fn new(streams: u16) -> Self {
            Self { streams, disk: (0..8 * 512).map(|i| (i % 253) as u8).collect(), ..Self::default() }
        }

        /// The data a command gives (a READ(10) of sector `lba`), or takes.
        fn answer(&mut self, cdb: &[u8], out: Option<&[u8]>) -> Vec<u8> {
            let lba = u32::from_be_bytes(cdb[2..6].try_into().unwrap()) as usize;
            let count = u16::from_be_bytes([cdb[7], cdb[8]]) as usize;
            match (cdb[0], out) {
                (0x28, _) => self.disk[lba * 512..(lba + count) * 512].to_vec(),
                (0x2A, Some(data)) => {
                    self.disk[lba * 512..lba * 512 + data.len()].copy_from_slice(data);
                    Vec::new()
                }
                _ => Vec::new(),
            }
        }

        fn status_for(&mut self, tag: u16) -> Vec<u8> {
            match self.fail.take() {
                Some(sense) => sense_iu(tag, CHECK_CONDITION, Some((sense.key, sense.code))),
                None => sense_iu(tag, GOOD, None),
            }
        }
    }

    impl Control for PretendCase {
        fn control_in(&mut self, _setup: descriptor::Setup, _buffer: &mut [u8]) -> Result<usize, UsbError> {
            Err(UsbError::Stall)
        }

        fn control_out(&mut self, _setup: descriptor::Setup, _data: &[u8]) -> Result<(), UsbError> {
            Ok(())
        }

        fn streams(&self, _endpoint: u8) -> u16 {
            self.streams
        }

        fn submit(&mut self, endpoint: u8, stream: u16, data: &[u8], length: usize) -> Result<(), UsbError> {
            assert!(self.streams > 0, "submitted only on streams");
            assert!(!self.submitted.iter().any(|s| s.0 == endpoint), "one at a time on each pipe");
            assert!((1..=self.streams).contains(&stream));
            self.submitted.push((endpoint, stream, data.to_vec(), length));
            Ok(())
        }

        fn collect(&mut self, endpoint: u8, into: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
            let at = self.submitted.iter().position(|s| s.0 == endpoint).expect("collected what was submitted");
            let (_, stream, out, length) = self.submitted[at].clone();
            match endpoint {
                // The status: of the command sent, on its stream (or the
                // answer to a task management IU).
                0x82 => {
                    if self.hang {
                        return Err(UsbError::Timeout);
                    }
                    self.submitted.remove(at);
                    let Some((tag, cdb)) = self.command.take() else {
                        let answer = [IU_RESPONSE, 0, (stream >> 8) as u8, stream as u8, 0, 0, 0, TMF_COMPLETE];
                        into[..8].copy_from_slice(&answer);
                        return Ok(8);
                    };
                    assert_eq!(tag, stream, "a command's status comes on its stream");
                    let written = self.submitted.iter().find(|s| s.0 == 0x04 && s.1 == tag).map(|s| s.2.clone());
                    let failing = self.fail.is_some();
                    let data = if failing { Vec::new() } else { self.answer(&cdb, written.as_deref()) };
                    if let Some(d) = self.submitted.iter_mut().find(|s| s.0 == 0x83 && s.1 == tag) {
                        d.2 = data;
                    }
                    // No data moves for a command refused.
                    self.refused = failing;
                    let status = self.status_for(tag);
                    into[..status.len()].copy_from_slice(&status);
                    Ok(status.len())
                }
                _ if self.refused => Err(UsbError::Timeout),
                0x83 => {
                    self.submitted.remove(at);
                    into[..out.len()].copy_from_slice(&out);
                    Ok(out.len())
                }
                _ => {
                    self.submitted.remove(at);
                    Ok(length)
                }
            }
        }

        fn cancel(&mut self, endpoint: u8) {
            self.cancelled.push(endpoint);
            self.submitted.retain(|s| s.0 != endpoint);
        }

        fn clear_halt(&mut self, endpoint: u8) -> Result<(), UsbError> {
            self.cleared.push(endpoint);
            Ok(())
        }

        fn send_within(&mut self, endpoint: u8, data: &[u8], _timeout_ms: u32) -> Result<(), UsbError> {
            match endpoint {
                0x01 if data[0] == IU_COMMAND => {
                    let tag = u16::from_be_bytes([data[2], data[3]]);
                    self.tags.push(tag);
                    self.refused = false;
                    self.command = Some((tag, data[16..32].to_vec()));
                    if self.streams == 0 {
                        let cdb = data[16..32].to_vec();
                        match cdb[0] {
                            0x28 => self.told.push(vec![IU_READ_READY, 0, (tag >> 8) as u8, tag as u8]),
                            0x2A => self.told.push(vec![IU_WRITE_READY, 0, (tag >> 8) as u8, tag as u8]),
                            _ => {
                                self.command = None;
                                let status = self.status_for(tag);
                                self.told.push(status);
                            }
                        }
                    }
                    Ok(())
                }
                0x01 if data[0] == IU_TASK_MANAGEMENT => {
                    self.tmfs.push(data[4]);
                    self.command = None;
                    Ok(())
                }
                0x04 => {
                    let (tag, cdb) = self.command.take().expect("data for a command");
                    self.answer(&cdb, Some(data));
                    let status = self.status_for(tag);
                    self.told.push(status);
                    Ok(())
                }
                _ => panic!("sent on {endpoint:#x}"),
            }
        }

        fn receive(&mut self, endpoint: u8, buffer: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
            assert_eq!(self.streams, 0, "received in turn only without streams");
            match endpoint {
                0x82 => {
                    if self.told.is_empty() {
                        return Err(UsbError::Timeout);
                    }
                    let iu = self.told.remove(0);
                    buffer[..iu.len()].copy_from_slice(&iu);
                    Ok(iu.len())
                }
                0x83 => {
                    let (tag, cdb) = self.command.take().expect("data for a command");
                    let data = self.answer(&cdb, None);
                    buffer[..data.len()].copy_from_slice(&data);
                    let status = self.status_for(tag);
                    self.told.push(status);
                    Ok(data.len())
                }
                _ => panic!("received on {endpoint:#x}"),
            }
        }
    }

    const READ_SECTOR_1: [u8; 10] = [0x28, 0, 0, 0, 0, 1, 0, 0, 1, 0];
    const WRITE_SECTOR_2: [u8; 10] = [0x2A, 0, 0, 0, 0, 2, 0, 0, 1, 0];
    const TEST_UNIT_READY: [u8; 6] = [0; 6];

    /// Read sector 1, write sector 2, ask whether it is ready.
    fn read_write_ask(streams: u16) -> (PretendCase, Uas) {
        let mut case = PretendCase::new(streams);
        let mut uas = Uas::new(pipes());
        uas.streams = streams;
        let mut sector = [0u8; 512];
        let done = uas.run(&mut case, &READ_SECTOR_1, Data::In(&mut sector), 1000).unwrap();
        assert_eq!(done, Done { moved: 512, status: GOOD, sense: Sense::default() });
        assert_eq!(sector[..], case.disk[512..1024]);
        let done = uas.run(&mut case, &WRITE_SECTOR_2, Data::Out(&[0xA5; 512]), 1000).unwrap();
        assert_eq!((done.moved, done.status), (512, GOOD));
        assert!(case.disk[1024..1536].iter().all(|&b| b == 0xA5));
        assert_eq!(uas.run(&mut case, &TEST_UNIT_READY, Data::None, 1000).unwrap().moved, 0);
        (case, uas)
    }

    #[test]
    fn on_streams_the_status_and_data_wait_on_the_commands_stream() {
        let (case, _) = read_write_ask(16);
        // Tags 1 and 2 in turn, each the stream of its command.
        assert_eq!(case.tags, [1, 2, 1]);
        assert!(case.submitted.is_empty(), "everything submitted was collected");
        assert!(case.cancelled.is_empty() && case.tmfs.is_empty());
    }

    #[test]
    fn without_streams_the_device_says_when_it_is_ready_for_the_data() {
        let (case, _) = read_write_ask(0);
        assert_eq!(case.tags, [1, 2, 1]);
        assert!(case.told.is_empty(), "every IU was read");
        assert!(case.cancelled.is_empty() && case.tmfs.is_empty());
    }

    #[test]
    fn a_refused_command_brings_its_sense_with_the_status() {
        for streams in [0, 16] {
            let mut case = PretendCase::new(streams);
            let mut uas = Uas::new(pipes());
            uas.streams = streams;
            case.fail = Some(Sense { key: 0x07, code: 0x27, qualifier: 0 });
            let done = uas.run(&mut case, &WRITE_SECTOR_2, Data::Out(&[0; 512]), 1000).unwrap();
            assert_eq!((done.status, done.sense.key, done.sense.code), (CHECK_CONDITION, 0x07, 0x27), "streams {streams}");
            assert!(case.tmfs.is_empty(), "no reset for a refusal");
            if streams > 0 {
                // Its data never moved: given up.
                assert_eq!((done.moved, &case.cancelled[..]), (0, &[0x04][..]));
            }
        }
    }

    #[test]
    fn a_command_that_never_ends_is_given_up_and_the_unit_reset() {
        let mut case = PretendCase::new(16);
        let mut uas = Uas::new(pipes());
        uas.streams = 16;
        case.hang = true;
        let mut sector = [0u8; 512];
        assert_eq!(uas.run(&mut case, &READ_SECTOR_1, Data::In(&mut sector), 1000), Err(Error::Transport(UsbError::Timeout)));
        // Everything submitted given up, all four pipes cleared, then a
        // logical unit reset (whose answer did not come either).
        assert_eq!(&case.cancelled[..3], &[0x82, 0x83, 0x04]);
        assert_eq!(case.cleared, [0x01, 0x82, 0x83, 0x04]);
        assert_eq!(case.tmfs, [LOGICAL_UNIT_RESET]);
        // It answers again: the next command works.
        case.hang = false;
        case.submitted.clear();
        assert_eq!(uas.run(&mut case, &READ_SECTOR_1, Data::In(&mut sector), 1000).unwrap().moved, 512);
        // A reset it answers says so (its response on the reset's stream).
        assert!(uas.reset(&mut case));
        assert_eq!(case.tmfs, [LOGICAL_UNIT_RESET, LOGICAL_UNIT_RESET]);
    }

    #[test]
    fn a_status_for_another_tag_resets_the_unit() {
        let mut case = PretendCase::new(0);
        let mut uas = Uas::new(pipes());
        case.told.push(sense_iu(7, GOOD, None));
        // (The pretend case answers the command after the stray status.)
        let result = uas.run(&mut case, &TEST_UNIT_READY, Data::None, 1000);
        assert_eq!(result, Err(Error::Transport(UsbError::Failed(0))));
        assert_eq!(case.cleared.len(), 4);
    }
}
