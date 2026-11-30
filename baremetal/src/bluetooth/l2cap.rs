//! L2CAP, the channels inside a connection: ACL packets and how frames
//! are cut into them and put back together, and the signalling that opens
//! and closes channels (classic: HID's two channels, SDP; LE: parameter
//! updates). Basic mode only, which is what HID and SDP use. Pure: tested
//! with hand-built frames.

use alloc::vec::Vec;

/// Fixed channels.
pub const SIGNALING: u16 = 0x0001;
pub const ATT: u16 = 0x0004;
pub const LE_SIGNALING: u16 = 0x0005;
pub const SMP: u16 = 0x0006;
/// The first channel ID given to a dynamic channel.
const FIRST_DYNAMIC: u16 = 0x0040;

/// Protocol/service multiplexers.
pub const PSM_SDP: u16 = 0x0001;
pub const PSM_HID_CONTROL: u16 = 0x0011;
pub const PSM_HID_INTERRUPT: u16 = 0x0013;

/// The MTU every basic mode channel takes without saying.
pub const DEFAULT_MTU: u16 = 672;

// Signalling commands.
const COMMAND_REJECT: u8 = 0x01;
const CONNECTION_REQUEST: u8 = 0x02;
const CONNECTION_RESPONSE: u8 = 0x03;
const CONFIGURATION_REQUEST: u8 = 0x04;
const CONFIGURATION_RESPONSE: u8 = 0x05;
const DISCONNECTION_REQUEST: u8 = 0x06;
const DISCONNECTION_RESPONSE: u8 = 0x07;
const ECHO_REQUEST: u8 = 0x08;
const ECHO_RESPONSE: u8 = 0x09;
const INFORMATION_REQUEST: u8 = 0x0A;
const INFORMATION_RESPONSE: u8 = 0x0B;
const PARAMETER_UPDATE_REQUEST: u8 = 0x12;
const PARAMETER_UPDATE_RESPONSE: u8 = 0x13;

// Connection results.
pub const SUCCESS: u16 = 0;
pub const PENDING: u16 = 1;
pub const PSM_NOT_SUPPORTED: u16 = 2;
#[cfg(test)]
pub const SECURITY_BLOCK: u16 = 3;

// ── ACL packets ──

/// An ACL packet: the handle with its packet boundary flags (first or
/// continuing; a first packet to an LE link is "not flushable"), the
/// length, the data.
pub fn acl(handle: u16, first: bool, le: bool, data: &[u8]) -> Vec<u8> {
    let boundary: u16 = match (first, le) {
        (false, _) => 0b01,
        (true, true) => 0b00,
        (true, false) => 0b10,
    };
    let mut packet = Vec::with_capacity(4 + data.len());
    packet.extend_from_slice(&(handle & 0x0FFF | boundary << 12).to_le_bytes());
    packet.extend_from_slice(&(data.len() as u16).to_le_bytes());
    packet.extend_from_slice(data);
    packet
}

/// An L2CAP frame (basic header: length, channel) on `cid`.
pub fn frame(cid: u16, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    frame.extend_from_slice(&cid.to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// A frame as ACL packets of at most `mtu` bytes of data each.
pub fn fragment(handle: u16, le: bool, frame: &[u8], mtu: usize) -> Vec<Vec<u8>> {
    let mtu = mtu.max(1);
    frame.chunks(mtu).enumerate().map(|(i, chunk)| acl(handle, i == 0, le, chunk)).collect()
}

/// An ACL packet's handle, whether it starts a frame, and its data.
pub fn parse_acl(packet: &[u8]) -> Option<(u16, bool, &[u8])> {
    let word = u16::from_le_bytes([*packet.first()?, *packet.get(1)?]);
    let length = u16::from_le_bytes([*packet.get(2)?, *packet.get(3)?]) as usize;
    let data = packet.get(4..4 + length)?;
    Some((word & 0x0FFF, (word >> 12) & 0b11 != 0b01, data))
}

/// Puts a connection's frames back together from its ACL packets.
#[derive(Clone, Debug, Default)]
pub struct Recombine {
    buffer: Vec<u8>,
}

impl Recombine {
    /// An ACL packet's data; the frame it completes, as (channel, payload).
    pub fn push(&mut self, first: bool, data: &[u8]) -> Option<(u16, Vec<u8>)> {
        if first {
            self.buffer.clear();
        } else if self.buffer.is_empty() {
            // A continuation of nothing (its start was lost).
            return None;
        }
        self.buffer.extend_from_slice(data);
        if self.buffer.len() < 4 {
            return None;
        }
        let length = u16::from_le_bytes([self.buffer[0], self.buffer[1]]) as usize;
        if self.buffer.len() < 4 + length {
            return None;
        }
        let cid = u16::from_le_bytes([self.buffer[2], self.buffer[3]]);
        let payload = self.buffer[4..4 + length].to_vec();
        self.buffer.clear();
        Some((cid, payload))
    }
}

// ── Signalling ──

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Our connection request is out.
    Connecting,
    /// The peer's request is answered "pending" until the link is secure.
    Pending { id: u8 },
    /// Configuring: whether the peer accepted ours, and we theirs.
    Config { ours: bool, theirs: bool },
    Open,
    /// Our disconnection request is out.
    Closing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel {
    pub psm: u16,
    pub local: u16,
    pub remote: u16,
    pub state: State,
    /// What the peer takes in a frame.
    pub remote_mtu: u16,
}

/// What signalling did to channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelEvent {
    Opened { local: u16, psm: u16 },
    Closed { local: u16, psm: u16 },
    /// Our connection request was turned down.
    Refused { psm: u16, result: u16 },
    /// An LE peripheral asks for other connection parameters (granted:
    /// the host updates the connection).
    ParameterUpdate { min: u16, max: u16, latency: u16, timeout: u16 },
}

/// Whether a peer may open a channel to a PSM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accept {
    Yes,
    /// Later (when the link is encrypted): `accept_pending`.
    Pending,
    No,
}

/// The signalling channel of one connection and the channels it opened.
#[derive(Clone, Debug)]
pub struct Signaling {
    pub le: bool,
    next_id: u8,
    pub channels: Vec<Channel>,
}

/// Frames to send (each a whole L2CAP frame) and what happened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub frames: Vec<Vec<u8>>,
    pub events: Vec<ChannelEvent>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

impl Signaling {
    pub fn new(le: bool) -> Self {
        Self { le, next_id: 1, channels: Vec::new() }
    }

    fn cid(&self) -> u16 {
        if self.le {
            LE_SIGNALING
        } else {
            SIGNALING
        }
    }

    fn id(&mut self) -> u8 {
        let id = self.next_id;
        self.next_id = if id == 0xFF { 1 } else { id + 1 };
        id
    }

    /// A signalling command frame.
    fn command(&self, code: u8, id: u8, data: &[u8]) -> Vec<u8> {
        let mut payload = Vec::with_capacity(4 + data.len());
        payload.push(code);
        payload.push(id);
        payload.extend_from_slice(&(data.len() as u16).to_le_bytes());
        payload.extend_from_slice(data);
        frame(self.cid(), &payload)
    }

    fn free_cid(&self) -> u16 {
        (FIRST_DYNAMIC..).find(|c| !self.channels.iter().any(|ch| ch.local == *c)).unwrap_or(FIRST_DYNAMIC)
    }

    pub fn channel(&self, local: u16) -> Option<&Channel> {
        self.channels.iter().find(|c| c.local == local)
    }

    /// The open channel to `psm`.
    pub fn open(&self, psm: u16) -> Option<&Channel> {
        self.channels.iter().find(|c| c.psm == psm && c.state == State::Open)
    }

    /// Open a channel to `psm`: its local ID, and the request.
    pub fn connect(&mut self, psm: u16) -> (u16, Vec<u8>) {
        let local = self.free_cid();
        self.channels.push(Channel { psm, local, remote: 0, state: State::Connecting, remote_mtu: DEFAULT_MTU });
        let id = self.id();
        let mut data = psm.to_le_bytes().to_vec();
        data.extend_from_slice(&local.to_le_bytes());
        (local, self.command(CONNECTION_REQUEST, id, &data))
    }

    /// Close a channel.
    pub fn disconnect(&mut self, local: u16) -> Option<Vec<u8>> {
        let id = self.id();
        let channel = self.channels.iter_mut().find(|c| c.local == local)?;
        channel.state = State::Closing;
        let mut data = channel.remote.to_le_bytes().to_vec();
        data.extend_from_slice(&local.to_le_bytes());
        Some(self.command(DISCONNECTION_REQUEST, id, &data))
    }

    fn connection_response(&self, id: u8, local: u16, remote: u16, result: u16, status: u16) -> Vec<u8> {
        let mut data = local.to_le_bytes().to_vec();
        data.extend_from_slice(&remote.to_le_bytes());
        data.extend_from_slice(&result.to_le_bytes());
        data.extend_from_slice(&status.to_le_bytes());
        self.command(CONNECTION_RESPONSE, id, &data)
    }

    /// Our configuration request (no options: the defaults suit HID).
    fn configure(&mut self, remote: u16) -> Vec<u8> {
        let id = self.id();
        let mut data = remote.to_le_bytes().to_vec();
        data.extend_from_slice(&0u16.to_le_bytes());
        self.command(CONFIGURATION_REQUEST, id, &data)
    }

    /// Answer the requests left pending (the link is secure now).
    pub fn accept_pending(&mut self) -> Outcome {
        let mut out = Outcome::default();
        let pending: Vec<(u8, u16, u16)> = self
            .channels
            .iter()
            .filter_map(|c| match c.state {
                State::Pending { id } => Some((id, c.local, c.remote)),
                _ => None,
            })
            .collect();
        for (id, local, remote) in pending {
            out.frames.push(self.connection_response(id, local, remote, SUCCESS, 0));
            out.frames.push(self.configure(remote));
            if let Some(c) = self.channels.iter_mut().find(|c| c.local == local) {
                c.state = State::Config { ours: false, theirs: false };
            }
        }
        out
    }

    /// A frame that came on the signalling channel. `accept` says whether
    /// a peer may open a channel to a PSM.
    pub fn receive(&mut self, payload: &[u8], accept: &dyn Fn(u16) -> Accept) -> Outcome {
        let mut out = Outcome::default();
        let mut at = 0;
        // (Classic signalling frames may hold several commands.)
        while at + 4 <= payload.len() {
            let code = payload[at];
            let id = payload[at + 1];
            let length = u16::from_le_bytes([payload[at + 2], payload[at + 3]]) as usize;
            let Some(data) = payload.get(at + 4..at + 4 + length) else { break };
            at += 4 + length;
            if self.handle(code, id, data, accept, &mut out).is_none() {
                // Not understood (or malformed).
                out.frames.push(self.command(COMMAND_REJECT, id, &[0, 0]));
            }
            if self.le {
                break;
            }
        }
        out
    }

    fn handle(&mut self, code: u8, id: u8, data: &[u8], accept: &dyn Fn(u16) -> Accept, out: &mut Outcome) -> Option<()> {
        match (code, self.le) {
            (CONNECTION_REQUEST, false) => {
                let psm = u16_at(data, 0)?;
                let remote = u16_at(data, 2)?;
                match accept(psm) {
                    Accept::No => out.frames.push(self.connection_response(id, 0, remote, PSM_NOT_SUPPORTED, 0)),
                    decision => {
                        let local = self.free_cid();
                        let pending = decision == Accept::Pending;
                        let state = if pending { State::Pending { id } } else { State::Config { ours: false, theirs: false } };
                        self.channels.push(Channel { psm, local, remote, state, remote_mtu: DEFAULT_MTU });
                        if pending {
                            // Authentication pending.
                            out.frames.push(self.connection_response(id, local, remote, PENDING, 1));
                        } else {
                            out.frames.push(self.connection_response(id, local, remote, SUCCESS, 0));
                            out.frames.push(self.configure(remote));
                        }
                    }
                }
            }
            (CONNECTION_RESPONSE, false) => {
                let remote = u16_at(data, 0)?;
                let local = u16_at(data, 2)?;
                let result = u16_at(data, 4)?;
                let index = self.channels.iter().position(|c| c.local == local && c.state == State::Connecting)?;
                match result {
                    SUCCESS => {
                        self.channels[index].remote = remote;
                        self.channels[index].state = State::Config { ours: false, theirs: false };
                        out.frames.push(self.configure(remote));
                    }
                    PENDING => {}
                    result => {
                        let channel = self.channels.remove(index);
                        out.events.push(ChannelEvent::Refused { psm: channel.psm, result });
                    }
                }
            }
            (CONFIGURATION_REQUEST, false) => {
                let local = u16_at(data, 0)?;
                let flags = u16_at(data, 2)?;
                let Some(index) = self.channels.iter().position(|c| c.local == local) else {
                    // Invalid channel ID.
                    let mut reject = 2u16.to_le_bytes().to_vec();
                    reject.extend_from_slice(&local.to_le_bytes());
                    reject.extend_from_slice(&0u16.to_le_bytes());
                    out.frames.push(self.command(COMMAND_REJECT, id, &reject));
                    return Some(());
                };
                // Options: take the MTU, accept the rest as they are.
                let mut options = &data[4.min(data.len())..];
                while options.len() >= 2 {
                    let (kind, length) = (options[0] & 0x7F, options[1] as usize);
                    let Some(value) = options.get(2..2 + length) else { break };
                    if kind == 1 && length == 2 {
                        self.channels[index].remote_mtu = u16::from_le_bytes([value[0], value[1]]);
                    }
                    options = &options[2 + length..];
                }
                let remote = self.channels[index].remote;
                let mut response = remote.to_le_bytes().to_vec();
                response.extend_from_slice(&(flags & 1).to_le_bytes());
                response.extend_from_slice(&SUCCESS.to_le_bytes());
                out.frames.push(self.command(CONFIGURATION_RESPONSE, id, &response));
                if flags & 1 == 0 {
                    self.configured(index, false, out);
                }
            }
            (CONFIGURATION_RESPONSE, false) => {
                let local = u16_at(data, 0)?;
                let result = u16_at(data, 4)?;
                let index = self.channels.iter().position(|c| c.local == local)?;
                if result == SUCCESS {
                    self.configured(index, true, out);
                } else {
                    // Our (empty) configuration refused: give up on it.
                    if let Some(frame) = self.disconnect(local) {
                        out.frames.push(frame);
                    }
                }
            }
            (DISCONNECTION_REQUEST, false) => {
                let local = u16_at(data, 0)?;
                let remote = u16_at(data, 2)?;
                let mut response = local.to_le_bytes().to_vec();
                response.extend_from_slice(&remote.to_le_bytes());
                out.frames.push(self.command(DISCONNECTION_RESPONSE, id, &response));
                if let Some(index) = self.channels.iter().position(|c| c.local == local) {
                    let channel = self.channels.remove(index);
                    out.events.push(ChannelEvent::Closed { local, psm: channel.psm });
                }
            }
            (DISCONNECTION_RESPONSE, false) => {
                let local = u16_at(data, 2)?;
                if let Some(index) = self.channels.iter().position(|c| c.local == local) {
                    let channel = self.channels.remove(index);
                    out.events.push(ChannelEvent::Closed { local, psm: channel.psm });
                }
            }
            (ECHO_REQUEST, false) => out.frames.push(self.command(ECHO_RESPONSE, id, data)),
            (INFORMATION_REQUEST, false) => {
                let kind = u16_at(data, 0)?;
                let mut response = kind.to_le_bytes().to_vec();
                match kind {
                    // Extended features: none.
                    2 => {
                        response.extend_from_slice(&SUCCESS.to_le_bytes());
                        response.extend_from_slice(&0u32.to_le_bytes());
                    }
                    // Fixed channels: signalling.
                    3 => {
                        response.extend_from_slice(&SUCCESS.to_le_bytes());
                        response.extend_from_slice(&2u64.to_le_bytes());
                    }
                    _ => response.extend_from_slice(&1u16.to_le_bytes()),
                }
                out.frames.push(self.command(INFORMATION_RESPONSE, id, &response));
            }
            (COMMAND_REJECT | ECHO_RESPONSE | INFORMATION_RESPONSE, _) => {}
            (PARAMETER_UPDATE_REQUEST, true) => {
                let (min, max, latency, timeout) = (u16_at(data, 0)?, u16_at(data, 2)?, u16_at(data, 4)?, u16_at(data, 6)?);
                // Within what the specification allows: granted.
                let valid = (6..=3200).contains(&min) && min <= max && max <= 3200 && latency <= 499 && (10..=3200).contains(&timeout);
                out.frames.push(self.command(PARAMETER_UPDATE_RESPONSE, id, &(!valid as u16).to_le_bytes()));
                if valid {
                    out.events.push(ChannelEvent::ParameterUpdate { min, max, latency, timeout });
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// One side of a channel's configuration is done (`ours`: the peer
    /// accepted ours).
    fn configured(&mut self, index: usize, ours_done: bool, out: &mut Outcome) {
        let channel = &mut self.channels[index];
        if let State::Config { ours, theirs } = channel.state {
            let (ours, theirs) = if ours_done { (true, theirs) } else { (ours, true) };
            channel.state = if ours && theirs { State::Open } else { State::Config { ours, theirs } };
            if channel.state == State::Open {
                out.events.push(ChannelEvent::Opened { local: channel.local, psm: channel.psm });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn command(code: u8, id: u8, data: &[u8]) -> Vec<u8> {
        let mut p = vec![code, id, data.len() as u8, 0];
        p.extend_from_slice(data);
        p
    }

    /// The signalling command in a frame: code, id, data.
    fn parse(frame: &[u8]) -> (u8, u8, Vec<u8>) {
        assert_eq!(u16::from_le_bytes([frame[2], frame[3]]), SIGNALING);
        (frame[4], frame[5], frame[8..].to_vec())
    }

    #[test]
    fn frames_are_cut_into_acl_packets_and_put_back_together() {
        let payload: Vec<u8> = (0..50).collect();
        let f = frame(0x0040, &payload);
        let packets = fragment(0x0001, false, &f, 27);
        assert_eq!(packets.len(), 2);
        // First: boundary 0b10 (classic), then continuing 0b01.
        assert_eq!(packets[0][..4], [0x01, 0x20, 27, 0]);
        assert_eq!(packets[1][..2], [0x01, 0x10]);
        let mut r = Recombine::default();
        let (h, first, data) = parse_acl(&packets[0]).unwrap();
        assert_eq!((h, first), (1, true));
        assert_eq!(r.push(first, data), None);
        let (_, first, data) = parse_acl(&packets[1]).unwrap();
        assert!(!first);
        assert_eq!(r.push(first, data), Some((0x0040, payload)));
        // LE's first packets are not flushable (0b00).
        assert_eq!(fragment(0x0040, true, &[1, 2], 27)[0][..2], [0x40, 0x00]);
        // A continuation without a start is dropped.
        assert_eq!(Recombine::default().push(false, &[1, 0, 4, 0, 9]), None);
    }

    #[test]
    fn we_open_a_channel_and_configure_it() {
        let mut s = Signaling::new(false);
        let (local, request) = s.connect(PSM_HID_CONTROL);
        assert_eq!(local, 0x40);
        assert_eq!(parse(&request), (CONNECTION_REQUEST, 1, vec![0x11, 0, 0x40, 0]));
        // Pending first, then success with the peer's channel 0x0070.
        let out = s.receive(&command(CONNECTION_RESPONSE, 1, &[0x70, 0, 0x40, 0, 1, 0, 0, 0]), &|_| Accept::No);
        assert!(out.frames.is_empty());
        let out = s.receive(&command(CONNECTION_RESPONSE, 1, &[0x70, 0, 0x40, 0, 0, 0, 0, 0]), &|_| Accept::No);
        assert_eq!(parse(&out.frames[0]), (CONFIGURATION_REQUEST, 2, vec![0x70, 0, 0, 0]));
        // Its configuration (an MTU of 48) accepted, ours accepted: open.
        let out = s.receive(&command(CONFIGURATION_REQUEST, 9, &[0x40, 0, 0, 0, 1, 2, 48, 0]), &|_| Accept::No);
        assert_eq!(parse(&out.frames[0]), (CONFIGURATION_RESPONSE, 9, vec![0x70, 0, 0, 0, 0, 0]));
        assert!(out.events.is_empty());
        let out = s.receive(&command(CONFIGURATION_RESPONSE, 2, &[0x40, 0, 0, 0, 0, 0]), &|_| Accept::No);
        assert_eq!(out.events, [ChannelEvent::Opened { local: 0x40, psm: PSM_HID_CONTROL }]);
        let channel = s.open(PSM_HID_CONTROL).unwrap();
        assert_eq!((channel.remote, channel.remote_mtu), (0x70, 48));
        // Closed by us.
        let request = s.disconnect(0x40).unwrap();
        assert_eq!(parse(&request), (DISCONNECTION_REQUEST, 3, vec![0x70, 0, 0x40, 0]));
        let out = s.receive(&command(DISCONNECTION_RESPONSE, 3, &[0x70, 0, 0x40, 0]), &|_| Accept::No);
        assert_eq!(out.events, [ChannelEvent::Closed { local: 0x40, psm: PSM_HID_CONTROL }]);
        assert!(s.channels.is_empty());
    }

    #[test]
    fn a_refused_connection_is_reported() {
        let mut s = Signaling::new(false);
        s.connect(PSM_HID_INTERRUPT);
        let out = s.receive(&command(CONNECTION_RESPONSE, 1, &[0, 0, 0x40, 0, 3, 0, 0, 0]), &|_| Accept::No);
        assert_eq!(out.events, [ChannelEvent::Refused { psm: PSM_HID_INTERRUPT, result: SECURITY_BLOCK }]);
        assert!(s.channels.is_empty());
    }

    #[test]
    fn a_device_reconnecting_opens_its_channels_once_the_link_is_secure() {
        let mut s = Signaling::new(false);
        let out = s.receive(&command(CONNECTION_REQUEST, 5, &[0x11, 0, 0x41, 0]), &|psm| if psm == PSM_HID_CONTROL { Accept::Pending } else { Accept::No });
        // Pending, authentication pending.
        assert_eq!(parse(&out.frames[0]), (CONNECTION_RESPONSE, 5, vec![0x40, 0, 0x41, 0, 1, 0, 1, 0]));
        let out = s.accept_pending();
        assert_eq!(parse(&out.frames[0]), (CONNECTION_RESPONSE, 5, vec![0x40, 0, 0x41, 0, 0, 0, 0, 0]));
        assert_eq!(parse(&out.frames[1]).0, CONFIGURATION_REQUEST);
        // To a PSM nobody serves.
        let out = s.receive(&command(CONNECTION_REQUEST, 6, &[0x17, 0, 0x42, 0]), &|_| Accept::No);
        assert_eq!(parse(&out.frames[0]), (CONNECTION_RESPONSE, 6, vec![0, 0, 0x42, 0, 2, 0, 0, 0]));
    }

    #[test]
    fn the_peer_closes_a_channel() {
        let mut s = Signaling::new(false);
        s.receive(&command(CONNECTION_REQUEST, 5, &[0x13, 0, 0x41, 0]), &|_| Accept::Yes);
        let out = s.receive(&command(DISCONNECTION_REQUEST, 7, &[0x40, 0, 0x41, 0]), &|_| Accept::Yes);
        assert_eq!(parse(&out.frames[0]), (DISCONNECTION_RESPONSE, 7, vec![0x40, 0, 0x41, 0]));
        assert_eq!(out.events, [ChannelEvent::Closed { local: 0x40, psm: PSM_HID_INTERRUPT }]);
    }

    #[test]
    fn information_echo_and_unknown_requests_are_answered() {
        let mut s = Signaling::new(false);
        let out = s.receive(&command(INFORMATION_REQUEST, 1, &[2, 0]), &|_| Accept::No);
        assert_eq!(parse(&out.frames[0]), (INFORMATION_RESPONSE, 1, vec![2, 0, 0, 0, 0, 0, 0, 0]));
        let out = s.receive(&command(ECHO_REQUEST, 2, &[9]), &|_| Accept::No);
        assert_eq!(parse(&out.frames[0]), (ECHO_RESPONSE, 2, vec![9]));
        let out = s.receive(&command(0x77, 3, &[]), &|_| Accept::No);
        assert_eq!(parse(&out.frames[0]), (COMMAND_REJECT, 3, vec![0, 0]));
        // Two commands in one frame.
        let mut two = command(ECHO_REQUEST, 4, &[]);
        two.extend(command(ECHO_REQUEST, 5, &[]));
        assert_eq!(s.receive(&two, &|_| Accept::No).frames.len(), 2);
    }

    #[test]
    fn le_parameter_updates_within_limits_are_granted() {
        let mut s = Signaling::new(true);
        let out = s.receive(&command(PARAMETER_UPDATE_REQUEST, 1, &[6, 0, 12, 0, 0, 0, 200, 0]), &|_| Accept::No);
        assert_eq!(out.frames[0][2..4], LE_SIGNALING.to_le_bytes());
        assert_eq!(out.frames[0][4..], [PARAMETER_UPDATE_RESPONSE, 1, 2, 0, 0, 0]);
        assert_eq!(out.events, [ChannelEvent::ParameterUpdate { min: 6, max: 12, latency: 0, timeout: 200 }]);
        let out = s.receive(&command(PARAMETER_UPDATE_REQUEST, 2, &[12, 0, 6, 0, 0, 0, 200, 0]), &|_| Accept::No);
        assert_eq!(out.frames[0][4..], [PARAMETER_UPDATE_RESPONSE, 2, 2, 0, 1, 0]);
        assert!(out.events.is_empty());
    }
}
