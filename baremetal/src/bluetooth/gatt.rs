//! GATT over ATT, as a HID host over LE (HOGP) needs it: find the HID
//! service of a keyboard or mouse, its report map and input reports, and
//! subscribe to them; then each notification is an input report. Also
//! what we answer a device that asks us (our MTU; no attributes). One
//! request at a time, as ATT has it. Pure: tested with hand-built PDUs.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::hidp::{Reports, BOOT_KEYBOARD, BOOT_MOUSE};

// ATT opcodes.
const ERROR: u8 = 0x01;
const MTU_REQUEST: u8 = 0x02;
const MTU_RESPONSE: u8 = 0x03;
const FIND_INFORMATION_REQUEST: u8 = 0x04;
const FIND_INFORMATION_RESPONSE: u8 = 0x05;
const READ_BY_TYPE_REQUEST: u8 = 0x08;
const READ_BY_TYPE_RESPONSE: u8 = 0x09;
const READ_REQUEST: u8 = 0x0A;
const READ_RESPONSE: u8 = 0x0B;
const READ_BLOB_REQUEST: u8 = 0x0C;
const READ_BLOB_RESPONSE: u8 = 0x0D;
const READ_BY_GROUP_TYPE_REQUEST: u8 = 0x10;
const READ_BY_GROUP_TYPE_RESPONSE: u8 = 0x11;
const WRITE_REQUEST: u8 = 0x12;
const WRITE_RESPONSE: u8 = 0x13;
const WRITE_COMMAND: u8 = 0x52;
const NOTIFICATION: u8 = 0x1B;
const INDICATION: u8 = 0x1D;
const CONFIRMATION: u8 = 0x1E;

const ATTRIBUTE_NOT_FOUND: u8 = 0x0A;
const INVALID_HANDLE: u8 = 0x01;
const REQUEST_NOT_SUPPORTED: u8 = 0x06;

// UUIDs.
const PRIMARY_SERVICE: u16 = 0x2800;
const CHARACTERISTIC: u16 = 0x2803;
const CLIENT_CONFIGURATION: u16 = 0x2902;
const REPORT_REFERENCE: u16 = 0x2908;
const HID_SERVICE: u16 = 0x1812;
const PROTOCOL_MODE: u16 = 0x2A4E;
const REPORT_MAP: u16 = 0x2A4B;
const REPORT: u16 = 0x2A4D;
const BOOT_KEYBOARD_INPUT: u16 = 0x2A22;
const BOOT_MOUSE_INPUT: u16 = 0x2A33;

/// The MTU we ask for and offer.
pub const MTU: u16 = 185;

/// A characteristic of the HID service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Characteristic {
    pub uuid: u16,
    pub properties: u8,
    pub value: u16,
    /// Its descriptors run to here.
    pub end: u16,
    pub configuration: Option<u16>,
    pub reference: Option<u16>,
    /// From its report reference: (report ID, type: 1 input).
    pub report: Option<(u8, u8)>,
}

const NOTIFY: u8 = 0x10;

/// A step of finding and subscribing to the reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Mtu,
    Services { from: u16 },
    Characteristics { from: u16 },
    Descriptors { index: usize, from: u16 },
    ReadMap,
    ReadReference { index: usize },
    /// Boot protocol (written without an answer).
    BootMode,
    Subscribe { index: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Discovering,
    /// Input reports come.
    Ready,
    /// The device has no HID service we can use.
    Failed,
}

/// The HOGP client of one LE connection.
#[derive(Clone, Debug)]
pub struct Client {
    pub mtu: u16,
    pub phase: Phase,
    /// The HID service's handles.
    service: Option<(u16, u16)>,
    pub characteristics: Vec<Characteristic>,
    map: Vec<u8>,
    steps: VecDeque<Step>,
    waiting: Option<Step>,
    pub reports: Option<Reports>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

fn pdu(opcode: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut p = alloc::vec![opcode];
    for part in parts {
        p.extend_from_slice(part);
    }
    p
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        let mut steps = VecDeque::new();
        steps.push_back(Step::Mtu);
        steps.push_back(Step::Services { from: 1 });
        Self { mtu: 23, phase: Phase::Discovering, service: None, characteristics: Vec::new(), map: Vec::new(), steps, waiting: None, reports: None }
    }

    /// The next request to send, if none waits for its answer.
    pub fn next(&mut self) -> Option<Vec<u8>> {
        while self.waiting.is_none() {
            let step = self.steps.pop_front()?;
            if let Some(request) = self.request(step) {
                if step != Step::BootMode {
                    self.waiting = Some(step);
                }
                return Some(request);
            }
        }
        None
    }

    fn request(&mut self, step: Step) -> Option<Vec<u8>> {
        let (_, end) = self.service.unwrap_or((1, 0xFFFF));
        Some(match step {
            Step::Mtu => pdu(MTU_REQUEST, &[&MTU.to_le_bytes()]),
            Step::Services { from } => pdu(READ_BY_GROUP_TYPE_REQUEST, &[&from.to_le_bytes(), &0xFFFFu16.to_le_bytes(), &PRIMARY_SERVICE.to_le_bytes()]),
            Step::Characteristics { from } => pdu(READ_BY_TYPE_REQUEST, &[&from.to_le_bytes(), &end.to_le_bytes(), &CHARACTERISTIC.to_le_bytes()]),
            Step::Descriptors { index, from } => {
                let c = self.characteristics.get(index)?;
                if from > c.end {
                    return None;
                }
                pdu(FIND_INFORMATION_REQUEST, &[&from.to_le_bytes(), &c.end.to_le_bytes()])
            }
            Step::ReadMap => {
                let handle = self.characteristics.iter().find(|c| c.uuid == REPORT_MAP)?.value;
                if self.map.is_empty() {
                    pdu(READ_REQUEST, &[&handle.to_le_bytes()])
                } else {
                    pdu(READ_BLOB_REQUEST, &[&handle.to_le_bytes(), &(self.map.len() as u16).to_le_bytes()])
                }
            }
            Step::ReadReference { index } => pdu(READ_REQUEST, &[&self.characteristics.get(index)?.reference?.to_le_bytes()]),
            Step::BootMode => {
                let handle = self.characteristics.iter().find(|c| c.uuid == PROTOCOL_MODE)?.value;
                pdu(WRITE_COMMAND, &[&handle.to_le_bytes(), &[0]])
            }
            Step::Subscribe { index } => {
                let handle = self.characteristics.get(index)?.configuration?;
                pdu(WRITE_REQUEST, &[&handle.to_le_bytes(), &1u16.to_le_bytes()])
            }
        })
    }

    /// A PDU from the device: an answer to our request, a notification
    /// (an input report, into `reports`'s input), or a request of its own
    /// (whose answer is returned).
    pub fn receive(&mut self, pdu: &[u8], now_us: u64, input: &mut Vec<crate::usb::class::InputEvent>) -> Option<Vec<u8>> {
        let (&opcode, rest) = pdu.split_first()?;
        match opcode {
            NOTIFICATION | INDICATION => {
                let handle = u16_at(rest, 0)?;
                self.notification(handle, &rest[2..], now_us, input);
                (opcode == INDICATION).then(|| alloc::vec![CONFIRMATION])
            }
            MTU_REQUEST => {
                if let Some(theirs) = u16_at(rest, 0) {
                    self.mtu = theirs.clamp(23, MTU);
                }
                Some(self::pdu(MTU_RESPONSE, &[&MTU.to_le_bytes()]))
            }
            // Requests: we have no attributes.
            FIND_INFORMATION_REQUEST | READ_BY_TYPE_REQUEST | READ_BY_GROUP_TYPE_REQUEST | 0x06 => {
                Some(self::pdu(ERROR, &[&[opcode], &rest.get(..2).unwrap_or(&[0, 0]), &[ATTRIBUTE_NOT_FOUND]]))
            }
            READ_REQUEST | READ_BLOB_REQUEST | WRITE_REQUEST => Some(self::pdu(ERROR, &[&[opcode], &rest.get(..2).unwrap_or(&[0, 0]), &[INVALID_HANDLE]])),
            // Commands go unanswered; other requests are not supported.
            op if op & 0x40 != 0 => None,
            CONFIRMATION => None,
            op if op & 1 == 0 && !matches!(op, MTU_RESPONSE | FIND_INFORMATION_RESPONSE | READ_BY_TYPE_RESPONSE | READ_RESPONSE | READ_BLOB_RESPONSE | READ_BY_GROUP_TYPE_RESPONSE | WRITE_RESPONSE) => {
                Some(self::pdu(ERROR, &[&[op], &[0, 0], &[REQUEST_NOT_SUPPORTED]]))
            }
            _ => {
                let step = self.waiting.take()?;
                self.answer(step, opcode, rest);
                None
            }
        }
    }

    fn answer(&mut self, step: Step, opcode: u8, p: &[u8]) {
        let error = opcode == ERROR;
        match step {
            Step::Mtu => {
                if let (MTU_RESPONSE, Some(theirs)) = (opcode, u16_at(p, 0)) {
                    self.mtu = theirs.clamp(23, MTU);
                }
            }
            Step::Services { .. } => {
                let mut last = 0xFFFF;
                if opcode == READ_BY_GROUP_TYPE_RESPONSE && !p.is_empty() {
                    let length = p[0] as usize;
                    for entry in p[1..].chunks_exact(length.max(4)) {
                        let (start, end) = (u16_at(entry, 0).unwrap_or(0), u16_at(entry, 2).unwrap_or(0xFFFF));
                        last = end;
                        if length == 6 && u16_at(entry, 4) == Some(HID_SERVICE) && self.service.is_none() {
                            self.service = Some((start, end));
                        }
                    }
                }
                if !error && last < 0xFFFF {
                    self.steps.push_front(Step::Services { from: last + 1 });
                } else if let Some((start, _)) = self.service {
                    self.steps.push_front(Step::Characteristics { from: start });
                } else {
                    self.phase = Phase::Failed;
                }
            }
            Step::Characteristics { .. } => {
                let (_, end) = self.service.unwrap_or((0, 0));
                let mut last = end;
                if opcode == READ_BY_TYPE_RESPONSE && !p.is_empty() {
                    let length = p[0] as usize;
                    for entry in p[1..].chunks_exact(length.max(7)) {
                        let declaration = u16_at(entry, 0).unwrap_or(end);
                        last = declaration;
                        // The previous characteristic ends before this one.
                        if let Some(previous) = self.characteristics.last_mut() {
                            previous.end = declaration - 1;
                        }
                        let uuid = if length == 7 { u16_at(entry, 5).unwrap_or(0) } else { 0 };
                        self.characteristics.push(Characteristic {
                            uuid,
                            properties: entry[2],
                            value: u16_at(entry, 3).unwrap_or(0),
                            end,
                            configuration: None,
                            reference: None,
                            report: None,
                        });
                    }
                }
                if !error && last < end && opcode == READ_BY_TYPE_RESPONSE {
                    self.steps.push_front(Step::Characteristics { from: last + 1 });
                } else {
                    self.plan();
                }
            }
            Step::Descriptors { index, .. } => {
                let mut last = None;
                if opcode == FIND_INFORMATION_RESPONSE && p.first() == Some(&1) {
                    for entry in p[1..].chunks_exact(4) {
                        let (handle, uuid) = (u16_at(entry, 0).unwrap_or(0), u16_at(entry, 2).unwrap_or(0));
                        last = Some(handle);
                        let c = &mut self.characteristics[index];
                        match uuid {
                            CLIENT_CONFIGURATION => c.configuration = Some(handle),
                            REPORT_REFERENCE => c.reference = Some(handle),
                            _ => {}
                        }
                    }
                }
                if let Some(last) = last.filter(|&l| l < self.characteristics[index].end) {
                    self.steps.push_front(Step::Descriptors { index, from: last + 1 });
                }
            }
            Step::ReadMap => {
                if matches!(opcode, READ_RESPONSE | READ_BLOB_RESPONSE) {
                    self.map.extend_from_slice(p);
                    // A full answer: there may be more.
                    if p.len() == self.mtu as usize - 1 && self.map.len() < 4096 {
                        self.steps.push_front(Step::ReadMap);
                    }
                }
            }
            Step::ReadReference { index } => {
                if opcode == READ_RESPONSE && p.len() >= 2 {
                    self.characteristics[index].report = Some((p[0], p[1]));
                }
            }
            Step::BootMode => {}
            Step::Subscribe { .. } => {}
        }
        if self.steps.is_empty() && self.waiting.is_none() && self.phase == Phase::Discovering {
            self.finish();
        }
    }

    /// The characteristics are known: their descriptors, the report map
    /// and the report references next.
    fn plan(&mut self) {
        let wanted = |c: &Characteristic| matches!(c.uuid, REPORT | BOOT_KEYBOARD_INPUT | BOOT_MOUSE_INPUT) && c.properties & NOTIFY != 0;
        for (index, c) in self.characteristics.iter().enumerate() {
            if wanted(c) && c.value < c.end {
                self.steps.push_back(Step::Descriptors { index, from: c.value + 1 });
            }
        }
        if self.characteristics.iter().any(|c| c.uuid == REPORT_MAP) {
            self.steps.push_back(Step::ReadMap);
        }
        // (Report references are read once the descriptors are found:
        // `finish` plans them.)
        if self.steps.is_empty() {
            self.finish();
        }
    }

    /// What was found decides how reports come: as the report map says,
    /// or in the boot protocol.
    fn finish(&mut self) {
        // Report references not read yet.
        let unread: Vec<usize> = self
            .characteristics
            .iter()
            .enumerate()
            .filter(|(_, c)| c.uuid == REPORT && c.reference.is_some() && c.report.is_none())
            .map(|(i, _)| i)
            .collect();
        if !unread.is_empty() && !self.characteristics.iter().any(|c| c.report == Some((0xFF, 0xFF))) {
            for index in unread {
                // (Marked so they are asked once.)
                self.characteristics[index].report = Some((0xFF, 0xFF));
                self.steps.push_back(Step::ReadReference { index });
            }
            return;
        }
        let from_map = Reports::from_descriptor(&self.map);
        let inputs: Vec<usize> = self
            .characteristics
            .iter()
            .enumerate()
            .filter(|(_, c)| c.uuid == REPORT && matches!(c.report, Some((_, 1))) && c.configuration.is_some())
            .map(|(i, _)| i)
            .collect();
        let boots: Vec<usize> = self
            .characteristics
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.uuid, BOOT_KEYBOARD_INPUT | BOOT_MOUSE_INPUT) && c.configuration.is_some())
            .map(|(i, _)| i)
            .collect();
        match from_map {
            Some(reports) if !inputs.is_empty() => {
                self.reports = Some(reports);
                self.steps.extend(inputs.into_iter().map(|index| Step::Subscribe { index }));
            }
            _ if !boots.is_empty() && self.characteristics.iter().any(|c| c.uuid == PROTOCOL_MODE) => {
                self.reports = Some(Reports::boot());
                self.steps.push_back(Step::BootMode);
                self.steps.extend(boots.into_iter().map(|index| Step::Subscribe { index }));
            }
            _ => {
                self.phase = Phase::Failed;
                return;
            }
        }
        self.phase = Phase::Ready;
    }

    /// A notification: an input report.
    fn notification(&mut self, handle: u16, value: &[u8], now_us: u64, input: &mut Vec<crate::usb::class::InputEvent>) {
        let Some(c) = self.characteristics.iter().find(|c| c.value == handle) else { return };
        let Some(reports) = self.reports.as_mut() else { return };
        let id = match (c.uuid, reports.is_boot()) {
            (BOOT_KEYBOARD_INPUT, true) => BOOT_KEYBOARD,
            (BOOT_MOUSE_INPUT, true) => BOOT_MOUSE,
            (REPORT, false) => match c.report {
                Some((id, 1)) => id,
                _ => return,
            },
            _ => return,
        };
        if reports.numbered() || reports.is_boot() {
            let mut report = Vec::with_capacity(1 + value.len());
            report.push(id);
            report.extend_from_slice(value);
            reports.input(&report, now_us, input);
        } else {
            reports.input(value, now_us, input);
        }
    }

    /// Whether every request is answered (the device is subscribed to).
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.waiting.is_none() && self.steps.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::class::InputEvent::Scan;
    use alloc::vec;

    /// A keyboard's report map: one input report, ID 1, boot layout.
    const MAP: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81,
        0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
    ];

    /// Run `client` against a pretend keyboard (HID service at 0x10-0x1F)
    /// until it has nothing more to ask; the requests it made.
    fn discover(client: &mut Client, map: &[u8], boot_only: bool) -> Vec<Vec<u8>> {
        let mut asked = vec![];
        let mut out = vec![];
        while let Some(request) = client.next() {
            asked.push(request.clone());
            let handle = u16_at(&request, 1).unwrap_or(0);
            let answer: Vec<u8> = match request[0] {
                MTU_REQUEST => vec![MTU_RESPONSE, 0x20, 0],
                READ_BY_GROUP_TYPE_REQUEST if handle == 1 => vec![READ_BY_GROUP_TYPE_RESPONSE, 6, 1, 0, 9, 0, 0x00, 0x18, 0x10, 0, 0x1F, 0, 0x12, 0x18],
                READ_BY_GROUP_TYPE_REQUEST => vec![ERROR, READ_BY_GROUP_TYPE_REQUEST, 0x20, 0, ATTRIBUTE_NOT_FOUND],
                READ_BY_TYPE_REQUEST if handle == 0x10 => {
                    // Protocol mode 0x12, report map 0x14, report 0x16
                    // (notify), boot keyboard input 0x1A (notify).
                    let mut r = vec![READ_BY_TYPE_RESPONSE, 7];
                    r.extend_from_slice(&[0x11, 0, 0x06, 0x12, 0, 0x4E, 0x2A]);
                    r.extend_from_slice(&[0x13, 0, 0x02, 0x14, 0, 0x4B, 0x2A]);
                    r.extend_from_slice(&[0x15, 0, 0x12, 0x16, 0, 0x4D, 0x2A]);
                    if boot_only {
                        r.truncate(2 + 14);
                    }
                    r.extend_from_slice(&[0x19, 0, 0x12, 0x1A, 0, 0x22, 0x2A]);
                    r
                }
                READ_BY_TYPE_REQUEST => vec![ERROR, READ_BY_TYPE_REQUEST, 0x1B, 0, ATTRIBUTE_NOT_FOUND],
                FIND_INFORMATION_REQUEST if handle == 0x17 => vec![FIND_INFORMATION_RESPONSE, 1, 0x17, 0, 0x02, 0x29, 0x18, 0, 0x08, 0x29],
                FIND_INFORMATION_REQUEST if handle == 0x1B => vec![FIND_INFORMATION_RESPONSE, 1, 0x1B, 0, 0x02, 0x29],
                FIND_INFORMATION_REQUEST => vec![ERROR, FIND_INFORMATION_REQUEST, request[1], request[2], ATTRIBUTE_NOT_FOUND],
                READ_REQUEST if handle == 0x14 => [&[READ_RESPONSE][..], &map[..map.len().min(0x1F)]].concat(),
                READ_BLOB_REQUEST if handle == 0x14 => {
                    let offset = u16_at(&request, 3).unwrap() as usize;
                    [&[READ_BLOB_RESPONSE][..], &map[offset.min(map.len())..map.len().min(offset + 0x1F)]].concat()
                }
                READ_REQUEST if handle == 0x18 => vec![READ_RESPONSE, 1, 1],
                WRITE_REQUEST => vec![WRITE_RESPONSE],
                WRITE_COMMAND => continue,
                _ => panic!("unexpected request {request:02x?}"),
            };
            assert_eq!(client.receive(&answer, 0, &mut out), None);
        }
        asked
    }

    #[test]
    fn a_keyboard_is_found_and_subscribed_to_as_its_report_map_says() {
        let mut client = Client::new();
        let asked = discover(&mut client, MAP, false);
        assert_eq!(client.mtu, 0x20);
        assert_eq!(client.phase, Phase::Ready);
        // The report map took a read and a blob read (longer than the MTU).
        assert!(asked.iter().any(|r| r[0] == READ_BLOB_REQUEST));
        let report = client.characteristics.iter().find(|c| c.uuid == REPORT).unwrap();
        assert_eq!((report.configuration, report.report), (Some(0x17), Some((1, 1))));
        // Subscribed to the report's notifications.
        assert_eq!(asked.last().unwrap(), &vec![WRITE_REQUEST, 0x17, 0, 1, 0]);
        assert!(client.idle());
        // A notification of report 0x16 is keyboard input.
        let mut out = vec![];
        assert_eq!(client.receive(&[NOTIFICATION, 0x16, 0, 0, 0, 0x04, 0, 0, 0, 0, 0], 0, &mut out), None);
        assert_eq!(out, [Scan(0x1E)]);
    }

    #[test]
    fn without_a_usable_report_map_the_boot_protocol_is_used() {
        let mut client = Client::new();
        let asked = discover(&mut client, &[0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0xC0], true);
        assert_eq!(client.phase, Phase::Ready);
        // Boot mode written (no answer), then the boot input subscribed to.
        assert!(asked.contains(&vec![WRITE_COMMAND, 0x12, 0, 0]));
        assert_eq!(asked.last().unwrap(), &vec![WRITE_REQUEST, 0x1B, 0, 1, 0]);
        let mut out = vec![];
        client.receive(&[NOTIFICATION, 0x1A, 0, 0x02, 0, 0x04, 0, 0, 0, 0, 0], 0, &mut out);
        assert_eq!(out, [Scan(0x2A), Scan(0x1E)]);
    }

    #[test]
    fn a_device_without_a_hid_service_fails() {
        let mut client = Client::new();
        let mut out = vec![];
        client.next();
        client.receive(&[MTU_RESPONSE, 23, 0], 0, &mut out);
        client.next();
        client.receive(&[ERROR, READ_BY_GROUP_TYPE_REQUEST, 1, 0, ATTRIBUTE_NOT_FOUND], 0, &mut out);
        assert_eq!(client.phase, Phase::Failed);
        assert_eq!(client.next(), None);
    }

    #[test]
    fn requests_from_the_device_are_answered() {
        let mut client = Client::new();
        let mut out = vec![];
        assert_eq!(client.receive(&[MTU_REQUEST, 0x00, 0x02], 0, &mut out), Some(vec![MTU_RESPONSE, MTU as u8, 0]));
        assert_eq!(client.mtu, MTU);
        assert_eq!(client.receive(&[READ_BY_GROUP_TYPE_REQUEST, 1, 0, 0xFF, 0xFF, 0x00, 0x28], 0, &mut out), Some(vec![ERROR, READ_BY_GROUP_TYPE_REQUEST, 1, 0, ATTRIBUTE_NOT_FOUND]));
        assert_eq!(client.receive(&[READ_REQUEST, 3, 0], 0, &mut out), Some(vec![ERROR, READ_REQUEST, 3, 0, INVALID_HANDLE]));
        assert_eq!(client.receive(&[WRITE_COMMAND, 3, 0, 1], 0, &mut out), None);
        assert_eq!(client.receive(&[INDICATION, 3, 0, 1], 0, &mut out), Some(vec![CONFIRMATION]));
    }
}
