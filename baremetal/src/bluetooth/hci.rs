//! The Host Controller Interface: the commands the host sends the
//! adapter, the events it answers with, and how both travel over USB
//! (commands as control requests, events on the interrupt endpoint, ACL
//! data on the bulk ones; a packet may come in several transfers). Pure:
//! tested with hand-built packets.

use alloc::string::String;
use alloc::vec::Vec;

use super::Address;

// ── Commands ──

/// An opcode from its group (OGF) and command (OCF).
pub const fn opcode(ogf: u16, ocf: u16) -> u16 {
    ogf << 10 | ocf
}

// Link control.
pub const INQUIRY: u16 = opcode(1, 0x01);
pub const INQUIRY_CANCEL: u16 = opcode(1, 0x02);
pub const CREATE_CONNECTION: u16 = opcode(1, 0x05);
pub const DISCONNECT: u16 = opcode(1, 0x06);
pub const ACCEPT_CONNECTION: u16 = opcode(1, 0x09);
pub const REJECT_CONNECTION: u16 = opcode(1, 0x0A);
pub const LINK_KEY_REPLY: u16 = opcode(1, 0x0B);
pub const LINK_KEY_NEGATIVE_REPLY: u16 = opcode(1, 0x0C);
pub const PIN_CODE_REPLY: u16 = opcode(1, 0x0D);
pub const PIN_CODE_NEGATIVE_REPLY: u16 = opcode(1, 0x0E);
pub const AUTHENTICATION_REQUESTED: u16 = opcode(1, 0x11);
pub const SET_CONNECTION_ENCRYPTION: u16 = opcode(1, 0x13);
pub const REMOTE_NAME_REQUEST: u16 = opcode(1, 0x19);
pub const IO_CAPABILITY_REPLY: u16 = opcode(1, 0x2B);
pub const USER_CONFIRMATION_REPLY: u16 = opcode(1, 0x2C);
pub const USER_CONFIRMATION_NEGATIVE_REPLY: u16 = opcode(1, 0x2D);
pub const USER_PASSKEY_NEGATIVE_REPLY: u16 = opcode(1, 0x2F);
pub const IO_CAPABILITY_NEGATIVE_REPLY: u16 = opcode(1, 0x34);
// Controller and baseband.
pub const SET_EVENT_MASK: u16 = opcode(3, 0x01);
pub const RESET: u16 = opcode(3, 0x03);
pub const WRITE_LOCAL_NAME: u16 = opcode(3, 0x13);
pub const WRITE_SCAN_ENABLE: u16 = opcode(3, 0x1A);
pub const WRITE_CLASS_OF_DEVICE: u16 = opcode(3, 0x24);
pub const WRITE_INQUIRY_MODE: u16 = opcode(3, 0x45);
pub const WRITE_SIMPLE_PAIRING_MODE: u16 = opcode(3, 0x56);
pub const WRITE_LE_HOST_SUPPORTED: u16 = opcode(3, 0x6D);
// Informational.
pub const READ_LOCAL_VERSION: u16 = opcode(4, 0x01);
pub const READ_BUFFER_SIZE: u16 = opcode(4, 0x05);
pub const READ_BD_ADDR: u16 = opcode(4, 0x09);
// LE.
pub const LE_SET_EVENT_MASK: u16 = opcode(8, 0x01);
pub const LE_READ_BUFFER_SIZE: u16 = opcode(8, 0x02);
pub const LE_SET_SCAN_PARAMETERS: u16 = opcode(8, 0x0B);
pub const LE_SET_SCAN_ENABLE: u16 = opcode(8, 0x0C);
pub const LE_CREATE_CONNECTION: u16 = opcode(8, 0x0D);
pub const LE_CREATE_CONNECTION_CANCEL: u16 = opcode(8, 0x0E);
pub const LE_ENABLE_ENCRYPTION: u16 = opcode(8, 0x19);
pub const LE_LTK_NEGATIVE_REPLY: u16 = opcode(8, 0x1B);
pub const LE_READ_LOCAL_P256_KEY: u16 = opcode(8, 0x25);
pub const LE_GENERATE_DHKEY: u16 = opcode(8, 0x26);

/// A command packet (as sent in a control request): opcode, length,
/// parameters.
pub fn command(opcode: u16, parameters: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(3 + parameters.len());
    packet.extend_from_slice(&opcode.to_le_bytes());
    packet.push(parameters.len() as u8);
    packet.extend_from_slice(parameters);
    packet
}

/// The general inquiry access code.
const GIAC: [u8; 3] = [0x33, 0x8B, 0x9E];

/// Look for classic devices for `length` x 1.28 s.
pub fn inquiry(length: u8) -> Vec<u8> {
    command(INQUIRY, &[GIAC[0], GIAC[1], GIAC[2], length, 0])
}

/// Connect to a classic device (`page_scan_mode` and `clock_offset` from
/// its inquiry answer, if any).
pub fn create_connection(address: Address, page_scan_mode: u8, clock_offset: u16) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&address.0);
    // DM1, DH1, DM3, DH3, DM5, DH5.
    p.extend_from_slice(&0xCC18u16.to_le_bytes());
    p.push(page_scan_mode);
    p.push(0);
    p.extend_from_slice(&(clock_offset | if clock_offset != 0 { 0x8000 } else { 0 }).to_le_bytes());
    // Role switch allowed.
    p.push(1);
    command(CREATE_CONNECTION, &p)
}

pub fn disconnect(handle: u16, reason: u8) -> Vec<u8> {
    let h = handle.to_le_bytes();
    command(DISCONNECT, &[h[0], h[1], reason])
}

/// Take a classic device's connection, as the central.
pub fn accept_connection(address: Address) -> Vec<u8> {
    let mut p = address.0.to_vec();
    p.push(0);
    command(ACCEPT_CONNECTION, &p)
}

pub fn reject_connection(address: Address, reason: u8) -> Vec<u8> {
    let mut p = address.0.to_vec();
    p.push(reason);
    command(REJECT_CONNECTION, &p)
}

pub fn link_key_reply(address: Address, key: &[u8; 16]) -> Vec<u8> {
    let mut p = address.0.to_vec();
    p.extend_from_slice(key);
    command(LINK_KEY_REPLY, &p)
}

/// A command whose only parameter is an address.
pub fn with_address(opcode: u16, address: Address) -> Vec<u8> {
    command(opcode, &address.0)
}

/// A legacy PIN (up to 16 bytes).
pub fn pin_code_reply(address: Address, pin: &[u8]) -> Vec<u8> {
    let mut p = address.0.to_vec();
    let pin = &pin[..pin.len().min(16)];
    p.push(pin.len() as u8);
    let mut padded = [0u8; 16];
    padded[..pin.len()].copy_from_slice(pin);
    p.extend_from_slice(&padded);
    command(PIN_CODE_REPLY, &p)
}

/// A command whose only parameter is a connection handle.
pub fn with_handle(opcode: u16, handle: u16) -> Vec<u8> {
    command(opcode, &handle.to_le_bytes())
}

pub fn set_connection_encryption(handle: u16, on: bool) -> Vec<u8> {
    let h = handle.to_le_bytes();
    command(SET_CONNECTION_ENCRYPTION, &[h[0], h[1], on as u8])
}

pub fn remote_name_request(address: Address, page_scan_mode: u8, clock_offset: u16) -> Vec<u8> {
    let mut p = address.0.to_vec();
    p.push(page_scan_mode);
    p.push(0);
    p.extend_from_slice(&(clock_offset | if clock_offset != 0 { 0x8000 } else { 0 }).to_le_bytes());
    command(REMOTE_NAME_REQUEST, &p)
}

/// IO capabilities.
pub const DISPLAY_ONLY: u8 = 0;
pub const DISPLAY_YES_NO: u8 = 1;
pub const KEYBOARD_ONLY: u8 = 2;
pub const NO_INPUT_NO_OUTPUT: u8 = 3;

/// Secure Simple Pairing: what this host can do (shows a number and asks
/// yes or no), bonding with protection against a man in the middle.
pub fn io_capability_reply(address: Address) -> Vec<u8> {
    let mut p = address.0.to_vec();
    // IO capability, no out-of-band data, general bonding with MITM.
    p.extend_from_slice(&[DISPLAY_YES_NO, 0, 0x05]);
    command(IO_CAPABILITY_REPLY, &p)
}

pub fn set_event_mask(mask: u64) -> Vec<u8> {
    command(SET_EVENT_MASK, &mask.to_le_bytes())
}

pub fn le_set_event_mask(mask: u64) -> Vec<u8> {
    command(LE_SET_EVENT_MASK, &mask.to_le_bytes())
}

/// The name others see (up to 248 bytes, NUL-padded).
pub fn write_local_name(name: &str) -> Vec<u8> {
    let mut p = [0u8; 248];
    let n = name.len().min(247);
    p[..n].copy_from_slice(&name.as_bytes()[..n]);
    command(WRITE_LOCAL_NAME, &p)
}

/// Inquiry scan (others find us) and page scan (others connect: paired
/// classic devices coming back).
pub fn write_scan_enable(inquiry: bool, page: bool) -> Vec<u8> {
    command(WRITE_SCAN_ENABLE, &[inquiry as u8 | (page as u8) << 1])
}

pub fn write_class_of_device(class: u32) -> Vec<u8> {
    let c = class.to_le_bytes();
    command(WRITE_CLASS_OF_DEVICE, &c[..3])
}

/// Scan for LE devices: actively (asking for their names) or not, every
/// `interval` x 0.625 ms for `window` of it.
pub fn le_set_scan_parameters(active: bool, interval: u16, window: u16) -> Vec<u8> {
    let mut p = vec_of(active as u8);
    p.extend_from_slice(&interval.to_le_bytes());
    p.extend_from_slice(&window.to_le_bytes());
    // Own address public, accept all advertisements.
    p.extend_from_slice(&[0, 0]);
    command(LE_SET_SCAN_PARAMETERS, &p)
}

fn vec_of(byte: u8) -> Vec<u8> {
    let mut v = Vec::new();
    v.push(byte);
    v
}

pub fn le_set_scan_enable(on: bool) -> Vec<u8> {
    // Duplicates filtered.
    command(LE_SET_SCAN_ENABLE, &[on as u8, 1])
}

/// Connect to an LE device (address type 0 public, 1 random).
pub fn le_create_connection(address_type: u8, address: Address) -> Vec<u8> {
    let mut p = Vec::new();
    // Scan interval and window (60 ms, 30 ms), the peer's address.
    p.extend_from_slice(&0x0060u16.to_le_bytes());
    p.extend_from_slice(&0x0030u16.to_le_bytes());
    p.push(0);
    p.push(address_type);
    p.extend_from_slice(&address.0);
    // Own address public; connection interval 7.5-15 ms (what HID asks),
    // no latency, a 2 s supervision timeout, any event length.
    p.push(0);
    p.extend_from_slice(&0x0006u16.to_le_bytes());
    p.extend_from_slice(&0x000Cu16.to_le_bytes());
    p.extend_from_slice(&0u16.to_le_bytes());
    p.extend_from_slice(&200u16.to_le_bytes());
    p.extend_from_slice(&0u16.to_le_bytes());
    p.extend_from_slice(&0u16.to_le_bytes());
    command(LE_CREATE_CONNECTION, &p)
}

/// Encrypt an LE link with `ltk` (`rand`, `ediv`: zero for a key from
/// LE Secure Connections).
pub fn le_enable_encryption(handle: u16, rand: u64, ediv: u16, ltk: &[u8; 16]) -> Vec<u8> {
    let mut p = handle.to_le_bytes().to_vec();
    p.extend_from_slice(&rand.to_le_bytes());
    p.extend_from_slice(&ediv.to_le_bytes());
    p.extend_from_slice(ltk);
    command(LE_ENABLE_ENCRYPTION, &p)
}

/// Generate the Diffie-Hellman key with the peer's public key (X then
/// Y, each little-endian).
pub fn le_generate_dhkey(peer: &[u8; 64]) -> Vec<u8> {
    command(LE_GENERATE_DHKEY, peer)
}

// ── Events ──

/// A classic device that answered an inquiry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InquiryAnswer {
    pub address: Address,
    pub page_scan_mode: u8,
    pub class: u32,
    pub clock_offset: u16,
    pub rssi: Option<i8>,
    /// Extended inquiry response data (name, ...).
    pub eir: Vec<u8>,
}

/// An LE advertisement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Advertisement {
    /// Connectable undirected 0, directed 1, scannable 2, not connectable
    /// 3, a scan response 4.
    pub kind: u8,
    pub address_type: u8,
    pub address: Address,
    pub data: Vec<u8>,
    pub rssi: i8,
}

/// An event from the adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    InquiryComplete { status: u8 },
    Inquiry(Vec<InquiryAnswer>),
    ConnectionComplete { status: u8, handle: u16, address: Address, link_type: u8, encrypted: bool },
    ConnectionRequest { address: Address, class: u32, link_type: u8 },
    DisconnectionComplete { status: u8, handle: u16, reason: u8 },
    AuthenticationComplete { status: u8, handle: u16 },
    RemoteName { status: u8, address: Address, name: String },
    EncryptionChange { status: u8, handle: u16, on: bool },
    CommandComplete { opcode: u16, status: u8, data: Vec<u8> },
    CommandStatus { status: u8, opcode: u16 },
    HardwareError(u8),
    /// (handle, packets) the adapter is done with.
    CompletedPackets(Vec<(u16, u16)>),
    PinCodeRequest(Address),
    LinkKeyRequest(Address),
    LinkKeyNotification { address: Address, key: [u8; 16], key_type: u8 },
    IoCapabilityRequest(Address),
    IoCapabilityResponse { address: Address, capability: u8, authentication: u8 },
    UserConfirmationRequest { address: Address, passkey: u32 },
    UserPasskeyRequest(Address),
    UserPasskeyNotification { address: Address, passkey: u32 },
    SimplePairingComplete { status: u8, address: Address },
    LeConnectionComplete { status: u8, handle: u16, central: bool, address_type: u8, address: Address },
    LeAdvertising(Vec<Advertisement>),
    LeLongTermKeyRequest { handle: u16, rand: u64, ediv: u16 },
    LeLocalP256Key { status: u8, key: [u8; 64] },
    LeDhKey { status: u8, key: [u8; 32] },
    /// The vendor's own (firmware loading).
    Vendor(Vec<u8>),
    Other { code: u8, data: Vec<u8> },
}

fn address(bytes: &[u8]) -> Option<Address> {
    Some(Address(bytes.get(..6)?.try_into().ok()?))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u24_at(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 3)?;
    Some(b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

impl Event {
    /// An event packet (code, length, parameters); None if it is cut short.
    pub fn decode(packet: &[u8]) -> Option<Self> {
        let (&code, rest) = packet.split_first()?;
        let (&length, rest) = rest.split_first()?;
        let p = rest.get(..length as usize)?;
        let byte = |at: usize| p.get(at).copied();
        Some(match code {
            0x01 => Self::InquiryComplete { status: byte(0)? },
            0x02 | 0x22 => {
                // Inquiry result (with RSSI): fields grouped by kind.
                let n = byte(0)? as usize;
                let with_rssi = code == 0x22;
                let mut answers = Vec::new();
                let stride_reserved = if with_rssi { 1 } else { 2 };
                let base = 1;
                let address_at = base;
                let mode_at = address_at + 6 * n;
                let class_at = mode_at + n * (1 + stride_reserved);
                let offset_at = class_at + 3 * n;
                let rssi_at = offset_at + 2 * n;
                for i in 0..n {
                    answers.push(InquiryAnswer {
                        address: address(p.get(address_at + 6 * i..)?)?,
                        page_scan_mode: byte(mode_at + i)?,
                        class: u24_at(p, class_at + 3 * i)?,
                        clock_offset: u16_at(p, offset_at + 2 * i)?,
                        rssi: if with_rssi { Some(byte(rssi_at + i)? as i8) } else { None },
                        eir: Vec::new(),
                    });
                }
                Self::Inquiry(answers)
            }
            0x2F => Self::Inquiry(alloc::vec![InquiryAnswer {
                address: address(p.get(1..)?)?,
                page_scan_mode: byte(7)?,
                class: u24_at(p, 9)?,
                clock_offset: u16_at(p, 12)?,
                rssi: Some(byte(14)? as i8),
                eir: p.get(15..).unwrap_or(&[]).to_vec(),
            }]),
            0x03 => Self::ConnectionComplete {
                status: byte(0)?,
                handle: u16_at(p, 1)? & 0x0FFF,
                address: address(p.get(3..)?)?,
                link_type: byte(9)?,
                encrypted: byte(10)? != 0,
            },
            0x04 => Self::ConnectionRequest { address: address(p)?, class: u24_at(p, 6)?, link_type: byte(9)? },
            0x05 => Self::DisconnectionComplete { status: byte(0)?, handle: u16_at(p, 1)? & 0x0FFF, reason: byte(3)? },
            0x06 => Self::AuthenticationComplete { status: byte(0)?, handle: u16_at(p, 1)? & 0x0FFF },
            0x07 => {
                let name = p.get(7..).unwrap_or(&[]);
                let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
                Self::RemoteName { status: byte(0)?, address: address(p.get(1..)?)?, name: String::from_utf8_lossy(&name[..end]).into_owned() }
            }
            0x08 => Self::EncryptionChange { status: byte(0)?, handle: u16_at(p, 1)? & 0x0FFF, on: byte(3)? != 0 },
            0x0E => Self::CommandComplete { opcode: u16_at(p, 1)?, status: byte(3).unwrap_or(0), data: p.get(3..).unwrap_or(&[]).to_vec() },
            0x0F => Self::CommandStatus { status: byte(0)?, opcode: u16_at(p, 2)? },
            0x10 => Self::HardwareError(byte(0)?),
            0x13 => {
                let n = byte(0)? as usize;
                let mut done = Vec::new();
                for i in 0..n {
                    done.push((u16_at(p, 1 + 4 * i)? & 0x0FFF, u16_at(p, 3 + 4 * i)?));
                }
                Self::CompletedPackets(done)
            }
            0x16 => Self::PinCodeRequest(address(p)?),
            0x17 => Self::LinkKeyRequest(address(p)?),
            0x18 => Self::LinkKeyNotification { address: address(p)?, key: p.get(6..22)?.try_into().ok()?, key_type: byte(22)? },
            0x31 => Self::IoCapabilityRequest(address(p)?),
            0x32 => Self::IoCapabilityResponse { address: address(p)?, capability: byte(6)?, authentication: byte(8)? },
            0x33 => Self::UserConfirmationRequest { address: address(p)?, passkey: u32_at(p, 6)? },
            0x34 => Self::UserPasskeyRequest(address(p)?),
            0x36 => Self::SimplePairingComplete { status: byte(0)?, address: address(p.get(1..)?)? },
            0x3B => Self::UserPasskeyNotification { address: address(p)?, passkey: u32_at(p, 6)? },
            0x3E => Self::decode_le(p)?,
            0xFF => Self::Vendor(p.to_vec()),
            code => Self::Other { code, data: p.to_vec() },
        })
    }

    fn decode_le(p: &[u8]) -> Option<Self> {
        let byte = |at: usize| p.get(at).copied();
        Some(match byte(0)? {
            // Connection complete, and the enhanced one (with resolvable
            // addresses in between).
            0x01 | 0x0A => Self::LeConnectionComplete {
                status: byte(1)?,
                handle: u16_at(p, 2)? & 0x0FFF,
                central: byte(4)? == 0,
                address_type: byte(5)?,
                address: address(p.get(6..)?)?,
            },
            0x02 => {
                let n = byte(1)? as usize;
                let mut reports = Vec::new();
                let mut at = 2;
                for _ in 0..n {
                    let kind = byte(at)?;
                    let address_type = byte(at + 1)?;
                    let address = address(p.get(at + 2..)?)?;
                    let length = byte(at + 8)? as usize;
                    let data = p.get(at + 9..at + 9 + length)?.to_vec();
                    let rssi = byte(at + 9 + length)? as i8;
                    at += 10 + length;
                    reports.push(Advertisement { kind, address_type, address, data, rssi });
                }
                Self::LeAdvertising(reports)
            }
            0x05 => Self::LeLongTermKeyRequest {
                handle: u16_at(p, 1)? & 0x0FFF,
                rand: u64::from_le_bytes(p.get(3..11)?.try_into().ok()?),
                ediv: u16_at(p, 11)?,
            },
            0x08 => Self::LeLocalP256Key { status: byte(1)?, key: p.get(2..66)?.try_into().ok()? },
            0x09 => Self::LeDhKey { status: byte(1)?, key: p.get(2..34)?.try_into().ok()? },
            _ => Self::Other { code: 0x3E, data: p.to_vec() },
        })
    }
}

// ── Advertising and extended inquiry response data ──

/// The (type, value) fields of advertising or EIR data.
pub fn fields(data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 0;
    core::iter::from_fn(move || {
        let length = *data.get(at)? as usize;
        if length == 0 {
            return None;
        }
        let field = data.get(at + 1..at + 1 + length)?;
        at += 1 + length;
        Some((field[0], &field[1..]))
    })
}

/// The device's name in advertising or EIR data (complete, or short).
pub fn name(data: &[u8]) -> Option<String> {
    let complete = fields(data).find(|(t, _)| *t == 0x09);
    let short = fields(data).find(|(t, _)| *t == 0x08);
    complete.or(short).map(|(_, v)| String::from_utf8_lossy(v).into_owned())
}

/// The LE appearance in advertising data.
pub fn appearance(data: &[u8]) -> Option<u16> {
    fields(data).find(|(t, v)| *t == 0x19 && v.len() == 2).map(|(_, v)| u16::from_le_bytes([v[0], v[1]]))
}

/// Whether advertising data lists the HID service (16-bit UUID 0x1812).
pub fn advertises_hid(data: &[u8]) -> bool {
    fields(data).filter(|(t, _)| *t == 0x02 || *t == 0x03).any(|(_, v)| v.chunks_exact(2).any(|u| u == [0x12, 0x18]))
}

// ── Over USB ──

/// Reassembles packets that come in pieces (an event over several
/// interrupt transfers, ACL data over several bulk ones): `header` bytes
/// of header, whose length field is at `length_at` (`wide`: 16 bits).
#[derive(Clone, Debug)]
pub struct Reassembly {
    header: usize,
    length_at: usize,
    wide: bool,
    buffer: Vec<u8>,
}

impl Reassembly {
    /// For events (code, a byte of length).
    pub fn events() -> Self {
        Self { header: 2, length_at: 1, wide: false, buffer: Vec::new() }
    }

    /// For ACL data (handle and flags, 16 bits of length).
    pub fn acl() -> Self {
        Self { header: 4, length_at: 2, wide: true, buffer: Vec::new() }
    }

    /// Take a transfer's data; the packets it completes.
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(data);
        let mut packets = Vec::new();
        loop {
            if self.buffer.len() < self.header {
                break;
            }
            let length = if self.wide {
                u16::from_le_bytes([self.buffer[self.length_at], self.buffer[self.length_at + 1]]) as usize
            } else {
                self.buffer[self.length_at] as usize
            };
            let total = self.header + length;
            if self.buffer.len() < total {
                break;
            }
            let rest = self.buffer.split_off(total);
            packets.push(core::mem::replace(&mut self.buffer, rest));
        }
        packets
    }

    /// Drop a packet cut short (the device went, or reset).
    pub fn clear(&mut self) {
        self.buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_opcode_length_parameters() {
        assert_eq!(command(RESET, &[]), [0x03, 0x0C, 0]);
        assert_eq!(write_scan_enable(false, true), [0x1A, 0x0C, 1, 2]);
        assert_eq!(inquiry(8), [0x01, 0x04, 5, 0x33, 0x8B, 0x9E, 8, 0]);
        assert_eq!(set_connection_encryption(0x0042, true), [0x13, 0x04, 3, 0x42, 0, 1]);
        assert_eq!(le_set_scan_enable(true), [0x0C, 0x20, 2, 1, 1]);
        let name = write_local_name("OTW");
        assert_eq!(name.len(), 3 + 248);
        assert_eq!(&name[..6], [0x13, 0x0C, 248, b'O', b'T', b'W']);
    }

    #[test]
    fn connection_commands_carry_the_address_little_endian() {
        let a = Address([1, 2, 3, 4, 5, 6]);
        let c = create_connection(a, 1, 0x1234);
        assert_eq!(c[..3], [0x05, 0x04, 13]);
        assert_eq!(c[3..9], [1, 2, 3, 4, 5, 6]);
        assert_eq!(c[9..11], [0x18, 0xCC]);
        // A valid clock offset has bit 15 set.
        assert_eq!(c[13..15], [0x34, 0x92]);
        assert_eq!(c[15], 1);
        let pin = pin_code_reply(a, b"1234");
        assert_eq!(pin.len(), 3 + 6 + 1 + 16);
        assert_eq!(pin[9], 4);
        assert_eq!(&pin[10..14], b"1234");
        let le = le_create_connection(1, a);
        assert_eq!(le[..3], [0x0D, 0x20, 25]);
        assert_eq!(le[8], 1);
        assert_eq!(le[9..15], [1, 2, 3, 4, 5, 6]);
        let io = io_capability_reply(a);
        assert_eq!(io[9..], [DISPLAY_YES_NO, 0, 0x05]);
    }

    #[test]
    fn command_complete_gives_status_and_return_parameters() {
        // Read BD_ADDR: status 0, then the address.
        let e = Event::decode(&[0x0E, 10, 1, 0x09, 0x10, 0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66]).unwrap();
        assert_eq!(e, Event::CommandComplete { opcode: READ_BD_ADDR, status: 0, data: alloc::vec![0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66] });
        assert_eq!(Event::decode(&[0x0F, 4, 0x0C, 1, 0x05, 0x04]), Some(Event::CommandStatus { status: 0x0C, opcode: CREATE_CONNECTION }));
        // Cut short.
        assert_eq!(Event::decode(&[0x0E, 10, 1, 0x09]), None);
    }

    #[test]
    fn connection_and_pairing_events_decode() {
        let a = [0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6];
        let mut p = alloc::vec![0x03, 11, 0, 0x01, 0x20];
        p.extend_from_slice(&a);
        p.extend_from_slice(&[1, 0]);
        assert_eq!(Event::decode(&p), Some(Event::ConnectionComplete { status: 0, handle: 1, address: Address(a), link_type: 1, encrypted: false }));
        let mut p = alloc::vec![0x04, 10];
        p.extend_from_slice(&a);
        p.extend_from_slice(&[0x40, 0x05, 0x00, 1]);
        assert_eq!(Event::decode(&p), Some(Event::ConnectionRequest { address: Address(a), class: 0x000540, link_type: 1 }));
        let mut p = alloc::vec![0x33, 10];
        p.extend_from_slice(&a);
        p.extend_from_slice(&123456u32.to_le_bytes());
        assert_eq!(Event::decode(&p), Some(Event::UserConfirmationRequest { address: Address(a), passkey: 123456 }));
        let mut p = alloc::vec![0x18, 23];
        p.extend_from_slice(&a);
        p.extend_from_slice(&[7; 16]);
        p.push(5);
        assert_eq!(Event::decode(&p), Some(Event::LinkKeyNotification { address: Address(a), key: [7; 16], key_type: 5 }));
        assert_eq!(Event::decode(&[0x05, 4, 0, 0x02, 0, 0x13]), Some(Event::DisconnectionComplete { status: 0, handle: 2, reason: 0x13 }));
        assert_eq!(Event::decode(&[0x13, 5, 1, 0x01, 0x00, 2, 0]), Some(Event::CompletedPackets(alloc::vec![(1, 2)])));
    }

    #[test]
    fn inquiry_results_group_their_fields() {
        // Two answers, with RSSI: addresses, page scan modes, reserved,
        // classes, clock offsets, RSSIs.
        let mut p = alloc::vec![0x22, 0, 2];
        p.extend_from_slice(&[1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2]);
        p.extend_from_slice(&[1, 2, 0, 0]);
        p.extend_from_slice(&[0x40, 0x05, 0x00, 0x80, 0x05, 0x00]);
        p.extend_from_slice(&[0x10, 0x00, 0x20, 0x00]);
        p.extend_from_slice(&[0xD0, 0xC0]);
        p[1] = (p.len() - 2) as u8;
        let Some(Event::Inquiry(answers)) = Event::decode(&p) else { panic!() };
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[1].address, Address([2; 6]));
        assert_eq!(answers[1].page_scan_mode, 2);
        assert_eq!(answers[0].class, 0x540);
        assert_eq!(answers[1].clock_offset, 0x20);
        assert_eq!(answers[1].rssi, Some(-64));
    }

    #[test]
    fn extended_inquiry_results_carry_the_name() {
        let mut p = alloc::vec![0x2F, 0, 1, 1, 2, 3, 4, 5, 6, 1, 0, 0x40, 0x05, 0x00, 0x34, 0x12, 0xC8];
        p.extend_from_slice(&[5, 0x09, b'K', b'e', b'y', b's', 0]);
        p[1] = (p.len() - 2) as u8;
        let Some(Event::Inquiry(answers)) = Event::decode(&p) else { panic!() };
        assert_eq!(answers[0].class, 0x540);
        assert_eq!(answers[0].clock_offset, 0x1234);
        assert_eq!(answers[0].rssi, Some(-56));
        assert_eq!(name(&answers[0].eir).as_deref(), Some("Keys"));
    }

    #[test]
    fn le_meta_events_decode() {
        // Connection complete: handle 0x40, central, random address.
        let mut p = alloc::vec![0x3E, 19, 0x01, 0, 0x40, 0, 0, 1, 1, 2, 3, 4, 5, 6, 0x18, 0, 0, 0, 0xC8, 0, 0];
        p[1] = (p.len() - 2) as u8;
        assert_eq!(Event::decode(&p), Some(Event::LeConnectionComplete { status: 0, handle: 0x40, central: true, address_type: 1, address: Address([1, 2, 3, 4, 5, 6]) }));
        // Two advertising reports.
        let mut p = alloc::vec![0x3E, 0, 0x02, 2];
        p.extend_from_slice(&[0, 1, 1, 2, 3, 4, 5, 6, 4, 3, 0x03, 0x12, 0x18, 0xB0]);
        p.extend_from_slice(&[4, 0, 9, 9, 9, 9, 9, 9, 4, 3, 0x09, b'M', b'X', 0xA0]);
        p[1] = (p.len() - 2) as u8;
        let Some(Event::LeAdvertising(reports)) = Event::decode(&p) else { panic!() };
        assert_eq!(reports.len(), 2);
        assert!(advertises_hid(&reports[0].data));
        assert_eq!(reports[0].rssi, -80);
        assert_eq!(reports[1].kind, 4);
        assert_eq!(name(&reports[1].data).as_deref(), Some("MX"));
        // Long term key request.
        let mut p = alloc::vec![0x3E, 13, 0x05, 0x40, 0];
        p.extend_from_slice(&0x0102030405060708u64.to_le_bytes());
        p.extend_from_slice(&0xBEEFu16.to_le_bytes());
        assert_eq!(Event::decode(&p), Some(Event::LeLongTermKeyRequest { handle: 0x40, rand: 0x0102030405060708, ediv: 0xBEEF }));
    }

    #[test]
    fn appearance_from_advertising() {
        assert_eq!(appearance(&[3, 0x19, 0xC1, 0x03, 2, 0x01, 0x06]), Some(0x03C1));
        assert_eq!(appearance(&[2, 0x01, 0x06]), None);
        // A zero length ends the data.
        assert_eq!(fields(&[0, 3, 0x19, 1, 2]).count(), 0);
    }

    #[test]
    fn events_split_across_transfers_are_put_together() {
        let mut r = Reassembly::events();
        // A 20-byte event over a 16-byte endpoint, then two small events in
        // one transfer.
        let event: Vec<u8> = [0x0E, 18].iter().copied().chain(0..18).collect();
        assert!(r.push(&event[..16]).is_empty());
        assert_eq!(r.push(&event[16..]), [event.clone()]);
        let two = [0x0F, 4, 0, 1, 3, 0x0C, 0x01, 1, 0];
        assert_eq!(r.push(&two), [two[..6].to_vec(), two[6..].to_vec()]);
    }

    #[test]
    fn acl_packets_split_across_transfers_are_put_together() {
        let mut r = Reassembly::acl();
        let packet = [0x01, 0x20, 5, 0, 1, 0, 0x40, 0, 0xA1];
        assert!(r.push(&packet[..3]).is_empty());
        assert_eq!(r.push(&packet[3..]), [packet.to_vec()]);
        r.push(&packet[..5]);
        r.clear();
        assert_eq!(r.push(&packet), [packet.to_vec()]);
    }
}
