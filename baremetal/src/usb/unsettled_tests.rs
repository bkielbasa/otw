//! Devices that stay in a command that failed, and go on with it later:
//! what the driver sends them then must not be taken for the old
//! command's data (#2872).

use super::*;
use alloc::collections::VecDeque;

const IN: u8 = 0x81;
const OUT: u8 = 0x02;
const BLOCK: usize = 512;
const NO_ANSWER: Result<(), UsbError> = Err(UsbError::Timeout);
const STALL: Result<(), UsbError> = Err(UsbError::Stall);

/// A bulk-only stick: a write it waits for the data of takes whatever
/// comes on its endpoint.
#[derive(Default)]
struct Stick {
    disk: Vec<u8>,
    /// A write from this byte waits for its data (its tag).
    waiting: Option<(usize, u32)>,
    /// What it gives next.
    answers: VecDeque<Vec<u8>>,
    /// The next so many transfers of data are not taken in time.
    hang: u32,
    /// The answers to the coming class resets, and to clearing a halt
    /// (none left: done).
    resets: VecDeque<Result<(), UsbError>>,
    clears: VecDeque<Result<(), UsbError>>,
    asked: u32,
}

impl Stick {
    fn new() -> Self {
        Self { disk: vec![0x11; 16 * BLOCK], ..Self::default() }
    }

    fn sector(&self, sector: usize) -> &[u8] {
        &self.disk[sector * BLOCK..(sector + 1) * BLOCK]
    }
}

fn status(tag: u32) -> Vec<u8> {
    [&b"USBS"[..], &tag.to_le_bytes(), &[0; 5]].concat()
}

impl Control for Stick {
    fn control_in(&mut self, _setup: Setup, _buffer: &mut [u8]) -> Result<usize, UsbError> {
        Err(UsbError::Stall)
    }

    fn control_out(&mut self, _setup: Setup, _data: &[u8]) -> Result<(), UsbError> {
        self.asked += 1;
        self.resets.pop_front().unwrap_or(Ok(()))?;
        self.waiting = None;
        self.answers.clear();
        Ok(())
    }

    fn clear_halt(&mut self, _endpoint: u8) -> Result<(), UsbError> {
        self.asked += 1;
        self.clears.pop_front().unwrap_or(Ok(()))
    }

    fn send_within(&mut self, endpoint: u8, data: &[u8], _timeout_ms: u32) -> Result<(), UsbError> {
        assert_eq!(endpoint, OUT);
        self.asked += 1;
        if let Some((at, tag)) = self.waiting {
            if self.hang > 0 {
                self.hang -= 1;
                return Err(UsbError::Timeout);
            }
            self.disk[at..at + data.len()].copy_from_slice(data);
            self.waiting = None;
            self.answers.push_back(status(tag));
            return Ok(());
        }
        assert_eq!(&data[..4], b"USBC");
        let tag = u32::from_le_bytes(data[4..8].try_into().unwrap());
        let at = u32::from_be_bytes(data[17..21].try_into().unwrap()) as usize * BLOCK;
        match data[15] {
            WRITE_10 => self.waiting = Some((at, tag)),
            READ_10 => self.answers.extend([self.disk[at..at + BLOCK].to_vec(), status(tag)]),
            _ => self.answers.push_back(status(tag)),
        }
        Ok(())
    }

    fn receive(&mut self, endpoint: u8, buffer: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
        assert_eq!(endpoint, IN);
        self.asked += 1;
        if self.hang > 0 {
            self.hang -= 1;
            return Err(UsbError::Timeout);
        }
        let answer = self.answers.pop_front().ok_or(UsbError::Timeout)?;
        let n = answer.len().min(buffer.len());
        buffer[..n].copy_from_slice(&answer[..n]);
        Ok(n)
    }
}

fn endpoint(address: u8, pipe: u8) -> Endpoint {
    Endpoint { address, attributes: 2, max_packet: 512, pipe, ..Default::default() }
}

fn unit() -> Unit {
    let interface = Interface { number: 0, alternate: 0, class: CLASS_STORAGE, subclass: SUBCLASS_SCSI, protocol: PROTOCOL_BULK_ONLY, endpoints: vec![endpoint(IN, 0), endpoint(OUT, 0)], hid_report_length: None };
    let mut unit = Unit::of(&interface).unwrap();
    (unit.block_size, unit.blocks) = (BLOCK, 16);
    unit
}

#[test]
fn a_write_left_waiting_for_its_data_never_gets_a_command_block() {
    let (mut unit, mut stick) = (unit(), Stick::new());
    // The data is not taken in time, the first reset not answered.
    stick.hang = 1;
    stick.resets = [NO_ANSWER].into();
    unit.write(&mut stick, 5, &[0xA5; BLOCK]).unwrap();
    unit.write(&mut stick, 6, &[0x66; BLOCK]).unwrap();
    assert_eq!((stick.sector(5), stick.sector(6)), (&[0xA5; BLOCK][..], &[0x66; BLOCK][..]));
    assert!(!stick.disk.windows(4).any(|w| w == b"USBC"), "a command block on the disk");
    assert!(!unit.unsettled && unit.recoveries == 2);
}

#[test]
fn a_stick_that_no_reset_reaches_is_given_up_for_good() {
    let (mut unit, mut stick) = (unit(), Stick::new());
    stick.hang = 1;
    stick.resets = [NO_ANSWER; 4].into();
    assert_eq!(unit.write(&mut stick, 5, &[0xA5; BLOCK]), Err(Error::GivenUp));
    // It would answer again now: too late, nothing more is asked of it.
    let asked = stick.asked;
    assert_eq!(unit.write(&mut stick, 6, &[0x66; BLOCK]), Err(Error::GivenUp));
    assert_eq!(unit.read(&mut stick, 6, &mut [0; BLOCK]), Err(Error::GivenUp));
    assert_eq!(unit.flush(&mut stick), Err(Error::GivenUp));
    assert_eq!(stick.asked, asked);
    assert!(stick.disk.iter().all(|&byte| byte == 0x11));
}

#[test]
fn a_stick_that_refuses_the_class_reset_goes_on_unless_it_waits_for_data() {
    // A read's status not given in time: no data can be mistaken.
    let (mut unit, mut stick) = (unit(), Stick::new());
    stick.hang = 1;
    stick.resets = [STALL].into();
    let _ = unit.command(&mut stick, &[TEST_UNIT_READY; 6], Data::None, 1000);
    assert!(!unit.unsettled);
    // A write's data not taken: the next block would be the data.
    stick.answers.clear();
    stick.hang = 1;
    stick.resets = [STALL; 4].into();
    assert_eq!(unit.write(&mut stick, 5, &[0xA5; BLOCK]), Err(Error::GivenUp));
    assert_eq!(stick.sector(5), [0x11; BLOCK]);
}

#[test]
fn an_endpoint_that_does_not_come_back_stops_the_commands_too() {
    // (The controller did not stop it: its buffer may still be sent.)
    let (mut unit, mut stick) = (unit(), Stick::new());
    stick.hang = 1;
    stick.clears = [Ok(()), NO_ANSWER].into();
    let command = [WRITE_10, 0, 0, 0, 0, 5, 0, 0, 1, 0];
    assert_eq!(unit.command(&mut stick, &command, Data::Out(&[0xA5; BLOCK]), 1000), Err(Error::Transport(UsbError::Timeout)));
    assert!(unit.unsettled);
    stick.clears = [NO_ANSWER].into();
    let asked = stick.asked;
    assert!(unit.command(&mut stick, &command, Data::Out(&[0xA5; BLOCK]), 1000).is_err());
    assert_eq!(stick.asked, asked + 3, "the recovery's three steps, no command");
    unit.write(&mut stick, 5, &[0xA5; BLOCK]).unwrap();
    assert_eq!(stick.sector(5), [0xA5; BLOCK]);
}

#[test]
fn a_crash_report_waits_for_the_recovery_the_driver_did_not_get() {
    let (mut unit, mut stick) = (unit(), Stick::new());
    stick.hang = 1;
    stick.resets = [NO_ANSWER].into();
    let command = [WRITE_10, 0, 0, 0, 0, 5, 0, 0, 1, 0];
    let _ = unit.command(&mut stick, &command, Data::Out(&[0xA5; BLOCK]), 1000);
    write_stopped(&unit.target(), &mut stick, 7, &[0x77; BLOCK]).unwrap();
    assert_eq!((stick.sector(5), stick.sector(7)), (&[0x11; BLOCK][..], &[0x77; BLOCK][..]));
}

/// A UAS case below SuperSpeed: what it says on its status pipe, and the
/// answers to the coming resets (None: none).
#[derive(Default)]
struct Case {
    told: VecDeque<Vec<u8>>,
    resets: VecDeque<Option<u8>>,
    /// Said before a reset's answer: an old command's status.
    late: Option<Vec<u8>>,
    commands: u32,
    hang: bool,
}

fn iu(kind: u8, tag: &[u8]) -> Vec<u8> {
    let mut iu = vec![0; 16];
    iu[0] = kind;
    iu[2..4].copy_from_slice(tag);
    iu
}

impl Control for Case {
    fn control_in(&mut self, _setup: Setup, _buffer: &mut [u8]) -> Result<usize, UsbError> {
        Err(UsbError::Stall)
    }

    fn control_out(&mut self, _setup: Setup, _data: &[u8]) -> Result<(), UsbError> {
        Ok(())
    }

    fn clear_halt(&mut self, _endpoint: u8) -> Result<(), UsbError> {
        Ok(())
    }

    fn send_within(&mut self, _endpoint: u8, data: &[u8], _timeout_ms: u32) -> Result<(), UsbError> {
        if data[0] == uas::IU_COMMAND {
            self.commands += 1;
            if !self.hang {
                self.told.push_back(iu(uas::IU_SENSE, &data[2..4]));
            }
        } else {
            self.told.extend(self.late.take());
            if let Some(code) = self.resets.pop_front().unwrap_or(Some(uas::TMF_COMPLETE)) {
                let mut answer = iu(uas::IU_RESPONSE, &data[2..4]);
                answer[7] = code;
                self.told.push_back(answer);
            }
        }
        Ok(())
    }

    fn receive(&mut self, _endpoint: u8, buffer: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
        let iu = self.told.pop_front().ok_or(UsbError::Timeout)?;
        buffer[..iu.len()].copy_from_slice(&iu);
        Ok(iu.len())
    }
}

#[test]
fn a_uas_case_gets_no_command_until_it_said_its_unit_was_reset() {
    let endpoints = vec![endpoint(0x01, 1), endpoint(0x82, 2), endpoint(0x83, 3), endpoint(0x04, 4)];
    let interface = Interface { number: 0, alternate: 0, class: CLASS_STORAGE, subclass: SUBCLASS_SCSI, protocol: uas::PROTOCOL_UAS, endpoints, hid_report_length: None };
    let mut unit = Unit::of(&interface).unwrap();
    let ask = |unit: &mut Unit, case: &mut Case| unit.command(case, &[TEST_UNIT_READY; 6], Data::None, 1000);
    // The command hangs; the reset is not answered, then refused.
    let mut case = Case { hang: true, resets: [None, Some(0x05)].into(), ..Case::default() };
    assert!(ask(&mut unit, &mut case).is_err());
    case.hang = false;
    assert!(ask(&mut unit, &mut case).is_err());
    assert_eq!((case.commands, unit.unsettled), (1, true));
    // Then done, the old command's status said before it.
    case.late = Some(iu(uas::IU_SENSE, &[0, 1]));
    assert_eq!(ask(&mut unit, &mut case), Ok(0));
    assert_eq!((case.commands, unit.unsettled), (2, false));
    // Never: given up.
    case.hang = true;
    case.resets = [None; 4].into();
    assert_eq!(unit.flush(&mut case), Err(Error::GivenUp));
    let commands = case.commands;
    assert_eq!(unit.flush(&mut case), Err(Error::GivenUp));
    assert_eq!(case.commands, commands);
}
